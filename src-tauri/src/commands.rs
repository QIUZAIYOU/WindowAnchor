use crate::activity::ActivityEvent;
use crate::model::{connected_monitor, compute_placement, exe_key, ArrangeOptions, Config, Layout, Monitor, MonitorKey, RecordedPlacement, Rule, SavedWindow, Settings, ThemePreference, WindowState, CONFIG_VERSION, MAX_ARRANGE_GAP};
use crate::platform;
use crate::program;
use crate::state::{now_ms, Shared};
use crate::store;
use serde::{Deserialize, Serialize};
use std::fs;
use std::process::Command;
use std::sync::Arc;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_clipboard_manager::ClipboardExt;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsView {
    pub theme: ThemePreference,
    pub apply_rules_on_startup: bool,
    pub close_to_tray: bool,
    pub auto_check_updates: bool,
    pub auto_download_updates: bool,
    pub show_update_notification: bool,
    pub show_release_notes_after_update: bool,
    pub last_update_check_ms: Option<u64>,
}

impl From<&Settings> for SettingsView {
    fn from(s: &Settings) -> Self {
        Self {
            theme: s.theme,
            apply_rules_on_startup: s.apply_rules_on_startup,
            close_to_tray: s.close_to_tray,
            auto_check_updates: s.auto_check_updates,
            auto_download_updates: s.auto_download_updates,
            show_update_notification: s.show_update_notification,
            show_release_notes_after_update: s.show_release_notes_after_update,
            last_update_check_ms: s.last_update_check_ms,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathsView {
    pub data_dir: String,
    pub config_dir: String,
    pub log_dir: String,
    pub config_file: String,
    pub log_file: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectiveView {
    pub target_device_path: String,
    pub target_label: String,
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub local_x: i32,
    pub local_y: i32,
    pub fallback: bool,
    pub adapted: bool,
    pub maximized: bool,
    pub bottom_adjusted: bool,
    pub arrangement_scaled: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleView {
    pub exe: String,
    pub name: String,
    pub enabled: bool,
    pub monitor: MonitorKey,
    pub layout: Layout,
    pub window: SavedWindow,
    pub state: WindowState,
    pub recorded: Option<RecordedPlacement>,
    pub recorded_at_ms: u64,
    pub bottom_margin: Option<i32>,
    pub arrange: Option<ArrangeOptions>,
    pub skip_ads: bool,
    pub arrange_supported: bool,
    pub connected: bool,
    pub effective: Option<EffectiveView>,
    pub last_event: Option<ActivityEvent>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub version: String,
    pub rules: Vec<RuleView>,
    pub monitors: Vec<Monitor>,
    pub paused: bool,
    pub started_at_ms: u64,
    pub autostart: bool,
    pub autostart_error: Option<String>,
    pub warning: Option<String>,
    pub settings: SettingsView,
    pub paths: PathsView,
    pub activity: Vec<ActivityEvent>,
}

fn view_rules(config: &Config, monitors: &[Monitor], events: &[ActivityEvent]) -> Vec<RuleView> {
    config.rules.iter().map(|rule| {
        let connected = connected_monitor(rule, monitors).is_some();
        let effective = compute_placement(rule, monitors).map(|p| EffectiveView {
            target_device_path: p.target.device_path.clone(),
            target_label: p.target.label.clone(),
            local_x: p.normal.left - p.target.work.left,
            local_y: p.normal.top - p.target.work.top,
            left: p.normal.left, top: p.normal.top, width: p.normal.width(), height: p.normal.height(),
            fallback: p.fallback_to_primary, adapted: p.adapted, maximized: p.maximized,
            bottom_adjusted: p.bottom_adjusted, arrangement_scaled: p.arrangement_scaled,
        });
        let last_event = events.iter().rev().find(|e| e.exe == rule.exe).cloned();
        RuleView {
            exe: rule.exe.clone(), name: program::display_name(&rule.exe), enabled: rule.enabled, monitor: rule.monitor.clone(), layout: rule.layout.clone(), window: rule.window, state: rule.state,
            recorded: rule.recorded.clone(), recorded_at_ms: rule.recorded_at_ms,
            bottom_margin: rule.bottom_margin, arrange: rule.arrange, skip_ads: rule.skip_ads, arrange_supported: program::category(&rule.exe).is_some(),
            connected, effective, last_event,
        }
    }).collect()
}

pub fn snapshot(shared: &Shared) -> Snapshot {
    let monitors = platform::enumerate_monitors();
    let (config, paused, warning, autostart_error, started_at_ms) = {
        let state = shared.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (state.config.clone(), state.paused, state.warning.clone(), state.autostart_error.clone(), state.started_at_ms)
    };
    let events = shared.activity.lock().map(|e| e.clone()).unwrap_or_default();
    let config_file = store::config_path();
    let log_file = store::log_path();
    let dir_text = |path: &std::path::Path| path.to_string_lossy().into();
    Snapshot {
        version: env!("CARGO_PKG_VERSION").into(),
        rules: view_rules(&config, &monitors, &events),
        monitors,
        paused,
        started_at_ms,
        autostart: crate::autostart::is_enabled(),
        autostart_error,
        warning: warning.or_else(store::storage_warning),
        settings: SettingsView::from(&config.settings),
        paths: PathsView {
            data_dir: dir_text(&store::data_dir()),
            config_dir: config_file.parent().map(dir_text).unwrap_or_default(),
            log_dir: log_file.parent().map(dir_text).unwrap_or_default(),
            config_file: dir_text(&config_file),
            log_file: dir_text(&log_file),
        },
        activity: events,
    }
}

#[tauri::command]
pub fn get_snapshot(shared: State<'_, Arc<Shared>>) -> Snapshot {
    snapshot(shared.inner())
}

#[tauri::command]
pub fn recheck_displays(shared: State<'_, Arc<Shared>>) -> Snapshot {
    snapshot(shared.inner())
}

/// Read-only discovery for the picker. Merely reading placement never moves a running window.
#[tauri::command]
pub fn list_open_programs() -> Vec<crate::model::OpenProgram> {
    platform::list_open_programs()
}

/// Read-only, batched icon lookup for the visible program lists.
#[tauri::command]
pub fn get_program_icons(exes: Vec<String>) -> std::collections::HashMap<String, String> {
    let mut icons = std::collections::HashMap::new();
    for exe in exes.into_iter().take(256) {
        let key = exe_key(&exe);
        if !key.is_empty() && !icons.contains_key(&key) {
            if let Some(icon) = program::icon_data_url(&key) { icons.insert(key, icon); }
        }
    }
    icons
}

#[derive(Clone, Debug, Deserialize)]
pub struct RuleInput {
    pub exe: String,
    pub name: String,
    pub monitor: MonitorKey,
    pub state: WindowState,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    #[serde(default, rename = "bottomMargin")]
    pub bottom_margin: Option<i32>,
    #[serde(default)]
    pub arrange: Option<ArrangeOptions>,
    #[serde(default, rename = "skipAds")]
    pub skip_ads: bool,
}

fn same_monitor_key(a: &MonitorKey, b: &MonitorKey) -> bool {
    match (a.hardware_key.as_deref().filter(|s| !s.is_empty()), b.hardware_key.as_deref().filter(|s| !s.is_empty())) {
        (Some(x), Some(y)) if x == y => true,
        _ => a.device_path.eq_ignore_ascii_case(&b.device_path),
    }
}

fn resolve_target(requested: &MonitorKey, existing: Option<&Rule>, monitors: &[Monitor]) -> Result<(MonitorKey, Layout), String> {
    if let Some(found) = monitors.iter().find(|m| same_monitor_key(&m.key(), requested)) {
        return Ok((found.key(), found.layout()));
    }
    if let Some(old) = existing {
        if same_monitor_key(&old.monitor, requested) {
            return Ok((old.monitor.clone(), old.layout.clone()));
        }
        return Err("monitor: 所选显示器现在没有连接，请选择一台在线的显示器。".into());
    }
    Err("monitor: 所选显示器现在没有连接，请重新选择。".into())
}

fn validate_geometry(layout: &Layout, state: WindowState, x: i32, y: i32, w: i32, h: i32) -> Result<SavedWindow, String> {
    let max_w = layout.work_w.max(1);
    let max_h = layout.work_h.max(1);
    if w <= 0 { return Err("w: 窗口宽度必须是大于 0 的整数。".into()); }
    if h <= 0 { return Err("h: 窗口高度必须是大于 0 的整数。".into()); }
    if w > max_w { return Err(format!("w: 这块屏幕的工作区只有 {max_w} px 宽，请把宽度改小。")); }
    if h > max_h { return Err(format!("h: 这块屏幕的工作区只有 {max_h} px 高，请把高度改小。")); }
    if x < 0 || x > max_w - w { return Err(format!("x: 保持窗口在屏幕内时，X 应在 0 到 {} 之间。", max_w - w)); }
    if y < 0 || y > max_h - h { return Err(format!("y: 保持窗口在屏幕内时，Y 应在 0 到 {} 之间。", max_h - h)); }
    let _ = state;
    Ok(SavedWindow { x, y, w, h })
}

fn validate_bottom_margin(layout: &Layout, y: i32, w: i32, h: i32, margin: i32) -> Result<(), String> {
    if margin < 0 { return Err("bottomMargin: 底边距必须是不小于 0 的整数；留空表示不启用。".into()); }
    let available = layout.work_h - margin - y;
    if available < 1 { return Err("bottomMargin: 这个底边距没有给窗口留下可用高度，请减小底边距或上移 Y。".into()); }
    let width = (w as f64 * available as f64 / h.max(1) as f64).round().max(1.0);
    if width > layout.work_w as f64 {
        return Err("bottomMargin: 按比例缩放后窗口会比屏幕还宽，请减小底边距或调整窗口宽高。".into());
    }
    Ok(())
}

fn build_rule(input: &RuleInput, existing: Option<&Rule>, monitors: &[Monitor]) -> Result<Rule, String> {
    let exe = exe_key(&input.exe);
    if exe.is_empty() { return Err("exe: 读不到程序路径。".into()); }
    if let Some(old) = existing {
        if old.exe != exe { return Err("exe: 规则身份不匹配，请刷新后重试。".into()); }
    }
    let (monitor, layout) = resolve_target(&input.monitor, existing, monitors)?;
    let window = validate_geometry(&layout, input.state, input.x, input.y, input.w, input.h)?;
    if let Some(margin) = input.bottom_margin {
        validate_bottom_margin(&layout, window.y, window.w, window.h, margin)?;
    }
    let mini_program = program::category(&exe).is_some();
    let arrange = if mini_program { input.arrange } else { None };
    let skip_ads = mini_program && input.skip_ads;
    if let Some(options) = arrange {
        if !(0..=MAX_ARRANGE_GAP).contains(&options.gap) {
            return Err(format!("gap: 窗口间距必须是 0 到 {MAX_ARRANGE_GAP} 之间的整数。"));
        }
    }
    let recorded_db = input.name.trim();
    let name = if recorded_db.is_empty() { program::display_name(&exe) } else { recorded_db.chars().take(120).collect() };
    let mut rule = Rule {
        exe: exe.clone(), name, enabled: existing.map(|r| r.enabled).unwrap_or(true),
        monitor, layout, window, state: input.state,
        recorded: None, recorded_at_ms: now_ms(),
        bottom_margin: input.bottom_margin, arrange, skip_ads,
    };
    match existing {
        Some(old) => {
            rule.name = old.name.clone();
            rule.enabled = old.enabled;
            rule.recorded = old.recorded.clone().or_else(|| Some(old.snapshot()));
            rule.recorded_at_ms = old.recorded_at_ms;
        }
        None => rule.recorded = Some(rule.snapshot()),
    }
    Ok(rule)
}

fn mutate<F>(shared: &Shared, action: F) -> Result<(), String>
where F: FnOnce(&mut Config) -> Result<(), String> {
    let mut state = shared.inner.lock().map_err(|_| "程序状态暂时不可用，请重试。".to_string())?;
    let mut candidate = state.config.clone();
    action(&mut candidate)?;
    candidate.version = CONFIG_VERSION;
    store::save(&candidate).map_err(|e| format!("保存失败，没有改动任何设置：{e}"))?;
    state.config = candidate;
    drop(state);
    shared.notify_changed();
    Ok(())
}

#[tauri::command]
pub fn create_rule(input: RuleInput, shared: State<'_, Arc<Shared>>) -> Result<(), String> {
    let monitors = platform::enumerate_monitors();
    let rule = build_rule(&input, None, &monitors)?;
    mutate(shared.inner(), |config| {
        if config.rules.iter().any(|r| r.exe == rule.exe) {
            return Err("already_exists: 这个程序已经有一条规则。".into());
        }
        config.rules.push(rule.clone());
        Ok(())
    })
}

#[tauri::command]
pub fn replace_rule(exe: String, input: RuleInput, shared: State<'_, Arc<Shared>>) -> Result<(), String> {
    let exe = exe_key(&exe);
    let monitors = platform::enumerate_monitors();
    mutate(shared.inner(), |config| {
        let index = config.rules.iter().position(|r| r.exe == exe).ok_or_else(|| "这条规则已经不在列表里，请刷新后重试。".to_string())?;
        if input.exe != exe {
            return Err("exe: 本次记录的程序与原规则不一致，不能覆盖。".into());
        }
        let mut replacement = build_rule(&input, None, &monitors)?;
        replacement.enabled = true;
        replacement.recorded = Some(replacement.snapshot());
        replacement.recorded_at_ms = now_ms();
        config.rules[index] = replacement;
        Ok(())
    })
}

#[tauri::command]
pub fn update_rule(exe: String, input: RuleInput, shared: State<'_, Arc<Shared>>) -> Result<(), String> {
    let exe = exe_key(&exe);
    let monitors = platform::enumerate_monitors();
    mutate(shared.inner(), |config| {
        let index = config.rules.iter().position(|r| r.exe == exe).ok_or_else(|| "这条规则已经不在列表里，请刷新后重试。".to_string())?;
        let old = config.rules[index].clone();
        let updated = build_rule(&input, Some(&old), &monitors)?;
        config.rules[index] = updated;
        Ok(())
    })
}

fn input_from_program(program: &crate::model::OpenProgram, old: &Rule) -> RuleInput {
    RuleInput {
        exe: program.exe.clone(), name: program.name.clone(), monitor: program.monitor.clone(), state: program.state,
        x: program.window.x, y: program.window.y, w: program.window.w, h: program.window.h,
        bottom_margin: old.bottom_margin, arrange: old.arrange, skip_ads: old.skip_ads,
    }
}

fn save_current_snapshot(config: &mut Config, exe: &str, program: &crate::model::OpenProgram, monitors: &[Monitor]) -> Result<(), String> {
    let exe = exe_key(exe);
    let index = config.rules.iter().position(|r| r.exe == exe).ok_or_else(|| "这条规则已经不在列表里，请刷新后重试。".to_string())?;
    let old = config.rules[index].clone();
    let updated = build_rule(&input_from_program(program, &old), Some(&old), monitors)?;
    config.rules[index] = updated;
    Ok(())
}

/// Snapshot the representative live window shown in the status strip as this rule's placement.
/// This only writes configuration: it never moves, restores, hides or records activity for the target.
#[tauri::command]
pub fn save_rule_from_status(exe: String, shared: State<'_, Arc<Shared>>) -> Result<(), String> {
    let program = platform::current_target_program(&exe).ok_or_else(|| "当前没有检测到可保存的目标主窗口，规则没有改动。".to_string())?;
    let monitors = platform::enumerate_monitors();
    mutate(shared.inner(), |config| save_current_snapshot(config, &exe, &program, &monitors))
}

/// One explicit placement of the saved rule. It does not rewrite the rule or enable the watcher's
/// automatic path; the watcher thread reports unchanged windows without writing or logging activity.
#[tauri::command]
pub async fn apply_rule_now(exe: String) -> Result<crate::watcher::ApplyReport, String> {
    tauri::async_runtime::spawn_blocking(move || crate::watcher::apply_rule_now(&exe))
        .await.map_err(|_| "窗口应用任务意外中断，请重试。".to_string())?
}

/// Read-only status for the rule inspector; never restores, moves, saves or records anything.
#[tauri::command]
pub fn get_target_status(exe: String) -> Option<crate::model::TargetStatus> {
    crate::platform::target_status(&exe)
}

/// Read-only batch liveness check for the rule list. Unknown or inaccessible processes are omitted.
#[tauri::command]
pub fn get_running_programs(exes: Vec<String>) -> Result<Vec<String>, String> {
    crate::platform::running_executables(&exes)
}

#[tauri::command]
pub fn set_rule_enabled(exe: String, enabled: bool, shared: State<'_, Arc<Shared>>) -> Result<(), String> {
    mutate(shared.inner(), |config| {
        let rule = config.rules.iter_mut().find(|r| r.exe == exe).ok_or_else(|| "这条规则已经不在列表里，请刷新后重试。".to_string())?;
        rule.enabled = enabled;
        Ok(())
    })
}

#[tauri::command]
pub fn delete_rule(exe: String, shared: State<'_, Arc<Shared>>) -> Result<(), String> {
    mutate(shared.inner(), |config| {
        let before = config.rules.len();
        config.rules.retain(|r| r.exe != exe);
        if config.rules.len() == before { return Err("这条规则已经不在列表里。".into()); }
        Ok(())
    })
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureResult {
    pub ok: bool,
    pub rule: Option<Rule>,
    pub error: Option<String>,
}

pub(crate) fn fit_capture(mut rule: Rule) -> Rule {
    let ww = rule.layout.work_w.max(1);
    let wh = rule.layout.work_h.max(1);
    rule.window.w = rule.window.w.clamp(1, ww);
    rule.window.h = rule.window.h.clamp(1, wh);
    rule.window.x = rule.window.x.clamp(0, ww - rule.window.w);
    rule.window.y = rule.window.y.clamp(0, wh - rule.window.h);
    rule.recorded = Some(rule.snapshot());
    rule.recorded_at_ms = now_ms();
    rule
}

#[tauri::command]
pub fn begin_capture(app: AppHandle, shared: State<'_, Arc<Shared>>) -> Result<crate::capture::CaptureView, String> {
    crate::capture::begin(&app, shared.inner())
}

#[tauri::command]
pub fn cancel_capture(app: AppHandle, shared: State<'_, Arc<Shared>>) {
    crate::capture::cancel(&app, shared.inner());
    crate::capture::reveal_main(&app);
}

#[tauri::command]
pub fn record_active_target(app: AppHandle, shared: State<'_, Arc<Shared>>) -> Result<(), String> {
    let shared_arc = shared.inner().clone();
    let target = crate::capture::take_target(&shared_arc)?;
    crate::capture::hide_overlay(&app);
    let _ = app.emit("capture-state", shared_arc.capture.view_current());
    let captured = platform::capture_selected(&target).map(fit_capture).map_err(|error| format!("这次没有记录成功：{error}"));
    crate::capture::reveal_main(&app);
    let payload = match captured {
        Ok(rule) => CaptureResult { ok: true, rule: Some(rule), error: None },
        Err(error) => CaptureResult { ok: false, rule: None, error: Some(error) },
    };
    let _ = app.emit("capture-ready", payload);
    Ok(())
}

pub fn pause_internal(app: &AppHandle, shared: &Arc<Shared>, tray: &crate::tray::TrayState, value: Option<bool>) -> bool {
    let now_paused = {
        let Ok(mut state) = shared.inner.lock() else { return shared.is_paused() };
        if let Some(value) = value { state.paused = value; } else { state.paused = !state.paused; }
        state.paused
    };
    crate::tray::sync_tray(app, tray, now_paused);
    crate::store::log_line(if now_paused { "watcher paused" } else { "watcher resumed" });
    shared.notify_changed();
    now_paused
}

#[tauri::command]
pub fn set_paused(paused: bool, app: AppHandle, shared: State<'_, Arc<Shared>>, tray: State<'_, crate::tray::TrayState>) -> Result<bool, String> {
    Ok(pause_internal(&app, shared.inner(), tray.inner(), Some(paused)))
}

#[tauri::command]
pub fn set_autostart(enabled: bool, shared: State<'_, Arc<Shared>>) -> Result<(), String> {
    match crate::autostart::set_enabled(enabled) {
        Ok(()) => {
            shared.set_autostart_error(None);
            crate::store::log_line(&format!("autostart {} by user pid={}", if enabled { "enabled" } else { "disabled" }, std::process::id()));
        }
        Err(error) => {
            let message = format!("开机启动设置没有保存：{error}");
            shared.set_autostart_error(Some(error));
            crate::store::log_line(&format!("autostart change failed pid={}: {}", std::process::id(), message));
            shared.notify_changed();
            return Err(message);
        }
    }
    shared.notify_changed();
    Ok(())
}

#[tauri::command]
pub fn set_theme(theme: ThemePreference, shared: State<'_, Arc<Shared>>) -> Result<(), String> {
    mutate(shared.inner(), |config| { config.settings.theme = theme; Ok(()) })
}

#[tauri::command]
pub fn set_apply_rules_on_startup(enabled: bool, shared: State<'_, Arc<Shared>>) -> Result<(), String> {
    mutate(shared.inner(), |config| { config.settings.apply_rules_on_startup = enabled; Ok(()) })
}

#[tauri::command]
pub fn set_close_to_tray(enabled: bool, shared: State<'_, Arc<Shared>>) -> Result<(), String> {
    mutate(shared.inner(), |config| { config.settings.close_to_tray = enabled; Ok(()) })
}

#[tauri::command]
pub fn set_auto_check_updates(enabled: bool, shared: State<'_, Arc<Shared>>) -> Result<(), String> {
    mutate(shared.inner(), |config| { config.settings.auto_check_updates = enabled; Ok(()) })
}

#[tauri::command]
pub fn set_auto_download_updates(enabled: bool, shared: State<'_, Arc<Shared>>) -> Result<(), String> {
    mutate(shared.inner(), |config| { config.settings.auto_download_updates = enabled; Ok(()) })
}

#[tauri::command]
pub fn set_show_update_notification(enabled: bool, shared: State<'_, Arc<Shared>>) -> Result<(), String> {
    mutate(shared.inner(), |config| { config.settings.show_update_notification = enabled; Ok(()) })
}

#[tauri::command]
pub fn set_show_release_notes_after_update(enabled: bool, shared: State<'_, Arc<Shared>>) -> Result<(), String> {
    mutate(shared.inner(), |config| { config.settings.show_release_notes_after_update = enabled; Ok(()) })
}

/// Returns the release notes queued by the last install, at most once per launch.
#[tauri::command]
pub fn take_pending_release_notes(shared: State<'_, Arc<Shared>>) -> Option<crate::model::PendingReleaseNotes> {
    let mut state = shared.inner.lock().ok()?;
    let notes = state.config.settings.pending_release_notes.take()?;
    if let Err(error) = store::save(&state.config) {
        store::log_line(&format!("could not clear pending release notes: {error}"));
    }
    Some(notes)
}

/// Per-rule switch: only a WeChat mini-program rule may carry it. Ordinary rules are rejected so
/// the UI can never turn it on for another program.
#[tauri::command]
pub fn set_rule_skip_ads(exe: String, enabled: bool, shared: State<'_, Arc<Shared>>) -> Result<(), String> {
    let exe = exe_key(&exe);
    mutate(shared.inner(), |config| {
        let rule = config.rules.iter_mut().find(|r| r.exe == exe)
            .ok_or_else(|| "这条规则已经不在列表里，请刷新后重试。".to_string())?;
        if program::category(&rule.exe).is_none() {
            return Err("只有微信小程序规则才能开启跳过广告。".into());
        }
        rule.skip_ads = enabled;
        Ok(())
    })
}

#[tauri::command]
pub fn dismiss_warning(shared: State<'_, Arc<Shared>>) {
    shared.dismiss_warning();
}

/// Native picker for one category; cancelling is not an error.
#[tauri::command]
pub fn choose_storage_folder(kind: String, app: AppHandle) -> Result<Option<String>, String> {
    use windows::core::IUnknown;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
    use windows::Win32::UI::Shell::{FileOpenDialog, IFileOpenDialog, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, SIGDN_FILESYSPATH};
    struct ComScope(bool);
    impl Drop for ComScope { fn drop(&mut self) { if self.0 { unsafe { CoUninitialize(); } } } }
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    if hr.is_err() && hr.0 != 0x80010106u32 as i32 { return Err(format!("无法打开文件夹选择窗口：{hr:?}")); }
    let _com = ComScope(hr.is_ok());
    let dialog: IFileOpenDialog = unsafe { CoCreateInstance(&FileOpenDialog, None::<&IUnknown>, CLSCTX_INPROC_SERVER) }
        .map_err(|error| format!("无法打开文件夹选择窗口：{error}"))?;
    let title = match kind.as_str() {
        "data" => "选择 WindowAnchor 运行数据的保存位置",
        "config" => "选择 WindowAnchor 配置文件的保存位置",
        "logs" => "选择 WindowAnchor 运行日志的保存位置",
        _ => return Err("未知的文件夹类别。".into()),
    };
    let wide_title: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        dialog.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR).map_err(|error| format!("无法设置文件夹选择窗口：{error}"))?;
        dialog.SetTitle(windows::core::PCWSTR(wide_title.as_ptr())).map_err(|error| format!("无法设置文件夹选择窗口：{error}"))?;
    }
    let parent = app.get_webview_window("main").and_then(|window| window.hwnd().ok()).map(|handle| HWND(handle.0 as *mut std::ffi::c_void));
    if let Err(error) = unsafe { dialog.Show(parent) } {
        if error.code().0 == 0x800704C7u32 as i32 { return Ok(None); }
        return Err(format!("文件夹选择没有完成：{error}"));
    }
    let item = unsafe { dialog.GetResult() }.map_err(|error| format!("读不到所选文件夹：{error}"))?;
    let wide = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }.map_err(|error| format!("读不到所选文件夹：{error}"))?;
    let text = unsafe { wide.to_string() };
    unsafe { CoTaskMemFree(Some(wide.0 as *const std::ffi::c_void)); }
    Ok(Some(text.map_err(|error| format!("文件夹路径无法读取：{error}"))?))
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MoveDataResult { pub snapshot: Snapshot, pub message: String }

#[tauri::command]
pub fn migrate_storage_folder(kind: String, path: String, shared: State<'_, Arc<Shared>>) -> Result<MoveDataResult, String> {
    let message = store::migrate_storage(&kind, &path)?;
    Ok(MoveDataResult { snapshot: snapshot(shared.inner()), message })
}

fn storage_directory(kind: &str) -> Result<std::path::PathBuf, String> {
    match kind {
        "data" => Ok(store::data_dir()),
        "config" => store::config_path().parent().map(|p| p.to_path_buf()).ok_or_else(|| "找不到配置文件夹。".to_string()),
        "logs" => store::log_path().parent().map(|p| p.to_path_buf()).ok_or_else(|| "找不到日志文件夹。".to_string()),
        _ => Err("未知的文件夹类别。".into()),
    }
}

#[tauri::command]
pub fn open_storage_folder(kind: String) -> Result<(), String> {
    let dir = storage_directory(&kind)?;
    fs::create_dir_all(&dir).map_err(|e| format!("打不开文件夹：{e}"))?;
    Command::new("explorer.exe").arg(&dir).spawn().map_err(|e| format!("打不开文件夹：{e}"))?;
    Ok(())
}

#[tauri::command]
pub fn open_log_file() -> Result<(), String> {
    let path = store::log_path();
    if let Some(dir) = path.parent() { fs::create_dir_all(dir).map_err(|e| format!("打不开日志：{e}"))?; }
    fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|e| format!("打不开日志：{e}"))?;
    Command::new("explorer.exe").arg(&path).spawn().map_err(|e| format!("打不开日志：{e}"))?;
    Ok(())
}

#[tauri::command]
pub fn copy_path(kind: String, app: AppHandle) -> Result<(), String> {
    let path = match kind.as_str() {
        "config" => store::config_path(),
        "log" => store::log_path(),
        "data" => store::data_dir(),
        "config-dir" => storage_directory("config")?,
        "logs-dir" => storage_directory("logs")?,
        _ => return Err("未知的路径种类。".into()),
    };
    app.clipboard().write_text(path.to_string_lossy().to_string()).map_err(|e| format!("没有复制成功：{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Rect;

    fn monitor(device: &str, w: i32, h: i32) -> Monitor {
        Monitor { device_path: device.into(), hardware_key: None, label: "Test".into(), bounds: Rect { left: 0, top: 0, right: w, bottom: h }, work: Rect { left: 0, top: 0, right: w, bottom: h - 40 }, dpi: 96, rotation: 1, primary: true }
    }
    fn input(mon: &Monitor, x: i32, y: i32, w: i32, h: i32) -> RuleInput {
        RuleInput { exe: "C:\\Apps\\Demo.EXE".into(), name: "Demo".into(), monitor: mon.key(), state: WindowState::Normal, x, y, w, h, bottom_margin: None, arrange: None, skip_ads: false }
    }

    #[test]
    fn new_rules_keep_a_snapshot_and_canonical_identity() {
        let m = monitor("A", 1920, 1080);
        let r = build_rule(&input(&m, 100, 80, 800, 600), None, &[m.clone()]).unwrap();
        assert_eq!(r.exe, "c:\\apps\\demo.exe");
        assert_eq!(r.recorded.as_ref().unwrap().window, SavedWindow { x: 100, y: 80, w: 800, h: 600 });
        assert_eq!(r.state, WindowState::Normal);
    }

    #[test]
    fn invalid_geometry_is_rejected_with_the_field_name() {
        let m = monitor("A", 1920, 1080);
        for (x, y, w, h, field) in [(-1,0,800,600,"x"), (0,-2,800,600,"y"), (0,0,0,600,"w"), (0,0,800,0,"h"), (1300,0,800,600,"x"), (0,800,800,600,"y"), (0,0,2000,600,"w"), (0,0,800,2000,"h")] {
            let error = build_rule(&input(&m, x, y, w, h), None, &[m.clone()]).unwrap_err();
            assert!(error.starts_with(&format!("{field}:")), "expected {field}, got {error}");
        }
    }

    #[test]
    fn manual_save_keeps_the_recorded_snapshot() {
        let a = monitor("A", 1920, 1080);
        let mut b = monitor("B", 2560, 1440);
        b.primary = false;
        let old = build_rule(&input(&a, 100, 80, 800, 600), None, &[a.clone()]).unwrap();
        let mut edited = input(&b, 200, 120, 1000, 700);
        edited.name = "ignored".into();
        let new = build_rule(&edited, Some(&old), &[a.clone(), b.clone()]).unwrap();
        assert_eq!(new.window, SavedWindow { x: 200, y: 120, w: 1000, h: 700 });
        assert_eq!(new.monitor.device_path, "B");
        assert_eq!(new.layout.width, 2560);
        assert_eq!(new.recorded.as_ref().unwrap().window, SavedWindow { x: 100, y: 80, w: 800, h: 600 });
        assert_eq!(new.name, "Demo");
    }

    #[test]
    fn disconnected_existing_target_can_be_edited_but_a_new_target_must_be_online() {
        let a = monitor("A", 1920, 1080);
        let b = monitor("B", 1920, 1080);
        let old = build_rule(&input(&a, 100, 80, 800, 600), None, &[a.clone()]).unwrap();
        let edited = build_rule(&input(&a, 110, 90, 800, 600), Some(&old), &[b.clone()]).unwrap();
        assert_eq!(edited.monitor.device_path, "A");
        let error = build_rule(&input(&a, 0, 0, 800, 600), None, &[b.clone()]).unwrap_err();
        assert!(error.starts_with("monitor:"));
    }

    #[test]
    fn save_current_snapshot_updates_placement_and_preserves_rule_metadata() {
        let a = monitor("A", 1920, 1080);
        let mut b = monitor("B", 2560, 1440); b.primary = false;
        let mut old = build_rule(&input(&a, 100, 80, 800, 600), None, &[a.clone()]).unwrap();
        old.bottom_margin = Some(40);
        let untouched = build_rule(&RuleInput { exe: "C:\\Apps\\Other.EXE".into(), ..input(&a, 10, 20, 700, 500) }, None, &[a.clone()]).unwrap();
        let mut config = Config { version: CONFIG_VERSION, rules: vec![old.clone(), untouched.clone()], settings: Settings::default() };
        config.rules[0].enabled = false;
        let snapshot = crate::model::OpenProgram { exe: old.exe.clone(), name: "ignored live name".into(), arrange_supported: false, monitor: b.key(), layout: b.layout(), window: SavedWindow { x: 200, y: 120, w: 1000, h: 700 }, state: WindowState::Maximized, minimized: false };
        save_current_snapshot(&mut config, &old.exe, &snapshot, &[a.clone(), b.clone()]).unwrap();
        let saved = config.rules[0].clone();
        assert_eq!(saved.window, snapshot.window);
        assert_eq!(saved.state, WindowState::Maximized);
        assert_eq!(saved.monitor.device_path, "B");
        assert_eq!(saved.layout.width, 2560);
        assert_eq!(saved.name, old.name);
        assert!(!saved.enabled, "saving a placement does not re-enable a disabled rule");
        assert_eq!(saved.recorded, old.recorded, "the original captured snapshot stays available");
        assert_eq!(saved.bottom_margin, Some(40), "bottom margin is policy metadata, not overwritten by a live snapshot");
        assert_eq!(config.rules[1], untouched);
        assert!(save_current_snapshot(&mut config, "c:\\apps\\missing.exe", &snapshot, &[a.clone(), b.clone()]).is_err());
        assert_eq!(config.rules[0], saved);
    }

    #[test]
    fn capture_is_clamped_into_the_current_work_area() {
        let m = monitor("A", 1920, 1080);
        let raw = build_rule(&input(&m, 100, 80, 800, 600), None, &[m.clone()]).unwrap();
        let clamped = fit_capture(Rule { window: SavedWindow { x: -90, y: 900, w: 2400, h: 900 }, ..raw });
        assert_eq!(clamped.window, SavedWindow { x: 0, y: 140, w: 1920, h: 900 });
        assert_eq!(clamped.recorded.as_ref().unwrap().window, clamped.window);
    }

    #[test]
    fn new_layout_options_are_validated_and_arrangement_is_mini_program_only() {
        let m = monitor("A", 1920, 1080);
        let runtime = r"C:\Users\aiide\AppData\Roaming\Tencent\xwechat\XPlugin\Plugins\RadiumWMPF\WeChatAppEx.exe";
        let mut mini = input(&m, 100, 80, 800, 600);
        mini.exe = runtime.into();
        mini.bottom_margin = Some(40);
        mini.arrange = Some(ArrangeOptions { gap: 20 });
        let saved = build_rule(&mini, None, &[m.clone()]).unwrap();
        assert_eq!(saved.bottom_margin, Some(40));
        assert_eq!(saved.arrange, Some(ArrangeOptions { gap: 20 }));
        assert!(program::category(&saved.exe).is_some());

        let mut ordinary = input(&m, 100, 80, 800, 600);
        ordinary.arrange = Some(ArrangeOptions { gap: 20 });
        let saved = build_rule(&ordinary, None, &[m.clone()]).unwrap();
        assert_eq!(saved.arrange, None, "other programs never receive arrangement even if a request includes it");

        for margin in [-1, 960] {
            let mut bad = input(&m, 100, 80, 800, 600);
            bad.bottom_margin = Some(margin);
            let error = build_rule(&bad, None, &[m.clone()]).unwrap_err();
            assert!(error.starts_with("bottomMargin:"), "{margin}: {error}");
        }
        let mut too_wide = input(&m, 0, 300, 1800, 600);
        too_wide.bottom_margin = Some(0);
        assert!(build_rule(&too_wide, None, &[m.clone()]).unwrap_err().starts_with("bottomMargin:"));
        for gap in [-1, 1001] {
            mini.arrange = Some(ArrangeOptions { gap });
            let error = build_rule(&mini, None, &[m.clone()]).unwrap_err();
            assert!(error.starts_with("gap:"), "{gap}: {error}");
        }
        mini.arrange = Some(ArrangeOptions { gap: 0 });
        assert_eq!(build_rule(&mini, None, &[m.clone()]).unwrap().arrange.unwrap().gap, 0);
    }

    #[test]
    fn skip_ads_is_kept_only_on_wechat_mini_program_rules() {
        let m = monitor("A", 1920, 1080);
        let runtime = r"C:\Users\aiide\AppData\Roaming\Tencent\xwechat\XPlugin\Plugins\RadiumWMPF\WeChatAppEx.exe";
        let mut mini = input(&m, 100, 80, 800, 600);
        mini.exe = runtime.into();
        mini.skip_ads = true;
        let saved = build_rule(&mini, None, &[m.clone()]).unwrap();
        assert!(saved.skip_ads, "a mini-program rule keeps the ad-skip switch");

        let mut ordinary = input(&m, 100, 80, 800, 600);
        ordinary.skip_ads = true;
        let saved = build_rule(&ordinary, None, &[m.clone()]).unwrap();
        assert!(!saved.skip_ads, "other programs never receive the ad-skip switch even if a request includes it");
    }

    #[test]
    fn saving_a_live_snapshot_preserves_mini_program_arrangement_settings() {
        let a = monitor("A", 1920, 1080);
        let runtime = r"C:\Users\aiide\AppData\Roaming\Tencent\xwechat\XPlugin\Plugins\RadiumWMPF\WeChatAppEx.exe";
        let mut input = input(&a, 100, 80, 800, 600);
        input.exe = runtime.into();
        input.bottom_margin = Some(40);
        input.arrange = Some(ArrangeOptions { gap: 24 });
        let old = build_rule(&input, None, &[a.clone()]).unwrap();
        let mut config = Config { version: CONFIG_VERSION, rules: vec![old.clone()], settings: Settings::default() };
        let snapshot = crate::model::OpenProgram { exe: old.exe.clone(), name: "微信小程序".into(), arrange_supported: true, monitor: a.key(), layout: a.layout(), window: SavedWindow { x: 200, y: 100, w: 900, h: 500 }, state: WindowState::Normal, minimized: false };
        save_current_snapshot(&mut config, &old.exe, &snapshot, &[a]).unwrap();
        let saved = &config.rules[0];
        assert_eq!(saved.window, snapshot.window);
        assert_eq!(saved.arrange, Some(ArrangeOptions { gap: 24 }));
        assert_eq!(saved.bottom_margin, Some(40));
    }
}
