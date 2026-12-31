//! Presentation details read from an executable: a friendly product name and its real icon.
//! Nothing here launches the program or changes its files.

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

const ICON_SIZE: i32 = 96;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgramCategory {
    WeChatMiniProgram,
}

impl ProgramCategory {
    pub fn display_name(self) -> &'static str {
        match self { Self::WeChatMiniProgram => "微信小程序" }
    }
}

/// Weixin 4.x hosts every mini program in this shared runtime, including windows shown from a
/// long-lived hidden process. The window title belongs to one mini program and is never identity.
#[optimize(speed)]
pub fn category(exe: &str) -> Option<ProgramCategory> {
    let key = crate::model::exe_key(exe);
    const RUNTIME_SUFFIXES: [&str; 2] = [
        r"\tencent\xwechat\xplugin\plugins\radiumwmpf\wechatappex.exe",
        r"\tencent\xwechat\plugin\plugins\radiumwmpf\wechatappex.exe",
    ];
    RUNTIME_SUFFIXES.iter().any(|suffix| key.ends_with(suffix)).then_some(ProgramCategory::WeChatMiniProgram)
}

/// Read `FileDescription`, then `ProductName`, from the executable's version resource.
/// Missing resources, or names made only of qualifiers, fall back to the executable stem.
pub fn display_name(exe: &str) -> String {
    if let Some(category) = category(exe) { return category.display_name().to_string(); }
    use std::collections::HashMap;
    use std::sync::{Mutex, OnceLock};
    static NAMES: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    let key = crate::model::exe_key(exe);
    let cache = NAMES.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(name) = cache.lock().ok().and_then(|map| map.get(&key).cloned()) { return name; }
    let name = version_resource_name(exe)
        .map(|name| clean_program_name(&name))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| {
            let fallback = std::path::Path::new(exe).file_stem().and_then(|s| s.to_str()).unwrap_or(exe);
            clean_program_name(fallback)
        });
    if let Ok(mut map) = cache.lock() { map.insert(key, name.clone()); }
    name
}

fn version_resource_name(exe: &str) -> Option<String> {
    let wide_path = wide(exe);
    let mut handle = 0u32;
    let size = unsafe { GetFileVersionInfoSizeW(wide_path.as_ptr(), &mut handle) };
    if size == 0 { return None; }
    let mut data = vec![0u8; size as usize];
    if unsafe { GetFileVersionInfoW(wide_path.as_ptr(), 0, size, data.as_mut_ptr().cast()) } == 0 { return None; }

    let mut translations: Vec<(u16, u16)> = Vec::new();
    let mut ptr = ptr::null_mut::<c_void>();
    let mut len = 0u32;
    let translation_path = wide("\\VarFileInfo\\Translation");
    if unsafe { VerQueryValueW(data.as_ptr().cast(), translation_path.as_ptr(), &mut ptr, &mut len) } != 0
        && !ptr.is_null() && len >= 4 {
        let words = unsafe { std::slice::from_raw_parts(ptr as *const u32, (len as usize) / 4) };
        translations.extend(words.iter().map(|word| ((*word & 0xffff) as u16, (*word >> 16) as u16)));
    }
    // Some hand-written resources omit the translation table; try the usual English/neutral blocks.
    for common in [(0x0409u16, 0x04b0u16), (0x0409, 0x04e4), (0x0000, 0x04b0)] {
        if !translations.contains(&common) { translations.push(common); }
    }
    for key in ["FileDescription", "ProductName"] {
        for &(lang, codepage) in &translations {
            let block = format!("\\StringFileInfo\\{:04x}{:04x}\\{}", lang, codepage, key);
            if let Some(value) = version_string(&data, &wide(&block)) {
                if !clean_program_name(&value).is_empty() { return Some(value); }
            }
        }
    }
    None
}

fn version_string(data: &[u8], subblock: &[u16]) -> Option<String> {
    let mut ptr = ptr::null_mut::<c_void>();
    let mut len = 0u32;
    if unsafe { VerQueryValueW(data.as_ptr().cast(), subblock.as_ptr(), &mut ptr, &mut len) } == 0 || ptr.is_null() || len == 0 { return None; }
    let units = unsafe { std::slice::from_raw_parts(ptr as *const u16, len as usize) };
    let value = String::from_utf16_lossy(units).trim_end_matches('\0').trim().to_string();
    (!value.is_empty()).then_some(value)
}

/// Remove trailing qualifiers such as `x64`, `64-bit`, `v1.2.3`, `版本 1.2` and their brackets.
/// Qualifiers need a separator before them, so brand names like `7-Zip` and `FooX64` stay intact.
pub fn clean_program_name(raw: &str) -> String {
    let mut name = raw.trim().trim_matches('"').trim();
    if name.len() > 4 && name.is_char_boundary(name.len() - 4) && name[name.len() - 4..].eq_ignore_ascii_case(".exe") { name = &name[..name.len() - 4]; }
    let original = name.trim();
    let cleaned = strip_qualifiers(original);
    if cleaned.is_empty() { original.to_string() } else { cleaned }
}

fn strip_qualifiers(input: &str) -> String {
    let mut value = input.trim().to_string();
    loop {
        let next = strip_one_qualifier(&value);
        match next {
            Some(rest) if rest.len() < value.len() => value = rest,
            _ => return value,
        }
    }
}

fn strip_one_qualifier(value: &str) -> Option<String> {
    let trimmed = value.trim_end_matches(|c: char| is_separator(c) || c.is_whitespace());
    if trimmed.is_empty() { return Some(String::new()); }
    // A trailing bracket is removed only when everything inside is a qualifier phrase.
    let closing = trimmed.chars().next_back()?;
    let opening = match closing { ')' => '(', '）' => '（', ']' => '[', '】' => '【', _ => '\0' };
    if opening != '\0' {
        if let Some(index) = trimmed.rfind(opening) {
            let inside = &trimmed[index + opening.len_utf8()..trimmed.len() - closing.len_utf8()];
            if !inside.trim().is_empty() && strip_qualifiers(inside).is_empty() {
                return Some(trimmed[..index].trim_end_matches(|c: char| is_separator(c) || c.is_whitespace()).to_string());
            }
        }
    }
    for token in ARCH_TOKENS {
        if let Some(start) = trailing_token_start(trimmed, token) {
            return Some(trimmed[..start].trim_end_matches(|c: char| is_separator(c) || c.is_whitespace()).to_string());
        }
    }
    for token in ["版本", "version", "ver"] {
        if let Some(start) = trailing_token_start(trimmed, token) {
            return Some(trimmed[..start].trim_end_matches(|c: char| is_separator(c) || c.is_whitespace()).to_string());
        }
    }
    if let Some(start) = dotted_version_start(trimmed) {
        return Some(trimmed[..start].trim_end_matches(|c: char| is_separator(c) || c.is_whitespace()).to_string());
    }
    None
}

const ARCH_TOKENS: [&str; 19] = ["x86_64", "x86-64", "amd64", "aarch64", "arm64", "x64", "x86", "win64", "win32", "ia32", "64-bit", "32-bit", "64bit", "32bit", "64 bit", "32 bit", "64 位", "32 位", "64位"];

fn is_separator(c: char) -> bool { matches!(c, '_' | '-' | '·' | ':' | '.' | '[' | '【') }

/// Find a trailing qualifier only when a separator precedes it. `位`/`位` forms may attach directly.
fn trailing_token_start(value: &str, token: &str) -> Option<usize> {
    if value.len() < token.len() { return None; }
    let start = value.len() - token.len();
    if !value.is_char_boundary(start) { return None; }
    let tail = &value[start..];
    let matches = if token.is_ascii() { tail.eq_ignore_ascii_case(token) } else { tail == token };
    if !matches { return None; }
    if start == 0 { return Some(0); }
    let before = value[..start].chars().next_back()?;
    if before.is_whitespace() || is_separator(before) || before == '(' || before == '（' || token.ends_with('位') { Some(start) } else { None }
}

/// Matches `v1.2`, `2.0.1`, `v1.2.3.4` as a whole trailing token. Plain years and names are untouched.
fn dotted_version_start(value: &str) -> Option<usize> {
    let trimmed = value.trim_end_matches(|c: char| is_separator(c) || c.is_whitespace());
    let bytes = trimmed.as_bytes();
    let mut i = bytes.len();
    while i > 0 && (bytes[i - 1].is_ascii_digit() || bytes[i - 1] == b'.') { i -= 1; }
    let digits = &trimmed[i..];
    if !digits.contains('.') || digits.starts_with('.') || digits.ends_with('.') || digits.contains("..") { return None; }
    if i > 0 && (bytes[i - 1] == b'v' || bytes[i - 1] == b'V') { i -= 1; }
    if i == 0 { return Some(0); }
    let before = trimmed[..i].chars().next_back()?;
    if before.is_whitespace() || is_separator(before) || before == '(' || before == '（' { Some(i) } else { None }
}

fn wide(value: &str) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    std::ffi::OsStr::new(value).encode_wide().chain(std::iter::once(0)).collect()
}

pub fn icon_data_url(exe: &str) -> Option<String> {
    let path = wide(exe);
    let mut icon = ptr::null_mut();
    let mut id = 0u32;
    let count = unsafe { PrivateExtractIconsW(path.as_ptr(), 0, ICON_SIZE, ICON_SIZE, &mut icon, &mut id, 1, 0) };
    if count == 0 || icon.is_null() {
        let mut info: SHFILEINFOW = unsafe { std::mem::zeroed() };
        let ok = unsafe { SHGetFileInfoW(path.as_ptr(), 0, &mut info, size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON) };
        if ok == 0 || info.hIcon.is_null() { return None; }
        icon = info.hIcon;
    }
    let _guard = IconHandle(icon);
    let rgba = render_icon(icon)?;
    let png = encode_png(ICON_SIZE as u32, ICON_SIZE as u32, &rgba).ok()?;
    use base64::Engine as _;
    Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(png)))
}

struct IconHandle(HICON);
impl Drop for IconHandle { fn drop(&mut self) { unsafe { DestroyIcon(self.0) }; } }

struct BitmapDc { dc: HDC, bitmap: HBITMAP, previous: HGDIOBJ }
impl Drop for BitmapDc {
    fn drop(&mut self) {
        unsafe { SelectObject(self.dc, self.previous); DeleteObject(self.bitmap); DeleteDC(self.dc); }
    }
}

fn render_icon(icon: HICON) -> Option<Vec<u8>> {
    let mut bmi: BITMAPINFO = unsafe { std::mem::zeroed() };
    bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = ICON_SIZE;
    bmi.bmiHeader.biHeight = -ICON_SIZE; // top-down: row zero is the top of the icon
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;
    unsafe {
        let dc = CreateCompatibleDC(ptr::null_mut());
        if dc.is_null() { return None; }
        let mut bits = ptr::null_mut::<c_void>();
        let bitmap = CreateDIBSection(dc, &bmi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
        if bitmap.is_null() || bits.is_null() { DeleteDC(dc); return None; }
        let previous = SelectObject(dc, bitmap);
        let surface = BitmapDc { dc, bitmap, previous };
        if DrawIconEx(surface.dc, 0, 0, icon, ICON_SIZE, ICON_SIZE, 0, ptr::null_mut(), DI_NORMAL) == 0 { return None; }
        let bgra = std::slice::from_raw_parts(bits as *const u8, (ICON_SIZE * ICON_SIZE * 4) as usize);
        Some(bgra_to_rgba(bgra))
    }
}

fn bgra_to_rgba(bgra: &[u8]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(bgra.len());
    let mut any_alpha = false;
    for px in bgra.chunks_exact(4) { if px[3] != 0 { any_alpha = true; break; } }
    for px in bgra.chunks_exact(4) {
        let (mut r, mut g, mut b, a) = (px[2], px[1], px[0], px[3]);
        if a == 0 {
            // Some legacy icons leave colour in fully transparent pixels; do not expose that fringe.
            r = 0; g = 0; b = 0;
        } else if a < 255 {
            // GDI alpha-blends into premultiplied colours; PNG stores straight alpha.
            r = (((r as u16 * 255) + a as u16 / 2) / a as u16).min(255) as u8;
            g = (((g as u16 * 255) + a as u16 / 2) / a as u16).min(255) as u8;
            b = (((b as u16 * 255) + a as u16 / 2) / a as u16).min(255) as u8;
        }
        rgba.extend_from_slice(&[r, g, b, if any_alpha { a } else { 255 }]);
    }
    rgba
}

fn encode_png(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, png::EncodingError> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(rgba)?;
    }
    Ok(out)
}

use windows_sys::Win32::Graphics::Gdi::{CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC, HGDIOBJ};
use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows_sys::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, DrawIconEx, PrivateExtractIconsW, DI_NORMAL, HICON};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn friendly_names_drop_arch_and_version_qualifiers() {
        assert_eq!(clean_program_name("Uninstall Tool"), "Uninstall Tool");
        assert_eq!(clean_program_name("Foo x64 v2.3.1"), "Foo");
        assert_eq!(clean_program_name("Bar (64-bit)"), "Bar");
        assert_eq!(clean_program_name("Bar（64位）"), "Bar");
        assert_eq!(clean_program_name("网易云音乐 版本 3.1.44 x64"), "网易云音乐");
        assert_eq!(clean_program_name("MyApp_win64_1.2.3"), "MyApp");
        assert_eq!(clean_program_name("示例 2.1.0 [x86]"), "示例");
        assert_eq!(clean_program_name("Foo - Version 2.0"), "Foo");
    }

    #[test]
    fn wechat_mini_programs_are_a_category_not_a_single_window_title() {
        let runtime = r"C:\Users\aiide\AppData\Roaming\Tencent\xwechat\XPlugin\Plugins\RadiumWMPF\WeChatAppEx.exe";
        let variant = "C:/USERS/AIIDE/appdata/roaming/tencent/XWeChat/xplugin/plugins/radiumwmpf/wechatappex.exe";
        let earlier_runtime_layout = r"C:\Users\aiide\AppData\Roaming\Tencent\xwechat\plugin\plugins\RadiumWMPF\WeChatAppEx.exe";
        assert_eq!(category(runtime), Some(ProgramCategory::WeChatMiniProgram));
        assert_eq!(category(variant), Some(ProgramCategory::WeChatMiniProgram));
        assert_eq!(category(earlier_runtime_layout), Some(ProgramCategory::WeChatMiniProgram));
        assert_eq!(display_name(runtime), "微信小程序");
        assert_eq!(display_name(variant), "微信小程序");
        for ordinary in [
            r"D:\Tencent\WeChat\Weixin\Weixin.exe",
            r"C:\Users\aiide\AppData\Roaming\Tencent\xwechat\plugin\plugins\RadiumWMPF\Helper.exe",
            r"C:\Users\aiide\AppData\Roaming\Tencent\xwechat\plugin\plugins\Other\WeChatAppEx.exe",
            r"D:\Other\WeChatAppEx.exe",
            r"C:\Users\aiide\AppData\Roaming\Tencent\xwechat\plugin\plugins\RadiumWMPF\WeChatAppEx.exe.bak",
        ] { assert_eq!(category(ordinary), None, "{ordinary}"); }
    }

    #[test]
    fn real_brand_names_and_attached_markers_survive() {
        for name in ["7-Zip", "WinRAR", "foobar2000", "FooX64", "Studio 2024", "MPC-HC x64 edition"] {
            assert_eq!(clean_program_name(name), name);
        }
    }

    #[test]
    fn suffix_only_name_falls_back_instead_of_disappearing() {
        assert_eq!(clean_program_name("x64"), "x64");
        assert_eq!(clean_program_name("Foo.exe"), "Foo");
        assert_eq!(clean_program_name("   "), "");
    }

    #[test]
    fn png_round_trip_keeps_rgba_size_and_alpha() {
        let pixels: Vec<u8> = (0..(4 * 3 * 4)).map(|i| i as u8).collect();
        let png = encode_png(4, 3, &pixels).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let decoder = png::Decoder::new(std::io::Cursor::new(png));
        let mut reader = decoder.read_info().unwrap();
        let mut decoded = vec![0u8; reader.output_buffer_size().unwrap_or(pixels.len())];
        let info = reader.next_frame(&mut decoded).unwrap();
        assert_eq!((info.width, info.height), (4, 3));
        assert_eq!(&decoded[..info.buffer_size()], &pixels[..]);
    }

    #[test]
    fn premultiplied_and_opaque_pixels_convert_to_straight_rgba() {
        let rgba = bgra_to_rgba(&[128, 64, 32, 128, 10, 20, 30, 255, 1, 2, 3, 0]);
        assert_eq!(rgba, vec![64, 128, 255, 128, 30, 20, 10, 255, 0, 0, 0, 0]);
    }
}
