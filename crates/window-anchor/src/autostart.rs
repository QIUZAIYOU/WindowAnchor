use std::io;
use std::path::{Path, PathBuf};
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_SET_VALUE};
use winreg::RegKey;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const APPROVED_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\WindowAnchor";
const MANUFACTURER_KEY: &str = r"Software\QIUZAIYOU\WindowAnchor";
const BINARY_NAME: &str = "WindowAnchor.exe";
const VALUE_NAME: &str = "WindowAnchor";

fn command_for(exe: &Path) -> String {
    format!("\"{}\" --background", exe.display())
}

fn clean_path(raw: &str) -> PathBuf {
    PathBuf::from(raw.trim().trim_matches('"').trim())
}

/// The installer registers its install directory under the current user. The release copy is
/// the only owner of the login entry; a debug or repository build must not replace its path.
fn installed_executable() -> Option<PathBuf> {
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let base = RegKey::predef(root);
        if let Ok(key) = base.open_subkey(UNINSTALL_KEY) {
            if let Ok(location) = key.get_value::<String, _>("InstallLocation") {
                let name = key.get_value::<String, _>("MainBinaryName").unwrap_or_else(|_| BINARY_NAME.into());
                let candidate = clean_path(&location).join(name);
                if candidate.is_file() { return Some(candidate); }
            }
        }
        if let Ok(key) = base.open_subkey(MANUFACTURER_KEY) {
            if let Ok(location) = key.get_value::<String, _>("") {
                let candidate = clean_path(&location).join(BINARY_NAME);
                if candidate.is_file() { return Some(candidate); }
            }
        }
    }
    None
}

pub fn target_executable() -> Result<PathBuf, String> {
    installed_executable().or_else(|| std::env::current_exe().ok()).ok_or_else(|| "找不到 WindowAnchor 程序路径。".to_string())
}

fn path_identity(path: &str) -> String {
    path.replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase()
}

fn command_matches(registered: &str, exe: &Path) -> bool {
    let text = registered.trim();
    let Some(after) = text.strip_prefix('"') else { return false };
    let Some(end) = after.find('"') else { return false };
    path_identity(&after[..end]) == path_identity(&exe.to_string_lossy())
        && after[end + 1..].trim().eq_ignore_ascii_case("--background")
}

fn registration_is_enabled(run_key: &str, exe: &Path) -> Result<bool, String> {
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(run_key, KEY_QUERY_VALUE)
        .map_err(|e| format!("打不开当前用户的启动项：{e}"))?;
    match key.get_value::<String, _>(VALUE_NAME) {
        Ok(value) => Ok(command_matches(&value, exe)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("读不到开机启动项：{e}")),
    }
}

fn clear_startup_approval(approved_key: &str) -> Result<(), String> {
    let key = match RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(approved_key, KEY_SET_VALUE) {
        Ok(key) => key,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("打不开 Windows 的启动开关记录：{e}")),
    };
    match key.delete_value(VALUE_NAME) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("清不掉 Windows 的启动开关记录：{e}")),
    }
}

fn write_registration(run_key: &str, approved_key: &str, exe: &Path, enabled: bool) -> Result<(), String> {
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(run_key, KEY_SET_VALUE | KEY_QUERY_VALUE)
        .map_err(|e| format!("打不开当前用户的启动项：{e}"))?;
    if enabled {
        clear_startup_approval(approved_key)?;
        key.set_value(VALUE_NAME, &command_for(exe)).map_err(|e| format!("写不进开机启动项：{e}"))
    } else {
        match key.delete_value(VALUE_NAME) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("删不掉开机启动项：{e}")),
        }
    }
}

pub fn status() -> Result<bool, String> {
    let target = target_executable()?;
    registration_is_enabled(RUN_KEY, &target)
}

pub fn is_enabled() -> bool {
    status().unwrap_or(false)
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    let target = target_executable()?;
    write_registration(RUN_KEY, APPROVED_KEY, &target, enabled)
}

/// Preserve an existing user choice while moving a stale developer path to the installed copy.
/// A missing value stays missing: starting the app never opts the user in.
pub fn reconcile() -> Result<Option<PathBuf>, String> {
    let target = target_executable()?;
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE | KEY_QUERY_VALUE)
        .map_err(|e| format!("打不开当前用户的启动项：{e}"))?;
    let current = match key.get_value::<String, _>(VALUE_NAME) {
        Ok(value) => value,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("读不到开机启动项：{e}")),
    };
    if command_matches(&current, &target) { return Ok(None); }
    clear_startup_approval(APPROVED_KEY)?;
    key.set_value(VALUE_NAME, &command_for(&target)).map_err(|e| format!("修不好旧的启动项：{e}"))?;
    Ok(Some(target))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_quotes_a_path_that_contains_spaces() {
        let exe = Path::new(r"D:\QA Apps\测试 项目\WindowAnchor.exe");
        let expected = "\"D:\\QA Apps\\测试 项目\\WindowAnchor.exe\" --background";
        assert_eq!(command_for(exe), expected);
        assert!(command_matches(expected, exe));
    }

    #[test]
    fn installed_location_may_be_quoted_and_commands_ignore_windows_path_case() {
        assert_eq!(clean_path("  \"D:\\QIAN\\WindowAnchor\"  "), PathBuf::from(r"D:\QIAN\WindowAnchor"));
        let exe = Path::new(r"D:\QIAN\WindowAnchor\WindowAnchor.exe");
        assert!(command_matches("\"d:/qian/windowanchor/WINDOWANCHOR.EXE\" --BACKGROUND", exe));
        assert!(!command_matches("\"D:\\Github\\SWUA\\src-tauri\\target\\debug\\WindowAnchor.exe\" --background", exe));
        assert!(!command_matches("\"D:\\QIAN\\WindowAnchor\\WindowAnchor.exe\"", exe));
        assert!(!command_matches("D:\\QIAN\\WindowAnchor\\WindowAnchor.exe --background", exe));
    }

    #[test]
    fn registration_uses_only_the_isolated_test_keys() {
        let base = format!(r"Software\WindowAnchor-AutostartTest-{}", std::process::id());
        let run_key = format!(r"{base}\Run");
        let approved_key = format!(r"{base}\Approved");
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let (root, _) = hkcu.create_subkey(&base).unwrap();
        root.create_subkey("Run").unwrap();
        root.create_subkey("Approved").unwrap();
        let exe = Path::new(r"D:\QA data\WindowAnchor\WindowAnchor.exe");

        write_registration(&run_key, &approved_key, exe, true).unwrap();
        assert!(registration_is_enabled(&run_key, exe).unwrap());
        // A disabled Task Manager approval is cleared when the app enables its own entry.
        let approved = root.open_subkey_with_flags("Approved", KEY_SET_VALUE).unwrap();
        approved.set_value(VALUE_NAME, &"disabled-marker").unwrap();
        write_registration(&run_key, &approved_key, exe, true).unwrap();
        assert!(approved.get_value::<String, _>(VALUE_NAME).is_err());

        write_registration(&run_key, &approved_key, exe, false).unwrap();
        assert!(!registration_is_enabled(&run_key, exe).unwrap());
        // Disabling an already absent value is still a success.
        write_registration(&run_key, &approved_key, exe, false).unwrap();

        let _ = hkcu.delete_subkey_all(&base);
    }
}
