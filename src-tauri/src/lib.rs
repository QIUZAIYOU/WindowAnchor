pub mod activity;
pub mod adskip;
pub mod arrangement;
pub mod autostart;
pub mod capture;
pub mod commands;
pub mod elevation;
pub mod model;
pub mod platform;
pub mod program;
pub mod state;
pub mod store;
pub mod tray;
pub mod updater;
pub mod watcher;

use state::Shared;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::{Manager, WindowEvent};

pub fn run() {
    store::install_panic_logger();
    let pid = std::process::id();
    let background = std::env::args().any(|arg| arg.eq_ignore_ascii_case("--background"));
    store::log_line(&format!("launch attempt: WindowAnchor {} pid={pid} background={background} elevated={}", env!("CARGO_PKG_VERSION"), elevation::current_process_is_elevated()));
    // A medium-integrity starter only asks Windows for the elevated copy. Every exit below is logged
    // with the PID so a UAC decline or failed handoff cannot look like a running app disappearing.
    match elevation::ensure_elevated() {
        elevation::Elevation::Elevated => {}
        elevation::Elevation::Handoff => {
            store::log_line(&format!("elevation requested: pid={pid} result=handoff"));
            return;
        }
        elevation::Elevation::Failed(code) => {
            store::log_line(&format!("launch failed: pid={pid} stage=elevation code={code}"));
            if !background { elevation::report_launch_failure(code); }
            return;
        }
    }
    store::prepare_storage();
    if let Some(previous) = store::previous_session_without_end() {
        if !elevation::process_is_alive(&previous) {
            store::log_line(&format!("previous session pid={previous} ended without a recorded session end"));
        }
    }
    platform::enable_per_monitor_dpi_awareness();
    let loaded = store::load();
    let activity = store::load_activity();
    let shared = Arc::new(Shared::new(loaded.config, loaded.warning, activity));
    match crate::autostart::reconcile() {
        Ok(Some(target)) => {
            store::log_line(&format!("autostart repaired to installed executable: {}", target.display()));
            shared.set_autostart_error(None);
        }
        Ok(None) => shared.set_autostart_error(None),
        Err(error) => {
            store::log_line(&format!("autostart repair failed: {error}"));
            shared.set_autostart_error(Some(error));
        }
    }
    let builder_shared = shared.clone();
    let close_shared = shared.clone();

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            let background = args.iter().any(|arg| arg.eq_ignore_ascii_case("--background"));
            crate::store::log_line(&format!("second launch handed to running instance pid={} background={background}", std::process::id()));
            if !args.iter().any(|arg| arg.eq_ignore_ascii_case("--background")) {
                tray::show_main(app);
            }
        }))
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(shared.clone())
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::recheck_displays,
            commands::list_open_programs,
            commands::get_program_icons,
            commands::create_rule,
            commands::replace_rule,
            commands::update_rule,
            commands::apply_rule_now,
            commands::get_target_status,
            commands::get_running_programs,
            commands::save_rule_from_status,
            commands::set_rule_enabled,
            commands::delete_rule,
            commands::begin_capture,
            commands::cancel_capture,
            commands::record_active_target,
            commands::set_paused,
            commands::set_autostart,
            commands::set_theme,
            commands::set_apply_rules_on_startup,
            commands::set_close_to_tray,
            commands::set_auto_check_updates,
            commands::set_auto_download_updates,
            commands::set_show_update_notification,
            commands::set_show_release_notes_after_update,
            commands::take_pending_release_notes,
            commands::set_rule_skip_ads,
            commands::dismiss_warning,
            commands::open_storage_folder,
            commands::open_log_file,
            commands::copy_path,
            commands::choose_storage_folder,
            commands::migrate_storage_folder,
            updater::get_update_state,
            updater::check_for_update,
            updater::refresh_update,
            updater::install_update,
        ])
        .setup(move |app| {
            // The single-instance plugin exits a second process before setup, so only the real
            // service session gets a `starting pid=` line for the next-launch exit check.
            store::log_line(&format!("WindowAnchor {} starting pid={pid}", env!("CARGO_PKG_VERSION")));
            let handle = app.handle().clone();
            app.manage(updater::UpdateRuntime::new(&app.package_info().version.to_string()));
            builder_shared.attach(handle.clone());
            if let Err(error) = capture::ensure_overlay(&handle) { store::log_line(&error); }
            let tray_state = tray::build(app, builder_shared.clone())?;
            app.manage(tray_state);
            watcher::spawn(builder_shared.clone());
            adskip::spawn(builder_shared.clone());
            if let Some(window) = app.get_webview_window("main") {
                if !background {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            Ok(())
        })
        .on_window_event(move |window, event| {
            if window.label() != "main" {
                return;
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                capture::cancel(window.app_handle(), &close_shared);
                if close_shared.is_exiting() {
                    return;
                }
                let keep_in_tray = close_shared.inner.lock().map(|state| state.config.settings.close_to_tray).unwrap_or(true);
                if keep_in_tray {
                    api.prevent_close();
                    let _ = window.hide();
                } else {
                    close_shared.exiting.store(true, Ordering::SeqCst);
                    crate::store::log_line(&format!("application exited from the close button; session ended reason=close_button pid={pid}"));
                    window.app_handle().exit(0);
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("WindowAnchor could not start");

    app.run(|_handle, _event| {});
}
