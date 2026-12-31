//! The floating capture button that follows the target window while recording.
use crate::state::{CaptureOutcome, Shared};
use crate::ui_helpers as h;
use cpui::{Color, IconName, Style, Ui, Window};
use std::sync::Arc;
use std::time::Duration;

pub fn overlay_window() -> Window { Window::named("capture-overlay") }

pub fn overlay_ui(ui: &mut Ui<'_>, shared: &Arc<Shared>) {
    let view = shared.capture.view_current();
    if view.phase == "inactive" {
        ui.close_window();
        return;
    }
    // Keep the button anchored to the target window's bottom-right corner at its own DPI.
    if let Some(window) = shared.capture.target_window() {
        if let Some(geometry) = crate::platform::capture_overlay_geometry(window.hwnd) {
            let (x, y, _w, _h) = crate::capture::overlay_rect(geometry);
            let scale = (geometry.dpi.max(1) as f32) / 96.0;
            ui.set_window_position(x as f32 / scale, y as f32 / scale);
        }
    }
    ui.column().fill().px(12.0).py(12.0).items_end().justify_end().children(|ui| {
        let bg = Color::hex(0x102B24);
        let hover = Color::hex(0x173D33);
        let style = Style::row().h(40.0).min_w(128.0).px(14.0).gap(7.0).rounded(12.0).bg(bg)
            .border(1.0, Color::hex(0x2C5548)).items_center().justify_center()
            .shadow(14.0, 2.0, Color::hex(0x000000).alpha(0.35));
        let (_, resp) = ui.container(style).hover(move |s| s.bg(hover)).children_with_response(|ui| {
            let _ = ui.icon(IconName::Mouse).size(16.0).text_color(h::lime());
            ui.text("记录窗口").text_size(13.0).font_semibold().text_color(Color::hex(0xF2FAF6));
        });
        if resp.clicked() {
            let result = crate::commands::record_active_target(shared);
            if let Ok(mut slot) = shared.capture_outcome.lock() {
                *slot = Some(CaptureOutcome { ok: result.ok, rule: result.rule, error: result.error });
            }
            shared.notify_changed();
            ui.close_window();
        }
    });
    ui.request_repaint_after(Duration::from_millis(120));
}
