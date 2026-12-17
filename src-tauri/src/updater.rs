use crate::state::{now_ms, Shared};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::State;
use tauri_plugin_updater::{Update, UpdaterExt};

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum UpdatePhase {
    Idle,
    Checking,
    UpToDate,
    Available,
    Downloading,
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

pub struct UpdateRuntime {
    view: Mutex<UpdateView>,
    pending: Mutex<Option<Update>>,
    busy: AtomicBool,
}

impl UpdateRuntime {
    pub fn new(current_version: &str) -> Self {
        Self { view: Mutex::new(UpdateView::idle(current_version)), pending: Mutex::new(None), busy: AtomicBool::new(false) }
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

#[tauri::command]
pub fn get_update_state(runtime: State<'_, UpdateRuntime>) -> UpdateView {
    runtime.view()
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
    view.checked_at_ms = Some(now_ms());
    rt.publish(&store_shared, view);

    let result = async {
        if let Some(token) = read_token() {
            // Authenticated private releases need GitHub API asset URLs, not the public static URL.
            check_private_release(&app, &token).await
        } else {
            let updater = app.updater_builder().timeout(Duration::from_secs(30)).build().map_err(|e| friendly_error(&e.to_string()))?;
            updater.check().await.map_err(|e| friendly_error(&e.to_string()))
        }
    }.await;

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
    let mut view = rt.view();
    view.phase = UpdatePhase::Downloading;
    view.error = None;
    view.downloaded = 0;
    view.total = None;
    view.progress = Some(0);
    rt.publish(&shared, view);
    crate::store::log_line(&format!("update download started: {}", update.version));

    let result = update.download_and_install(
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
        || {
            if let Ok(mut current) = rt.view.lock() {
                current.phase = UpdatePhase::Installing;
                current.progress = Some(100);
                let snapshot = current.clone();
                drop(current);
                shared.emit_update(&snapshot);
            }
        },
    ).await;

    match result {
        Ok(()) => {
            let mut current = rt.view();
            current.phase = UpdatePhase::Installing;
            current.progress = Some(100);
            // The updater exits this process after handing control to the NSIS installer.
            shared.exiting.store(true, Ordering::SeqCst);
            rt.busy.store(false, Ordering::SeqCst);
            crate::store::log_line(&format!("update verified; installer launched; session ended reason=update_installer pid={}", std::process::id()));
            rt.publish(&shared, current.clone());
            Ok(current)
        }
        Err(error) => {
            let message = friendly_error(&error.to_string());
            let mut current = rt.view();
            current.phase = UpdatePhase::Error;
            current.error = Some(message.clone());
            // Keep the downloaded update for a retry if the download itself succeeded.
            if let Ok(mut pending) = rt.pending.lock() { *pending = Some(update); }
            rt.busy.store(false, Ordering::SeqCst);
            rt.publish(&shared, current);
            crate::store::log_line("update download or install failed");
            Err(message)
        }
    }
}
