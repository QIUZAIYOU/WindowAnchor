use crate::activity::ActivityEvent;
use crate::model::{Config, CONFIG_VERSION};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};
use serde::{Deserialize, Serialize};
use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH};

pub struct Loaded {
    pub config: Config,
    pub warning: Option<String>,
}

const LOCATION_FILE: &str = "storage-location.json";
const LOCATION_TMP: &str = "storage-location.json.tmp";
static STORE_IO_LOCK: Mutex<()> = Mutex::new(());

fn store_guard() -> MutexGuard<'static, ()> { STORE_IO_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

/// Fixed anchor that remembers where the movable data lives. The override isolates both.
fn bootstrap_dir() -> PathBuf {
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

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StorageLocation { version: u32, data_dir: PathBuf }

fn location_path(base: &Path) -> PathBuf { base.join(LOCATION_FILE) }

fn read_location(base: &Path) -> Option<PathBuf> {
    let text = fs::read_to_string(location_path(base)).ok()?;
    let saved: StorageLocation = serde_json::from_str(&text).ok()?;
    (saved.version == 1 && saved.data_dir.is_absolute()).then_some(saved.data_dir)
}

fn write_location(base: &Path, target: &Path) -> io::Result<()> {
    fs::create_dir_all(base)?;
    let tmp = base.join(LOCATION_TMP);
    let mut file = File::create(&tmp)?;
    serde_json::to_writer_pretty(&mut file, &StorageLocation { version: 1, data_dir: target.to_path_buf() }).map_err(io::Error::other)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    drop(file);
    replace_file(&tmp, &location_path(base))
}

/// Environment override and the default bootstrap keep automated tests away from real user data.
pub fn data_dir() -> PathBuf {
    let base = bootstrap_dir();
    read_location(&base).unwrap_or(base)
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
    let _guard = store_guard();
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
    let _guard = store_guard();
    save_to(&config_path(), config)
}

pub fn load_activity() -> Vec<ActivityEvent> {
    let _guard = store_guard();
    let Ok(text) = fs::read_to_string(activity_path()) else { return Vec::new() };
    text.lines().filter(|line| !line.trim().is_empty()).filter_map(|line| serde_json::from_str(line).ok()).collect()
}

pub fn save_activity(events: &[ActivityEvent]) -> io::Result<()> {
    let _guard = store_guard();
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
    let _guard = store_guard();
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

fn display_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        if let Some(unc) = rest.strip_prefix(r"UNC\") { return PathBuf::from(format!(r"\\{unc}")); }
        return PathBuf::from(rest);
    }
    path.to_path_buf()
}

fn canonical_dir(path: &Path) -> io::Result<PathBuf> { fs::canonicalize(path).map(|p| display_path(&p)) }

fn rollback_files(paths: &[PathBuf]) { for path in paths { let _ = fs::remove_file(path); } }

fn is_location_file(name: &OsStr) -> bool { name == LOCATION_FILE || name == LOCATION_TMP }

/// Copy everything to empty staging files first; only switch the pointer after every copy is durable. Source files stay intact until the switch succeeds.
fn migrate_in(base: &Path, target_raw: &Path) -> Result<String, String> {
    let source_raw = read_location(base).unwrap_or_else(|| base.to_path_buf());
    if !source_raw.is_dir() { return Err(format!("当前数据位置不可用，无法安全迁移：{}", source_raw.display())); }
    let source = canonical_dir(&source_raw).map_err(|e| format!("读不到当前数据位置：{e}"))?;
    let target = canonical_dir(target_raw).map_err(|e| format!("打不开所选文件夹：{e}"))?;
    if !target.is_dir() { return Err("请选择一个文件夹，而不是文件。".into()); }
    if source == target { return Err("这里就是当前保存位置，不需要迁移。".into()); }
    if target.starts_with(&source) || source.starts_with(&target) { return Err("新位置不能和当前数据文件夹互相包含，请另选一个独立文件夹。".into()); }
    let base_canon = canonical_dir(base).ok();
    let returning_home = base_canon.as_ref() == Some(&target);
    let mut target_entries = fs::read_dir(&target).map_err(|e| format!("读不到所选文件夹：{e}"))?;
    for item in &mut target_entries {
        let entry = item.map_err(|e| format!("读不到所选文件夹：{e}"))?;
        if returning_home && is_location_file(&entry.file_name()) { continue; }
        return Err(format!("“{}”里已有内容，请选一个空文件夹。", target.display()));
    }
    let mut files: Vec<PathBuf> = Vec::new();
    let entries = fs::read_dir(&source).map_err(|e| format!("读不到当前数据文件夹：{e}"))?;
    for item in entries {
        let entry = item.map_err(|e| format!("读不到当前数据文件夹：{e}"))?;
        if is_location_file(&entry.file_name()) { continue; }
        let kind = entry.file_type().map_err(|e| format!("读不到 {}：{e}", entry.path().display()))?;
        if kind.is_file() { files.push(entry.path()); }
    }
    files.sort();
    let mut staged: Vec<PathBuf> = Vec::with_capacity(files.len());
    for (index, original) in files.iter().enumerate() {
        let staging = target.join(format!(".window-anchor-migrate-{index}.tmp"));
        let copied = fs::copy(original, &staging).and_then(|bytes| {
            if bytes != fs::metadata(original)?.len() { return Err(io::Error::other("复制的字节数与源文件不一致")); }
            fs::OpenOptions::new().write(true).open(&staging)?.sync_all()
        });
        if let Err(error) = copied {
            rollback_files(&staged);
            return Err(format!("复制 {} 时失败：{error}。原位置和数据没有改动。", original.file_name().unwrap_or_default().to_string_lossy()));
        }
        staged.push(staging);
    }
    let mut published: Vec<PathBuf> = Vec::with_capacity(files.len());
    for (staging, original) in staged.iter().zip(files.iter()) {
        let destination = target.join(original.file_name().unwrap_or_default());
        if let Err(error) = fs::rename(staging, &destination) {
            rollback_files(&published); rollback_files(&staged);
            return Err(format!("写入新位置时失败：{error}。原位置和数据没有改动。"));
        }
        published.push(destination);
    }
    let switched = if returning_home {
        match fs::remove_file(location_path(base)) { Ok(()) => Ok(()), Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()), Err(error) => Err(error) }
    } else { write_location(base, &target) };
    if let Err(error) = switched {
        rollback_files(&published); rollback_files(&staged);
        return Err(format!("保存新位置时失败：{error}。原位置和数据没有改动。"));
    }
    let mut leftovers: Vec<String> = Vec::new();
    for original in &files {
        if let Err(error) = fs::remove_file(original) {
            if error.kind() != io::ErrorKind::NotFound { leftovers.push(format!("{}（{error}）", original.file_name().unwrap_or_default().to_string_lossy())); }
        }
    }
    if base_canon.as_ref() != Some(&source) && leftovers.is_empty() { let _ = fs::remove_dir(&source); }
    if leftovers.is_empty() { Ok(format!("已把数据和日志迁移到 {}", target.display())) }
    else { Ok(format!("已切换到 {}。旧位置有文件暂时没能清理：{}，可以稍后手动移除。", target.display(), leftovers.join("、"))) }
}

/// Move config, backups, activity and logs together, then persist the new active location.
pub fn migrate_data_dir(target: &str) -> Result<String, String> {
    let path = PathBuf::from(target.trim());
    if target.trim().is_empty() || !path.is_absolute() { return Err("请选择一个有效的文件夹。".into()); }
    let result = { let _guard = store_guard(); migrate_in(&bootstrap_dir(), &path) };
    if result.is_ok() { log_line(&format!("data location changed: {}", data_dir().display())); }
    result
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
    #[test]
    fn migration_moves_config_logs_and_activity_and_can_return_home() {
        let root = std::env::temp_dir().join(format!("window-anchor-test-{}-migration", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let base = root.join("bootstrap"); let first = root.join("first"); let second = root.join("second");
        for dir in [&base, &first, &second] { fs::create_dir_all(dir).unwrap(); }
        let names = ["config.json", "config.json.bak", "activity.jsonl", "window-anchor.log", "window-anchor.old.log"];
        for (index, name) in names.iter().enumerate() { fs::write(base.join(name), format!("payload-{index}")).unwrap(); }
        fs::write(location_path(&base), "{broken").unwrap();
        assert_eq!(read_location(&base), None, "a broken pointer must fall back to the bootstrap data");
        fs::remove_file(location_path(&base)).unwrap();
        migrate_in(&base, &first).unwrap();
        for (index, name) in names.iter().enumerate() { assert_eq!(fs::read_to_string(first.join(name)).unwrap(), format!("payload-{index}")); assert!(!base.join(name).exists()); }
        assert_eq!(read_location(&base), Some(canonical_dir(&first).unwrap()));
        fs::write(first.join("window-anchor.log"), "new log").unwrap();
        migrate_in(&base, &second).unwrap();
        assert_eq!(fs::read_to_string(second.join("window-anchor.log")).unwrap(), "new log");
        assert!(!first.join("config.json").exists());
        assert_eq!(read_location(&base), Some(canonical_dir(&second).unwrap()));
        migrate_in(&base, &base).unwrap();
        assert_eq!(read_location(&base), None, "returning to the bootstrap removes the redirect");
        assert_eq!(fs::read_to_string(base.join("config.json")).unwrap(), "payload-0");
        assert_eq!(fs::read_to_string(base.join("activity.jsonl")).unwrap(), "payload-2");
        assert_eq!(fs::read_to_string(base.join("window-anchor.log")).unwrap(), "new log");
        assert!(!second.join("config.json").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn failed_migration_keeps_the_original_location_and_all_files() {
        let root = std::env::temp_dir().join(format!("window-anchor-test-{}-migration-failure", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let base = root.join("bootstrap"); let occupied = root.join("occupied"); let nested = occupied.join("nested");
        fs::create_dir_all(&base).unwrap(); fs::create_dir_all(&occupied).unwrap(); fs::create_dir_all(&nested).unwrap();
        fs::write(location_path(&base), serde_json::to_string(&StorageLocation { version: 1, data_dir: occupied.clone() }).unwrap()).unwrap();
        fs::write(occupied.join("config.json"), "original").unwrap();
        let same = migrate_in(&base, &occupied).unwrap_err(); assert!(same.contains("当前保存位置"));
        let inside = migrate_in(&base, &nested).unwrap_err(); assert!(inside.contains("互相包含"));
        fs::remove_dir(&nested).unwrap();
        let nonempty = root.join("not-empty"); fs::create_dir_all(&nonempty).unwrap(); fs::write(nonempty.join("notes.txt"), "mine").unwrap();
        let refused = migrate_in(&base, &nonempty).unwrap_err(); assert!(refused.contains("已有内容"));
        assert_eq!(fs::read_to_string(occupied.join("config.json")).unwrap(), "original");
        assert_eq!(fs::read_to_string(nonempty.join("notes.txt")).unwrap(), "mine");
        assert_eq!(read_location(&base), Some(occupied.clone()));
        assert!(fs::read_dir(&occupied).unwrap().all(|entry| entry.unwrap().file_name() == "config.json"));
        let _ = fs::remove_dir_all(&root);
    }
}
