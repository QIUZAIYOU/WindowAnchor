#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! WindowAnchor 安装器（CPUI 原生界面）：内嵌主程序，支持安装、升级、修复、静默安装与卸载。
use cpui::{App, Color, IconName, Options, Theme, Ui};
use std::fs;
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::Duration;
use winreg::enums::{HKEY_CURRENT_USER, KEY_WRITE};
use winreg::RegKey;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const PAYLOAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/payload.exe"));
const PRODUCT: &str = "WindowAnchor";
const PUBLISHER: &str = "QIUZAIYOU";
const DEFAULT_TARGET: &str = r"D:\QIAN\WindowAnchor";
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\WindowAnchor";
const MANU_PRODUCT_KEY: &str = r"Software\QIUZAIYOU\WindowAnchor";
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn wide(text: &str) -> Vec<u16> { text.encode_utf16().chain(std::iter::once(0)).collect() }

fn is_elevated() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 { return false; }
        let mut elevation: TOKEN_ELEVATION = std::mem::zeroed();
        let mut returned = 0u32;
        let ok = GetTokenInformation(token, TokenElevation, &mut elevation as *mut _ as *mut _, std::mem::size_of::<TOKEN_ELEVATION>() as u32, &mut returned);
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

fn relaunch_elevated() -> bool {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let Ok(exe) = std::env::current_exe() else { return false };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let params = args.iter().map(|a| if a.contains(' ') || a.contains('"') { format!("\"{}\"", a.replace('"', "\\\"")) } else { a.clone() }).collect::<Vec<_>>().join(" ");
    let verb = wide("runas");
    let file = wide(&exe.to_string_lossy());
    let params_w = wide(&params);
    let result = unsafe {
        ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), if params.is_empty() { std::ptr::null() } else { params_w.as_ptr() }, std::ptr::null(), SW_SHOWNORMAL)
    };
    result as isize > 32
}

fn diag_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("WindowAnchor-Setup")
}

fn write_diag(line: &str) {
    let dir = diag_dir();
    let _ = fs::create_dir_all(&dir);
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(dir.join("installer-diagnostics.log")) {
        let _ = writeln!(f, "---- WindowAnchor {VERSION} ----\n{line}\nsource={:?}\ntarget={DEFAULT_TARGET}", std::env::current_exe().ok());
    }
}

fn installed() -> Option<(String, String)> {
    let root = RegKey::predef(HKEY_CURRENT_USER).open_subkey(UNINSTALL_KEY).ok()?;
    let version: String = root.get_value("DisplayVersion").ok()?;
    let location: String = root.get_value("InstallLocation").unwrap_or_default();
    (!version.trim().is_empty()).then_some((version, location.trim().trim_matches('"').to_string()))
}

fn registered_dir() -> Option<String> {
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey(MANU_PRODUCT_KEY).ok()?;
    let dir: String = key.get_value("").ok()?;
    let trimmed = dir.trim().trim_matches('"').trim_end_matches(['\\', '/']).to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn parts(v: &str) -> (u64, u64, u64) {
    let mut i = v.trim_start_matches('v').split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    (i.next().unwrap_or(0), i.next().unwrap_or(0), i.next().unwrap_or(0))
}

fn ps_quote(s: &str) -> String { s.replace('\'', "''") }

fn quiet_powershell(script: &str) -> std::io::Result<std::process::Output> {
    Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", script])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .output()
}

fn create_shortcuts(target: &Path) -> Result<(), String> {
    let exe = target.join("WindowAnchor.exe").to_string_lossy().to_string();
    let dir = target.to_string_lossy().to_string();
    let script = format!(
        "$ErrorActionPreference='Stop'; $ws = New-Object -ComObject WScript.Shell; $exe='{exe}'; $dir='{dir}'; $desk=[Environment]::GetFolderPath('Desktop'); $lnk=$ws.CreateShortcut((Join-Path $desk 'WindowAnchor.lnk')); $lnk.TargetPath=$exe; $lnk.WorkingDirectory=$dir; $lnk.IconLocation=\"$exe,0\"; $lnk.Save(); $programs=[Environment]::GetFolderPath('Programs'); $lnk2=$ws.CreateShortcut((Join-Path $programs 'WindowAnchor.lnk')); $lnk2.TargetPath=$exe; $lnk2.WorkingDirectory=$dir; $lnk2.IconLocation=\"$exe,0\"; $lnk2.Save()",
        exe = ps_quote(&exe), dir = ps_quote(&dir)
    );
    let out = quiet_powershell(&script).map_err(|e| format!("无法创建快捷方式：{e}"))?;
    if !out.status.success() { return Err(format!("创建快捷方式失败：{}", String::from_utf8_lossy(&out.stderr).trim())); }
    Ok(())
}

fn remove_shortcuts() -> Result<(), String> {
    let script = "$ErrorActionPreference='SilentlyContinue'; $desk=[Environment]::GetFolderPath('Desktop'); Remove-Item -LiteralPath (Join-Path $desk 'WindowAnchor.lnk') -Force -ErrorAction SilentlyContinue; $programs=[Environment]::GetFolderPath('Programs'); Remove-Item -LiteralPath (Join-Path $programs 'WindowAnchor.lnk') -Force -ErrorAction SilentlyContinue";
    let out = quiet_powershell(script).map_err(|e| format!("无法删除快捷方式：{e}"))?;
    if !out.status.success() { return Err(format!("删除快捷方式失败：{}", String::from_utf8_lossy(&out.stderr).trim())); }
    Ok(())
}

fn write_registry(target: &Path) -> Result<(), String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let dir = target.to_string_lossy().to_string();
    let (manu, _) = hkcu.create_subkey(MANU_PRODUCT_KEY).map_err(|e| format!("无法写入安装位置登记：{e}"))?;
    manu.set_value("", &dir).map_err(|e| format!("无法写入安装位置登记：{e}"))?;
    let (key, _) = hkcu.create_subkey(UNINSTALL_KEY).map_err(|e| format!("无法登记卸载信息：{e}"))?;
    let exe = target.join("WindowAnchor.exe").to_string_lossy().to_string();
    let uninst = target.join("uninstall.exe").to_string_lossy().to_string();
    let size_kb = (fs::metadata(target.join("WindowAnchor.exe")).map(|m| m.len()).unwrap_or(0) + fs::metadata(target.join("uninstall.exe")).map(|m| m.len()).unwrap_or(0)) / 1024;
    let values: Vec<(&str, String)> = vec![
        ("MainBinaryName", "WindowAnchor.exe".into()),
        ("DisplayName", PRODUCT.into()),
        ("DisplayIcon", format!("\"{exe}\"")),
        ("DisplayVersion", VERSION.into()),
        ("Publisher", PUBLISHER.into()),
        ("InstallLocation", format!("\"{dir}\"")),
        ("UninstallString", format!("\"{uninst}\"")),
        ("NoModify", "1".into()),
        ("NoRepair", "1".into()),
        ("EstimatedSize", size_kb.to_string()),
    ];
    for (name, value) in values {
        if name == "NoModify" || name == "NoRepair" || name == "EstimatedSize" {
            key.set_value(name, &value.parse::<u32>().unwrap_or(0)).map_err(|e| format!("无法登记卸载信息：{e}"))?;
        } else {
            key.set_value(name, &value).map_err(|e| format!("无法登记卸载信息：{e}"))?;
        }
    }
    Ok(())
}

fn kill_running() {
    // Never use /T here: when the updater launches this installer, the installer is a child of
    // the old WindowAnchor.exe, so a tree kill would terminate the installer itself mid-update.
    // The app is a single process; killing by image name is enough, and the rename loop retries.
    let _ = Command::new("taskkill")
        .args(["/IM", "WindowAnchor.exe", "/F"])
        .creation_flags(CREATE_NO_WINDOW)
        .stdout(Stdio::null()).stderr(Stdio::null()).status();
    std::thread::sleep(Duration::from_millis(450));
}

#[derive(Clone, Debug)]
enum InstallEvent { Progress(u32, String), Done(Result<(), String>) }

#[derive(Default)]
struct Tx { moved_exe: bool, moved_uninst: bool, placed_exe: bool, placed_uninst: bool }

fn rollback(target: &Path, backup: &Path, tx: &mut Tx) {
    if tx.placed_uninst { let _ = fs::remove_file(target.join("uninstall.exe")); tx.placed_uninst = false; }
    if tx.placed_exe { let _ = fs::remove_file(target.join("WindowAnchor.exe")); tx.placed_exe = false; }
    if tx.moved_uninst {
        if backup.join("uninstall.exe").is_file() { let _ = fs::rename(backup.join("uninstall.exe"), target.join("uninstall.exe")); }
        tx.moved_uninst = false;
    }
    if tx.moved_exe {
        if backup.join("WindowAnchor.exe").is_file() { let _ = fs::rename(backup.join("WindowAnchor.exe"), target.join("WindowAnchor.exe")); }
        tx.moved_exe = false;
    }
}

fn migrate_legacy_local(local: &Path, target: &Path) {
    if local.join("WindowAnchor").join("storage-location.json").is_file() { return; }
    let legacy = local.join("WindowAnchor");
    if !legacy.join("config.json").is_file() { return; }
    let data = target.join("data");
    if data.join("config.json").exists() { return; }
    let _ = fs::create_dir_all(&data);
    if let Ok(entries) = fs::read_dir(&legacy) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() { let _ = fs::copy(&path, data.join(entry.file_name())); }
        }
    }
}

fn install_payload(target: &Path, progress: impl Fn(u32, &str) + Send + 'static) -> Result<(), String> {
    if PAYLOAD.is_empty() { return Err("安装器没有内嵌程序文件，请先构建 WindowAnchor 并通过发布脚本重新生成安装器。".into()); }
    if installed().as_ref().is_some_and(|(v, _)| parts(v) > parts(VERSION)) {
        return Err("这台电脑上的版本比安装程序更新，不能通过它降级。".into());
    }
    let previous_dir = registered_dir();
    let stage = target.join(".windowanchor-setup");
    let backup = target.join(".windowanchor-previous");
    progress(4, "正在准备安装目录");
    fs::create_dir_all(target).map_err(|e| format!("无法访问安装位置 {}：{e}", target.display()))?;
    // Restore a previous interrupted transaction before touching anything.
    if backup.join("WindowAnchor.exe").is_file() && !target.join("WindowAnchor.exe").exists() {
        let _ = fs::rename(backup.join("WindowAnchor.exe"), target.join("WindowAnchor.exe"));
        if backup.join("uninstall.exe").is_file() { let _ = fs::rename(backup.join("uninstall.exe"), target.join("uninstall.exe")); }
    }
    let _ = fs::remove_dir_all(&backup);
    let _ = fs::remove_dir_all(&stage);
    progress(10, "正在关闭 WindowAnchor");
    kill_running();
    progress(18, "正在准备新版程序文件");
    fs::create_dir_all(&stage).map_err(|e| format!("无法创建暂存目录：{e}"))?;
    let staged_exe = stage.join("WindowAnchor.exe");
    fs::write(&staged_exe, PAYLOAD).map_err(|e| format!("无法写入新版程序文件：{e}"))?;
    let staged_uninst = stage.join("uninstall.exe");
    let me = std::env::current_exe().map_err(|e| format!("找不到安装器自身：{e}"))?;
    if me != target.join("uninstall.exe") {
        fs::copy(&me, &staged_uninst).map_err(|e| format!("无法准备卸载程序：{e}"))?;
    } else {
        fs::copy(&me, &staged_uninst).map_err(|e| format!("无法准备卸载程序：{e}"))?;
    }
    progress(38, "正在保留旧版本以便回滚");
    fs::create_dir_all(&backup).map_err(|e| format!("无法创建备份目录：{e}"))?;
    let mut tx = Tx::default();
    let old_exe = target.join("WindowAnchor.exe");
    if old_exe.exists() {
        let mut moved = false;
        let mut last_error = String::new();
        for attempt in 0..8 {
            match fs::rename(&old_exe, backup.join("WindowAnchor.exe")) { Ok(()) => { moved = true; break; } Err(e) => { last_error = e.to_string(); kill_running(); std::thread::sleep(Duration::from_millis(300)); } }
            let _ = attempt;
        }
        if !moved { let _ = fs::remove_dir_all(&stage); let _ = fs::remove_dir_all(&backup); return Err(format!("原程序文件被占用，无法替换：{last_error}")); }
        tx.moved_exe = true;
    }
    let old_uninst = target.join("uninstall.exe");
    if old_uninst.exists() {
        if let Err(e) = fs::rename(&old_uninst, backup.join("uninstall.exe")) {
            rollback(target, &backup, &mut tx);
            let _ = fs::remove_dir_all(&stage);
            let _ = fs::remove_dir_all(&backup);
            return Err(format!("旧的卸载程序被占用：{e}"));
        }
        tx.moved_uninst = true;
    }
    progress(56, "正在替换新版程序文件");
    if let Err(e) = fs::rename(&staged_exe, target.join("WindowAnchor.exe")) {
        rollback(target, &backup, &mut tx);
        let _ = fs::remove_dir_all(&stage); let _ = fs::remove_dir_all(&backup);
        let detail = format!("替换程序文件失败：{e}"); write_diag(&detail); return Err(detail);
    }
    tx.placed_exe = true;
    if let Err(e) = fs::rename(&staged_uninst, target.join("uninstall.exe")) {
        rollback(target, &backup, &mut tx);
        let _ = fs::remove_dir_all(&stage); let _ = fs::remove_dir_all(&backup);
        let detail = format!("替换卸载程序失败：{e}"); write_diag(&detail); return Err(detail);
    }
    tx.placed_uninst = true;
    let _ = fs::remove_file(backup.join("WindowAnchor.exe"));
    let _ = fs::remove_file(backup.join("uninstall.exe"));
    let _ = fs::remove_dir_all(&backup);
    let _ = fs::remove_dir_all(&stage);
    progress(70, "正在准备数据文件夹");
    for dir in ["data", "config", "logs"] { let _ = fs::create_dir_all(target.join(dir)); }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) { migrate_legacy_local(&local, target); }
    progress(80, "正在创建快捷方式");
    if let Err(e) = create_shortcuts(target) { write_diag(&e); return Err(e); }
    progress(88, "正在登记卸载信息");
    if let Err(e) = write_registry(target) { write_diag(&e); return Err(e); }
    progress(94, "正在核对安装结果");
    let ok = installed().map(|(v, _)| v == VERSION).unwrap_or(false);
    if !ok { return Err(format!("安装文件已写入，但没有在注册表中核对到 v{VERSION}。")); }
    // Clean only the two known binaries of a legacy previous install directory.
    if let Some(prev) = previous_dir {
        let prev_path = PathBuf::from(&prev);
        if !prev.trim().eq_ignore_ascii_case(&target.to_string_lossy()) {
            let _ = fs::remove_file(prev_path.join("WindowAnchor.exe"));
            let _ = fs::remove_file(prev_path.join("uninstall.exe"));
            let _ = fs::remove_dir(&prev_path);
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) { let _ = fs::remove_dir(local.join("Programs").join("WindowAnchor")); }
    progress(100, "安装完成");
    Ok(())
}

fn launch_app(target: &Path) -> Result<(), String> {
    let exe = target.join("WindowAnchor.exe");
    if !exe.is_file() { return Err("没有找到已安装的 WindowAnchor.exe。".into()); }
    Command::new(&exe).current_dir(target).spawn().map(|_| ()).map_err(|e| format!("无法启动 WindowAnchor：{e}"))
}

fn uninstall() -> Result<(), String> {
    let target = installed().map(|(_, loc)| PathBuf::from(loc)).filter(|p| p.join("WindowAnchor.exe").is_file()).unwrap_or_else(|| PathBuf::from(DEFAULT_TARGET));
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let had_install = target.join("WindowAnchor.exe").is_file() || installed().is_some();
    if !had_install { return Ok(()); }
    kill_running();
    let _ = remove_shortcuts();
    let _ = hkcu.delete_subkey_all(UNINSTALL_KEY);
    if let Ok(run) = hkcu.open_subkey_with_flags(RUN_KEY, KEY_WRITE) { let _ = run.delete_value("WindowAnchor"); }
    for name in ["WindowAnchor.exe", "uninstall.exe"] { let _ = fs::remove_file(target.join(name)); }
    let _ = fs::remove_dir_all(target.join(".windowanchor-setup"));
    let _ = fs::remove_dir_all(target.join(".windowanchor-previous"));
    let _ = fs::remove_dir(&target);
    // The uninstaller cannot delete itself while running; let cmd finish it after exit.
    let script = format!("ping -n 2 127.0.0.1 >nul & del /f /q \"{}\" >nul 2>nul & rmdir \"{}\" >nul 2>nul", target.join("uninstall.exe").display(), target.display());
    let _ = Command::new("cmd").args(["/C", &script]).creation_flags(CREATE_NO_WINDOW).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    Ok(())
}

fn apply_installer_icon() -> bool {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::Shell::ExtractIconExW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, SendMessageW, HICON, ICON_BIG, ICON_SMALL, WM_SETICON};
    let Ok(exe) = std::env::current_exe() else { return false };
    let exe_w: Vec<u16> = exe.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut found: isize = 0;
    unsafe extern "system" fn find(hwnd: HWND, data: LPARAM) -> i32 {
        let out = &mut *(data as *mut isize);
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        if pid != std::process::id() { return 1; }
        let len = unsafe { GetWindowTextLengthW(hwnd) };
        if len > 0 {
            let mut buffer = vec![0u16; len as usize + 1];
            let copied = unsafe { GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32) };
            if copied > 0 {
                let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
                if String::from_utf16_lossy(&buffer[..end]) == "WindowAnchor 安装" {
                    *out = hwnd as isize;
                    return 0;
                }
            }
        }
        1
    }
    unsafe { EnumWindows(Some(find), &mut found as *mut _ as LPARAM) };
    if found == 0 { return false; }
    let mut large: HICON = std::ptr::null_mut();
    let mut small: HICON = std::ptr::null_mut();
    let count = unsafe { ExtractIconExW(exe_w.as_ptr(), 0, &mut large, &mut small, 1) };
    if count == 0 { return false; }
    let hwnd = found as HWND;
    unsafe {
        if !large.is_null() { SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, large as isize); }
        if !small.is_null() { SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, small as isize); }
    }
    true
}

#[derive(Default)]
struct SetupTheme;

fn theme() -> Theme {
    let mut t = Theme::light();
    t.background = Color::hex(0xEDF1ED);
    t.foreground = Color::hex(0x14231F);
    t.surface = Color::hex(0xFFFFFF);
    t.muted = Color::hex(0xF6F8F5);
    t.muted_foreground = Color::hex(0x556860);
    t.border = Color::hex(0xDAE3DD);
    t.border_strong = Color::hex(0xC4D0C9);
    t.accent = Color::hex(0x173D33);
    t.accent_hover = Color::hex(0x1F4D41);
    t.accent_active = Color::hex(0x12352C);
    t.accent_foreground = Color::hex(0xFFFFFF);
    t.radius = 9.0;
    t.radius_lg = 13.0;
    t.radius_sm = 6.0;
    t.control_height = 34.0;
    t.control_height_lg = 40.0;
    t.font_size = 13.0;
    t.font_size_heading = 15.0;
    t.font_size_title = 25.0;
    t.spacing = 8.0;
    t
}

fn rail_theme() -> Theme {
    let mut t = Theme::dark();
    t.background = Color::hex(0x102B24);
    t.surface = Color::hex(0x16382F);
    t.muted = Color::hex(0x16382F);
    t.foreground = Color::hex(0xE6F1EB);
    t.muted_foreground = Color::hex(0x94B0A4);
    t.accent = Color::hex(0xD2F36B);
    t.accent_foreground = Color::hex(0x14231F);
    t
}

fn wrap_long(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 24);
    let mut run = 0usize;
    for c in s.chars() {
        out.push(c);
        if matches!(c, '\\' | '/' | '_' | '-' | '.' | ',' | ';' | ':' | '=' | '&' | '?' | '#' | '%') { out.push('\u{200B}'); run = 0; }
        else { run += 1; if run >= 20 { out.push('\u{200B}'); run = 0; } }
    }
    out
}

fn button(ui: &mut Ui<'_>, label: &str, primary: bool, icon: Option<IconName>, enabled: bool) -> bool {
    let t = ui.theme();
    let (bg, hover, fg, border) = if primary {
        (Color::hex(0x173D33), Color::hex(0x1F4D41), Color::hex(0xF5FAF7), Color::hex(0x173D33))
    } else {
        (t.surface, Color::hex(0xE7EEE9), t.foreground, t.border_strong)
    };
    let style = cpui::Style::row().min_h(36.0).px(16.0).gap(6.0).rounded(9.0).bg(bg).border(1.0, border).items_center().justify_center().opacity(if enabled { 1.0 } else { 0.45 });
    let (_, resp) = ui.container(style).hover(move |s| if enabled { s.bg(hover) } else { s }).children_with_response(|ui| {
        if let Some(ic) = icon { let _ = ui.icon(ic).size(15.0).text_color(fg); }
        ui.text(label).text_size(13.0).font_medium().text_color(fg);
    });
    enabled && resp.clicked()
}

struct SetupApp {
    target: PathBuf,
    installed: Option<(String, String)>,
    mode: &'static str,
    update_flow: bool,
    stage: u8,
    progress: u32,
    stage_text: String,
    rx: Option<Receiver<InstallEvent>>,
    error: String,
    auto_started: bool,
    busy: bool,
    icon_applied: bool,
}

impl SetupApp {
    fn probe() -> Self {
        let old = installed();
        let mode = match old.as_ref().map(|x| x.0.as_str()) {
            None => "install",
            Some(v) if parts(v) < parts(VERSION) => "update",
            Some(v) if parts(v) == parts(VERSION) => "repair",
            _ => "downgrade",
        };
        let update_flow = std::env::args().any(|a| a.eq_ignore_ascii_case("--update") || a.eq_ignore_ascii_case("/UPDATE"));
        Self { target: PathBuf::from(DEFAULT_TARGET), installed: old, mode, update_flow, stage: 0, progress: 0, stage_text: "准备安装".into(), rx: None, error: String::new(), auto_started: false, busy: false, icon_applied: false }
    }

    fn start_install(&mut self, ui: &mut Ui<'_>) {
        if self.busy { return; }
        if self.mode == "downgrade" { self.error = "这台电脑上的版本比安装程序更新，不能通过它降级。".into(); self.stage = 3; return; }
        self.busy = true;
        self.stage = 1;
        self.progress = 0;
        self.stage_text = "准备安装".into();
        self.error.clear();
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let target = self.target.clone();
        let waker = ui.waker();
        std::thread::spawn(move || {
            let tx2 = tx.clone();
            let w = waker.clone();
            let r = install_payload(&target, move |p, t| { let _ = tx2.send(InstallEvent::Progress(p, t.to_string())); w.wake(); });
            let _ = tx.send(InstallEvent::Done(r));
            waker.wake();
        });
    }

    fn reset(&mut self) { self.stage = 0; self.progress = 0; self.error.clear(); self.busy = false; self.rx = None; }

    fn drain(&mut self, ui: &mut Ui<'_>) {
        let events: Vec<InstallEvent> = match &self.rx { Some(rx) => rx.try_iter().collect(), None => Vec::new() };
        for ev in events {
            match ev {
                InstallEvent::Progress(p, text) => { self.progress = p; self.stage_text = text; }
                InstallEvent::Done(Ok(())) => {
                    self.busy = false;
                    self.progress = 100;
                    self.stage = 2;
                    if self.update_flow {
                        if launch_app(&self.target).is_ok() { ui.quit(); return; }
                    }
                }
                InstallEvent::Done(Err(e)) => { self.busy = false; self.error = e; self.stage = 3; }
            }
        }
        if self.busy { ui.request_repaint_after(Duration::from_millis(100)); }
    }
}

impl App for SetupApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        if !self.icon_applied && apply_installer_icon() { self.icon_applied = true; }
        self.drain(ui);
        if self.update_flow && !self.auto_started && self.stage == 0 && self.mode != "downgrade" {
            self.auto_started = true;
            self.start_install(ui);
        }
        let t = ui.theme();
        ui.row().fill().bg(t.background).items_stretch().children(|ui| {
            ui.with_theme(rail_theme(), |ui| {
                ui.column().w(206.0).h_fill().bg(Color::hex(0x102B24)).pl(20.0).pr(20.0).pt(24.0).pb(18.0).gap(8.0).drag_window().children(|ui| {
                    ui.row().w_fill().gap(10.0).items_center().children(|ui| {
                        ui.container(cpui::Style::row().w(34.0).h(34.0).center().rounded(9.0).bg(Color::hex(0xD2F36B))).children(|ui| {
                            let _ = ui.icon(IconName::FloatingWindow).size(20.0).text_color(Color::hex(0x14231F));
                        });
                        ui.column().gap(1.0).children(|ui| {
                            ui.text("WindowAnchor").font_semibold().text_size(17.0).text_color(Color::hex(0xF4FAF7));
                            ui.text("窗口归位").text_size(11.0).text_color(Color::hex(0x94B0A4)).letter_spacing(1.4);
                        });
                    });
                    ui.spacer();
                    ui.text("安装程序").text_size(11.0).text_color(Color::hex(0x8FA99D)).letter_spacing(1.4);
                    ui.text("把常用的窗口，放回熟悉的位置。").text_size(16.0).font_semibold().text_color(Color::hex(0xE6F1EB));
                    ui.text(format!("安装 v{VERSION}，原有规则、运行记录和日志都会保留。")).text_size(12.0).text_color(Color::hex(0x9BB8AC)).line_height(18.0);
                    ui.spacer();
                    ui.text(format!("Windows · v{VERSION}")).text_size(11.5).mono().text_color(Color::hex(0x7E9C90));
                });
            });
            ui.column().w_fill().h_fill().px(30.0).pt(22.0).pb(22.0).gap(10.0).children(|ui| {
                ui.row().w_fill().items_center().children(|ui| {
                    ui.text("WindowAnchor 安装").text_size(11.5).font_semibold().text_color(Color::hex(0x1F836A)).letter_spacing(1.4);
                    ui.spacer();
                    let (_, close) = ui.container(cpui::Style::row().w(30.0).h(28.0).center().rounded(7.0)).hover(|s| s.bg(Color::hex(0xE2E9E4))).children_with_response(|ui| { let _ = ui.icon(IconName::Close).size(14.0).text_color(Color::hex(0x556860)); });
                    if close.clicked() { ui.request_close(); }
                });
                match self.stage {
                    0 => {
                        let (title, lede, btn) = match self.mode {
                            "repair" => ("修复 WindowAnchor 的安装。", "会重新写入当前版本的程序文件，原有规则、记录和日志不会删除。", "修复安装"),
                            "update" => ("把 WindowAnchor 升到新版本。", "安装会替换程序文件并保留规则、记录和日志，完成后会自动启动新版。", "升级"),
                            "downgrade" => ("这台电脑上的版本更新。", "不能通过旧版安装程序降级。现有程序没有任何改动。", "无法安装"),
                            _ => ("先把 WindowAnchor 装到这台电脑上。", "装好之后它会记住每个常用窗口所在的屏幕、大小和位置，下次打开时放回原处。", "安装"),
                        };
                        ui.text(title).font_semibold().text_size(24.0).text_color(t.foreground);
                        ui.text(wrap_long(lede)).text_size(13.0).muted().line_height(20.0).w_fill();
                        ui.column().w_fill().gap(4.0).px(14.0).py(11.0).rounded(10.0).bg(t.surface).border(1.0, t.border).children(|ui| {
                            ui.text("安装位置").text_size(11.0).muted();
                            ui.row().w_fill().gap(7.0).items_center().children(|ui| {
                                let _ = ui.icon(IconName::Folder).size(15.0).text_color(Color::hex(0x1F836A));
                                ui.text(wrap_long(&self.target.to_string_lossy())).text_size(12.5).mono().w_fill();
                            });
                        });
                        let note = match &self.installed {
                            Some((v, _)) if self.mode == "downgrade" => format!("已安装 v{v}，比安装程序 v{VERSION} 更新，不能降级。"),
                            Some((v, _)) if self.mode == "repair" => format!("已安装 v{v}，将重新安装 v{VERSION}。"),
                            Some((v, _)) => format!("已安装 v{v}，将升级到 v{VERSION}。"),
                            None => format!("这是第一次安装 v{VERSION}。"),
                        };
                        ui.alert(note).warning();
                        ui.text("规则、运行记录和日志保存在安装目录的 data、config、logs 下；覆盖安装不会清除它们。").text_size(11.5).muted().w_fill();
                        ui.spacer();
                        ui.row().w_fill().gap(8.0).items_center().children(|ui| {
                            if button(ui, btn, true, Some(IconName::Download), self.mode != "downgrade" && !self.busy) { self.start_install(ui); }
                            if button(ui, "取消", false, None, true) { ui.request_close(); }
                        });
                    }
                    1 => {
                        ui.text(if self.progress >= 100 { "正在完成安装" } else { "正在安装 WindowAnchor" }).font_semibold().text_size(24.0);
                        ui.text(format!("{}（{}%）", self.stage_text, self.progress)).text_size(13.0).muted();
                        ui.progress(self.progress as f64 / 100.0);
                        ui.text("安装期间请不要打开 WindowAnchor；完成后首次安装会显示启动按钮。").text_size(11.5).muted();
                    }
                    2 => {
                        ui.text("安装完成").font_semibold().text_size(24.0).text_color(Color::hex(0x1F836A));
                        ui.text(format!("v{VERSION} 已安装到 {}", self.target.display())).text_size(13.0).muted().w_fill();
                        ui.text("程序文件、快捷方式和卸载信息已更新；原有规则、运行记录和日志保留不变。").text_size(12.0).muted().w_fill();
                        ui.spacer();
                        ui.row().w_fill().gap(8.0).items_center().children(|ui| {
                            if button(ui, "启动 WindowAnchor", true, Some(IconName::Play), true) { let _ = launch_app(&self.target); ui.quit(); }
                            if button(ui, "关闭", false, None, true) { ui.request_close(); }
                        });
                    }
                    _ => {
                        ui.text("安装没有完成").font_semibold().text_size(24.0);
                        ui.alert(wrap_long(&self.error)).danger().title("安装失败");
                        ui.text("现有安装没有被替换，可以重试；诊断信息保存在 %LOCALAPPDATA%\\WindowAnchor-Setup\\installer-diagnostics.log。").text_size(11.5).muted().w_fill();
                        ui.spacer();
                        ui.row().w_fill().gap(8.0).items_center().children(|ui| {
                            if button(ui, "重试", true, Some(IconName::Refresh), true) { self.reset(); }
                            if button(ui, "关闭", false, None, true) { ui.request_close(); }
                        });
                    }
                }
            });
        });
    }
}

fn write_silent_error(text: &str) {
    let dir = diag_dir();
    let _ = fs::create_dir_all(&dir);
    let _ = fs::write(dir.join("silent-error.txt"), text);
}

fn main() -> Result<(), cpui::Error> {
    let args: Vec<String> = std::env::args().collect();
    let has = |names: &[&str]| args.iter().any(|a| names.iter().any(|n| a.eq_ignore_ascii_case(n)));
    if !is_elevated() {
        relaunch_elevated();
        return Ok(());
    }
    if has(&["--uninstall", "/UNINSTALL"]) {
        match uninstall() {
            Ok(()) => std::process::exit(0),
            Err(e) => { write_silent_error(&e); write_diag(&e); std::process::exit(1); }
        }
    }
    if has(&["--silent", "/S"]) {
        if installed().as_ref().is_some_and(|(v, _)| parts(v) > parts(VERSION)) { std::process::exit(2); }
        let target = PathBuf::from(DEFAULT_TARGET);
        match install_payload(&target, |_, _| {}) {
            Ok(()) => { let _ = launch_app(&target); std::process::exit(0); }
            Err(e) => { write_silent_error(&e); write_diag(&e); std::process::exit(1); }
        }
    }
    let mut options = Options::new("WindowAnchor 安装").size(720.0, 470.0).min_size(700.0, 450.0).centered().decorations(false).theme(theme());
    if let Ok(icon) = cpui::Bitmap::from_png(include_bytes!("../assets/icon.png")) { options = options.icon(icon); }
    cpui::run(options, SetupApp::probe())
}
