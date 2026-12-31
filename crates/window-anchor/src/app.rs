//! Application state, shell layout and background job coordination.
use crate::commands::{self, MoveDataResult, RuleInput, RuleView, Snapshot};
use crate::model::{exe_key, ArrangeOptions, MonitorKey, OpenProgram, Rule, TargetStatus, ThemePreference, WindowState, DEFAULT_ARRANGE_GAP, MAX_ARRANGE_GAP};
use crate::state::{now_ms, CaptureOutcome, Shared};
use crate::ui_helpers as h;
use crate::ui_helpers::{wrap_long, muted2};
use crate::{overlay, theme, updater};
use cpui::{AppControl, Bitmap, Color, IconName, Sizing, Style, Ui, Window};
use cpui_desktop::{SingleInstance, Tray, TrayEvent, TrayItem, TrayMenu};
use cpui_notify::{Notification, Notifications};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page { Rules, Displays, Activity, Settings }

impl Page {
    pub fn title(self) -> &'static str {
        match self { Page::Rules => "窗口规则", Page::Displays => "显示设备", Page::Activity => "运行记录", Page::Settings => "设置" }
    }
    pub fn icon(self) -> IconName {
        match self { Page::Rules => IconName::List, Page::Displays => IconName::Monitor, Page::Activity => IconName::Clock, Page::Settings => IconName::Settings }
    }
}

#[derive(Clone, Debug)]
pub struct Draft {
    pub monitor: MonitorKey,
    pub state: WindowState,
    pub x: String, pub y: String, pub w: String, pub h: String,
    pub bottom_margin: String,
    pub arrange_enabled: bool,
    pub gap: String,
    pub skip_ads_enabled: bool,
}

pub fn draft_from_rule(rule: &RuleView) -> Draft {
    Draft {
        monitor: rule.monitor.clone(),
        state: rule.state,
        x: rule.window.x.to_string(), y: rule.window.y.to_string(),
        w: rule.window.w.to_string(), h: rule.window.h.to_string(),
        bottom_margin: rule.bottom_margin.map(|v| v.to_string()).unwrap_or_default(),
        arrange_enabled: rule.arrange.is_some(),
        gap: rule.arrange.map(|a| a.gap).unwrap_or(DEFAULT_ARRANGE_GAP).to_string(),
        skip_ads_enabled: rule.skip_ads,
    }
}

pub fn draft_from_recorded(rule: &RuleView) -> Draft {
    let Some(rec) = &rule.recorded else { return draft_from_rule(rule) };
    Draft {
        monitor: rec.monitor.clone(),
        state: rec.state,
        x: rec.window.x.to_string(), y: rec.window.y.to_string(),
        w: rec.window.w.to_string(), h: rec.window.h.to_string(),
        ..draft_from_rule(rule)
    }
}

pub fn draft_from_placement(rule: &Rule) -> Draft {
    Draft {
        monitor: rule.monitor.clone(),
        state: rule.state,
        x: rule.window.x.to_string(), y: rule.window.y.to_string(),
        w: rule.window.w.to_string(), h: rule.window.h.to_string(),
        bottom_margin: rule.bottom_margin.map(|v| v.to_string()).unwrap_or_default(),
        arrange_enabled: rule.arrange.is_some(),
        gap: rule.arrange.map(|a| a.gap).unwrap_or(DEFAULT_ARRANGE_GAP).to_string(),
        skip_ads_enabled: rule.skip_ads,
    }
}

pub fn rule_from_program(p: &OpenProgram) -> Rule {
    let mut rule = Rule {
        exe: p.exe.clone(), name: p.name.clone(), enabled: true,
        monitor: p.monitor.clone(), layout: p.layout.clone(), window: p.window, state: p.state,
        recorded: None, recorded_at_ms: now_ms(), bottom_margin: None, arrange: None, skip_ads: false,
    };
    rule.recorded = Some(rule.snapshot());
    rule
}

pub fn rule_from_view(v: &RuleView) -> Rule {
    Rule {
        exe: v.exe.clone(), name: v.name.clone(), enabled: v.enabled,
        monitor: v.monitor.clone(), layout: v.layout.clone(), window: v.window, state: v.state,
        recorded: v.recorded.clone(), recorded_at_ms: v.recorded_at_ms,
        bottom_margin: v.bottom_margin, arrange: v.arrange, skip_ads: v.skip_ads,
    }
}

pub fn draft_from_program(p: &OpenProgram, old: Option<&Rule>) -> Draft {
    Draft {
        monitor: p.monitor.clone(),
        state: p.state,
        x: p.window.x.to_string(), y: p.window.y.to_string(),
        w: p.window.w.to_string(), h: p.window.h.to_string(),
        bottom_margin: old.and_then(|r| r.bottom_margin).map(|v| v.to_string()).unwrap_or_default(),
        arrange_enabled: old.and_then(|r| r.arrange).is_some(),
        gap: old.and_then(|r| r.arrange).map(|a| a.gap).unwrap_or(DEFAULT_ARRANGE_GAP).to_string(),
        skip_ads_enabled: old.map(|r| r.skip_ads).unwrap_or(false),
    }
}

pub fn same_draft(a: &Draft, b: &Draft) -> bool {
    let same_monitor = a.monitor.device_path == b.monitor.device_path
        && a.monitor.hardware_key.as_deref().filter(|s| !s.is_empty()) == b.monitor.hardware_key.as_deref().filter(|s| !s.is_empty());
    let norm = |s: &str| -> String { let t = s.trim(); match t.parse::<i64>() { Ok(n) => n.to_string(), Err(_) => t.to_string() } };
    let ints_match = ["x", "y", "w", "h"].iter().all(|k| {
        let va = match *k { "x" => &a.x, "y" => &a.y, "w" => &a.w, _ => &a.h };
        let vb = match *k { "x" => &b.x, "y" => &b.y, "w" => &b.w, _ => &b.h };
        let (ta, tb) = (va.trim(), vb.trim());
        ta.parse::<i64>().ok().zip(tb.parse::<i64>().ok()).map(|(x, y)| x == y).unwrap_or(false)
    });
    same_monitor && a.state == b.state && ints_match
        && norm(&a.bottom_margin) == norm(&b.bottom_margin)
        && a.arrange_enabled == b.arrange_enabled
        && (!a.arrange_enabled || norm(&a.gap) == norm(&b.gap))
        && a.skip_ads_enabled == b.skip_ads_enabled
}

pub struct ParsedFields {
    pub x: i32, pub y: i32, pub w: i32, pub h: i32,
    pub bottom_margin: Option<i32>,
    pub arrange: Option<ArrangeOptions>,
    pub skip_ads: bool,
}

pub fn parse_fields(draft: &Draft) -> Result<ParsedFields, HashMap<String, String>> {
    let mut errors: HashMap<String, String> = HashMap::new();
    let mut int_field = |key: &str, raw: &str, label: &str| -> i32 {
        let t = raw.trim();
        match t.parse::<i32>() {
            Ok(n) => n,
            Err(_) => {
                if t.parse::<i64>().is_ok() { errors.insert(key.to_string(), "这个数字超出了范围。".to_string()); }
                else { errors.insert(key.to_string(), format!("{label}必须是整数。")); }
                0
            }
        }
    };
    let x = int_field("x", &draft.x, "X");
    let y = int_field("y", &draft.y, "Y");
    let w = int_field("w", &draft.w, "窗口宽度");
    let h = int_field("h", &draft.h, "窗口高度");
    let margin_raw = draft.bottom_margin.trim();
    let bottom_margin = if margin_raw.is_empty() { None } else if margin_raw.chars().all(|c| c.is_ascii_digit()) {
        match margin_raw.parse::<i64>() { Ok(n) if n <= i32::MAX as i64 => Some(n as i32), _ => { errors.insert("bottomMargin".into(), "底边距必须是非负整数；留空表示不启用。".into()); None } }
    } else { errors.insert("bottomMargin".into(), "底边距必须是非负整数；留空表示不启用。".into()); None };
    let mut arrange = None;
    if draft.arrange_enabled {
        let gap_raw = draft.gap.trim();
        match gap_raw.parse::<i64>() {
            Ok(n) if (0..=MAX_ARRANGE_GAP as i64).contains(&n) => arrange = Some(ArrangeOptions { gap: n as i32 }),
            _ => { errors.insert("gap".into(), format!("窗口间距必须是 0 到 {MAX_ARRANGE_GAP} 之间的整数。")); }
        }
    }
    if errors.is_empty() { Ok(ParsedFields { x, y, w, h, bottom_margin, arrange, skip_ads: draft.skip_ads_enabled }) } else { Err(errors) }
}

pub fn rule_input(rule: &Rule, draft: &Draft, parsed: &ParsedFields) -> RuleInput {
    RuleInput {
        exe: rule.exe.clone(), name: rule.name.clone(), monitor: draft.monitor.clone(), state: draft.state,
        x: parsed.x, y: parsed.y, w: parsed.w, h: parsed.h,
        bottom_margin: parsed.bottom_margin, arrange: parsed.arrange, skip_ads: parsed.skip_ads,
    }
}

pub enum PickerState {
    Loading { query: String, error: Option<String> },
    Loaded { query: String, items: Vec<OpenProgram> },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DiscardNext { Route(Page), Capture }

pub enum Modal {
    None,
    Capture { rule: Rule, draft: Draft, picked: bool, target_menu: bool },
    Picker(PickerState),
    Replace { old: Rule, rule: Rule, draft: Draft },
    ConfirmDelete { exe: String },
    Discard { next: DiscardNext },
    Help,
    StorageMove { kind: String, target: String, busy: bool, error: Option<String> },
    ReleaseNotes { version: String, notes: String },
}

impl Modal {
    pub fn is_none(&self) -> bool { matches!(self, Modal::None) }
}

pub enum LiveState {
    Loading(String),
    None(String),
    Ready(String, TargetStatus),
    Error(String),
}

pub enum Msg {
    Picker(Result<Vec<OpenProgram>, String>),
    Live(String, Option<TargetStatus>),
    LiveError(String),
    Running(Vec<String>),
    Icons(HashMap<String, String>),
    Apply(Result<crate::watcher::ApplyReport, String>, bool),
    Storage(Result<MoveDataResult, String>),
}

pub struct App {
    pub shared: Arc<Shared>,
    pub update: Arc<updater::UpdateRuntime>,
    pub instance: Option<SingleInstance>,
    pub tray: Option<Tray>,
    pub tray_tried: bool,
    pub tray_menu_paused: bool,
    pub notifications: Option<Result<Notifications, cpui_notify::Error>>,
    pub page: Page,
    pub snapshot: Snapshot,
    pub toast: Option<(String, bool)>,
    pub modal: Modal,
    pub search: String,
    pub selected_exe: Option<String>,
    pub draft: Option<Draft>,
    pub draft_dirty: bool,
    pub field_errors: HashMap<String, String>,
    pub target_menu: bool,
    pub more_menu: bool,
    pub rule_busy: Option<&'static str>,
    pub live: Option<LiveState>,
    pub live_in_flight: bool,
    pub running_exes: HashSet<String>,
    pub running_in_flight: bool,
    pub last_running_refresh: Instant,
    pub icons: HashMap<String, Bitmap>,
    pub icons_requested: HashSet<String>,
    pub icon_failed: HashSet<String>,
    pub activity_filter: u8,
    pub activity_expanded: bool,
    pub storage_busy: bool,
    pub pending_folder_kind: Option<String>,
    pub update_view: updater::UpdateView,
    pub last_update_phase: updater::UpdatePhase,
    pub prompt_update: bool,
    pub last_offer_refresh: Instant,
    pub tx: Sender<Msg>,
    pub rx: Receiver<Msg>,
    pub started: bool,
    pub background_requested: bool,
    pub pending_hide: bool,
    pub tick: Instant,
    pub last_snapshot_refresh: Instant,
    pub last_auto_check: Instant,
    pub applied_theme: Option<ThemePreference>,
    pub picker_in_flight: bool,
    pub focused_once: bool,
    pub icon_applied: bool,
    pub test_mode: bool,
}

impl App {
    pub fn new(shared: Arc<Shared>, instance: Option<SingleInstance>) -> Self {
        let snapshot = commands::snapshot(&shared);
        let update = Arc::new(updater::UpdateRuntime::new(env!("CARGO_PKG_VERSION")));
        let update_view = update.view();
        let selected = snapshot.rules.first().map(|r| r.exe.clone());
        let draft = selected.as_ref().and_then(|exe| snapshot.rules.iter().find(|r| &r.exe == exe).map(draft_from_rule));
        let (tx, rx) = mpsc::channel();
        let background = std::env::args().any(|a| a.eq_ignore_ascii_case("--background"));
        let mut app = App {
            shared, update, instance, tray: None, tray_tried: false, tray_menu_paused: false,
            notifications: None, page: Page::Rules, snapshot, toast: None, modal: Modal::None,
            search: String::new(), selected_exe: selected, draft, draft_dirty: false, field_errors: HashMap::new(),
            target_menu: false, more_menu: false, rule_busy: None, live: None, live_in_flight: false,
            running_exes: HashSet::new(), running_in_flight: false, last_running_refresh: Instant::now() - Duration::from_secs(10), icons: HashMap::new(),
            icons_requested: HashSet::new(), icon_failed: HashSet::new(),
            activity_filter: 0, activity_expanded: false, storage_busy: false, pending_folder_kind: None,
            update_view: update_view.clone(), last_update_phase: update_view.phase.clone(), prompt_update: false,
            last_offer_refresh: Instant::now(), tx, rx, started: false, background_requested: background,
            pending_hide: false, tick: Instant::now(), last_snapshot_refresh: Instant::now(),
            last_auto_check: Instant::now(), applied_theme: None, picker_in_flight: false, focused_once: false, icon_applied: false,
            test_mode: std::env::var_os("WINDOWANCHOR_TEST_UI").is_some(),
        };
        // Release notes queued by the previous update are shown once.
        if let Some(notes) = commands::take_pending_release_notes(&app.shared) {
            if !notes.notes.trim().is_empty() {
                app.modal = Modal::ReleaseNotes { version: notes.version, notes: notes.notes };
            }
        }
        app
    }

    pub fn toast(&mut self, text: impl Into<String>, error: bool) {
        self.toast = Some((text.into(), error));
    }

    pub fn selected_rule(&self) -> Option<RuleView> {
        let exe = self.selected_exe.as_ref()?;
        self.snapshot.rules.iter().find(|r| &r.exe == exe).cloned()
    }

    pub fn select_exe(&mut self, exe: &str) {
        self.selected_exe = Some(exe.to_string());
        self.draft_dirty = false;
        self.field_errors.clear();
        self.target_menu = false;
        self.more_menu = false;
        self.draft = self.selected_rule().map(|r| draft_from_rule(&r));
        self.live = None;
        self.live_in_flight = false;
    }

    pub fn refresh_snapshot(&mut self) {
        self.snapshot = commands::snapshot(&self.shared);
        match self.selected_exe.clone() {
            Some(exe) if self.snapshot.rules.iter().any(|r| r.exe == exe) => {}
            _ => {
                self.selected_exe = self.snapshot.rules.first().map(|r| r.exe.clone());
                self.draft_dirty = false;
            }
        }
        if !self.draft_dirty {
            self.draft = self.selected_rule().map(|r| draft_from_rule(&r));
        }
    }

    pub fn recompute_dirty(&mut self) {
        self.draft_dirty = match (self.selected_rule(), &self.draft) {
            (Some(rule), Some(draft)) => !same_draft(draft, &draft_from_rule(&rule)),
            _ => false,
        };
    }

    pub fn apply_server_error(&mut self, error: String) {
        let mut handled = false;
        if let Some((key, message)) = error.split_once(':') {
            let key = key.trim();
            if ["x", "y", "w", "h", "bottomMargin", "gap", "monitor", "exe"].contains(&key) {
                self.field_errors.insert(key.to_string(), message.trim().to_string());
                handled = true;
            }
        }
        if !handled { self.toast(error, true); }
    }

    pub fn navigate(&mut self, page: Page) {
        if self.page == page { self.target_menu = false; self.more_menu = false; return; }
        if self.page == Page::Rules && self.draft_dirty { self.modal = Modal::Discard { next: DiscardNext::Route(page) }; return; }
        if self.page == Page::Rules { self.draft_dirty = false; self.draft = None; }
        self.page = page;
        self.target_menu = false; self.more_menu = false; self.field_errors.clear();
        if !matches!(self.modal, Modal::ReleaseNotes { .. }) && !matches!(self.modal, Modal::Help) { self.modal = Modal::None; }
        if page == Page::Rules { if let Some(exe) = self.selected_exe.clone() { self.select_exe(&exe); } else { self.selected_exe = self.snapshot.rules.first().map(|r| r.exe.clone()); self.draft = self.selected_rule().map(|r| draft_from_rule(&r)); } }
    }

    pub fn bg<F: FnOnce() -> Msg + Send + 'static>(&self, f: F) {
        let tx = self.tx.clone();
        let shared = self.shared.clone();
        std::thread::spawn(move || {
            let msg = f();
            let _ = tx.send(msg);
            shared.notify_changed();
        });
    }

    pub fn open_picker(&mut self) {
        if self.picker_in_flight { return; }
        self.picker_in_flight = true;
        self.modal = Modal::Picker(PickerState::Loading { query: String::new(), error: None });
        self.bg(|| Msg::Picker(Ok(commands::list_open_programs())));
    }

    pub fn start_capture(&mut self) {
        if self.rule_busy.is_some() { return; }
        if self.draft_dirty { self.modal = Modal::Discard { next: DiscardNext::Capture }; return; }
        if self.shared.capture.view_current().phase != "inactive" { return; }
        self.modal = Modal::None;
        self.field_errors.clear();
        self.target_menu = false; self.more_menu = false; self.prompt_update = false;
        let shared = self.shared.clone();
        if let Err(error) = commands::begin_capture(&shared) { self.toast(error, true); }
    }

    pub fn cancel_capture(&mut self) {
        let shared = self.shared.clone();
        commands::cancel_capture(&shared);
    }

    pub fn toggle_pause(&mut self) {
        let next = !self.snapshot.paused;
        match commands::set_paused(next, &self.shared) {
            Ok(paused) => { self.snapshot = commands::snapshot(&self.shared); let _ = paused; }
            Err(error) => self.toast(error, true),
        }
    }

    pub fn check_update(&mut self, manual: bool) {
        let phase = self.update.view().phase;
        if self.update.is_busy() { if manual { self.toast("正在检查或下载更新，请稍等片刻。", false); } return; }
        if matches!(phase, updater::UpdatePhase::Available | updater::UpdatePhase::Downloading | updater::UpdatePhase::Downloaded | updater::UpdatePhase::Installing) {
            if manual { self.prompt_update = true; }
            return;
        }
        if phase == updater::UpdatePhase::Checking { if manual { self.toast("正在检查更新…", false); } return; }
        updater::spawn_check(&self.update, &self.shared, manual);
    }

    pub fn open_rail_update(&mut self) {
        let phase = self.update.view().phase;
        if matches!(phase, updater::UpdatePhase::Available | updater::UpdatePhase::Downloading | updater::UpdatePhase::Downloaded)
            || (phase == updater::UpdatePhase::Error && self.update.view().version.is_some()) {
            self.prompt_update = true;
            return;
        }
        self.check_update(true);
    }

    pub fn notify(&mut self, title: &str, body: &str) {
        let mut sent = false;
        if let Some(Ok(n)) = &self.notifications {
            sent = n.send("windowanchor-update", Notification::new(title.to_string()).body(body.to_string())).is_ok();
        }
        if !sent { self.toast(format!("{title}：{body}"), false); }
        crate::store::log_line(&format!("notification: {title} sent={sent}"));
    }

    fn handle_msg(&mut self, msg: Msg) {
        match msg {
            Msg::Picker(result) => {
                self.picker_in_flight = false;
                if let Modal::Picker(state) = &mut self.modal {
                    let query = match state { PickerState::Loading { query, .. } => query.clone(), PickerState::Loaded { query, .. } => query.clone() };
                    *state = match result {
                        Ok(items) => PickerState::Loaded { query, items },
                        Err(error) => PickerState::Loading { query, error: Some(error) },
                    };
                }
            }
            Msg::Live(exe, status) => {
                self.live_in_flight = false;
                if self.selected_exe.as_deref() == Some(exe.as_str()) {
                    self.live = Some(match status { Some(s) => LiveState::Ready(exe, s), None => LiveState::None(exe) });
                }
            }
            Msg::LiveError(exe) => {
                self.live_in_flight = false;
                if self.selected_exe.as_deref() == Some(exe.as_str()) { self.live = Some(LiveState::Error(exe)); }
            }
            Msg::Running(list) => {
                self.running_in_flight = false;
                self.running_exes = list.into_iter().map(|e| exe_key(&e)).collect();
            }
            Msg::Icons(map) => {
                for (exe, url) in map {
                    let key = exe_key(&exe);
                    if let Some(bitmap) = h::bitmap_from_data_url(&url) { self.icons.insert(key, bitmap); } else { self.icon_failed.insert(key); }
                }
            }
            Msg::Apply(result, saved) => {
                self.rule_busy = None;
                self.refresh_snapshot();
                let rule_name = self.selected_exe.as_ref().and_then(|e| self.snapshot.rules.iter().find(|r| &r.exe == e).map(|r| r.name.clone())).unwrap_or_default();
                match result {
                    Ok(report) => {
                        let warn = report.outcome == crate::watcher::ApplyResult::Degraded;
                        self.toast(format!("{rule_name}：{}", report.message), warn);
                    }
                    Err(error) => {
                        if saved { self.toast(format!("规则已保存，但没有应用：{error}"), true); }
                        else { self.toast(format!("没有应用：{error}"), true); }
                    }
                }
            }
            Msg::Storage(result) => {
                self.storage_busy = false;
                match result {
                    Ok(moved) => {
                        self.snapshot = moved.snapshot;
                        self.modal = Modal::None;
                        self.draft_dirty = false;
                        self.refresh_snapshot();
                        self.toast(if moved.message.is_empty() { "已迁移到新位置".to_string() } else { moved.message }, false);
                    }
                    Err(error) => {
                        if let Modal::StorageMove { busy, error: err, .. } = &mut self.modal { *busy = false; *err = Some(error); }
                    }
                }
            }
        }
    }

    fn handle_capture_outcome(&mut self, outcome: CaptureOutcome) {
        if !outcome.ok {
            self.toast(outcome.error.unwrap_or_else(|| "这次没有记录到窗口。".into()), true);
            self.refresh_snapshot();
            return;
        }
        let Some(rule) = outcome.rule else { return };
        self.refresh_snapshot();
        let old = self.snapshot.rules.iter().find(|r| r.exe == rule.exe).cloned();
        self.field_errors.clear();
        self.draft_dirty = false;
        match old {
            Some(old_view) => {
                let draft = draft_from_placement(&rule);
                self.modal = Modal::Replace { old: rule_from_view(&old_view), rule, draft };
            }
            None => {
                let draft = draft_from_placement(&rule);
                self.modal = Modal::Capture { rule, draft, picked: false, target_menu: false };
            }
        }
    }

    fn tick(&mut self, ui: &mut Ui<'_>) {
        let now = Instant::now();
        if now.duration_since(self.last_snapshot_refresh) >= Duration::from_secs(1) {
            self.last_snapshot_refresh = now;
            self.refresh_snapshot();
        }
        if self.page == Page::Rules && self.modal.is_none() {
            if let Some(exe) = self.selected_exe.clone() {
                let need_live = match &self.live {
                    Some(LiveState::Ready(e, _)) | Some(LiveState::None(e)) | Some(LiveState::Loading(e)) | Some(LiveState::Error(e)) => e != &exe,
                    None => true,
                };
                if need_live && !self.live_in_flight {
                    self.live = Some(LiveState::Loading(exe.clone()));
                    self.live_in_flight = true;
                    let exe_clone = exe.clone();
                    self.bg(move || {
                        let status = commands::get_target_status(exe_clone.clone());
                        Msg::Live(exe_clone, status)
                    });
                }
            }
        }
        // Poll running state on a timer; polling every frame creates a wake loop (thread -> Msg -> wake).
        if self.page == Page::Rules && !self.running_in_flight && self.last_running_refresh.elapsed() >= Duration::from_secs(3) {
            let exes: Vec<String> = self.snapshot.rules.iter().map(|r| r.exe.clone()).collect();
            if !exes.is_empty() {
                self.last_running_refresh = Instant::now();
                self.running_in_flight = true;
                self.bg(move || Msg::Running(commands::get_running_programs(exes).unwrap_or_default()));
            }
        }
        // Program icons for the rules page, loaded once per executable.
        let wanted: Vec<String> = self.snapshot.rules.iter().map(|r| r.exe.clone())
            .filter(|e| !self.icons.contains_key(e) && !self.icon_failed.contains(e) && !self.icons_requested.contains(e))
            .take(24).collect();
        for exe in &wanted { self.icons_requested.insert(exe.clone()); }
        if !wanted.is_empty() {
            self.bg(move || Msg::Icons(commands::get_program_icons(wanted)));
        }
        ui.request_repaint_after(Duration::from_secs(1));
    }

    fn update_tick(&mut self, ui: &mut Ui<'_>) {
        let view = self.update.view();
        if view.phase != self.last_update_phase {
            use updater::UpdatePhase::*;
            if view.phase == Available && self.last_update_phase == Checking { self.prompt_update = true; }
            if view.phase == Downloaded && self.last_update_phase == Downloading { self.prompt_update = true; }
            if view.phase == Error && matches!(self.last_update_phase, Downloading | Installing) && !self.prompt_update {
                if let Some(err) = &view.error { self.toast(err.clone(), true); }
            }
            self.last_update_phase = view.phase.clone();
        }
        self.update_view = view.clone();
        for (title, body) in self.update.take_notifications() { self.notify(&title, &body); }
        if self.started && !self.update.is_busy() {
            let now_ms_value = now_ms();
            let last_check = self.snapshot.settings.last_update_check_ms.unwrap_or(0);
            let wait: u64 = if view.phase == updater::UpdatePhase::Error { 2 * 3_600_000 } else { 24 * 3_600_000 };
            let due = self.snapshot.settings.auto_check_updates
                && matches!(view.phase, updater::UpdatePhase::Idle | updater::UpdatePhase::UpToDate | updater::UpdatePhase::Error)
                && (last_check == 0 || now_ms_value.saturating_sub(last_check) >= wait);
            if due && self.last_auto_check.elapsed() > Duration::from_secs(30) {
                self.last_auto_check = Instant::now();
                updater::spawn_check(&self.update, &self.shared, false);
            }
            if matches!(view.phase, updater::UpdatePhase::Available | updater::UpdatePhase::Downloaded)
                && now_ms_value.saturating_sub(view.checked_at_ms.unwrap_or(0)) >= 5 * 60 * 1000
                && self.last_offer_refresh.elapsed() >= Duration::from_secs(60) {
                self.last_offer_refresh = Instant::now();
                updater::spawn_refresh(&self.update, &self.shared);
            }
        }
        ui.request_repaint_after(Duration::from_secs(1));
    }

    fn rail(&mut self, ui: &mut Ui<'_>) {
        let current = self.page;
        let count = self.snapshot.rules.len();
        let displays = self.snapshot.monitors.len();
        let paused = self.snapshot.paused;
        let version = self.snapshot.version.clone();
        let update_view = self.update_view.clone();
        let ready = self.snapshot.rules.iter().filter(|r| r.enabled).count();
        ui.with_theme(theme::rail(), |ui| {
            ui.column().w(216.0).h_fill().bg(Color::hex(0x102B24)).pl(12.0).pr(12.0).pt(18.0).pb(12.0).children(|ui| {
                ui.row().w_fill().gap(10.0).px(8.0).pb(22.0).items_center().children(|ui| {
                    ui.container(Style::row().w(34.0).h(34.0).center().rounded(9.0).bg(Color::hex(0xD2F36B))).children(|ui| {
                        let _ = ui.icon(IconName::FloatingWindow).size(20.0).text_color(Color::hex(0x14231F));
                    });
                    ui.column().gap(1.0).children(|ui| {
                        ui.text("WindowAnchor").font_semibold().text_size(15.0).text_color(Color::hex(0xF4FAF7));
                        ui.text("窗口归位").text_size(11.0).text_color(Color::hex(0x94B0A4)).letter_spacing(1.4);
                    });
                });
                ui.container(Style::row().w_fill().px(10.0).pb(8.0)).children(|ui| { ui.text("工作区").text_size(11.0).font_medium().text_color(Color::hex(0x7E9C90)).letter_spacing(1.4); });
                let mut go: Option<Page> = None;
                if rail_item(ui, current == Page::Rules, "窗口规则", IconName::List, Some((count, false)), None) { go = Some(Page::Rules); }
                if rail_item(ui, current == Page::Displays, "显示设备", IconName::Monitor, Some((displays, false)), None) { go = Some(Page::Displays); }
                if rail_item(ui, current == Page::Activity, "运行记录", IconName::Clock, None, if paused { None } else { Some(true) }) { go = Some(Page::Activity); }
                ui.spacer();
                // Listening status card
                let (dot, title, desc) = if paused {
                    (Color::hex(0xE2AB55), "已暂停监听", "新窗口暂时不会被摆放。\n继续后，只处理之后新打开的窗口。")
                } else {
                    (Color::hex(0xD2F36B), "正在监听", "留意新打开的主窗口，\n每扇窗口只摆放一次。")
                };
                ui.container(Style::column().w_fill().px(12.0).pt(12.0).pb(11.0).gap(6.0).rounded(10.0).bg(Color::hex(0x16382F)).border(1.0, Color::hex(0x1D4338))).children(|ui| {
                    ui.row().w_fill().gap(7.0).items_center().children(|ui| {
                        ui.container(Style::row().w(7.0).h(7.0).rounded(4.0).bg(dot));
                        ui.text(title).text_size(13.0).font_semibold().text_color(Color::hex(0xE9F5EF));
                    });
                    ui.text(desc).text_size(12.0).text_color(Color::hex(0x9BB8AC)).line_height(18.0).w_fill();
                    let (_, resp) = ui.container(Style::row().w_fill().min_h(30.0).mt(4.0).gap(6.0).rounded(7.0).border(1.0, Color::hex(0x2C5548)).items_center().justify_center())
                        .hover(|s| s.bg(Color::hex(0xFFFFFF).alpha(0.06)))
                        .children_with_response(|ui| {
                            let _ = ui.icon(if paused { IconName::Play } else { IconName::Pause }).size(14.0).text_color(Color::hex(0xC9DDD3));
                            ui.text(if paused { "继续监听" } else { "暂停监听" }).text_size(12.0).text_color(Color::hex(0xC9DDD3));
                        });
                    if resp.clicked() { self.toggle_pause(); }
                });
                ui.row().w_fill().px(4.0).pt(10.0).items_center().children(|ui| {
                    let (_, resp) = ui.container(Style::row().min_h(30.0).px(8.0).gap(6.0).rounded(7.0).items_center())
                        .hover(|s| s.bg(Color::hex(0xFFFFFF).alpha(0.06)))
                        .children_with_response(|ui| {
                            let _ = ui.icon(IconName::Settings).size(15.0).text_color(Color::hex(0xA6BAB0));
                            ui.text("设置").text_size(12.0).text_color(Color::hex(0xB9CEC4));
                        });
                    if resp.clicked() { go = Some(Page::Settings); }
                    ui.spacer();
                    ui.column().items_end().gap(2.0).children(|ui| {
                        if h::rail_version_button(ui, &version, &update_view) { self.open_rail_update(); }
                    });
                });
                let _ = ready;
                if let Some(target) = go { self.navigate(target); }
            });
        });
    }

    fn topbar(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        let page = self.page;
        let meta = self.topbar_meta();
        let bar = Style::row().w_fill().h(48.0).pl(26.0).pr(8.0).gap(14.0).items_center()
            .bg(if t.is_dark() { Color::hex(0x0F1A16) } else { Color::hex(0xF7FAF8) });
        ui.container(bar).drag_window().children(|ui| {
            ui.row().gap(7.0).items_center().children(|ui| {
                ui.text("WindowAnchor").text_size(13.0).muted();
                ui.text("/").text_size(13.0).text_color(muted2(&t));
                ui.text(page.title()).text_size(13.0).font_medium().text_color(t.foreground);
            });
            ui.spacer();
            ui.text(wrap_long(&meta)).text_size(12.0).text_color(if meta.contains("暂停") { h::amber(&t) } else if meta.contains("待适配") || meta.contains("未保存") { h::amber(&t) } else { muted2(&t) }).truncate();
            ui.row().gap(2.0).items_center().children(|ui| {
                if winbtn(ui, IconName::Minus, false) { ui.minimize_window(); }
                let maximized = ui.window_maximized();
                if winbtn(ui, if maximized { IconName::WindowRestore } else { IconName::WindowMaximize }, false) { ui.set_window_maximized(!maximized); }
                if winbtn(ui, IconName::Close, true) { ui.request_close(); }
            });
        });
        ui.container(Style::row().w_fill().h(1.0).bg(t.border));
    }

    fn topbar_meta(&self) -> String {
        match self.page {
            Page::Rules => {
                let pending = self.snapshot.rules.iter().filter(|r| !r.connected).count();
                let paused = self.snapshot.paused;
                if pending > 0 {
                    if self.draft_dirty { format!("有未保存的更改 · 发现 {pending} 条待适配规则") } else { format!("发现 {pending} 条待适配规则") }
                } else if paused {
                    if self.draft_dirty { "有未保存的更改 · 监听已暂停".into() } else { "监听已暂停".into() }
                } else if self.draft_dirty { "有未保存的更改".into() } else { "配置已保存".into() }
            }
            Page::Displays => format!("{} 台显示器在线", self.snapshot.monitors.len()),
            Page::Activity => "只保存在这台电脑上".into(),
            Page::Settings => "仅保存在本机".into(),
        }
    }

    fn shell(&mut self, ui: &mut Ui<'_>) {
        let t = ui.theme();
        let page = self.page;
        let warning = self.snapshot.warning.clone();
        ui.row().fill().bg(t.background).items_stretch().children(|ui| {
            self.rail(ui);
            ui.column().w_fill().h_fill().children(|ui| {
                self.topbar(ui);
                if let Some(text) = warning {
                    let t = ui.theme();
                    let mut dismiss = false;
                    ui.container(Style::row().w_fill().px(26.0).pt(12.0)).children(|ui| {
                        ui.row().w_fill().gap(10.0).items_center().px(14.0).py(10.0).rounded(10.0).bg(h::amber_soft(&t)).border(1.0, h::amber_border(&t)).children(|ui| {
                            let _ = ui.icon(IconName::Warning).size(16.0).text_color(h::amber(&t));
                            ui.text(wrap_long(&text)).text_size(12.0).text_color(h::amber(&t)).w_fill();
                            if ui.button("知道").small().ghost().clicked() { dismiss = true; }
                        });
                    });
                    if dismiss { self.shared.dismiss_warning(); }
                }
                match page {
                    Page::Rules => { crate::page_rules::ui(self, ui); }
                    Page::Displays => {
                        ui.scroll().w_fill().h_fill().children(|ui| {
                            ui.column().w_fill().px(28.0).pt(22.0).pb(26.0).gap(16.0).children(|ui| { crate::page_displays::ui(self, ui); });
                        });
                    }
                    Page::Activity => {
                        ui.scroll().w_fill().h_fill().children(|ui| {
                            ui.column().w_fill().px(28.0).pt(22.0).pb(26.0).gap(16.0).children(|ui| { crate::page_activity::ui(self, ui); });
                        });
                    }
                    Page::Settings => {
                        ui.scroll().w_fill().h_fill().children(|ui| {
                            ui.column().w_fill().px(28.0).pt(22.0).pb(26.0).gap(16.0).children(|ui| { crate::page_settings::ui(self, ui); });
                        });
                    }
                }
            });
        });
    }
}

pub fn rail_item(ui: &mut Ui<'_>, active: bool, label: &str, icon: IconName, badge: Option<(usize, bool)>, live_dot: Option<bool>) -> bool {
    let bg = if active { Color::hex(0x1A3D32) } else { Color::hex(0x102B24).alpha(0.0) };
    let hover_bg = Color::hex(0xFFFFFF).alpha(0.05);
    let fg = if active { Color::hex(0xF1FAF6) } else { Color::hex(0xA9C0B6) };
    let icon_color = if active { Color::hex(0xD2F36B) } else { Color::hex(0x6E8C7F) };
    let style = Style::row().w_fill().min_h(36.0).rounded(8.0).bg(bg).items_center();
    let (_, resp) = ui.container(style).hover(move |s| s.bg(if active { bg } else { hover_bg })).children_with_response(|ui| {
        ui.container(Style::row().w(2.0).h(18.0).rounded(2.0).bg(if active { Color::hex(0xD2F36B) } else { bg }));
        ui.row().w_fill().gap(10.0).items_center().pl(8.0).pr(10.0).children(|ui| {
            let _ = ui.icon(icon).size(17.0).text_color(icon_color);
            ui.text(label).text_size(13.0).text_color(fg).font_medium();
            if let Some(on) = live_dot { if on { ui.container(Style::row().w(6.0).h(6.0).rounded(3.0).bg(Color::hex(0xD2F36B))); } }
            ui.spacer();
            if let Some((count, signal)) = badge {
                if count > 0 {
                    let (bbg, bfg) = if active { (Color::hex(0xD2F36B), Color::hex(0x14231F)) } else if signal { (Color::hex(0xD2F36B).alpha(0.15), Color::hex(0xD2F36B)) } else { (Color::hex(0xFFFFFF).alpha(0.07), Color::hex(0x94B0A4)) };
                    ui.container(Style::row().min_w(20.0).px(6.0).py(1.0).rounded(999.0).bg(bbg).items_center().justify_center()).children(|ui| {
                        ui.text(count.to_string()).text_size(11.0).text_color(bfg).tabular_nums(true);
                    });
                }
            }
        });
    });
    resp.clicked()
}

pub fn winbtn(ui: &mut Ui<'_>, icon: IconName, close: bool) -> bool {
    let t = ui.theme();
    let hover = if close { Color::hex(0xA43B33) } else if t.is_dark() { Color::hex(0x1E2E27) } else { Color::hex(0xE2E7E7) };
    let base = Color::hex(0xFFFFFF).alpha(0.0);
    let icon_color = t.foreground.mix(t.muted_foreground, 0.45);
    let (_, resp) = ui.container(Style::row().w(38.0).h(32.0).center().rounded(7.0).bg(base))
        .hover(move |s| s.bg(hover))
        .children_with_response(|ui| { let _ = ui.icon(icon).size(15.0).text_color(if close { icon_color } else { icon_color }); });
    resp.clicked()
}

impl App {
    pub fn pick_program(&mut self, exe: &str) {
        if self.snapshot.rules.iter().any(|r| r.exe == exe) {
            self.modal = Modal::None;
            self.page = Page::Rules;
            self.select_exe(exe);
            return;
        }
        let program = match &self.modal {
            Modal::Picker(PickerState::Loaded { items, .. }) => items.iter().find(|p| p.exe == exe).cloned(),
            _ => None,
        };
        if let Some(p) = program {
            let rule = rule_from_program(&p);
            let old = self.snapshot.rules.iter().find(|r| r.exe == p.exe).map(rule_from_view);
            let draft = draft_from_program(&p, old.as_ref());
            self.field_errors.clear();
            self.modal = Modal::Capture { rule, draft, picked: true, target_menu: false };
        }
    }

    pub fn recheck_displays(&mut self) {
        self.snapshot = commands::recheck_displays(&self.shared);
        self.refresh_snapshot();
        self.toast("已重新检测显示器", false);
    }

    pub fn open_storage_folder(&mut self, kind: &str) {
        if let Err(error) = commands::open_storage_folder(kind.to_string()) { self.toast(error, true); }
    }

    pub fn open_log(&mut self) {
        if let Err(error) = commands::open_log_file() { self.toast(error, true); }
    }

    pub fn on_frame(&mut self, ui: &mut Ui<'_>) {
        if !self.icon_applied && crate::platform::apply_main_window_icon() { self.icon_applied = true; }
        // Theme preference changes apply immediately.
        let pref = self.snapshot.settings.theme;
        if self.applied_theme != Some(pref) {
            self.applied_theme = Some(pref);
            let name = match pref { ThemePreference::Light => "light", ThemePreference::Dark => "dark", ThemePreference::System => "system" };
            ui.set_appearance(theme::appearance(name));
        }
        if !self.started {
            self.started = true;
            let waker = ui.waker();
            self.shared.attach_waker(waker.clone());
            if !self.test_mode { self.notifications = Some(Notifications::new("WindowAnchor", waker)); }
            crate::store::log_line(&format!("WindowAnchor {} starting pid={}", env!("CARGO_PKG_VERSION"), std::process::id()));
            if !self.background_requested { crate::store::log_line(&format!("main window shown pid={}", std::process::id())); }
        }
        // Keyboard page shortcuts: Ctrl+1 Rules, Ctrl+2 Displays, Ctrl+3 Activity, Ctrl+4 Settings.
        if ui.shortcut_pressed(cpui::Shortcut::command('1')) { self.navigate(Page::Rules); }
        if ui.shortcut_pressed(cpui::Shortcut::command('2')) { self.navigate(Page::Displays); }
        if ui.shortcut_pressed(cpui::Shortcut::command('3')) { self.navigate(Page::Activity); }
        if ui.shortcut_pressed(cpui::Shortcut::command('4')) { self.navigate(Page::Settings); }
        while let Ok(msg) = self.rx.try_recv() { self.handle_msg(msg); }
        let outcome = self.shared.capture_outcome.lock().ok().and_then(|mut slot| slot.take());
        if let Some(outcome) = outcome { self.handle_capture_outcome(outcome); }
        if self.shared.is_exiting() { crate::store::log_line(&format!("application exited; session ended pid={}", std::process::id())); ui.quit(); return; }
        self.update_tick(ui);
        // Keep the floating capture button open while recording is active.
        let capture_active = self.shared.capture.view_current().phase != "inactive";
        let overlay = overlay::overlay_window();
        if capture_active && !ui.is_window_open(overlay) {
            if let Some(window) = self.shared.capture.target_window() {
                if let Some(geometry) = crate::platform::capture_overlay_geometry(window.hwnd) {
                    let (x, y, _w, _h) = crate::capture::overlay_rect(geometry);
                    let scale = (geometry.dpi.max(1) as f32) / 96.0;
                    let options = cpui::Options::new("WindowAnchor 记录窗口")
                        .size(crate::capture::OVERLAY_CSS_WIDTH as f32, crate::capture::OVERLAY_CSS_HEIGHT as f32)
                        .position(x as f32 / scale, y as f32 / scale)
                        .resizable(false).decorations(false).transparent(true)
                        .always_on_top(true).focused(false).skip_taskbar(true).visible(true);
                    ui.open_window(overlay, options);
                }
            }
        }
        self.tick(ui);
        self.shell(ui);
        crate::dialogs::ui(self, ui);
        if let Some((text, error)) = self.toast.take() {
            if error { ui.toast(&text).danger(); } else { ui.toast(&text).success(); }
        }
    }
}

/// Renders a small program tile: real icon bitmap when available, otherwise a monogram.
pub fn program_tile(ui: &mut Ui<'_>, icons: &HashMap<String, Bitmap>, name: &str, exe: &str, size: f32) {
    let t = ui.theme();
    let key = exe_key(exe);
    if let Some(bitmap) = icons.get(&key) {
        ui.container(Style::row().w(size).h(size).center().rounded(size * 0.24).bg(h::surface3(&t)).border(1.0, h::line_soft(&t))).children(|ui| {
            let _ = ui.image(bitmap).size(size - 6.0, size - 6.0);
        });
    } else {
        let palette = [Color::hex(0x1B2E40), Color::hex(0x382817), Color::hex(0x34232E), Color::hex(0x173326), Color::hex(0x1D2E28), Color::hex(0x272345)];
        let idx = key.bytes().fold(0usize, |a, b| a.wrapping_add(b as usize)) % palette.len();
        let colors = [(Color::hex(0x1B2E40), Color::hex(0x8CC7F2)), (Color::hex(0x382817), Color::hex(0xFFB877)), (Color::hex(0x34232E), Color::hex(0xF2A7D5)), (Color::hex(0x173326), Color::hex(0x7FE0A9)), (Color::hex(0x1D2E28), Color::hex(0xA7D0BE)), (Color::hex(0x272345), Color::hex(0xC0B2F5))];
        let (bg, fg) = colors[idx];
        let _ = palette;
        ui.container(Style::row().w(size).h(size).center().rounded(size * 0.24).bg(bg)).children(|ui| {
            ui.text(h::monogram(name)).text_size(size * 0.4).font_semibold().text_color(fg);
        });
    }
}

impl App {
    pub fn commit_capture(&mut self, apply: bool) {
        let Modal::Capture { rule, draft, picked, .. } = &self.modal else { return };
        let (rule, draft, picked) = (rule.clone(), draft.clone(), *picked);
        let parsed = match parse_fields(&draft) { Ok(p) => p, Err(errors) => { self.field_errors = errors; return; } };
        self.field_errors.clear();
        let input = rule_input(&rule, &draft, &parsed);
        let exists = self.snapshot.rules.iter().any(|r| r.exe == rule.exe);
        let result = if exists { commands::replace_rule(rule.exe.clone(), input, &self.shared) } else { commands::create_rule(input, &self.shared) };
        match result {
            Ok(()) => {
                self.modal = Modal::None;
                self.draft_dirty = false;
                self.refresh_snapshot();
                self.select_exe(&rule.exe);
                let label = rule.name.clone();
                if apply {
                    self.rule_busy = Some("apply");
                    let exe = rule.exe.clone();
                    self.bg(move || Msg::Apply(commands::apply_rule_now(&exe), true));
                    self.toast(format!("已保存 {label} 的规则，正在应用…"), false);
                } else if picked {
                    self.toast(format!("已为 {label} 保存规则"), false);
                } else {
                    self.toast("规则已保存，下次重新打开时自动生效", false);
                }
            }
            Err(error) => self.apply_server_error(error),
        }
    }

    pub fn confirm_replace(&mut self) {
        let Modal::Replace { old, rule, draft } = &self.modal else { return };
        let (old, rule, draft) = (old.clone(), rule.clone(), draft.clone());
        let parsed = match parse_fields(&draft) { Ok(p) => p, Err(errors) => { self.field_errors = errors; return; } };
        let input = rule_input(&rule, &draft, &parsed);
        match commands::replace_rule(old.exe.clone(), input, &self.shared) {
            Ok(()) => {
                self.modal = Modal::None;
                self.draft_dirty = false;
                self.refresh_snapshot();
                self.select_exe(&rule.exe);
                self.toast(format!("已更新 {} 的规则", rule.name), false);
            }
            Err(error) => self.apply_server_error(error),
        }
    }

    pub fn discard_modal(&mut self) {
        match &self.modal {
            Modal::Discard { .. } | Modal::StorageMove { busy: false, .. } => { self.modal = Modal::None; }
            Modal::Capture { .. } | Modal::Replace { .. } => { self.modal = Modal::None; }
            _ => { self.modal = Modal::None; }
        }
    }
}

impl cpui::App for App {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        if ui.window() == overlay::overlay_window() {
            crate::overlay::overlay_ui(ui, &self.shared);
            return;
        }
        self.on_frame(ui);
    }

    fn close_requested(&mut self, window: Window) -> bool {
        if window == overlay::overlay_window() { return true; }
        let shared = self.shared.clone();
        commands::cancel_capture(&shared);
        if self.shared.is_exiting() { return true; }
        let keep_in_tray = self.shared.inner.lock().map(|s| s.config.settings.close_to_tray).unwrap_or(true);
        if keep_in_tray {
            self.pending_hide = true;
            false
        } else {
            self.shared.exiting.store(true, std::sync::atomic::Ordering::SeqCst);
            crate::store::log_line(&format!("application exited from the close button; session ended reason=close_button pid={}", std::process::id()));
            true
        }
    }

    fn update(&mut self, app: &mut AppControl<'_>) {
        if self.pending_hide {
            self.pending_hide = false;
            app.hide_window(Window::MAIN);
        }
        if let Some(instance) = &self.instance {
            instance.wake_with(app.waker());
            for activation in instance.activations() {
                let background = activation.args().iter().any(|a| a.to_string_lossy().eq_ignore_ascii_case("--background"));
                crate::store::log_line(&format!("second launch handed to running instance pid={} background={background}", std::process::id()));
                if !background {
                    app.show_window(Window::MAIN);
                    app.focus_window(Window::MAIN);
                }
            }
        }
        if !self.test_mode && !self.tray_tried {
            self.tray_tried = true;
            if let Ok(icon) = Bitmap::from_png(include_bytes!("../assets/icon-32.png")) {
                match Tray::new("com.windowanchor.app", &icon) {
                    Ok(tray) => {
                        let paused = self.shared.is_paused();
                        tray.set_tooltip(if paused { "WindowAnchor · 已暂停监听" } else { "WindowAnchor · 正在监听" });
                        tray.set_menu(&tray_menu(paused));
                        tray.wake_with(app.waker());
                        self.tray = Some(tray);
                        self.tray_menu_paused = paused;
                    }
                    Err(error) => crate::store::log_line(&format!("tray unavailable: {error}")),
                }
            }
        }
        if let Some(tray) = &self.tray {
            let paused = self.snapshot.paused;
            if self.tray_menu_paused != paused {
                self.tray_menu_paused = paused;
                tray.set_menu(&tray_menu(paused));
                tray.set_tooltip(if paused { "WindowAnchor · 已暂停监听" } else { "WindowAnchor · 正在监听" });
            }
            let events: Vec<TrayEvent> = tray.events().collect();
            for event in events {
                match event {
                    TrayEvent::Clicked => { app.show_window(Window::MAIN); app.focus_window(Window::MAIN); }
                    TrayEvent::Menu(id) => match id.as_str() {
                        "open" => { app.show_window(Window::MAIN); app.focus_window(Window::MAIN); }
                        "pause" => self.toggle_pause(),
                        "quit" => {
                            self.shared.exiting.store(true, std::sync::atomic::Ordering::SeqCst);
                            crate::store::log_line(&format!("application exited by user; session ended reason=tray_quit pid={}", std::process::id()));
                            app.quit();
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
        }
        if self.shared.is_exiting() { app.quit(); }
    }
}

fn tray_menu(paused: bool) -> TrayMenu {
    TrayMenu::new()
        .item(TrayItem::new("open", "打开 WindowAnchor"))
        .item(TrayItem::new("pause", if paused { "继续监听" } else { "暂停监听" }))
        .separator()
        .item(TrayItem::new("quit", "退出 WindowAnchor"))
}
