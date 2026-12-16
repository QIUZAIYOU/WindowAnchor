use std::ffi::OsStr;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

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

fn relaunch_parameters(background: bool) -> Option<Vec<u16>> {
    background.then(|| wide(OsStr::new("--background")))
}

/// Returns true when the current process may run the app. A medium-integrity starter hands off
/// to its elevated child through the standard UAC prompt, then exits.
pub fn ensure_elevated() -> bool {
    if current_process_is_elevated() { return true; }
    let Ok(exe) = std::env::current_exe() else { return false; };
    let background = std::env::args_os().skip(1).any(|arg| arg.eq_ignore_ascii_case("--background"));
    let exe = wide(exe.as_os_str());
    let verb = wide(OsStr::new("runas"));
    let parameters = relaunch_parameters(background);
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
    fn elevated_relaunch_keeps_only_the_background_mode_switch() {
        assert_eq!(relaunch_parameters(true), Some(wide(OsStr::new("--background"))));
        assert_eq!(relaunch_parameters(false), None);
    }
}
