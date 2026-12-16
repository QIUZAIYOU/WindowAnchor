use winreg::enums::{HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE};
use winreg::RegKey;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "WindowAnchor";

fn command() -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    Ok(format!("\"{}\" --background", exe.display()))
}

pub fn is_enabled() -> bool {
    let Ok(expected) = command() else { return false };
    RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_QUERY_VALUE)
        .and_then(|key| key.get_value::<String, _>(VALUE_NAME))
        .map(|value| value == expected)
        .unwrap_or(false)
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN_KEY, KEY_SET_VALUE | KEY_QUERY_VALUE)
        .map_err(|e| format!("打不开当前用户的启动项：{e}"))?;
    if enabled {
        key.set_value(VALUE_NAME, &command()?).map_err(|e| format!("写不进开机启动项：{e}"))
    } else {
        match key.delete_value(VALUE_NAME) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("删不掉开机启动项：{e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_quotes_a_path_that_contains_spaces() {
        let exe = std::env::current_exe().unwrap();
        let expected = format!("\"{}\" --background", exe.display());
        assert_eq!(command().unwrap(), expected);
        assert!(expected.starts_with('"') && expected.ends_with("--background"));
    }

    #[test]
    #[ignore = "writes the current user's Run key; run explicitly during acceptance"]
    fn autostart_round_trip() {
        let result = std::panic::catch_unwind(|| {
            set_enabled(true).unwrap();
            assert!(is_enabled());
        });
        // Always remove the test value, including after a failed assertion.
        let cleaned = set_enabled(false);
        assert!(cleaned.is_ok());
        assert!(!is_enabled());
        result.unwrap();
    }
}

