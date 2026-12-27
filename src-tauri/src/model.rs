use serde::{Deserialize, Serialize};

pub const CONFIG_VERSION: u32 = 2;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MonitorKey {
    pub device_path: String,
    #[serde(default)]
    pub hardware_key: Option<String>,
    pub label: String,
}

/// The display geometry that surrounded a captured window.
/// The work area is relative to the monitor's top-left corner.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Layout {
    pub dpi: u32,
    pub rotation: i32,
    pub width: i32,
    pub height: i32,
    pub work_x: i32,
    pub work_y: i32,
    pub work_w: i32,
    pub work_h: i32,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct SavedWindow {
    /// Window top-left relative to the work-area top-left, in physical pixels at the saved DPI.
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// A running program's main window, normalised into the same draft geometry a rule uses.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct OpenProgram {
    pub exe: String,
    pub name: String,
    pub arrange_supported: bool,
    pub monitor: MonitorKey,
    pub layout: Layout,
    pub window: SavedWindow,
    pub state: WindowState,
    pub minimized: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum WindowState {
    #[default]
    Normal,
    Maximized,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Rule {
    /// Normalised, lowercase executable path. This is the rule's identity.
    pub exe: String,
    pub name: String,
    pub enabled: bool,
    pub monitor: MonitorKey,
    pub layout: Layout,
    pub window: SavedWindow,
    pub state: WindowState,
    /// The placement as first captured. Manual edits keep it for "restore recorded values".
    #[serde(default)]
    pub recorded: Option<RecordedPlacement>,
    #[serde(default)]
    pub recorded_at_ms: u64,
    /// Empty means no bottom fitting. Present means the bottom edge sits exactly this far above
    /// the taskbar for an ordinary window. Value is physical pixels, not DIPs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom_margin: Option<i32>,
    /// Present only on WeChat mini-program rules. Other programs never enter the arranger.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arrange: Option<ArrangeOptions>,
    /// Per-rule switch for skipping in-app ads. Only WeChat mini-program rules can carry it.
    #[serde(default)]
    pub skip_ads: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArrangeOptions {
    pub gap: i32,
}

pub const DEFAULT_ARRANGE_GAP: i32 = 20;
pub const MAX_ARRANGE_GAP: i32 = 1000;
/// Overflow may shrink the preferred tile to no less than half its width and height.
pub const MIN_ARRANGE_SCALE: f64 = 0.5;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecordedPlacement {
    pub monitor: MonitorKey,
    pub layout: Layout,
    pub window: SavedWindow,
    pub state: WindowState,
}

impl Rule {
    pub fn snapshot(&self) -> RecordedPlacement {
        RecordedPlacement { monitor: self.monitor.clone(), layout: self.layout.clone(), window: self.window, state: self.state }
    }
    pub fn ensure_snapshot(&mut self) {
        if self.recorded.is_none() {
            self.recorded = Some(self.snapshot());
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Config {
    pub version: u32,
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(default)]
    pub settings: Settings,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(default)]
pub struct PendingReleaseNotes {
    pub version: String,
    pub notes: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    pub theme: ThemePreference,
    /// Apply enabled rules to windows that are already open once, on every launch. Off by default.
    pub apply_rules_on_startup: bool,
    pub close_to_tray: bool,
    pub auto_check_updates: bool,
    pub auto_download_updates: bool,
    pub show_update_notification: bool,
    pub show_release_notes_after_update: bool,
    pub last_update_check_ms: Option<u64>,
    /// Release notes waiting to be shown once after the app restarted into a new version.
    pub pending_release_notes: Option<PendingReleaseNotes>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            apply_rules_on_startup: false,
            close_to_tray: true,
            auto_check_updates: true,
            auto_download_updates: false,
            show_update_notification: true,
            show_release_notes_after_update: true,
            last_update_check_ms: None,
            pending_release_notes: None,
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self { version: CONFIG_VERSION, rules: Vec::new(), settings: Settings::default() }
    }
}

impl Config {
    /// v1 had no settings or recorded snapshot. Loading never rewrites the file by itself.
    pub fn upgrade(&mut self) {
        self.version = CONFIG_VERSION;
        for rule in &mut self.rules {
            rule.ensure_snapshot();
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq, Default)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(self) -> i32 { self.right - self.left }
    pub fn height(self) -> i32 { self.bottom - self.top }
}

/// State of the currently open target window, independent of its saved rule.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TargetWindowState { Normal, Maximized, Minimized }

/// Read-only live snapshot for the rule inspector. Geometry is relative to the current display's
/// work area; for a minimized window it describes the rectangle Windows will restore to.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TargetStatus {
    pub state: TargetWindowState,
    pub monitor: String,
    pub x: i32, pub y: i32, pub w: i32, pub h: i32,
    pub restore_maximized: bool,
    pub windows: u32,
}

/// A live display. All rectangles are absolute physical pixels.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Monitor {
    pub device_path: String,
    pub hardware_key: Option<String>,
    pub label: String,
    pub bounds: Rect,
    pub work: Rect,
    pub dpi: u32,
    pub rotation: i32,
    pub primary: bool,
}

impl Monitor {
    pub fn key(&self) -> MonitorKey {
        MonitorKey {
            device_path: self.device_path.clone(),
            hardware_key: self.hardware_key.clone(),
            label: self.label.clone(),
        }
    }

    pub fn layout(&self) -> Layout {
        Layout {
            dpi: if self.dpi == 0 { 96 } else { self.dpi },
            rotation: self.rotation,
            width: self.bounds.width(),
            height: self.bounds.height(),
            work_x: self.work.left - self.bounds.left,
            work_y: self.work.top - self.bounds.top,
            work_w: self.work.width(),
            work_h: self.work.height(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub target: Monitor,
    pub normal: Rect,
    pub maximized: bool,
    pub fallback_to_primary: bool,
    pub adapted: bool,
    pub bottom_adjusted: bool,
    pub arrangement_scaled: bool,
}

#[derive(Clone, Debug)]
pub struct ArrangementPlan {
    pub placements: Vec<Placement>,
    pub rows: i32,
    pub cols: i32,
    pub tile_w: i32,
    pub tile_h: i32,
    pub gap: i32,
    pub scaled: bool,
}

#[optimize(speed)]
fn find_target<'a>(rule: &Rule, monitors: &'a [Monitor]) -> Option<&'a Monitor> {
    if let Some(hardware) = rule.monitor.hardware_key.as_deref().filter(|s| !s.is_empty()) {
        let mut matching = monitors.iter().filter(|m| m.hardware_key.as_deref() == Some(hardware));
        if let Some(only) = matching.next() {
            if matching.next().is_none() {
                return Some(only);
            }
        }
    }
    monitors.iter().find(|m| m.device_path == rule.monitor.device_path)
}

/// The currently connected display a rule points at, if it can be identified unambiguously.
pub fn connected_monitor<'a>(rule: &Rule, monitors: &'a [Monitor]) -> Option<&'a Monitor> {
    find_target(rule, monitors)
}

/// Turn the saved rule into an absolute normal-window rectangle on a currently connected display.
/// With an unchanged display the saved pixels are used verbatim. With changed DPIs the apparent
/// (logical) size is kept, and any configuration change is clamped to the current work area.
#[optimize(speed)]
pub(crate) fn compute_base_placement(rule: &Rule, monitors: &[Monitor]) -> Option<Placement> {
    if monitors.is_empty() {
        return None;
    }
    let found = find_target(rule, monitors);
    let fallback_to_primary = found.is_none();
    let target = found.or_else(|| monitors.iter().find(|m| m.primary)).or_else(|| monitors.first())?;
    if target.work.width() <= 0 || target.work.height() <= 0 || rule.window.w <= 0 || rule.window.h <= 0 {
        return None;
    }

    let unchanged = !fallback_to_primary && rule.layout == target.layout();
    if unchanged {
        return Some(Placement {
            normal: Rect {
                left: target.work.left + rule.window.x,
                top: target.work.top + rule.window.y,
                right: target.work.left + rule.window.x + rule.window.w,
                bottom: target.work.top + rule.window.y + rule.window.h,
            },
            target: target.clone(),
            maximized: rule.state == WindowState::Maximized,
            fallback_to_primary: false,
            adapted: false,
            bottom_adjusted: false,
            arrangement_scaled: false,
        });
    }

    let saved_dpi = if rule.layout.dpi == 0 { 96.0 } else { rule.layout.dpi as f64 };
    let current_dpi = if target.dpi == 0 { 96.0 } else { target.dpi as f64 };
    let scale = |pixels: i32| -> i32 {
        ((pixels as f64 * 96.0 / saved_dpi) * current_dpi / 96.0).round() as i32
    };
    let work = target.work;
    let w = scale(rule.window.w).clamp(1, work.width());
    let h = scale(rule.window.h).clamp(1, work.height());
    let x = scale(rule.window.x).clamp(0, work.width() - w);
    let y = scale(rule.window.y).clamp(0, work.height() - h);
    Some(Placement {
        normal: Rect { left: work.left + x, top: work.top + y, right: work.left + x + w, bottom: work.top + y + h },
        target: target.clone(),
        maximized: rule.state == WindowState::Maximized,
        fallback_to_primary,
        adapted: true,
        bottom_adjusted: false,
        arrangement_scaled: false,
    })
}

/// The single public placement entry: adapt to the live display, then apply the universal bottom
/// margin to ordinary windows. Maximized windows ignore the margin because they fill the work area.
#[optimize(speed)]
pub fn compute_placement(rule: &Rule, monitors: &[Monitor]) -> Option<Placement> {
    let mut placement = compute_base_placement(rule, monitors)?;
    let Some(margin) = rule.bottom_margin else { return Some(placement) };
    if placement.maximized { return Some(placement); }
    let work = placement.target.work;
    let bottom = work.bottom - margin;
    let height = bottom - placement.normal.top;
    if height <= 0 || margin < 0 { return None; }
    let ratio = height as f64 / placement.normal.height().max(1) as f64;
    let mut width = ((placement.normal.width().max(1) as f64) * ratio).round().max(1.0) as i32;
    // A topology change can make enlargement wider than the new screen. Preserve the exact
    // bottom line and keep the whole window visible, flagging that the ratio had to be capped.
    if width > work.width() { width = work.width(); placement.adapted = true; }
    if width < 1 { return None; }
    let mut left = placement.normal.left;
    if left + width > work.right { left = work.right - width; }
    left = left.clamp(work.left, work.right - width);
    placement.normal = Rect { left, top: placement.normal.top, right: left + width, bottom };
    placement.bottom_adjusted = true;
    Some(placement)
}

/// Windows paths are case-insensitive. Stored identities omit the verbatim prefix so a path
/// returned by canonicalize and one returned by QueryFullProcessImageName compare equal.
#[optimize(speed)]
pub fn exe_key(path: &str) -> String {
    let path = path.trim().trim_matches('"');
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    path.replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

#[optimize(speed)]
pub fn exe_display_name(exe: &str) -> String {
    exe.rsplit('\\').next().filter(|s| !s.is_empty()).unwrap_or(exe).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(device: &str, x: i32, y: i32, w: i32, h: i32, dpi: u32, primary: bool) -> Monitor {
        Monitor {
            device_path: device.into(),
            hardware_key: None,
            label: "Test screen".into(),
            bounds: Rect { left: x, top: y, right: x + w, bottom: y + h },
            work: Rect { left: x, top: y + 40, right: x + w, bottom: y + h },
            dpi,
            rotation: 1,
            primary,
        }
    }

    fn rule_for(m: &Monitor, x: i32, y: i32, w: i32, h: i32) -> Rule {
        Rule {
            exe: "c:\\apps\\demo.exe".into(),
            name: "demo.exe".into(),
            enabled: true,
            monitor: m.key(),
            layout: m.layout(),
            window: SavedWindow { x, y, w, h },
            state: WindowState::Normal,
            recorded: Some(RecordedPlacement { monitor: m.key(), layout: m.layout(), window: SavedWindow { x, y, w, h }, state: WindowState::Normal }),
            recorded_at_ms: 1_700_000_000_000,
            bottom_margin: None,
            arrange: None,
            skip_ads: false,
        }
    }

    #[test]
    fn unchanged_layout_restores_exact_pixels_even_when_partly_offscreen() {
        let m = monitor("A", 1920, 0, 2560, 1440, 144, false);
        let rule = rule_for(&m, -80, 125, 1801, 977);
        let p = compute_placement(&rule, &[monitor("P", 0, 0, 1920, 1080, 96, true), m.clone()]).unwrap();
        assert!(!p.adapted && !p.fallback_to_primary);
        assert_eq!(p.normal, Rect { left: 1920 - 80, top: 40 + 125, right: 1920 - 80 + 1801, bottom: 40 + 125 + 977 });
        assert_eq!(p.target.device_path, "A");
    }

    #[test]
    fn moving_the_virtual_origin_keeps_the_window_relative_to_its_work_area() {
        let old = monitor("A", 1920, 0, 1920, 1080, 96, false);
        let rule = rule_for(&old, 300, 100, 800, 600);
        let moved = monitor("A", -1920, -200, 1920, 1080, 96, true);
        let p = compute_placement(&rule, &[moved.clone()]).unwrap();
        assert_eq!(p.normal.left, moved.work.left + 300);
        assert_eq!(p.normal.top, moved.work.top + 100);
        assert_eq!(p.normal.width(), 800);
    }

    #[test]
    fn dpi_change_scales_apparent_size_and_clamps_to_work_area() {
        let old = monitor("A", 0, 0, 3840, 2160, 144, true);
        let mut rule = rule_for(&old, 120, 180, 1500, 900);
        rule.state = WindowState::Maximized;
        let new = monitor("A", 0, 0, 3840, 2160, 192, true);
        let p = compute_placement(&rule, &[new]).unwrap();
        assert!(p.adapted && p.maximized);
        assert_eq!(p.normal.width(), 2000);
        assert_eq!(p.normal.height(), 1200);
        assert!(p.normal.left >= 0 && p.normal.top >= 0);
    }

    #[test]
    fn a_bigger_window_is_shrunk_to_fit_a_smaller_work_area() {
        let old = monitor("A", 0, 0, 3840, 2160, 96, true);
        let rule = rule_for(&old, 250, 200, 2200, 1400);
        let small = monitor("A", 0, 0, 1366, 768, 96, true);
        let p = compute_placement(&rule, &[small.clone()]).unwrap();
        assert_eq!(p.normal.width(), small.work.width());
        assert_eq!(p.normal.height(), small.work.height());
        assert_eq!(p.normal.left, small.work.left);
        assert_eq!(p.normal.top, small.work.top);
    }

    #[test]
    fn missing_target_falls_back_to_primary_and_preserves_the_rule() {
        let old = monitor("A", 1920, 0, 1920, 1080, 96, false);
        let rule = rule_for(&old, 100, 100, 900, 700);
        let primary = monitor("P", 0, 0, 1280, 720, 96, true);
        let p = compute_placement(&rule, &[primary.clone()]).unwrap();
        assert!(p.fallback_to_primary && p.adapted);
        assert_eq!(p.normal.left, primary.work.left + 100);
        assert_eq!(p.normal.width(), 900);
        assert_eq!(p.normal.height(), primary.work.height());
        assert_eq!(rule.window, SavedWindow { x: 100, y: 100, w: 900, h: 700 });
    }

    #[test]
    fn unique_hardware_identity_survives_a_changed_port_path() {
        let old = monitor("OLD-PATH", 0, 0, 1920, 1080, 96, true);
        let mut rule = rule_for(&old, 10, 20, 800, 600);
        rule.monitor.hardware_key = Some("DEL:1234:serial".into());
        let mut now = monitor("NEW-PATH", 0, 0, 1920, 1080, 96, true);
        now.hardware_key = Some("DEL:1234:serial".into());
        let p = compute_placement(&rule, &[now]).unwrap();
        assert!(!p.fallback_to_primary);
    }

    #[test]
    fn duplicate_hardware_keys_do_not_steal_the_wrong_monitor() {
        let old = monitor("OLD", 0, 0, 1920, 1080, 96, true);
        let mut rule = rule_for(&old, 10, 20, 800, 600);
        rule.monitor.hardware_key = Some("same".into());
        let mut left = monitor("L", 0, 0, 1920, 1080, 96, true);
        left.hardware_key = Some("same".into());
        let mut right = monitor("R", 1920, 0, 1920, 1080, 96, false);
        right.hardware_key = Some("same".into());
        let p = compute_placement(&rule, &[left, right]).unwrap();
        assert!(p.fallback_to_primary);
        assert_eq!(p.target.device_path, "L");
    }

    #[test]
    fn exe_keys_compare_without_case_or_verbatim_prefix() {
        assert_eq!(exe_key(r"\\?\C:\Apps\Demo.EXE"), exe_key("c:/apps/demo.exe"));
        assert_eq!(exe_display_name("c:\\apps\\demo.exe"), "demo.exe");
    }

    #[test]
    fn config_round_trips() {
        let m = monitor("A", 0, 0, 1920, 1080, 120, true);
        let cfg = Config { version: CONFIG_VERSION, rules: vec![rule_for(&m, 1, 2, 300, 400)], settings: Settings::default() };
        let text = serde_json::to_string(&cfg).unwrap();
        assert_eq!(serde_json::from_str::<Config>(&text).unwrap(), cfg);
    }

    #[test]
    fn older_configs_without_a_theme_follow_the_system() {
        let mut value = serde_json::to_value(Config::default()).unwrap();
        value["settings"].as_object_mut().unwrap().remove("theme");
        let cfg: Config = serde_json::from_value(value).unwrap();
        assert_eq!(cfg.settings.theme, ThemePreference::System);
        assert_eq!(serde_json::from_str::<ThemePreference>("\"dark\"").unwrap(), ThemePreference::Dark);
        assert_eq!(serde_json::to_string(&ThemePreference::Light).unwrap(), "\"light\"");
    }

    #[test]
    fn apply_rules_on_startup_defaults_off_for_new_and_old_configs() {
        assert!(!Settings::default().apply_rules_on_startup);
        let mut value = serde_json::to_value(Config::default()).unwrap();
        value["settings"].as_object_mut().unwrap().remove("apply_rules_on_startup");
        let cfg: Config = serde_json::from_value(value).unwrap();
        assert!(!cfg.settings.apply_rules_on_startup);
    }
}
