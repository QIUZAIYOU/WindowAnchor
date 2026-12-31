use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_INVALID_PARAMETER, HANDLE};
use windows_sys::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, SW_SHOWNORMAL};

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

/// A missing end record for a process that is still running belongs to the running primary
/// instance, not to a crash. Access denied still means the process exists.
pub fn process_is_alive(pid: &str) -> bool {
    let Ok(pid) = pid.parse::<u32>() else { return false };
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if !handle.is_null() { CloseHandle(handle); return true; }
        GetLastError() != ERROR_INVALID_PARAMETER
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

#[derive(Debug, PartialEq, Eq)]
pub enum Elevation {
    Elevated,
    /// The UAC request was accepted by Windows; only the elevated child continues the app.
    Handoff,
    Failed(isize),
}

pub fn ensure_elevated() -> Elevation {
    restore_data_dir_override();
    if current_process_is_elevated() { return Elevation::Elevated; }
    let Ok(exe) = std::env::current_exe() else { return Elevation::Failed(-1); };
    let background = std::env::args_os().skip(1).any(|arg| arg.eq_ignore_ascii_case("--background"));
    let data_dir = std::env::var_os("WINDOWANCHOR_DATA_DIR").filter(|value| !value.is_empty());
    let exe = wide(exe.as_os_str());
    let verb = wide(OsStr::new("runas"));
    let parameters = relaunch_parameters(background, data_dir.as_deref());
    let result = unsafe {
        ShellExecuteW(null_mut(), verb.as_ptr(), exe.as_ptr(), parameters.as_ref().map_or(null(), |value| value.as_ptr()), null(), SW_SHOWNORMAL)
    };
    if result as isize > 32 { Elevation::Handoff } else { Elevation::Failed(result as isize) }
}

pub fn failure_message(code: isize) -> String {
    match code {
        5 => "WindowAnchor 没有拿到管理员权限，可能刚才取消了用户账户控制确认。\n\n重新打开程序，并在确认窗口点“是”就可以正常使用。".into(),
        2 | 3 => "Windows 找不到 WindowAnchor 的程序文件，所以没有启动。\n\n请重新安装一次。".into(),
        _ => format!("Windows 没有启动管理员权限的 WindowAnchor（代码 {code}）。\n\n请稍后重试；仍然不行时重新安装一次。"),
    }
}

pub fn report_launch_failure(code: isize) {
    let text = wide(OsStr::new(&failure_message(code)));
    let title = wide(OsStr::new("WindowAnchor 没有启动"));
    unsafe { MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONWARNING | MB_SETFOREGROUND) };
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

    #[test]
    fn launch_failures_explain_cancelled_uac_and_missing_files() {
        assert!(failure_message(5).contains("管理员权限"));
        assert!(failure_message(2).contains("找不到"));
        assert!(failure_message(31).contains("31"));
    }

    #[test]
    fn only_a_vanished_pid_is_treated_as_an_unfinished_session() {
        assert!(process_is_alive(&std::process::id().to_string()));
        assert!(!process_is_alive("999999999"));
        assert!(!process_is_alive("not-a-pid"));
    }
}
