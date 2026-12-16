use crate::activity::ActivityEvent;
use crate::model::{Config, CONFIG_VERSION};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH};

pub struct Loaded {
    pub config: Config,
    pub warning: Option<String>,
}

/// The override exists for automated tests and for a portable diagnostics run.
pub fn data_dir() -> PathBuf {
    if let Some(custom) = std::env::var_os("WINDOWANCHOR_DATA_DIR") {
        if !custom.is_empty() {
            return PathBuf::from(custom);
        }
    }
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("WindowAnchor")
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

pub fn log_path() -> PathBuf {
    data_dir().join("window-anchor.log")
}

pub fn activity_path() -> PathBuf {
    data_dir().join("activity.jsonl")
}

fn backup_path(path: &Path) -> PathBuf {
    path.with_extension("json.bak")
}

fn temp_path(path: &Path) -> PathBuf {
    path.with_extension("json.tmp")
}

fn read_config(path: &Path) -> Result<Config, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut config: Config = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if config.version != 1 && config.version != CONFIG_VERSION {
        return Err(format!("unsupported config version {}", config.version));
    }
    config.upgrade();
    Ok(config)
}

fn preserve_broken(path: &Path) -> Option<PathBuf> {
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    for attempt in 0..100u32 {
        let candidate = path.with_extension(format!("json.corrupt-{stamp}-{attempt}"));
        if !candidate.exists() {
            return fs::rename(path, &candidate).ok().map(|_| candidate);
        }
    }
    None
}

pub fn load_from(path: &Path) -> Loaded {
    if !path.exists() {
        return Loaded { config: Config::default(), warning: None };
    }
    match read_config(path) {
        Ok(config) => Loaded { config, warning: None },
        Err(first) => {
            let preserved = preserve_broken(path);
            let backup = backup_path(path);
            match read_config(&backup) {
                Ok(config) => Loaded {
                    config,
                    warning: Some(format!(
                        "原配置无法读取（{first}），已恢复上一份备份。{}",
                        preserved.as_ref().map(|p| format!("损坏文件保留在 {}", p.display())).unwrap_or_default()
                    )),
                },
                Err(_) => Loaded {
                    config: Config::default(),
                    warning: Some(format!(
                        "配置无法读取（{first}），暂时使用空配置。{}",
                        preserved.as_ref().map(|p| format!("损坏文件保留在 {}", p.display())).unwrap_or_default()
                    )),
                },
            }
        }
    }
}

pub fn load() -> Loaded {
    load_from(&config_path())
}

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn replace_file(from: &Path, to: &Path) -> io::Result<()> {
    let from = wide(from.as_os_str());
    let to = wide(to.as_os_str());
    let ok = unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH) };
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

/// Write through a temporary file and keep the previous config as the single backup.
pub fn save_to(path: &Path, config: &Config) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = temp_path(path);
    let mut file = File::create(&tmp)?;
    serde_json::to_writer_pretty(&mut file, config).map_err(io::Error::other)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    drop(file);
    if path.exists() {
        fs::copy(path, backup_path(path))?;
    }
    replace_file(&tmp, path)
}

pub fn save(config: &Config) -> io::Result<()> {
    save_to(&config_path(), config)
}

pub fn load_activity() -> Vec<ActivityEvent> {
    let Ok(text) = fs::read_to_string(activity_path()) else { return Vec::new() };
    text.lines().filter(|line| !line.trim().is_empty()).filter_map(|line| serde_json::from_str(line).ok()).collect()
}

pub fn save_activity(events: &[ActivityEvent]) -> io::Result<()> {
    let dir = data_dir();
    fs::create_dir_all(&dir)?;
    let path = activity_path();
    let tmp = path.with_extension("jsonl.tmp");
    let mut file = File::create(&tmp)?;
    for event in events {
        serde_json::to_writer(&mut file, event).map_err(io::Error::other)?;
        file.write_all(b"\n")?;
    }
    file.sync_all()?;
    drop(file);
    replace_file(&tmp, &path)
}

/// Append a short diagnostic line. The log is deliberately local and bounded.
pub fn log_line(message: &str) {
    let dir = data_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = log_path();
    if fs::metadata(&path).map(|m| m.len() > 512 * 1024).unwrap_or(false) {
        let _ = fs::rename(&path, dir.join("window-anchor.old.log"));
    }
    let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(path) else { return };
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let _ = writeln!(file, "[{stamp}] {message}");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::{ActivityEvent, Outcome};
    use crate::model::{Layout, MonitorKey, RecordedPlacement, Rule, SavedWindow, Settings, WindowState};

    fn temp_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("window-anchor-test-{}-{}", std::process::id(), name));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir.join("config.json")
    }

    fn sample() -> Config {
        Config {
            version: CONFIG_VERSION,
            rules: vec![Rule {
                exe: "c:\\apps\\demo.exe".into(),
                name: "demo.exe".into(),
                enabled: true,
                monitor: MonitorKey { device_path: "path".into(), hardware_key: None, label: "Screen".into() },
                layout: Layout { dpi: 96, rotation: 1, width: 1920, height: 1080, work_x: 0, work_y: 0, work_w: 1920, work_h: 1040 },
                window: SavedWindow { x: 1, y: 2, w: 300, h: 400 },
                state: WindowState::Normal,
                recorded: Some(RecordedPlacement { monitor: MonitorKey { device_path: "path".into(), hardware_key: None, label: "Screen".into() }, layout: Layout { dpi: 96, rotation: 1, width: 1920, height: 1080, work_x: 0, work_y: 0, work_w: 1920, work_h: 1040 }, window: SavedWindow { x: 1, y: 2, w: 300, h: 400 }, state: WindowState::Normal }),
                recorded_at_ms: 1_700_000_000_000,
            }],
            settings: Settings::default(),
        }
    }

    #[test]
    fn saves_atomically_and_keeps_a_backup() {
        let path = temp_file("backup");
        let a = sample();
        save_to(&path, &a).unwrap();
        assert_eq!(read_config(&path).unwrap(), a);
        let mut b = a.clone();
        b.rules[0].window.x = 77;
        save_to(&path, &b).unwrap();
        assert_eq!(read_config(&path).unwrap(), b);
        assert_eq!(read_config(&backup_path(&path)).unwrap(), a);
        assert!(!temp_path(&path).exists());
    }

    #[test]
    fn broken_config_is_preserved_and_the_backup_is_loaded() {
        let path = temp_file("broken");
        let good = sample();
        save_to(&path, &good).unwrap();
        let mut newer = good.clone();
        newer.rules[0].window.x = 88;
        save_to(&path, &newer).unwrap();
        fs::write(&path, "{ not json").unwrap();
        let loaded = load_from(&path);
        assert_eq!(loaded.config, good);
        assert!(loaded.warning.is_some());
        assert!(fs::read_dir(path.parent().unwrap()).unwrap().any(|e| e.unwrap().file_name().to_string_lossy().contains("corrupt")));
    }

    #[test]
    fn wrong_version_is_not_silently_used() {
        let path = temp_file("version");
        let mut cfg = sample();
        cfg.version = 99;
        fs::write(&path, serde_json::to_string(&cfg).unwrap()).unwrap();
        let loaded = load_from(&path);
        assert!(loaded.config.rules.is_empty());
        assert!(loaded.warning.is_some());
    }

    #[test]
    fn version_one_migrates_in_memory_without_changing_the_existing_rule() {
        let path = temp_file("v1");
        let old = r#"{"version":1,"rules":[{"exe":"c:\\apps\\old.exe","name":"old.exe","enabled":false,"monitor":{"device_path":"p","label":"Old screen"},"layout":{"dpi":96,"rotation":1,"width":1920,"height":1080,"work_x":0,"work_y":0,"work_w":1920,"work_h":1040},"window":{"x":10,"y":20,"w":800,"h":600},"state":"maximized"}]}"#;
        fs::write(&path, old).unwrap();
        let loaded = load_from(&path);
        assert!(loaded.warning.is_none());
        assert_eq!(loaded.config.version, CONFIG_VERSION);
        assert!(loaded.config.settings.close_to_tray && loaded.config.settings.auto_check_updates);
        let rule = &loaded.config.rules[0];
        assert_eq!(rule.window, SavedWindow { x: 10, y: 20, w: 800, h: 600 });
        assert_eq!(rule.recorded.as_ref().unwrap().window, rule.window);
        assert_eq!(rule.recorded_at_ms, 0);
        assert_eq!(fs::read_to_string(&path).unwrap(), old, "loading must not rewrite the source file");
    }

    #[test]
    fn malformed_activity_lines_are_ignored() {
        let dir = std::env::temp_dir().join(format!("window-anchor-test-{}-activity", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let good = ActivityEvent::new(123, "c:\\a.exe", "a.exe", Outcome::Placed, Some("S".into()), Some(800), Some(600), "ok".into());
        fs::write(dir.join("activity.jsonl"), format!("not-json\n{}\n{{}}\n", serde_json::to_string(&good).unwrap())).unwrap();
        std::env::set_var("WINDOWANCHOR_DATA_DIR", &dir);
        assert_eq!(load_activity(), vec![good]);
        std::env::remove_var("WINDOWANCHOR_DATA_DIR");
    }
}
