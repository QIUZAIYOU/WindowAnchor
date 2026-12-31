// WindowAnchor is a tray/desktop program. Never attach or open a console.
#![windows_subsystem = "windows"]

mod activity;
mod adskip;
mod app;
mod arrangement;
mod autostart;
mod capture;
mod commands;
mod dialogs;
mod elevation;
mod overlay;
mod page_activity;
mod page_displays;
mod page_rules;
mod page_settings;
mod platform;
mod program;
mod state;
mod store;
mod theme;
mod ui_helpers;
mod updater;
mod watcher;

use app::App;
use cpui::{Bitmap, Locale, Options};
use cpui_desktop::{Acquired, SingleInstance};
use model::ThemePreference;
use state::Shared;
use std::sync::Arc;

mod model;

fn main() -> Result<(), cpui::Error> {
    store::install_panic_logger();
    let pid = std::process::id();
    let background = std::env::args().any(|arg| arg.eq_ignore_ascii_case("--background"));
    let test_mode = std::env::var_os("WINDOWANCHOR_TEST_UI").is_some();
    store::log_line(&format!("launch attempt: WindowAnchor {} pid={pid} background={background} elevated={}", env!("CARGO_PKG_VERSION"), elevation::current_process_is_elevated()));
    if !test_mode { match elevation::ensure_elevated() {
        elevation::Elevation::Elevated => {}
        elevation::Elevation::Handoff => {
            store::log_line(&format!("elevation requested: pid={pid} result=handoff"));
            return Ok(());
        }
        elevation::Elevation::Failed(code) => {
            store::log_line(&format!("launch failed: pid={pid} stage=elevation code={code}"));
            if !background { elevation::report_launch_failure(code); }
            return Ok(());
        }
    } }
    store::prepare_storage();
    if let Some(previous) = store::previous_session_without_end() {
        if !elevation::process_is_alive(&previous) {
            store::log_line(&format!("previous session pid={previous} ended without a recorded session end"));
        }
    }
    platform::enable_per_monitor_dpi_awareness();
    let instance_id = if test_mode { "com.windowanchor.app.devtest" } else { "com.windowanchor.app" };
    let instance = match SingleInstance::acquire(instance_id) {
        Ok(Acquired::Held(instance)) => Some(instance),
        Ok(Acquired::Forwarded) => {
            store::log_line(&format!("second launch forwarded to running instance pid={pid} background={background}"));
            return Ok(());
        }
        Err(error) => {
            store::log_line(&format!("single instance unavailable, continuing: {error}"));
            None
        }
    };
    let loaded = store::load();
    let activity = store::load_activity();
    let shared = Arc::new(Shared::new(loaded.config, loaded.warning, activity));
    if !test_mode { match autostart::reconcile() {
        Ok(Some(target)) => {
            store::log_line(&format!("autostart repaired to installed executable: {}", target.display()));
            shared.set_autostart_error(None);
        }
        Ok(None) => shared.set_autostart_error(None),
        Err(error) => {
            store::log_line(&format!("autostart repair failed: {error}"));
            shared.set_autostart_error(Some(error));
        }
    } }
    if !test_mode {
        watcher::spawn(shared.clone());
        adskip::spawn(shared.clone());
    }
    let theme_pref = shared.inner.lock().map(|s| s.config.settings.theme).unwrap_or_default();
    let theme_name = match theme_pref { ThemePreference::Light => "light", ThemePreference::Dark => "dark", ThemePreference::System => "system" };
    let mut options = Options::new("WindowAnchor")
        .size(1280.0, 820.0)
        .min_size(1100.0, 700.0)
        .centered()
        .decorations(false)
        .locale(Locale::zh_cn())
        .themes(theme::light(), theme::dark())
        .appearance(theme::appearance(theme_name))
        .app_id("com.windowanchor.app");
    if background { options = options.visible(false); }
    if let Ok(icon) = Bitmap::from_png(include_bytes!("../assets/icon-128.png")) { options = options.icon(icon); }
    cpui::run(options, App::new(shared, instance))
}
