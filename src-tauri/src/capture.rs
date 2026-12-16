use crate::platform::{self, OverlayGeometry, WindowInstance};
use crate::state::Shared;
use serde::Serialize;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

pub const OVERLAY_LABEL: &str = "capture-overlay";
const OVERLAY_CSS_WIDTH: f64 = 168.0;
const OVERLAY_CSS_HEIGHT: f64 = 64.0;
/// The window includes an 8 CSS px shadow margin around the visible capsule.
const OVERLAY_OUTER_INSET: f64 = 12.0;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CaptureView {
    pub phase: &'static str,
    pub target_name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TrackedTarget { window: WindowInstance, name: String }

struct ActiveCapture { id: u64, target: Option<TrackedTarget> }

struct CaptureInner { next_id: u64, active: Option<ActiveCapture> }

/// The guide never completes on a timer. This state changes only on user actions and foreground updates.
pub struct CaptureRuntime { inner: Mutex<CaptureInner> }

impl CaptureRuntime {
    pub fn new() -> Self { Self { inner: Mutex::new(CaptureInner { next_id: 0, active: None }) } }

    fn view(inner: &CaptureInner) -> CaptureView {
        match &inner.active {
            None => CaptureView { phase: "inactive", target_name: None },
            Some(capture) => CaptureView { phase: if capture.target.is_some() { "ready" } else { "waiting" }, target_name: capture.target.as_ref().map(|t| t.name.clone()) },
        }
    }

    fn arm(&self) -> Result<u64, String> {
        let mut inner = self.inner.lock().map_err(|_| "记录引导状态不可用，请重试。".to_string())?;
        if inner.active.is_some() { return Err("已经在记录窗口，请先完成或取消当前记录。".into()); }
        inner.next_id = inner.next_id.wrapping_add(1).max(1);
        let id = inner.next_id;
        inner.active = Some(ActiveCapture { id, target: None });
        Ok(id)
    }

    pub fn view_current(&self) -> CaptureView {
        self.inner.lock().map(|inner| Self::view(&inner)).unwrap_or(CaptureView { phase: "inactive", target_name: None })
    }

    fn is_current(&self, id: u64) -> bool {
        self.inner.lock().ok().and_then(|inner| inner.active.as_ref().map(|active| active.id == id)).unwrap_or(false)
    }

    fn update_target(&self, id: u64, target: Option<TrackedTarget>) -> Option<CaptureView> {
        let mut inner = self.inner.lock().ok()?;
        let active = inner.active.as_mut()?;
        if active.id != id { return None; }
        if active.target == target { return None; }
        active.target = target;
        Some(Self::view(&inner))
    }

    fn take_target(&self) -> Result<TrackedTarget, String> {
        let mut inner = self.inner.lock().map_err(|_| "记录引导状态不可用，请重试。".to_string())?;
        let active = inner.active.take().ok_or_else(|| "记录引导已经结束，请重新点「记录窗口」。".to_string())?;
        active.target.ok_or_else(|| "还没有选中目标窗口，请先切到要记录的应用。".to_string())
    }

    fn cancel_active(&self) -> bool {
        let Ok(mut inner) = self.inner.lock() else { return false };
        inner.active.take().is_some()
    }

    fn show_if_current<F: FnOnce() -> bool>(&self, id: u64, window: WindowInstance, show: F) -> bool {
        let Ok(inner) = self.inner.lock() else { return false };
        let Some(active) = inner.active.as_ref() else { return false };
        if active.id != id || active.target.as_ref().map(|t| t.window) != Some(window) { return false; }
        show()
    }
}

fn overlay_hwnd(app: &AppHandle) -> isize {
    app.get_webview_window(OVERLAY_LABEL)
        .and_then(|window| window.hwnd().ok())
        .map(|hwnd| hwnd.0 as isize)
        .unwrap_or(0)
}

/// Create the hidden prompt once. It is reused across recording sessions and exits with the app.
pub fn ensure_overlay(app: &AppHandle) -> Result<(), String> {
    if app.get_webview_window(OVERLAY_LABEL).is_some() { return Ok(()); }
    let window = WebviewWindowBuilder::new(app, OVERLAY_LABEL, WebviewUrl::App("capture-overlay.html".into()))
        .title("WindowAnchor 记录")
        .inner_size(OVERLAY_CSS_WIDTH, OVERLAY_CSS_HEIGHT)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .maximizable(false)
        .minimizable(false)
        .closable(false)
        .focused(false)
        .visible(false)
        .build()
        .map_err(|error| format!("无法准备记录浮窗：{error}"))?;
    let hwnd = window.hwnd().map(|value| value.0 as isize).unwrap_or(0);
    if hwnd == 0 { return Err("无法取得记录浮窗的窗口句柄".into()); }
    platform::prepare_capture_overlay(hwnd);
    Ok(())
}

fn emit_state(app: &AppHandle, view: &CaptureView) {
    let _ = app.emit("capture-state", view);
}

pub fn begin(app: &AppHandle, shared: &Arc<Shared>) -> Result<CaptureView, String> {
    ensure_overlay(app)?;
    let id = shared.capture.arm()?;
    platform::hide_capture_overlay(overlay_hwnd(app));
    let view = shared.capture.view_current();
    emit_state(app, &view);
    let worker_app = app.clone();
    let worker_shared = shared.clone();
    let spawned = thread::Builder::new().name("capture-guide".into()).spawn(move || watch(worker_app, worker_shared, id));
    if let Err(error) = spawned {
        shared.capture.cancel_active();
        let inactive = shared.capture.view_current();
        emit_state(app, &inactive);
        return Err(format!("无法开始查找目标窗口：{error}"));
    }
    Ok(view)
}

pub fn cancel(app: &AppHandle, shared: &Arc<Shared>) {
    shared.capture.cancel_active();
    platform::hide_capture_overlay(overlay_hwnd(app));
    emit_state(app, &CaptureView { phase: "inactive", target_name: None });
}

pub fn take_target(shared: &Arc<Shared>) -> Result<WindowInstance, String> {
    shared.capture.take_target().map(|target| target.window)
}

pub fn hide_overlay(app: &AppHandle) { platform::hide_capture_overlay(overlay_hwnd(app)); }

pub fn reveal_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn rounded(value: f64) -> i32 { value.round() as i32 }

/// Bottom-right inside the target's visible frame, clamped to keep the whole prompt on the same screen.
fn overlay_rect(geometry: OverlayGeometry) -> (i32, i32, i32, i32) {
    let scale = geometry.dpi.max(1) as f64 / 96.0;
    let width = rounded(OVERLAY_CSS_WIDTH * scale).max(1);
    let height = rounded(OVERLAY_CSS_HEIGHT * scale).max(1);
    let inset = rounded(OVERLAY_OUTER_INSET * scale);
    let work = geometry.work;
    let max_x = (work.right - width).max(work.left);
    let max_y = (work.bottom - height).max(work.top);
    let x = (geometry.visible.right - width - inset).clamp(work.left, max_x);
    let y = (geometry.visible.bottom - height - inset).clamp(work.top, max_y);
    (x, y, width, height)
}

fn watch(app: AppHandle, shared: Arc<Shared>, id: u64) {
    let overlay = overlay_hwnd(&app);
    let mut current: Option<TrackedTarget> = None;
    let mut shown_rect: Option<(i32, i32, i32, i32)> = None;
    while shared.capture.is_current(id) {
        let foreground = platform::foreground_window();
        let desired = if foreground != 0 && foreground == overlay {
            current.clone()
        } else if foreground == 0 || platform::pid_of_window(foreground) == std::process::id() {
            None
        } else {
            platform::probe_capture_target(foreground).map(|rule| TrackedTarget {
                window: WindowInstance { hwnd: foreground, pid: platform::pid_of_window(foreground) },
                name: rule.name,
            })
        };
        let geometry = desired.as_ref().and_then(|target| platform::capture_overlay_geometry(target.window.hwnd));
        let effective = if geometry.is_some() { desired } else { None };
        if let Some(view) = shared.capture.update_target(id, effective.clone()) { emit_state(&app, &view); }
        current = effective.clone();
        let Some(target) = effective else {
            if shown_rect.take().is_some() { platform::hide_capture_overlay(overlay); }
            thread::sleep(Duration::from_millis(80));
            continue;
        };
        let rect = overlay_rect(geometry.unwrap());
        if shown_rect == Some(rect) {
            thread::sleep(Duration::from_millis(80));
            continue;
        }
        let shown = shared.capture.show_if_current(id, target.window, || platform::show_capture_overlay(overlay, rect.0, rect.1, rect.2, rect.3));
        if !shown { break; }
        shown_rect = Some(rect);
        thread::sleep(Duration::from_millis(80));
    }
    platform::hide_capture_overlay(overlay);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Rect;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect { Rect { left, top, right, bottom } }

    #[test]
    fn overlay_stays_inside_the_active_target_at_its_dpi() {
        let geometry = OverlayGeometry { visible: rect(100, 100, 1100, 700), work: rect(0, 0, 1920, 1040), dpi: 96 };
        assert_eq!(overlay_rect(geometry), (920, 624, 168, 64));
        let hidpi = OverlayGeometry { visible: rect(0, 0, 2560, 1440), work: rect(0, 0, 2560, 1400), dpi: 168 };
        assert_eq!(overlay_rect(hidpi), (2245, 1288, 294, 112));
    }

    #[test]
    fn tiny_or_edge_targets_keep_the_overlay_on_the_same_work_area() {
        let tiny = OverlayGeometry { visible: rect(30, 40, 130, 100), work: rect(0, 0, 1920, 1040), dpi: 96 };
        assert_eq!(overlay_rect(tiny), (0, 24, 168, 64));
        let left_screen = OverlayGeometry { visible: rect(-1900, 0, -100, 1080), work: rect(-1920, 0, 0, 1040), dpi: 96 };
        assert_eq!(overlay_rect(left_screen), (-280, 976, 168, 64));
    }

    #[test]
    fn guide_waits_for_a_target_and_rejects_stale_generation() {
        let runtime = CaptureRuntime::new();
        let id = runtime.arm().unwrap();
        assert!(runtime.arm().is_err());
        assert_eq!(runtime.view_current(), CaptureView { phase: "waiting", target_name: None });
        let target = TrackedTarget { window: WindowInstance { hwnd: 42, pid: 9 }, name: "Demo".into() };
        assert!(runtime.update_target(id + 1, Some(target.clone())).is_none());
        let ready = runtime.update_target(id, Some(target.clone())).unwrap();
        assert_eq!(ready, CaptureView { phase: "ready", target_name: Some("Demo".into()) });
        assert!(runtime.update_target(id, Some(target.clone())).is_none());
        assert_eq!(runtime.take_target().unwrap(), target);
        assert_eq!(runtime.view_current(), CaptureView { phase: "inactive", target_name: None });
        assert!(runtime.take_target().is_err());
        assert!(!runtime.is_current(id));
    }

    #[test]
    fn cancel_clears_the_target_and_ignores_later_probes() {
        let runtime = CaptureRuntime::new();
        let id = runtime.arm().unwrap();
        let target = TrackedTarget { window: WindowInstance { hwnd: 7, pid: 8 }, name: "Demo".into() };
        runtime.update_target(id, Some(target));
        assert!(runtime.cancel_active());
        assert!(!runtime.cancel_active());
        assert!(runtime.update_target(id, None).is_none());
        assert!(!runtime.show_if_current(id, WindowInstance { hwnd: 7, pid: 8 }, || true));
    }
}
