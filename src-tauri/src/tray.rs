use crate::commands;
use crate::state::Shared;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{App, AppHandle, Manager, Wry};

pub struct TrayState {
    pub pause_item: CheckMenuItem<Wry>,
}

pub fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

pub fn sync_tray(app: &AppHandle, state: &TrayState, paused: bool) {
    let _ = state.pause_item.set_checked(paused);
    let _ = state.pause_item.set_text(if paused { "继续监听" } else { "暂停监听" });
    if let Some(tray) = app.tray_by_id("main-tray") {
        let _ = tray.set_tooltip(Some(if paused { "WindowAnchor · 已暂停监听" } else { "WindowAnchor · 正在监听" }));
    }
}

fn quit(app: &AppHandle) {
    if let Some(shared) = app.try_state::<Arc<Shared>>() {
        shared.exiting.store(true, Ordering::SeqCst);
    }
    crate::store::log_line(&format!("application exited by user; session ended reason=tray_quit pid={}", std::process::id()));
    app.exit(0);
}

pub fn build(app: &App, shared: Arc<Shared>) -> Result<TrayState, String> {
    let open = MenuItem::with_id(app, "open", "打开 WindowAnchor", true, None::<&str>).map_err(|e| e.to_string())?;
    let pause = CheckMenuItem::with_id(app, "pause", "暂停监听", true, false, None::<&str>).map_err(|e| e.to_string())?;
    let separator = PredefinedMenuItem::separator(app).map_err(|e| e.to_string())?;
    let quit_item = MenuItem::with_id(app, "quit", "退出 WindowAnchor", true, None::<&str>).map_err(|e| e.to_string())?;
    let menu = Menu::with_items(app, &[&open, &pause, &separator, &quit_item]).map_err(|e| e.to_string())?;
    let icon = app.default_window_icon().cloned().ok_or_else(|| "缺少托盘图标".to_string())?;
    let _ = shared;
    TrayIconBuilder::with_id("main-tray")
        .icon(icon)
        .tooltip("WindowAnchor · 正在监听")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            let id = event.id().as_ref();
            match id {
                "open" => show_main(app),
                "pause" => {
                    let shared = app.state::<Arc<Shared>>();
                    let tray = app.state::<TrayState>();
                    commands::pause_internal(app, shared.inner(), tray.inner(), None);
                }
                "quit" => quit(app),
                _ => {}
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_main(tray.app_handle());
            }
        })
        .build(app)
        .map_err(|e| format!("托盘图标没有创建成功：{e}"))?;
    Ok(TrayState { pause_item: pause })
}
