use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

const DATA_DIR_ARG: &str = "--windowanchor-data-dir-hex=";

pub fn current_process_is_elevated() -> bool {
    unsafe {
        let mut token: HANDLE = null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 { return false; }
        let mut elevation: TOKEN_ELEVATION = zeroed();
        let mut returned = 0;
        let ok = GetTokenInformation(token, TokenElevation, (&mut elevation as *mut TOKEN_ELEVATION).cast(), size_of::<TOKEN_ELEVATION>() as u32, &mut returned);
        CloseHandle(token);
        ok != 0 && elevation.TokenIsElevated != 0
    }
}

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain(std::iter::once(0)).collect()
}

fn encode_data_dir(value: &OsStr) -> String {
    let mut encoded = String::from(DATA_DIR_ARG);
    for unit in value.encode_wide() { let _ = write!(encoded, "{unit:04x}"); }
    encoded
}

fn decode_data_dir(value: &OsStr) -> Option<OsString> {
    let text = value.to_str()?;
    let hex = text.strip_prefix(DATA_DIR_ARG)?;
    if hex.is_empty() || hex.len() % 4 != 0 { return None; }
    let units = hex.as_bytes().chunks_exact(4).map(|chunk| {
        u16::from_str_radix(std::str::from_utf8(chunk).ok()?, 16).ok()
    }).collect::<Option<Vec<u16>>>()?;
    Some(OsString::from_wide(&units))
}

/// UAC starts the elevated child with a fresh environment. Pass only the documented data-dir
/// override as hex in the command line, so a space or quote in the path cannot alter arguments.
fn relaunch_parameters(background: bool, data_dir: Option<&OsStr>) -> Option<Vec<u16>> {
    let mut parameters = Vec::new();
    if background { parameters.push("--background".to_owned()); }
    if let Some(dir) = data_dir { parameters.push(encode_data_dir(dir)); }
    (!parameters.is_empty()).then(|| wide(OsStr::new(&parameters.join(" "))))
}

fn restore_data_dir_override() {
    if let Some(arg) = std::env::args_os().skip(1).find(|arg| arg.to_string_lossy().starts_with(DATA_DIR_ARG)) {
        if let Some(dir) = decode_data_dir(&arg) { std::env::set_var("WINDOWANCHOR_DATA_DIR", dir); }
    }
}

/// Returns true when the current process may run the app. A medium-integrity starter hands off
/// to its elevated child through the standard UAC prompt, then exits.
pub fn ensure_elevated() -> bool {
    restore_data_dir_override();
    if current_process_is_elevated() { return true; }
    let Ok(exe) = std::env::current_exe() else { return false; };
    let background = std::env::args_os().skip(1).any(|arg| arg.eq_ignore_ascii_case("--background"));
    let data_dir = std::env::var_os("WINDOWANCHOR_DATA_DIR").filter(|value| !value.is_empty());
    let exe = wide(exe.as_os_str());
    let verb = wide(OsStr::new("runas"));
    let parameters = relaunch_parameters(background, data_dir.as_deref());
    let _ = unsafe {
        ShellExecuteW(null_mut(), verb.as_ptr(), exe.as_ptr(), parameters.as_ref().map_or(null(), |value| value.as_ptr()), null(), SW_SHOWNORMAL)
    };
    // The starter exits even when the user cancels UAC. Only the elevated child runs the app.
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elevated_relaunch_keeps_background_mode_and_isolated_data_path() {
        assert_eq!(relaunch_parameters(false, None), None);
        let dir = OsStr::new(r"D:\QA data\测试 项目");
        let encoded = encode_data_dir(dir);
        assert!(encoded.starts_with("--windowanchor-data-dir-hex=0044"));
        assert!(encoded.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'=' || byte == b'-'));
        assert_eq!(decode_data_dir(OsStr::new(&encoded)).as_deref(), Some(dir));
        let parameters = relaunch_parameters(true, Some(dir)).unwrap();
        assert_eq!(String::from_utf16(&parameters[..parameters.len() - 1]).unwrap(), format!("--background {encoded}"));
        assert_eq!(decode_data_dir(OsStr::new("--windowanchor-data-dir-hex=zzzz")), None);
    }
}
