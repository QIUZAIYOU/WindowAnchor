use crate::model::PendingReleaseNotes;
use crate::state::{now_ms, Shared};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use minisign_verify::{PublicKey, Signature};
use serde::Serialize;
use serde_json::Value;
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Networking::Connectivity::NetworkInformation;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

const MANIFEST_URL: &str = "https://github.com/QIUZAIYOU/WindowAnchor/releases/latest/download/latest.json";
const GITHUB_RELEASES_LATEST: &str = "https://api.github.com/repos/QIUZAIYOU/WindowAnchor/releases/latest";
/// Same minisign public key as the former updater configuration (base64-wrapped minisign text).
const UPDATE_PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDJDMTI3OUM0QkExRTI3QTQKUldTa0p4NjZ4SGtTTEhWL2Rvb09YdncybGRaVGJvQkRxK25qTzhTTFd5L2Ftb2hydmdtOFBEckIK";

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum UpdatePhase { Idle, Checking, UpToDate, Available, Downloading, Downloaded, Installing, Error }

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateView {
    pub phase: UpdatePhase,
    pub current_version: String,
    pub version: Option<String>,
    pub notes: Option<String>,
    pub published_at: Option<String>,
    pub checked_at_ms: Option<u64>,
    pub error: Option<String>,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub progress: Option<u8>,
}

impl UpdateView {
    fn idle(version: &str) -> Self {
        Self { phase: UpdatePhase::Idle, current_version: version.into(), version: None, notes: None, published_at: None, checked_at_ms: None, error: None, downloaded: 0, total: None, progress: None }
    }
}

#[derive(Clone, Debug)]
struct UpdateInfo {
    version: String,
    notes: String,
    pub_date: Option<String>,
    url: String,
    signature: String,
    token_auth: bool,
}

struct Downloaded {
    version: String,
    bytes: Vec<u8>,
}

pub struct UpdateRuntime {
    view: Mutex<UpdateView>,
    pending: Mutex<Option<UpdateInfo>>,
    downloaded: Mutex<Option<Downloaded>>,
    busy: AtomicBool,
    refreshing: AtomicBool,
    pub notifications: Mutex<Vec<(String, String)>>,
}

impl UpdateRuntime {
    pub fn new(current_version: &str) -> Self {
        Self {
            view: Mutex::new(UpdateView::idle(current_version)),
            pending: Mutex::new(None),
            downloaded: Mutex::new(None),
            busy: AtomicBool::new(false),
            refreshing: AtomicBool::new(false),
            notifications: Mutex::new(Vec::new()),
        }
    }

    pub fn is_busy(&self) -> bool { self.busy.load(Ordering::SeqCst) }

    pub fn view(&self) -> UpdateView {
        self.view.lock().map(|v| v.clone()).unwrap_or_else(|_| UpdateView::idle(""))
    }

    fn publish(&self, shared: &Shared, view: UpdateView) {
        if let Ok(mut slot) = self.view.lock() { *slot = view; }
        shared.notify_changed();
    }

    fn push_notification(&self, title: &str, body: &str) {
        if let Ok(mut list) = self.notifications.lock() { list.push((title.to_string(), body.to_string())); }
    }

    pub fn take_notifications(&self) -> Vec<(String, String)> {
        self.notifications.lock().map(|mut l| std::mem::take(&mut *l)).unwrap_or_default()
    }
}

fn read_token() -> Option<String> {
    std::env::var("WINDOWANCHOR_UPDATE_TOKEN").ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn friendly_error(error: &str) -> String {
    let lower = error.to_lowercase();
    if lower.contains("signature") || lower.contains("verify") || lower.contains("minisign") {
        return "更新包的签名校验没有通过，因此没有安装。请稍后重试或重新下载安装包。".into();
    }
    if lower.contains("404") || lower.contains("not found") || lower.contains("valid release json") {
        return "更新源没有可用的发布版本（404）。如果仓库仍是私有的，请为程序提供有读取权限的 GitHub 令牌。".into();
    }
    if lower.contains("401") || lower.contains("403") || lower.contains("unauthorized") || lower.contains("forbidden") {
        return "GitHub 拒绝了这次更新请求。请检查私有仓库的访问令牌是否仍然有效。".into();
    }
    if lower.contains("timed out") || lower.contains("timeout") || lower.contains("connect") || lower.contains("dns") || lower.contains("error sending request") {
        return "连接不上 GitHub，请检查网络后重试。".into();
    }
    format!("检查更新时出了问题：{}", error.trim().trim_end_matches('.'))
}

fn remember_check(shared: &Shared, at_ms: u64) {
    if let Ok(mut state) = shared.inner.lock() {
        state.config.settings.last_update_check_ms = Some(at_ms);
        if let Err(error) = crate::store::save(&state.config) {
            crate::store::log_line(&format!("could not save last update check: {error}"));
        }
    }
}

fn remember_pending_notes(shared: &Shared, version: &str, notes: &str) {
    if notes.trim().is_empty() { return; }
    if let Ok(mut state) = shared.inner.lock() {
        if !state.config.settings.show_release_notes_after_update { return; }
        state.config.settings.pending_release_notes = Some(PendingReleaseNotes { version: version.to_string(), notes: notes.to_string() });
        if let Err(error) = crate::store::save(&state.config) {
            crate::store::log_line(&format!("could not save pending release notes: {error}"));
        }
    }
}

fn update_notifications_enabled(shared: &Shared) -> bool {
    shared.inner.lock().map(|state| state.config.settings.show_update_notification).unwrap_or(false)
}

fn is_metered_connection() -> bool {
    unsafe { let _ = RoInitialize(RO_INIT_MULTITHREADED); }
    let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else { return false };
    if profile.IsWwanConnectionProfile().unwrap_or(false) { return true; }
    let Ok(cost) = profile.GetConnectionCost() else { return false };
    if cost.Roaming().unwrap_or(false) || cost.OverDataLimit().unwrap_or(false) { return true; }
    matches!(cost.NetworkCostType(), Ok(kind) if kind == windows::Networking::Connectivity::NetworkCostType::Fixed || kind == windows::Networking::Connectivity::NetworkCostType::Variable)
}

fn agent(timeout: Option<Duration>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(timeout)
        .http_status_as_error(false)
        .build()
        .into()
}

fn parse_version(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches('v').split(|c: char| !c.is_ascii_digit() && c != '.').next().unwrap_or("")
        .split('.').map(|p| p.parse::<u64>().unwrap_or(0)).collect()
}

pub fn is_newer(current: &str, latest: &str) -> bool {
    let a = parse_version(current);
    let b = parse_version(latest);
    let n = a.len().max(b.len());
    for i in 0..n {
        let x = *a.get(i).unwrap_or(&0);
        let y = *b.get(i).unwrap_or(&0);
        if y != x { return y > x; }
    }
    false
}

fn manifest_to_update(manifest_text: &str, token_auth: bool) -> Result<Option<UpdateInfo>, String> {
    let v: Value = serde_json::from_str(manifest_text).map_err(|_| "更新清单不是有效的 JSON。".to_string())?;
    let version = v["version"].as_str().unwrap_or("").trim().to_string();
    if version.is_empty() { return Err("更新清单缺少 version 字段。".into()); }
    if !is_newer(env!("CARGO_PKG_VERSION"), &version) { return Ok(None); }
    let platform = &v["platforms"]["windows-x86_64"];
    let url = platform["url"].as_str().unwrap_or("").trim().to_string();
    let signature = platform["signature"].as_str().unwrap_or("").trim().to_string();
    if url.is_empty() || signature.is_empty() { return Err("更新清单缺少 Windows x64 的下载地址或签名。".into()); }
    Ok(Some(UpdateInfo {
        version,
        notes: v["notes"].as_str().unwrap_or("").to_string(),
        pub_date: v["pub_date"].as_str().map(|s| s.to_string()),
        url,
        signature,
        token_auth,
    }))
}

fn github_text(resp: &mut ureq::http::Response<ureq::Body>) -> Result<String, String> {
    let status = resp.status().as_u16();
    let text = resp.body_mut().read_to_string().unwrap_or_default();
    if !(200..300).contains(&status) {
        let detail: String = text.chars().take(400).collect();
        return Err(friendly_error(&format!("GitHub API {status}: {detail}")));
    }
    Ok(text)
}

fn check_private_release(token: &str, timeout: Duration) -> Result<Option<UpdateInfo>, String> {
    let agent = agent(Some(timeout));
    let mut resp = agent.get(GITHUB_RELEASES_LATEST)
        .header("User-Agent", concat!("WindowAnchor/", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .header("Authorization", &format!("Bearer {token}"))
        .call().map_err(|e| friendly_error(&e.to_string()))?;
    let release: Value = serde_json::from_str(&github_text(&mut resp)?).map_err(|_| "GitHub 返回的发布信息无法解析。".to_string())?;
    let assets = release.get("assets").and_then(|v| v.as_array()).ok_or_else(|| "GitHub 的发布信息里没有资产列表。".to_string())?;
    let manifest_asset = assets.iter().find(|a| a.get("name").and_then(|v| v.as_str()) == Some("latest.json")).ok_or_else(|| "最新发布里没有 latest.json。".to_string())?;
    let manifest_url = manifest_asset.get("url").and_then(|v| v.as_str()).ok_or_else(|| "latest.json 的下载地址缺失。".to_string())?.to_string();
    let mut resp = agent.get(&manifest_url)
        .header("User-Agent", concat!("WindowAnchor/", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/octet-stream")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .header("Authorization", &format!("Bearer {token}"))
        .call().map_err(|e| friendly_error(&e.to_string()))?;
    let manifest_text = github_text(&mut resp)?;
    let mut manifest: Value = serde_json::from_str(&manifest_text).map_err(|_| "更新清单不是有效的 JSON。".to_string())?;
    let public_url = manifest.pointer("/platforms/windows-x86_64/url").and_then(|v| v.as_str()).ok_or_else(|| "更新清单缺少 Windows x64 安装包。".to_string())?.to_string();
    let file_name = public_url.rsplit('/').next().unwrap_or(&public_url);
    let installer_asset = assets.iter().find(|a| a.get("name").and_then(|v| v.as_str()) == Some(file_name)).ok_or_else(|| "更新清单指向的安装包不在这次发布里。".to_string())?;
    let installer_api_url = installer_asset.get("url").and_then(|v| v.as_str()).ok_or_else(|| "安装包的下载地址缺失。".to_string())?.to_string();
    if let Some(platform) = manifest.pointer_mut("/platforms/windows-x86_64") {
        platform["url"] = Value::String(installer_api_url);
    }
    manifest_to_update(&manifest.to_string(), true)
}

fn fetch_latest_update(timeout: Duration) -> Result<Option<UpdateInfo>, String> {
    if let Some(token) = read_token() {
        return check_private_release(&token, timeout);
    }
    let agent = agent(Some(timeout));
    let mut resp = agent.get(MANIFEST_URL)
        .header("User-Agent", concat!("WindowAnchor/", env!("CARGO_PKG_VERSION")))
        .header("Accept", "application/json")
        .call().map_err(|e| friendly_error(&e.to_string()))?;
    let status = resp.status().as_u16();
    let body = resp.body_mut().read_to_string().map_err(|e| format!("读取更新清单失败：{e}"))?;
    if status != 200 {
        return Err(friendly_error(&format!("GitHub API {status}: {}", body.chars().take(200).collect::<String>())));
    }
    manifest_to_update(&body, false)
}

fn verify_signature(bytes: &[u8], signature_b64: &str, announced_version: &str) -> Result<(), String> {
    let pub_text = STANDARD.decode(UPDATE_PUBKEY).map_err(|e| format!("公钥解码失败：{e}"))?;
    let pub_text = String::from_utf8(pub_text).map_err(|_| "公钥不是 UTF-8".to_string())?;
    let public_key = PublicKey::decode(&pub_text).map_err(|e| format!("公钥格式错误：{e}"))?;
    let sig_text = STANDARD.decode(signature_b64.trim()).map_err(|e| format!("签名 base64 解码失败：{e}"))?;
    let sig_text = String::from_utf8(sig_text).map_err(|_| "签名不是 UTF-8 文本".to_string())?;
    let signature = Signature::decode(&sig_text).map_err(|e| format!("签名格式错误：{e}"))?;
    public_key.verify(bytes, &signature, true).map_err(|e| format!("更新包签名校验没有通过：{e}"))?;
    if let Some(rest) = signature.trusted_comment().split("version:").nth(1) {
        let signed = rest.split(|c: char| c == '\t' || c == '\n' || c == ' ').next().unwrap_or("").trim();
        if !signed.is_empty() && signed.trim_start_matches('v') != announced_version.trim_start_matches('v') {
            return Err(format!("签名版本 {signed} 与清单版本 {announced_version} 不一致"));
        }
    }
    Ok(())
}

fn download_bytes(rt: &UpdateRuntime, shared: &Shared, update: &UpdateInfo) -> Result<Vec<u8>, String> {
    let mut view = rt.view();
    view.phase = UpdatePhase::Downloading;
    view.error = None;
    view.downloaded = 0;
    view.total = None;
    view.progress = Some(0);
    rt.publish(shared, view);
    crate::store::log_line(&format!("update download started: {}", update.version));
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(None)
        .timeout_connect(Some(Duration::from_secs(30)))
        .http_status_as_error(false)
        .build()
        .into();
    let mut req = agent.get(&update.url).header("User-Agent", concat!("WindowAnchor/", env!("CARGO_PKG_VERSION")));
    if update.token_auth {
        if let Some(token) = read_token() {
            req = req.header("Accept", "application/octet-stream").header("Authorization", &format!("Bearer {token}"));
        }
    }
    let mut resp = req.call().map_err(|e| friendly_error(&e.to_string()))?;
    let status = resp.status().as_u16();
    if !(200..300).contains(&status) { return Err(friendly_error(&format!("GitHub API {status}"))); }
    let total = resp.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|s| s.parse::<u64>().ok()).filter(|n| *n > 0);
    let mut reader = resp.body_mut().as_reader();
    let mut buf = vec![0u8; 64 * 1024];
    let mut bytes: Vec<u8> = Vec::with_capacity(total.unwrap_or(0).min(64 * 1024 * 1024) as usize);
    let mut last_notify = Instant::now();
    loop {
        let n = match reader.read(&mut buf) { Ok(0) => break, Ok(n) => n, Err(e) => return Err(friendly_error(&format!("download interrupted: {e}"))) };
        bytes.extend_from_slice(&buf[..n]);
        if bytes.len() > 512 * 1024 * 1024 { return Err("更新安装包超过大小上限。".into()); }
        let downloaded = bytes.len() as u64;
        if let Ok(mut current) = rt.view.lock() {
            current.downloaded = downloaded;
            current.total = total;
            current.progress = total.filter(|t| *t > 0).map(|t| ((downloaded.min(t) as f64 / t as f64) * 100.0).floor() as u8);
        }
        if last_notify.elapsed() >= Duration::from_millis(60) {
            last_notify = Instant::now();
            shared.notify_changed();
        }
    }
    verify_signature(&bytes, &update.signature, &update.version).map_err(|e| friendly_error(&e))?;
    Ok(bytes)
}

fn finalize_downloaded(rt: &UpdateRuntime, shared: &Shared, update: &UpdateInfo, bytes: Vec<u8>) {
    if let Ok(mut slot) = rt.downloaded.lock() { *slot = Some(Downloaded { version: update.version.clone(), bytes }); }
    let mut view = rt.view();
    view.phase = UpdatePhase::Downloaded;
    view.progress = Some(100);
    view.error = None;
    rt.publish(shared, view);
    crate::store::log_line(&format!("update downloaded: {}", update.version));
    if update_notifications_enabled(shared) && !rt.busy.load(Ordering::SeqCst) {
        rt.push_notification(&format!("WindowAnchor v{} 已下载完成", update.version), "更新包已通过签名校验，打开 WindowAnchor 的设置即可安装。");
    }
}

/// Runs the download on a worker thread. Callers must already hold the busy flag.
fn run_download(rt: Arc<UpdateRuntime>, shared: Arc<Shared>, update: UpdateInfo) {
    match download_bytes(&rt, &shared, &update) {
        Ok(bytes) => {
            if let Ok(mut slot) = rt.downloaded.lock() { *slot = Some(Downloaded { version: update.version.clone(), bytes }); }
            let mut view = rt.view();
            view.phase = UpdatePhase::Downloaded;
            view.progress = Some(100);
            view.error = None;
            rt.publish(&shared, view);
            crate::store::log_line(&format!("update downloaded: {}", update.version));
            if update_notifications_enabled(&shared) {
                rt.push_notification(&format!("WindowAnchor v{} 已下载完成", update.version), "更新包已通过签名校验，打开 WindowAnchor 的设置即可安装。");
            }
        }
        Err(message) => {
            let mut view = rt.view();
            view.phase = UpdatePhase::Error;
            view.error = Some(message.clone());
            rt.publish(&shared, view);
            crate::store::log_line("update download failed");
        }
    }
    rt.busy.store(false, Ordering::SeqCst);
    shared.notify_changed();
}

/// Starts a background download of the pending offer. Returns whether it was started.
pub fn start_auto_download(rt: &Arc<UpdateRuntime>, shared: &Arc<Shared>) -> bool {
    if rt.busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() { return false; }
    let Some(update) = rt.pending.lock().ok().and_then(|slot| slot.clone()) else {
        rt.busy.store(false, Ordering::SeqCst);
        return false;
    };
    let rt = rt.clone();
    let shared = shared.clone();
    std::thread::spawn(move || run_download(rt, shared, update));
    true
}

/// Explicit download (dialog or settings button). Downloads and verifies, then waits for install.
pub fn spawn_download(rt: &Arc<UpdateRuntime>, shared: &Arc<Shared>) {
    if rt.busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() { return; }
    let Some(update) = rt.pending.lock().ok().and_then(|slot| slot.clone()) else {
        rt.busy.store(false, Ordering::SeqCst);
        return;
    };
    let rt = rt.clone();
    let shared = shared.clone();
    std::thread::spawn(move || run_download(rt, shared, update));
}

pub fn spawn_check(rt: &Arc<UpdateRuntime>, shared: &Arc<Shared>, manual: bool) {
    if rt.busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        if manual { crate::store::log_line("update check ignored: busy"); }
        return;
    }
    crate::store::log_line(&format!("update check started (manual={manual})"));
    {
        let mut view = rt.view();
        view.phase = UpdatePhase::Checking;
        view.error = None;
        view.version = None;
        view.notes = None;
        view.published_at = None;
        view.downloaded = 0;
        view.total = None;
        view.progress = None;
        view.checked_at_ms = Some(now_ms());
        if let Ok(mut pending) = rt.pending.lock() { *pending = None; }
        if let Ok(mut downloaded) = rt.downloaded.lock() { *downloaded = None; }
        rt.publish(shared, view);
    }
    let rt = rt.clone();
    let shared = shared.clone();
    std::thread::spawn(move || {
        let result = fetch_latest_update(Duration::from_secs(30));
        rt.busy.store(false, Ordering::SeqCst);
        let checked_at = now_ms();
        remember_check(&shared, checked_at);
        let mut next = rt.view();
        next.checked_at_ms = Some(checked_at);
        match result {
            Ok(Some(update)) => {
                if let Ok(mut pending) = rt.pending.lock() { *pending = Some(update.clone()); }
                next.phase = UpdatePhase::Available;
                next.version = Some(update.version.clone());
                next.notes = Some(update.notes.clone());
                next.published_at = update.pub_date.clone();
                next.error = None;
                next.downloaded = 0;
                next.total = None;
                next.progress = None;
                rt.publish(&shared, next);
                crate::store::log_line(&format!("update available: {}", update.version));
                if !manual {
                    let auto = shared.inner.lock().map(|state| state.config.settings.auto_download_updates).unwrap_or(false);
                    let started = auto && !is_metered_connection() && start_auto_download(&rt, &shared);
                    if !started && update_notifications_enabled(&shared) {
                        rt.push_notification("发现新版本", &format!("WindowAnchor v{} 已发布，打开设置可以查看更新内容。", update.version));
                    }
                }
            }
            Ok(None) => {
                if let Ok(mut pending) = rt.pending.lock() { *pending = None; }
                next.phase = UpdatePhase::UpToDate;
                next.version = None;
                next.notes = None;
                next.published_at = None;
                next.error = None;
                next.downloaded = 0;
                next.total = None;
                next.progress = None;
                rt.publish(&shared, next);
                crate::store::log_line("update check: already current");
            }
            Err(message) => {
                next.phase = UpdatePhase::Error;
                next.error = Some(message);
                rt.publish(&shared, next);
                crate::store::log_line("update check failed");
            }
        }
    });
}

pub fn spawn_install(rt: &Arc<UpdateRuntime>, shared: &Arc<Shared>) {
    if rt.busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() { return; }
    let Some(update) = rt.pending.lock().ok().and_then(|mut slot| slot.take()) else {
        rt.busy.store(false, Ordering::SeqCst);
        return;
    };
    if let Ok(mut pending) = rt.pending.lock() { *pending = Some(update.clone()); }
    let rt = rt.clone();
    let shared = shared.clone();
    std::thread::spawn(move || {
        let cached = rt.downloaded.lock().ok().and_then(|mut slot| slot.take()).filter(|item| item.version == update.version);
        let bytes = match cached {
            Some(item) => item.bytes,
            None => match download_bytes(&rt, &shared, &update) {
                Ok(bytes) => bytes,
                Err(message) => {
                    let mut current = rt.view();
                    current.phase = UpdatePhase::Error;
                    current.error = Some(message);
                    rt.busy.store(false, Ordering::SeqCst);
                    rt.publish(&shared, current);
                    crate::store::log_line("update download failed");
                    return;
                }
            },
        };
        let notes = rt.view().notes.unwrap_or_default();
        remember_pending_notes(&shared, &update.version, &notes);
        let mut current = rt.view();
        current.phase = UpdatePhase::Installing;
        current.progress = Some(100);
        rt.publish(&shared, current);
        match run_installer(&update.version, &bytes) {
            Ok(()) => {
                shared.exiting.store(true, Ordering::SeqCst);
                rt.busy.store(false, Ordering::SeqCst);
                crate::store::log_line(&format!("update verified; installer launched; session ended reason=update_installer pid={}", std::process::id()));
                shared.notify_changed();
            }
            Err(error) => {
                let message = friendly_error(&error.to_string());
                let mut failed = rt.view();
                failed.phase = UpdatePhase::Error;
                failed.error = Some(message);
                if let Ok(mut pending) = rt.pending.lock() { *pending = Some(update); }
                rt.busy.store(false, Ordering::SeqCst);
                rt.publish(&shared, failed);
                crate::store::log_line("update install failed");
            }
        }
    });
}

fn run_installer(version: &str, bytes: &[u8]) -> Result<(), String> {
    let dir: PathBuf = std::env::temp_dir().join("WindowAnchorUpdate");
    std::fs::create_dir_all(&dir).map_err(|e| format!("创建更新缓存目录失败：{e}"))?;
    let safe_version: String = version.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' { c } else { '_' }).collect();
    let path = dir.join(format!("WindowAnchor_{safe_version}_x64-setup.exe"));
    std::fs::write(&path, bytes).map_err(|e| format!("保存更新安装包失败：{e}"))?;
    use std::os::windows::process::CommandExt;
    std::process::Command::new(&path)
        .arg("--silent")
        .creation_flags(0x0800_0000)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("无法启动更新安装器：{e}"))
}

pub fn spawn_refresh(rt: &Arc<UpdateRuntime>, shared: &Arc<Shared>) {
    let offered = rt.view();
    if !matches!(offered.phase, UpdatePhase::Available | UpdatePhase::Downloaded) { return; }
    if rt.refreshing.swap(true, Ordering::SeqCst) { return; }
    let rt = rt.clone();
    let shared = shared.clone();
    std::thread::spawn(move || {
        let result = fetch_latest_update(Duration::from_secs(30));
        rt.refreshing.store(false, Ordering::SeqCst);
        let checked_at = now_ms();
        match result {
            Ok(Some(update)) if offered.version.as_deref() != Some(update.version.as_str()) => {
                let current = rt.view();
                if !matches!(current.phase, UpdatePhase::Available | UpdatePhase::Downloaded) || current.version != offered.version { return; }
                if let Ok(mut pending) = rt.pending.lock() { *pending = Some(update.clone()); }
                if let Ok(mut downloaded) = rt.downloaded.lock() { *downloaded = None; }
                let mut next = rt.view();
                next.phase = UpdatePhase::Available;
                next.version = Some(update.version.clone());
                next.notes = Some(update.notes.clone());
                next.published_at = update.pub_date.clone();
                next.error = None;
                next.checked_at_ms = Some(checked_at);
                next.downloaded = 0;
                next.total = None;
                next.progress = None;
                rt.publish(&shared, next);
                remember_check(&shared, checked_at);
                crate::store::log_line(&format!("update offer refreshed: {}", update.version));
            }
            _ => {
                if let Ok(mut slot) = rt.view.lock() { slot.checked_at_ms = Some(checked_at); }
                remember_check(&shared, checked_at);
                shared.notify_changed();
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offer_is_replaced_only_when_the_latest_release_differs() {
        let needs = |offered: Option<&str>, latest: Option<&str>| matches!(latest, Some(l) if offered != Some(l));
        assert!(!needs(Some("1.6.2"), Some("1.6.2")));
        assert!(needs(Some("1.6.2"), Some("1.7.0")));
        assert!(needs(Some("1.6.2"), Some("1.6.1")));
        assert!(!needs(Some("1.6.2"), None));
        assert!(!needs(None, None));
    }

    #[test]
    fn version_comparison_is_numeric() {
        assert!(is_newer("1.7.2", "1.7.3"));
        assert!(is_newer("1.7.9", "1.8.0"));
        assert!(!is_newer("1.7.2", "1.7.2"));
        assert!(!is_newer("1.8.0", "1.7.9"));
        assert!(is_newer("1.7.2", "v1.10.0"));
    }

    #[test]
    fn public_key_decodes() {
        let text = String::from_utf8(STANDARD.decode(UPDATE_PUBKEY).unwrap()).unwrap();
        assert!(PublicKey::decode(&text).is_ok());
    }
}
