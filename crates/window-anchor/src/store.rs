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
static STARTUP_WARNING: Mutex<Option<String>> = Mutex::new(None);

fn store_guard() -> MutexGuard<'static, ()> { STORE_IO_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageKind { Data, Config, Logs }

impl StorageKind {
    fn parse(value: &str) -> Result<Self, String> {
        match value {
            "data" => Ok(Self::Data),
            "config" => Ok(Self::Config),
            "logs" => Ok(Self::Logs),
            _ => Err("未知的文件夹类别。".into()),
        }
    }
    fn name(self) -> &'static str { match self { Self::Data => "data", Self::Config => "config", Self::Logs => "logs" } }
    fn label(self) -> &'static str { match self { Self::Data => "运行数据", Self::Config => "配置文件", Self::Logs => "运行日志" } }
}

#[derive(Clone, Debug)]
struct StoragePaths {
    data: PathBuf,
    config: PathBuf,
    logs: PathBuf,
}

impl StoragePaths {
    fn dir(&self, kind: StorageKind) -> &Path {
        match kind { StorageKind::Data => &self.data, StorageKind::Config => &self.config, StorageKind::Logs => &self.logs }
    }
    fn set(&mut self, kind: StorageKind, path: PathBuf) {
        match kind { StorageKind::Data => self.data = path, StorageKind::Config => self.config = path, StorageKind::Logs => self.logs = path }
    }
}

#[derive(Clone, Debug)]
struct StorageContext {
    install_root: PathBuf,
    bootstrap: PathBuf,
}

impl StorageContext {
    fn defaults(&self) -> StoragePaths {
        StoragePaths { data: self.install_root.join("data"), config: self.install_root.join("config"), logs: self.install_root.join("logs") }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
struct StorageLocation {
    version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    data_dir: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    config_dir: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    log_dir: Option<PathBuf>,
}

impl StorageLocation {
    fn from_paths(paths: &StoragePaths, defaults: &StoragePaths) -> Self {
        let override_for = |path: &Path, fallback: &Path| (!same_path(path, fallback)).then(|| path.to_path_buf());
        Self {
            version: 2,
            data_dir: override_for(&paths.data, &defaults.data),
            config_dir: override_for(&paths.config, &defaults.config),
            log_dir: override_for(&paths.logs, &defaults.logs),
        }
    }
    fn absolute_overrides(&self) -> Result<(), String> {
        for path in [&self.data_dir, &self.config_dir, &self.log_dir].into_iter().flatten() {
            if !path.is_absolute() { return Err("保存位置标记不是绝对路径。".into()); }
        }
        Ok(())
    }
}

/// Fixed anchor for custom paths; the executable directory is the default installation root.
fn local_bootstrap() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("WindowAnchor")
}

fn context() -> StorageContext {
    if let Some(custom) = std::env::var_os("WINDOWANCHOR_DATA_DIR") {
        if !custom.is_empty() {
            let root = PathBuf::from(custom);
            return StorageContext { bootstrap: root.clone(), install_root: root };
        }
    }
    let bootstrap = local_bootstrap();
    let root = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)).unwrap_or_else(|| bootstrap.clone());
    StorageContext { install_root: root, bootstrap }
}

fn location_path(bootstrap: &Path) -> PathBuf { bootstrap.join(LOCATION_FILE) }

fn read_saved(bootstrap: &Path) -> Result<Option<StorageLocation>, String> {
    let text = match fs::read_to_string(location_path(bootstrap)) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(format!("读不到存储位置标记：{error}")),
    };
    let saved: StorageLocation = serde_json::from_str(&text).map_err(|error| format!("存储位置标记无法解析：{error}"))?;
    match saved.version {
        1 => {
            let data = saved.data_dir.ok_or_else(|| "存储位置标记缺少旧的保存位置。".to_string())?;
            if !data.is_absolute() { return Err("旧的保存位置不是绝对路径。".into()); }
            Ok(Some(StorageLocation { version: 1, data_dir: Some(data), config_dir: None, log_dir: None }))
        }
        2 => {
            saved.absolute_overrides()?;
            Ok(Some(saved))
        }
        other => Err(format!("不支持的存储位置标记版本 {other}。")),
    }
}

fn write_location(bootstrap: &Path, saved: &StorageLocation) -> io::Result<()> {
    fs::create_dir_all(bootstrap)?;
    let tmp = bootstrap.join(LOCATION_TMP);
    let mut file = File::create(&tmp)?;
    serde_json::to_writer_pretty(&mut file, saved).map_err(io::Error::other)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    drop(file);
    replace_file(&tmp, &location_path(bootstrap))
}

struct Resolved {
    paths: StoragePaths,
    warning: Option<String>,
}

fn resolve(ctx: &StorageContext) -> Resolved {
    let defaults = ctx.defaults();
    match read_saved(&ctx.bootstrap) {
        Ok(None) => Resolved { paths: defaults, warning: None },
        Ok(Some(saved)) if saved.version == 1 => {
            // An unmigrated legacy directory holds every category in one folder.
            let dir = saved.data_dir.expect("validated version 1 location");
            Resolved { paths: StoragePaths { data: dir.clone(), config: dir.clone(), logs: dir }, warning: None }
        }
        Ok(Some(saved)) => Resolved {
            paths: StoragePaths {
                data: saved.data_dir.unwrap_or(defaults.data),
                config: saved.config_dir.unwrap_or(defaults.config),
                logs: saved.log_dir.unwrap_or(defaults.logs),
            },
            warning: None,
        },
        Err(error) => Resolved { paths: defaults, warning: Some(format!("{error} 暂时使用安装目录下的 data、config、logs；原标记未改动。")) },
    }
}

fn startup_warning() -> Option<String> { STARTUP_WARNING.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone() }
fn set_startup_warning(value: Option<String>) { *STARTUP_WARNING.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = value; }

pub fn storage_warning() -> Option<String> {
    let resolved = resolve(&context());
    resolved.warning.or_else(startup_warning)
}

pub fn data_dir() -> PathBuf { resolve(&context()).paths.data }
fn config_dir() -> PathBuf { resolve(&context()).paths.config }
fn logs_dir() -> PathBuf { resolve(&context()).paths.logs }

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

pub fn log_path() -> PathBuf {
    logs_dir().join("window-anchor.log")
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

fn read_activity_file(path: &Path) -> Vec<ActivityEvent> {
    let Ok(text) = fs::read_to_string(path) else { return Vec::new() };
    text.lines().filter(|line| !line.trim().is_empty()).filter_map(|line| serde_json::from_str(line).ok()).collect()
}

pub fn load_activity() -> Vec<ActivityEvent> {
    let _guard = store_guard();
    read_activity_file(&activity_path())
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
    let dir = logs_dir();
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

/// Panic logging deliberately bypasses the store lock: a panic while that lock is held must still
/// reach disk before the release profile aborts the process.
pub fn log_panic(message: &str) {
    let dir = logs_dir();
    if fs::create_dir_all(&dir).is_err() { return; }
    let Ok(mut file) = fs::OpenOptions::new().create(true).append(true).open(log_path()) else { return };
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let line = format!("[{stamp}] {message}\n");
    let _ = file.write_all(line.as_bytes());
}

pub fn install_panic_logger() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let message = info.payload().downcast_ref::<String>().map(String::as_str)
            .or_else(|| info.payload().downcast_ref::<&'static str>().copied()).unwrap_or("unknown panic");
        let place = info.location().map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column())).unwrap_or_else(|| "unknown location".into());
        log_panic(&format!("panic pid={} at {place}: {message}", std::process::id()));
        previous(info);
    }));
}

/// The elevated service writes one `starting pid=...` line per process and one `session ended` line
/// on every normal shutdown path. A missing matching end line tells the next launch that the last
/// process stopped without reaching any of those paths.
pub fn previous_session_without_end() -> Option<String> {
    let _guard = store_guard();
    let text = fs::read_to_string(log_path()).ok()?;
    previous_session_without_end_in(&text)
}

fn previous_session_without_end_in(text: &str) -> Option<String> {
    let marker = " starting pid=";
    let start = text.rfind(marker)?;
    let pid_start = start + marker.len();
    let pid_len = text[pid_start..].bytes().take_while(|byte| byte.is_ascii_digit()).count();
    if pid_len == 0 { return None; }
    let pid = &text[pid_start..pid_start + pid_len];
    let wanted = format!("pid={pid}");
    let ended = text[pid_start + pid_len..].lines().any(|line| line.contains("session ended reason=") && line.split_whitespace().any(|token| token == wanted.as_str()));
    (!ended).then(|| pid.to_string())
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

fn path_key(path: &Path) -> String {
    display_path(path).to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

fn same_path(a: &Path, b: &Path) -> bool { path_key(a) == path_key(b) }

fn contains_path(outer: &Path, inner: &Path) -> bool {
    let outer = path_key(outer);
    let inner = path_key(inner);
    inner == outer || inner.strip_prefix(&outer).map(|rest| rest.starts_with('\\')).unwrap_or(false)
}

fn owns(kind: StorageKind, name: &OsStr) -> bool {
    let name = name.to_string_lossy();
    match kind {
        StorageKind::Data => matches!(name.as_ref(), "activity.jsonl" | "activity.jsonl.tmp"),
        StorageKind::Config => matches!(name.as_ref(), "config.json" | "config.json.bak" | "config.json.tmp") || name.starts_with("config.json.corrupt-"),
        StorageKind::Logs => matches!(name.as_ref(), "window-anchor.log" | "window-anchor.old.log"),
    }
}

fn owned_files(dir: &Path, kind: StorageKind) -> io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_file() && owns(kind, &entry.file_name()) { files.push(entry.path()); }
    }
    files.sort();
    Ok(files)
}

struct PlannedMove {
    target: PathBuf,
    files: Vec<(PathBuf, PathBuf, PathBuf)>,
}

impl PlannedMove {
    fn discard_staged(&self) {
        for (_, staging, _) in &self.files { let _ = fs::remove_file(staging); }
    }
}

struct PublishedMove {
    originals: Vec<PathBuf>,
    destinations: Vec<PathBuf>,
}

impl PublishedMove {
    fn rollback(&self) {
        for path in &self.destinations { let _ = fs::remove_file(path); }
    }
    fn cleanup_source(&self) -> Vec<String> {
        let mut leftovers = Vec::new();
        for original in &self.originals {
            if let Err(error) = fs::remove_file(original) {
                if error.kind() != io::ErrorKind::NotFound {
                    leftovers.push(format!("{}（{error}）", original.file_name().unwrap_or_default().to_string_lossy()));
                }
            }
        }
        if leftovers.is_empty() {
            if let Some(parent) = self.originals.first().and_then(|path| path.parent()) { let _ = fs::remove_dir(parent); }
        }
        leftovers
    }
}

fn plan_move(kind: StorageKind, source_raw: &Path, target_raw: &Path, create_target: bool) -> Result<PlannedMove, String> {
    if !source_raw.is_dir() { return Err(format!("当前{}位置不可用：{}", kind.label(), source_raw.display())); }
    let source = canonical_dir(source_raw).map_err(|e| format!("读不到当前{}位置：{e}", kind.label()))?;
    if create_target { fs::create_dir_all(target_raw).map_err(|e| format!("打不开所选文件夹：{e}"))?; }
    let target = canonical_dir(target_raw).map_err(|e| format!("打不开所选文件夹：{e}"))?;
    if !target.is_dir() { return Err("请选择一个文件夹，而不是文件。".into()); }
    if same_path(&source, &target) { return Err("这里就是当前保存位置，不需要迁移。".into()); }
    if contains_path(&target, &source) || contains_path(&source, &target) { return Err("新位置不能和当前文件夹互相包含，请另选一个独立文件夹。".into()); }
    let mut entries = fs::read_dir(&target).map_err(|e| format!("读不到所选文件夹：{e}"))?;
    if let Some(item) = entries.next() {
        item.map_err(|e| format!("读不到所选文件夹：{e}"))?;
        return Err(format!("“{}”里已有内容，请选一个空文件夹。", target.display()));
    }
    let originals = owned_files(&source, kind).map_err(|e| format!("读不到当前{}位置：{e}", kind.label()))?;
    let mut plan = PlannedMove { target, files: Vec::with_capacity(originals.len()) };
    for (index, original) in originals.into_iter().enumerate() {
        let staging = plan.target.join(format!(".window-anchor-migrate-{}-{index}.tmp", kind.name()));
        let name = original.file_name().unwrap_or_default().to_string_lossy().to_string();
        let copied = fs::copy(&original, &staging).and_then(|bytes| {
            if bytes != fs::metadata(&original)?.len() { return Err(io::Error::other("复制的字节数与源文件不一致")); }
            fs::OpenOptions::new().write(true).open(&staging)?.sync_all()
        });
        if let Err(error) = copied {
            let _ = fs::remove_file(&staging);
            plan.discard_staged();
            return Err(format!("复制 {name} 时失败：{error}。原位置和数据没有改动。"));
        }
        let destination = plan.target.join(&name);
        plan.files.push((original, staging, destination));
    }
    Ok(plan)
}

fn publish_move(plan: PlannedMove) -> Result<PublishedMove, String> {
    let mut published = PublishedMove { originals: Vec::new(), destinations: Vec::new() };
    for (original, staging, destination) in &plan.files {
        if let Err(error) = fs::rename(staging, destination) {
            published.rollback();
            plan.discard_staged();
            return Err(format!("写入新位置时失败：{error}。原位置和数据没有改动。"));
        }
        published.originals.push(original.clone());
        published.destinations.push(destination.clone());
    }
    Ok(published)
}

fn leftovers_note(target: &Path, leftovers: &[String], kind: StorageKind) -> String {
    if leftovers.is_empty() { format!("已把{}迁移到 {}", kind.label(), target.display()) }
    else { format!("已把{}切换到 {}。旧位置有文件暂时没能清理：{}，可以稍后手动移除。", kind.label(), target.display(), leftovers.join("、")) }
}

fn migrate_with(ctx: &StorageContext, kind: StorageKind, target_text: &str) -> Result<String, String> {
    let trimmed = target_text.trim();
    let target_path = PathBuf::from(trimmed);
    if trimmed.is_empty() || !target_path.is_absolute() { return Err("请选择一个有效的文件夹。".into()); }
    let _guard = store_guard();
    let current = resolve(ctx).paths;
    let defaults = ctx.defaults();
    let source = current.dir(kind).to_path_buf();
    let returning_home = same_path(&target_path, defaults.dir(kind));
    let check_target = if returning_home {
        fs::create_dir_all(&target_path).map_err(|e| format!("打不开所选文件夹：{e}"))?;
        canonical_dir(&target_path).map_err(|e| format!("打不开所选文件夹：{e}"))?
    } else {
        canonical_dir(&target_path).map_err(|e| format!("打不开所选文件夹：{e}"))?
    };
    let target = canonical_dir(&check_target).map_err(|e| format!("打不开所选文件夹：{e}"))?;
    for other in [StorageKind::Data, StorageKind::Config, StorageKind::Logs] {
        if other == kind { continue; }
        let other_dir = current.dir(other);
        if same_path(other_dir, &source) { continue; }
        if contains_path(other_dir, &target) || contains_path(&target, other_dir) {
            return Err(format!("新位置不能和{}的文件夹互相包含或相同，请另选一个独立文件夹。", other.label()));
        }
    }
    let plan = plan_move(kind, &source, &target, returning_home)?;
    let target_display = plan.target.clone();
    let mut after = current;
    after.set(kind, target_display.clone());
    let published = publish_move(plan)?;
    let saved = StorageLocation::from_paths(&after, &defaults);
    if let Err(error) = write_location(&ctx.bootstrap, &saved) {
        published.rollback();
        return Err(format!("保存新位置时失败：{error}。原位置和数据没有改动。"));
    }
    let leftovers = published.cleanup_source();
    set_startup_warning(None);
    drop(_guard);
    let message = leftovers_note(&target_display, &leftovers, kind);
    log_line(&format!("{} location changed: {}", kind.name(), target_display.display()));
    Ok(message)
}

pub fn migrate_storage(kind: &str, target: &str) -> Result<String, String> {
    migrate_with(&context(), StorageKind::parse(kind)?, target)
}

/// One-time split of the default version 1 directory. Config and logs are staged in their
/// new siblings first; the version 2 pointer changes only after both copies are durable.
fn split_legacy_locked(ctx: &StorageContext, source: &Path) -> Result<Vec<String>, String> {
    let defaults = ctx.defaults();
    let mut plans = Vec::new();
    for kind in [StorageKind::Config, StorageKind::Logs] {
        match plan_move(kind, source, defaults.dir(kind), true) {
            Ok(plan) => plans.push(plan),
            Err(error) => { for plan in &plans { plan.discard_staged(); } return Err(error); }
        }
    }
    let mut published = Vec::new();
    for plan in plans {
        match publish_move(plan) {
            Ok(move_result) => published.push(move_result),
            Err(error) => { for item in &published { item.rollback(); } return Err(error); }
        }
    }
    let saved = StorageLocation { version: 2, data_dir: None, config_dir: None, log_dir: None };
    if let Err(error) = write_location(&ctx.bootstrap, &saved) {
        for item in &published { item.rollback(); }
        return Err(format!("保存新位置时失败：{error}"));
    }
    let mut leftovers = Vec::new();
    for item in &published { leftovers.extend(item.cleanup_source()); }
    Ok(leftovers)
}

fn prepare_with(ctx: &StorageContext) -> std::result::Result<Option<Vec<String>>, String> {
    let defaults = ctx.defaults();
    let saved = read_saved(&ctx.bootstrap)?;
    let source = match saved {
        Some(saved) if saved.version == 1 => {
            let source = saved.data_dir.expect("validated version 1 location");
            if !same_path(&source, &defaults.data) || !source.is_dir() { return Ok(None); }
            source
        }
        // The installer stages very old LocalAppData files in install\data before any pointer exists.
        None => {
            if !defaults.data.is_dir() { return Ok(None); }
            let has_legacy_files = [StorageKind::Config, StorageKind::Logs].into_iter().any(|kind| owned_files(&defaults.data, kind).map(|files| !files.is_empty()).unwrap_or(false));
            if !has_legacy_files { return Ok(None); }
            defaults.data.clone()
        }
        Some(_) => return Ok(None),
    };
    let source = canonical_dir(&source).map_err(|e| e.to_string())?;
    let _guard = store_guard();
    split_legacy_locked(ctx, &source).map(Some)
}

/// Called once before config loading or logging; repeated calls are harmless.
pub fn prepare_storage() {
    let ctx = context();
    match prepare_with(&ctx) {
        Ok(Some(leftovers)) => {
            if leftovers.is_empty() {
                log_line("storage split into data, config and logs");
            } else {
                let note = format!("存储目录已拆分，但旧位置有文件暂时没能清理：{}。可以稍后手动移除。", leftovers.join("、"));
                set_startup_warning(Some(note.clone()));
                log_line(&note);
            }
        }
        Ok(None) => {}
        Err(error) => {
            let note = format!("存储位置标记有问题：{error}。原标记和数据没有被改动。");
            set_startup_warning(Some(note.clone()));
            log_line(&note);
        }
    }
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

    fn test_context(name: &str) -> StorageContext {
        let root = std::env::temp_dir().join(format!("window-anchor-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let install_root = root.join("install");
        let bootstrap = root.join("bootstrap");
        fs::create_dir_all(&install_root).unwrap();
        fs::create_dir_all(&bootstrap).unwrap();
        StorageContext { install_root, bootstrap }
    }

    fn write_legacy(ctx: &StorageContext, dir: &Path, files: &[&str]) {
        fs::create_dir_all(dir).unwrap();
        for (index, name) in files.iter().enumerate() { fs::write(dir.join(name), format!("payload-{name}-{index}")).unwrap(); }
        let saved = StorageLocation { version: 1, data_dir: Some(dir.to_path_buf()), config_dir: None, log_dir: None };
        write_location(&ctx.bootstrap, &saved).unwrap();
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
                bottom_margin: None,
                arrange: None,
                skip_ads: false,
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
        let path = temp_file("activity").with_file_name("activity.jsonl");
        let good = ActivityEvent::new(123, "c:\\a.exe", "a.exe", Outcome::Placed, Some("S".into()), Some(800), Some(600), "ok".into());
        fs::write(&path, format!("not-json\n{}\n{{}}\n", serde_json::to_string(&good).unwrap())).unwrap();
        assert_eq!(read_activity_file(&path), vec![good]);
    }

    #[test]
    fn defaults_are_named_folders_under_the_install_root() {
        let ctx = test_context("defaults");
        let paths = ctx.defaults();
        assert!(same_path(&paths.data, &ctx.install_root.join("data")));
        assert!(same_path(&paths.config, &ctx.install_root.join("config")));
        assert!(same_path(&paths.logs, &ctx.install_root.join("logs")));
        let resolved = resolve(&ctx);
        assert!(resolved.warning.is_none());
        assert!(same_path(&resolved.paths.data, &paths.data));
    }

    #[test]
    fn each_category_moves_only_its_own_files_and_can_return_home() {
        let ctx = test_context("categories");
        let defaults = ctx.defaults();
        fs::create_dir_all(&defaults.data).unwrap(); fs::create_dir_all(&defaults.config).unwrap(); fs::create_dir_all(&defaults.logs).unwrap();
        for name in ["config.json", "config.json.bak", "config.json.tmp", "config.json.corrupt-1-0", "notes.txt"] { fs::write(defaults.config.join(name), format!("cfg-{name}")).unwrap(); }
        for name in ["window-anchor.log", "window-anchor.old.log", "keep.txt"] { fs::write(defaults.logs.join(name), format!("log-{name}")).unwrap(); }
        fs::write(defaults.data.join("activity.jsonl"), "activity").unwrap();
        let custom = ctx.install_root.join("custom-config");
        fs::create_dir_all(&custom).unwrap();
        let message = migrate_with(&ctx, StorageKind::Config, custom.to_str().unwrap()).unwrap();
        assert!(message.contains("配置文件"));
        for name in ["config.json", "config.json.bak", "config.json.tmp", "config.json.corrupt-1-0"] { assert!(custom.join(name).exists(), "{name} moved"); }
        assert!(!defaults.config.join("config.json").exists());
        assert!(defaults.config.join("notes.txt").exists(), "unknown files stay put");
        assert!(defaults.logs.join("window-anchor.log").exists(), "logs are untouched");
        assert!(defaults.data.join("activity.jsonl").exists(), "activity is untouched");
        let saved = read_saved(&ctx.bootstrap).unwrap().unwrap();
        assert_eq!(saved.version, 2);
        assert!(same_path(saved.config_dir.as_deref().unwrap(), &canonical_dir(&custom).unwrap()));
        assert!(saved.data_dir.is_none() && saved.log_dir.is_none());
        // Unknown files deliberately stay behind, so the non-empty home folder must be emptied before returning.
        assert!(migrate_with(&ctx, StorageKind::Config, defaults.config.to_str().unwrap()).is_err());
        fs::remove_file(defaults.config.join("notes.txt")).unwrap();
        let returned = migrate_with(&ctx, StorageKind::Config, defaults.config.to_str().unwrap()).unwrap();
        assert!(returned.contains("已把配置文件迁移"));
        assert!(defaults.config.join("config.json").exists());
        assert!(!custom.join("config.json").exists());
        let saved = read_saved(&ctx.bootstrap).unwrap().unwrap();
        assert!(saved.config_dir.is_none(), "returning home clears the override");
        let _ = fs::remove_dir_all(&ctx.install_root);
    }

    #[test]
    fn legacy_default_is_split_atomically_and_keeps_unknown_files() {
        let ctx = test_context("legacy-split");
        let old = ctx.defaults().data;
        write_legacy(&ctx, &old, &["config.json", "config.json.bak", "activity.jsonl", "window-anchor.log", "window-anchor.old.log", "mine.txt"]);
        let leftovers = prepare_with(&ctx).unwrap().unwrap();
        assert!(leftovers.is_empty());
        assert!(old.join("activity.jsonl").exists());
        assert!(old.join("mine.txt").exists(), "unknown files are never moved");
        assert!(!old.join("config.json").exists());
        assert!(!old.join("window-anchor.log").exists());
        assert!(ctx.install_root.join("config/config.json").exists());
        assert!(ctx.install_root.join("config/config.json.bak").exists());
        assert!(ctx.install_root.join("logs/window-anchor.log").exists());
        assert!(ctx.install_root.join("logs/window-anchor.old.log").exists());
        let saved = read_saved(&ctx.bootstrap).unwrap().unwrap();
        assert_eq!(saved.version, 2);
        assert!(saved.data_dir.is_none() && saved.config_dir.is_none() && saved.log_dir.is_none());
        let resolved = resolve(&ctx);
        assert!(same_path(&resolved.paths.config, &ctx.install_root.join("config")));
        let _ = fs::remove_dir_all(&ctx.install_root);
    }

    #[test]
    fn installer_staged_legacy_files_without_a_pointer_are_split() {
        let ctx = test_context("installer-legacy");
        let old = ctx.defaults().data;
        fs::create_dir_all(&old).unwrap();
        for name in ["config.json", "config.json.bak", "activity.jsonl", "window-anchor.log"] { fs::write(old.join(name), format!("old-{name}")).unwrap(); }
        assert!(prepare_with(&ctx).unwrap().unwrap().is_empty());
        assert!(old.join("activity.jsonl").exists());
        assert!(!old.join("config.json").exists());
        assert_eq!(fs::read_to_string(ctx.install_root.join("config/config.json")).unwrap(), "old-config.json");
        assert_eq!(fs::read_to_string(ctx.install_root.join("logs/window-anchor.log")).unwrap(), "old-window-anchor.log");
        assert_eq!(read_saved(&ctx.bootstrap).unwrap().unwrap().version, 2);
        let _ = fs::remove_dir_all(&ctx.install_root);
    }

    #[test]
    fn legacy_custom_directory_is_preserved_until_the_user_moves_a_category() {
        let ctx = test_context("legacy-custom");
        let custom = ctx.install_root.join("my-old-storage");
        write_legacy(&ctx, &custom, &["config.json", "activity.jsonl", "window-anchor.log"]);
        assert!(prepare_with(&ctx).unwrap().is_none(), "custom locations are not silently moved");
        let resolved = resolve(&ctx);
        assert!(same_path(&resolved.paths.data, &custom) && same_path(&resolved.paths.config, &custom) && same_path(&resolved.paths.logs, &custom));
        let new_config = ctx.install_root.join("new-config");
        fs::create_dir_all(&new_config).unwrap();
        migrate_with(&ctx, StorageKind::Config, new_config.to_str().unwrap()).unwrap();
        assert!(!custom.join("config.json").exists());
        assert!(custom.join("activity.jsonl").exists() && custom.join("window-anchor.log").exists());
        let saved = read_saved(&ctx.bootstrap).unwrap().unwrap();
        assert_eq!(saved.version, 2);
        assert!(same_path(saved.config_dir.as_deref().unwrap(), &canonical_dir(&new_config).unwrap()));
        assert!(same_path(saved.data_dir.as_deref().unwrap(), &canonical_dir(&custom).unwrap()));
        assert!(same_path(saved.log_dir.as_deref().unwrap(), &canonical_dir(&custom).unwrap()));
        let _ = fs::remove_dir_all(&ctx.install_root);
    }

    #[test]
    fn occupied_legacy_target_keeps_version_one_and_every_file() {
        let ctx = test_context("occupied-legacy");
        let old = ctx.defaults().data;
        write_legacy(&ctx, &old, &["config.json", "activity.jsonl", "window-anchor.log"]);
        fs::create_dir_all(ctx.install_root.join("config")).unwrap();
        fs::write(ctx.install_root.join("config/config.json"), "existing").unwrap();
        assert!(prepare_with(&ctx).is_err());
        assert!(old.join("config.json").exists() && old.join("window-anchor.log").exists());
        assert_eq!(read_saved(&ctx.bootstrap).unwrap().unwrap().version, 1);
        let resolved = resolve(&ctx);
        assert!(same_path(&resolved.paths.config, &old) && same_path(&resolved.paths.logs, &old));
        assert_eq!(fs::read_to_string(ctx.install_root.join("config/config.json")).unwrap(), "existing");
        let _ = fs::remove_dir_all(&ctx.install_root);
    }

    #[test]
    fn migration_refuses_same_nested_occupied_and_other_category_targets() {
        let ctx = test_context("refusals");
        let defaults = ctx.defaults();
        fs::create_dir_all(&defaults.data).unwrap(); fs::create_dir_all(&defaults.config).unwrap();
        fs::write(defaults.data.join("activity.jsonl"), "a").unwrap();
        fs::write(defaults.config.join("config.json"), "c").unwrap();
        let same = migrate_with(&ctx, StorageKind::Data, defaults.data.to_str().unwrap()).unwrap_err();
        assert!(same.contains("当前保存位置"));
        let occupied = ctx.install_root.join("occupied"); fs::create_dir_all(&occupied).unwrap(); fs::write(occupied.join("notes.txt"), "mine").unwrap();
        let refused = migrate_with(&ctx, StorageKind::Data, occupied.to_str().unwrap()).unwrap_err();
        assert!(refused.contains("已有内容"));
        let crossed = migrate_with(&ctx, StorageKind::Data, defaults.config.to_str().unwrap()).unwrap_err();
        assert!(crossed.contains("互相包含") || crossed.contains("相同"));
        let inside = defaults.config.join("inner"); fs::create_dir_all(&inside).unwrap();
        let nested = migrate_with(&ctx, StorageKind::Data, inside.to_str().unwrap());
        assert!(nested.is_err(), "a child of another active category is refused");
        assert!(defaults.data.join("activity.jsonl").exists() && defaults.config.join("config.json").exists());
        assert_eq!(fs::read_to_string(occupied.join("notes.txt")).unwrap(), "mine");
        assert!(read_saved(&ctx.bootstrap).unwrap().is_none());
        let _ = fs::remove_dir_all(&ctx.install_root);
    }

    #[test]
    fn pointer_write_failure_rolls_back_published_files() {
        let ctx = test_context("rollback");
        let defaults = ctx.defaults();
        fs::create_dir_all(&defaults.config).unwrap();
        fs::write(defaults.config.join("config.json"), "original").unwrap();
        fs::write(defaults.config.join("config.json.bak"), "backup").unwrap();
        let custom = ctx.install_root.join("custom"); fs::create_dir_all(&custom).unwrap();
        let blocked = StorageContext { install_root: ctx.install_root.clone(), bootstrap: ctx.bootstrap.join("blocked") };
        fs::write(&blocked.bootstrap, "not a directory").unwrap();
        let error = migrate_with(&blocked, StorageKind::Config, custom.to_str().unwrap()).unwrap_err();
        assert!(error.contains("保存新位置时失败"));
        assert_eq!(fs::read_to_string(defaults.config.join("config.json")).unwrap(), "original");
        assert_eq!(fs::read_to_string(defaults.config.join("config.json.bak")).unwrap(), "backup");
        assert!(fs::read_dir(&custom).unwrap().next().is_none(), "published copies and staging files are removed");
        let _ = fs::remove_dir_all(&ctx.install_root);
    }

    #[test]
    fn invalid_pointer_reports_a_warning_and_does_not_get_overwritten() {
        let ctx = test_context("bad-pointer");
        fs::write(location_path(&ctx.bootstrap), "{broken").unwrap();
        let resolved = resolve(&ctx);
        assert!(resolved.warning.is_some());
        assert!(same_path(&resolved.paths.data, &ctx.install_root.join("data")));
        assert_eq!(fs::read_to_string(location_path(&ctx.bootstrap)).unwrap(), "{broken");
        let _ = fs::remove_dir_all(&ctx.install_root);
    }

    #[test]
    fn only_an_unfinished_latest_session_is_reported() {
        assert_eq!(previous_session_without_end_in(""), None);
        assert_eq!(previous_session_without_end_in("[1] WindowAnchor 1.2.1 starting"), None, "unannotated legacy logs are ignored");
        let started = "[100] WindowAnchor 1.3.0 starting pid=42\n[101] watcher busy\n";
        assert_eq!(previous_session_without_end_in(started).as_deref(), Some("42"));
        let ended = format!("{started}[102] application exited by user; session ended reason=tray_quit pid=42\n");
        assert_eq!(previous_session_without_end_in(&ended), None);
        assert_eq!(previous_session_without_end_in(&format!("{ended}[200] WindowAnchor 1.3.0 starting pid=43\n")).as_deref(), Some("43"), "only the latest process counts");
        assert_eq!(previous_session_without_end_in(&format!("{started}[103] session ended reason=update_installer pid=99\n")).as_deref(), Some("42"), "another process ending is not this session ending");
        let rotated = format!("{started}[104] session ended reason=close_button pid=42\n[200] WindowAnchor 1.3.0 starting pid=43\n[201] launch attempt pid=44\n[202] elevation requested: pid=44 result=handoff\n");
        assert_eq!(previous_session_without_end_in(&rotated).as_deref(), Some("43"), "the medium starter is not a service session");
    }
}
