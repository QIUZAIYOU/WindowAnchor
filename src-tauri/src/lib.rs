pub mod activity;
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
    // Keep the app a normal desktop process launched directly by Windows; the child inherits the
    // original --background mode and runs the UI and watcher with the elevated token.
    if !elevation::ensure_elevated() { return; }
    store::prepare_storage();
    platform::enable_per_monitor_dpi_awareness();
    let loaded = store::load();
    let activity = store::load_activity();
    let shared = Arc::new(Shared::new(loaded.config, loaded.warning, activity));
    store::log_line(&format!("WindowAnchor {} starting", env!("CARGO_PKG_VERSION")));
    let background = std::env::args().any(|arg| arg.eq_ignore_ascii_case("--background"));
    let builder_shared = shared.clone();
    let close_shared = shared.clone();

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if !args.iter().any(|arg| arg.eq_ignore_ascii_case("--background")) {
                tray::show_main(app);
            }
        }))
        .plugin(tauri_plugin_clipboard_manager::init())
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
            commands::set_close_to_tray,
            commands::set_auto_check_updates,
            commands::dismiss_warning,
            commands::open_storage_folder,
            commands::open_log_file,
            commands::copy_path,
            commands::choose_storage_folder,
            commands::migrate_storage_folder,
            updater::get_update_state,
            updater::check_for_update,
            updater::install_update,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            app.manage(updater::UpdateRuntime::new(&app.package_info().version.to_string()));
            builder_shared.attach(handle.clone());
            if let Err(error) = capture::ensure_overlay(&handle) { store::log_line(&error); }
            let tray_state = tray::build(app, builder_shared.clone())?;
            app.manage(tray_state);
            watcher::spawn(builder_shared.clone());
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
                    crate::store::log_line("application exited from the close button");
                    window.app_handle().exit(0);
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("WindowAnchor could not start");

    app.run(|_handle, _event| {});
}
