use crate::model::PendingReleaseNotes;
use crate::state::{now_ms, Shared};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{Manager, State};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_updater::{Update, UpdaterExt};
use windows::Networking::Connectivity::NetworkInformation;
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum UpdatePhase {
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading,
    Downloaded,
    Installing,
    Error,
}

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

struct Downloaded {
    version: String,
    bytes: Vec<u8>,
}

pub struct UpdateRuntime {
    view: Mutex<UpdateView>,
    pending: Mutex<Option<Update>>,
    downloaded: Mutex<Option<Downloaded>>,
    busy: AtomicBool,
    refreshing: AtomicBool,
}

impl UpdateRuntime {
    pub fn new(current_version: &str) -> Self {
        Self { view: Mutex::new(UpdateView::idle(current_version)), pending: Mutex::new(None), downloaded: Mutex::new(None), busy: AtomicBool::new(false), refreshing: AtomicBool::new(false) }
    }

    fn view(&self) -> UpdateView {
        self.view.lock().map(|v| v.clone()).unwrap_or_else(|_| UpdateView::idle(""))
    }

    fn publish(&self, shared: &Shared, view: UpdateView) {
        if let Ok(mut slot) = self.view.lock() {
            *slot = view.clone();
        }
        shared.emit_update(&view);
    }
}

/// A private repository needs a read-only token. It comes from the process environment only so it
/// is never written to config, IPC, crash text or logs.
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

fn notify_update(app: &tauri::AppHandle, title: &str, body: &str) {
    if let Err(error) = app.notification().builder().title(title).body(body).show() {
        crate::store::log_line(&format!("update notification failed: {error}"));
    }
}

/// A metered connection (WWAN, roaming, over data limit, fixed/variable cost) must never silently
/// download an update in the background.
fn is_metered_connection() -> bool {
    unsafe { let _ = RoInitialize(RO_INIT_MULTITHREADED); }
    let Ok(profile) = NetworkInformation::GetInternetConnectionProfile() else { return false };
    if profile.IsWwanConnectionProfile().unwrap_or(false) { return true; }
    let Ok(cost) = profile.GetConnectionCost() else { return false };
    if cost.Roaming().unwrap_or(false) || cost.OverDataLimit().unwrap_or(false) { return true; }
    matches!(cost.NetworkCostType(), Ok(kind) if kind == windows::Networking::Connectivity::NetworkCostType::Fixed || kind == windows::Networking::Connectivity::NetworkCostType::Variable)
}

const GITHUB_RELEASES_LATEST: &str = "https://api.github.com/repos/QIUZAIYOU/WindowAnchor/releases/latest";

async fn github_text(response: reqwest::Response) -> Result<String, String> {
    let status = response.status();
    let text = response.text().await.unwrap_or_default();
    if !status.is_success() {
        let detail: String = text.chars().take(400).collect();
        return Err(friendly_error(&format!("GitHub API {}: {detail}", status.as_u16())));
    }
    Ok(text)
}

/// GitHub does not serve asset links from private repositories to anonymous or bearer requests.
/// With a read token, read the release and its manifest through the API, then point the updater
/// at the API asset URL for the signed installer. The URL lives only in the in-memory Update.
async fn check_private_release(app: &tauri::AppHandle, token: &str) -> Result<Option<Update>, String> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent(concat!("WindowAnchor/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| friendly_error(&e.to_string()))?;
    let release: serde_json::Value = serde_json::from_str(
        &github_text(client.get(GITHUB_RELEASES_LATEST).bearer_auth(token).header("Accept", "application/vnd.github+json").header("X-GitHub-Api-Version", "2022-11-28").send().await.map_err(|e| friendly_error(&e.to_string()))?).await?,
    ).map_err(|_| "GitHub 返回的发布信息无法解析。".to_string())?;
    let assets = release.get("assets").and_then(|v| v.as_array()).ok_or_else(|| "GitHub 的发布信息里没有资产列表。".to_string())?;
    let manifest_asset = assets.iter().find(|a| a.get("name").and_then(|v| v.as_str()) == Some("latest.json")).ok_or_else(|| "最新发布里没有 latest.json。".to_string())?;
    let manifest_url = manifest_asset.get("url").and_then(|v| v.as_str()).ok_or_else(|| "latest.json 的下载地址缺失。".to_string())?;
    let manifest_text = github_text(client.get(manifest_url).bearer_auth(token).header("Accept", "application/octet-stream").header("X-GitHub-Api-Version", "2022-11-28").send().await.map_err(|e| friendly_error(&e.to_string()))?).await?;
    let mut manifest: serde_json::Value = serde_json::from_str(&manifest_text).map_err(|_| "更新清单不是有效的 JSON。".to_string())?;
    let public_url = manifest.pointer("/platforms/windows-x86_64/url").and_then(|v| v.as_str()).ok_or_else(|| "更新清单缺少 Windows x64 安装包。".to_string())?;
    let file_name = public_url.rsplit('/').next().unwrap_or(public_url);
    let installer_asset = assets.iter().find(|a| a.get("name").and_then(|v| v.as_str()) == Some(file_name)).ok_or_else(|| "更新清单指向的安装包不在这次发布里。".to_string())?;
    let installer_api_url = installer_asset.get("url").and_then(|v| v.as_str()).ok_or_else(|| "安装包的下载地址缺失。".to_string())?;
    if let Some(platform) = manifest.pointer_mut("/platforms/windows-x86_64") {
        platform["url"] = serde_json::Value::String(installer_api_url.to_string());
    }
    let updater = app.updater_builder().timeout(Duration::from_secs(30))
        .header("Authorization", format!("Bearer {token}")).map_err(|_| "更新令牌的格式不正确。".to_string())?
        .build().map_err(|e| friendly_error(&e.to_string()))?;
    updater.restore_update(manifest).map_err(|e| friendly_error(&e.to_string()))
}

async fn fetch_latest_update(app: &tauri::AppHandle) -> Result<Option<Update>, String> {
    if let Some(token) = read_token() {
        // Authenticated private releases need GitHub API asset URLs, not the public static URL.
        check_private_release(app, &token).await
    } else {
        let updater = app.updater_builder().timeout(Duration::from_secs(30)).build().map_err(|e| friendly_error(&e.to_string()))?;
        updater.check().await.map_err(|e| friendly_error(&e.to_string()))
    }
}

/// Whether a still-waiting offer should be replaced by the release that is latest now.
fn offer_needs_replace(offered_version: Option<&str>, latest_version: Option<&str>) -> bool {
    matches!(latest_version, Some(latest) if offered_version != Some(latest))
}

async fn download_bytes(rt: &UpdateRuntime, shared: &Shared, update: &Update) -> Result<Vec<u8>, String> {
    let mut view = rt.view();
    view.phase = UpdatePhase::Downloading;
    view.error = None;
    view.downloaded = 0;
    view.total = None;
    view.progress = Some(0);
    rt.publish(shared, view);
    crate::store::log_line(&format!("update download started: {}", update.version));

    update.download(
        |chunk_length, total| {
            if let Ok(mut current) = rt.view.lock() {
                current.downloaded = current.downloaded.saturating_add(chunk_length as u64);
                current.total = total;
                current.progress = total.filter(|t| *t > 0).map(|t| ((current.downloaded.min(t) as f64 / t as f64) * 100.0).floor() as u8);
                let snapshot = current.clone();
                drop(current);
                shared.emit_update(&snapshot);
            }
        },
        || {},
    ).await.map_err(|error| friendly_error(&error.to_string()))
}

/// Starts the background download after a check found an update, when the user enabled auto-download
/// and the connection is not metered. Returns whether the download was started.
pub fn maybe_start_auto_download(app: &tauri::AppHandle, shared: &Arc<Shared>) -> bool {
    let enabled = shared.inner.lock().map(|state| state.config.settings.auto_download_updates).unwrap_or(false);
    if !enabled || is_metered_connection() { return false; }
    let Some(state) = app.try_state::<UpdateRuntime>() else { return false };
    {
        let rt = state.inner();
        if rt.view().phase != UpdatePhase::Available { return false; }
        if rt.busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() { return false; }
    }
    let update = match state.inner().pending.lock().ok().and_then(|slot| slot.clone()) {
        Some(update) => update,
        None => {
            state.inner().busy.store(false, Ordering::SeqCst);
            return false;
        }
    };
    let app_handle = app.clone();
    let shared_arc = shared.clone();
    tauri::async_runtime::spawn(async move {
        let state = app_handle.state::<UpdateRuntime>();
        let rt = state.inner();
        match download_bytes(rt, &shared_arc, &update).await {
            Ok(bytes) => {
                if let Ok(mut slot) = rt.downloaded.lock() { *slot = Some(Downloaded { version: update.version.clone(), bytes }); }
                let mut view = rt.view();
                view.phase = UpdatePhase::Downloaded;
                view.progress = Some(100);
                rt.publish(&shared_arc, view);
                crate::store::log_line(&format!("update downloaded: {}", update.version));
                if update_notifications_enabled(&shared_arc) {
                    notify_update(&app_handle, &format!("WindowAnchor v{} 已下载完成", update.version), "更新包已通过签名校验，打开 WindowAnchor 的设置即可安装。");
                }
            }
            Err(message) => {
                let mut view = rt.view();
                view.phase = UpdatePhase::Error;
                view.error = Some(message.clone());
                rt.publish(&shared_arc, view);
                crate::store::log_line("update download failed");
            }
        }
        rt.busy.store(false, Ordering::SeqCst);
    });
    true
}

#[tauri::command]
pub fn get_update_state(runtime: State<'_, UpdateRuntime>) -> UpdateView {
    runtime.view()
}

/// Re-checks the update source while an offered update is waiting for the user, so an open dialog
/// does not keep offering a release that has already been superseded. The visible offer is left
/// alone when the check fails, finds nothing newer, or another operation changed it meanwhile.
#[tauri::command]
pub async fn refresh_update(app: tauri::AppHandle, runtime: State<'_, UpdateRuntime>, shared: State<'_, Arc<Shared>>) -> Result<UpdateView, String> {
    let rt = runtime.inner();
    let shared = shared.inner().clone();
    let offered = rt.view();
    if !matches!(offered.phase, UpdatePhase::Available | UpdatePhase::Downloaded) {
        return Ok(offered);
    }
    if rt.refreshing.swap(true, Ordering::SeqCst) {
        return Ok(offered);
    }
    let result = fetch_latest_update(&app).await;
    rt.refreshing.store(false, Ordering::SeqCst);
    let checked_at = now_ms();
    match result {
        Ok(Some(update)) if offer_needs_replace(offered.version.as_deref(), Some(update.version.as_str())) => {
            let current = rt.view();
            if !matches!(current.phase, UpdatePhase::Available | UpdatePhase::Downloaded) || current.version != offered.version {
                return Ok(current);
            }
            let Ok(mut pending) = rt.pending.lock() else { return Ok(current) };
            *pending = Some(update.clone());
            drop(pending);
            if let Ok(mut downloaded) = rt.downloaded.lock() { *downloaded = None; }
            let mut next = rt.view();
            next.phase = UpdatePhase::Available;
            next.version = Some(update.version.clone());
            next.notes = update.body.clone();
            next.published_at = update.date.map(|d| d.to_string());
            next.error = None;
            next.checked_at_ms = Some(checked_at);
            next.downloaded = 0;
            next.total = None;
            next.progress = None;
            rt.publish(&shared, next);
            remember_check(&shared, checked_at);
            crate::store::log_line(&format!("update offer refreshed: {}", update.version));
            maybe_start_auto_download(&app, &shared);
            Ok(rt.view())
        }
        Ok(_) => {
            let mut view = rt.view();
            view.checked_at_ms = Some(checked_at);
            if let Ok(mut slot) = rt.view.lock() { slot.checked_at_ms = Some(checked_at); }
            remember_check(&shared, checked_at);
            Ok(view)
        }
        Err(message) => {
            crate::store::log_line(&format!("update refresh failed: {message}"));
            let mut view = rt.view();
            view.checked_at_ms = Some(checked_at);
            if let Ok(mut slot) = rt.view.lock() { slot.checked_at_ms = Some(checked_at); }
            remember_check(&shared, checked_at);
            Ok(view)
        }
    }
}

#[tauri::command]
pub async fn check_for_update(app: tauri::AppHandle, runtime: State<'_, UpdateRuntime>, shared: State<'_, Arc<Shared>>, manual: bool) -> Result<UpdateView, String> {
    let rt = runtime.inner();
    let store_shared = shared.inner().clone();
    if rt.busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        return Err("正在检查或下载更新，请稍等片刻。".into());
    }
    crate::store::log_line(&format!("update check started (manual={manual})"));
    let mut view = rt.view();
    view.phase = UpdatePhase::Checking;
    view.error = None;
    // A fresh check must not leave an older release looking installable if this request fails.
    view.version = None;
    view.notes = None;
    view.published_at = None;
    view.downloaded = 0;
    view.total = None;
    view.progress = None;
    if let Ok(mut pending) = rt.pending.lock() { *pending = None; }
    if let Ok(mut downloaded) = rt.downloaded.lock() { *downloaded = None; }
    view.checked_at_ms = Some(now_ms());
    rt.publish(&store_shared, view);

    let result = fetch_latest_update(&app).await;

    rt.busy.store(false, Ordering::SeqCst);
    let checked_at = now_ms();
    remember_check(&store_shared, checked_at);
    let mut next = rt.view();
    next.checked_at_ms = Some(checked_at);
    next.phase = UpdatePhase::Checking;
    match result {
        Ok(Some(update)) => {
            let mut pending = rt.pending.lock().map_err(|_| "更新状态暂时不可用。".to_string())?;
            *pending = Some(update.clone());
            drop(pending);
            next.phase = UpdatePhase::Available;
            next.version = Some(update.version.clone());
            next.notes = update.body.clone();
            next.published_at = update.date.map(|d| d.to_string());
            next.error = None;
            next.downloaded = 0;
            next.total = None;
            next.progress = None;
            rt.publish(&store_shared, next.clone());
            crate::store::log_line(&format!("update available: {}", update.version));
            // A manual check already shows the dialog; only the background check downloads
            // on its own and posts a system notification.
            if !manual {
                let auto_started = maybe_start_auto_download(&app, &store_shared);
                if !auto_started && update_notifications_enabled(&store_shared) {
                    notify_update(&app, "发现新版本", &format!("WindowAnchor v{} 已发布，打开设置可以查看更新内容。", update.version));
                }
            }
            Ok(next)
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
            rt.publish(&store_shared, next.clone());
            crate::store::log_line("update check: already current");
            Ok(next)
        }
        Err(message) => {
            next.phase = UpdatePhase::Error;
            next.error = Some(message.clone());
            rt.publish(&store_shared, next);
            crate::store::log_line("update check failed");
            Err(message)
        }
    }
}

#[tauri::command]
pub async fn install_update(runtime: State<'_, UpdateRuntime>, shared: State<'_, Arc<Shared>>) -> Result<UpdateView, String> {
    let rt = runtime.inner();
    let shared = shared.inner().clone();
    if rt.busy.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_err() {
        return Err("正在检查或下载更新，请稍等片刻。".into());
    }
    let update = match rt.pending.lock().ok().and_then(|mut slot| slot.take()) {
        Some(update) => update,
        None => {
            rt.busy.store(false, Ordering::SeqCst);
            return Err("当前没有待安装的更新，请先检查更新。".into());
        }
    };
    // A verified installer downloaded in the background is reused; otherwise download it now.
    let cached = rt.downloaded.lock().ok().and_then(|mut slot| slot.take()).filter(|item| item.version == update.version);
    let bytes = match cached {
        Some(item) => item.bytes,
        None => match download_bytes(rt, &shared, &update).await {
            Ok(bytes) => bytes,
            Err(message) => {
                let mut current = rt.view();
                current.phase = UpdatePhase::Error;
                current.error = Some(message.clone());
                if let Ok(mut pending) = rt.pending.lock() { *pending = Some(update); }
                rt.busy.store(false, Ordering::SeqCst);
                rt.publish(&shared, current);
                crate::store::log_line("update download failed");
                return Err(message);
            }
        },
    };
    let mut current = rt.view();
    if let Some(notes) = current.notes.clone() {
        remember_pending_notes(&shared, &update.version, &notes);
    }
    current.phase = UpdatePhase::Installing;
    current.progress = Some(100);
    rt.publish(&shared, current.clone());
    match update.install(&bytes) {
        Ok(()) => {
            // The updater exits this process after handing control to the NSIS installer.
            shared.exiting.store(true, Ordering::SeqCst);
            rt.busy.store(false, Ordering::SeqCst);
            crate::store::log_line(&format!("update verified; installer launched; session ended reason=update_installer pid={}", std::process::id()));
            Ok(current)
        }
        Err(error) => {
            let message = friendly_error(&error.to_string());
            let mut failed = rt.view();
            failed.phase = UpdatePhase::Error;
            failed.error = Some(message.clone());
            if let Ok(mut pending) = rt.pending.lock() { *pending = Some(update); }
            rt.busy.store(false, Ordering::SeqCst);
            rt.publish(&shared, failed);
            crate::store::log_line("update install failed");
            Err(message)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offer_is_replaced_only_when_the_latest_release_differs() {
        assert!(!offer_needs_replace(Some("1.6.2"), Some("1.6.2")));
        assert!(offer_needs_replace(Some("1.6.2"), Some("1.7.0")));
        assert!(offer_needs_replace(Some("1.6.2"), Some("1.6.1")));
        assert!(!offer_needs_replace(Some("1.6.2"), None));
        assert!(!offer_needs_replace(None, None));
    }
}
