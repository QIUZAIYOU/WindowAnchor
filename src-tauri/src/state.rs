use crate::activity::{ActivityEvent, MAX_EVENTS};
use crate::capture::CaptureRuntime;
use crate::model::Config;
use crate::store;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

pub struct RuntimeState {
    pub config: Config,
    pub paused: bool,
    /// Shown once after loading a damaged config. It is not written back to disk.
    pub warning: Option<String>,
    pub autostart_error: Option<String>,
    pub started_at_ms: u64,
}

pub struct Shared {
    pub inner: Mutex<RuntimeState>,
    pub activity: Mutex<Vec<ActivityEvent>>,
    app: OnceLock<AppHandle>,
    pub exiting: AtomicBool,
    pub capture: CaptureRuntime,
}

impl Shared {
    pub fn new(config: Config, warning: Option<String>, activity: Vec<ActivityEvent>) -> Self {
        Self {
            inner: Mutex::new(RuntimeState { config, paused: false, warning, autostart_error: None, started_at_ms: now_ms() }),
            activity: Mutex::new(activity),
            app: OnceLock::new(),
            exiting: AtomicBool::new(false),
            capture: CaptureRuntime::new(),
        }
    }

    pub fn attach(&self, app: AppHandle) {
        let _ = self.app.set(app);
    }

    /// Tell the UI to fetch a fresh snapshot. Safe to call from the watcher thread.
    pub fn notify_changed(&self) {
        if let Some(app) = self.app.get() {
            let _ = app.emit("state-changed", ());
        }
    }

    pub fn emit_update(&self, state: &impl serde::Serialize) {
        if let Some(app) = self.app.get() {
            let _ = app.emit("update-state", state);
        }
    }

    pub fn record_event(&self, event: ActivityEvent) {
        let Ok(mut events) = self.activity.lock() else { return };
        events.push(event);
        if events.len() > MAX_EVENTS {
            let drop = events.len() - MAX_EVENTS;
            events.drain(0..drop);
        }
        if let Err(error) = store::save_activity(&events) {
            store::log_line(&format!("activity write failed: {error}"));
        }
        drop(events);
        self.notify_changed();
    }

    pub fn dismiss_warning(&self) {
        if let Ok(mut state) = self.inner.lock() {
            state.warning = None;
        }
        self.notify_changed();
    }

    pub fn set_autostart_error(&self, error: Option<String>) {
        if let Ok(mut state) = self.inner.lock() { state.autostart_error = error; }
    }

    /// True when at least one enabled WeChat mini-program rule has the ad-skip switch on. Read on
    /// every poll, so turning the last switch off stops the watcher immediately.
    pub fn any_rule_skips_ads(&self) -> bool {
        self.inner.lock().map(|s| s.config.rules.iter().any(|r| r.enabled && r.skip_ads && crate::program::category(&r.exe).is_some())).unwrap_or(false)
    }

    /// Whether the rule for this executable wants ads skipped, including its enabled state.
    pub fn rule_skips_ads(&self, exe: &str) -> bool {
        let exe = crate::model::exe_key(exe);
        self.inner.lock().map(|s| s.config.rules.iter().any(|r| r.exe == exe && r.enabled && r.skip_ads && crate::program::category(&r.exe).is_some())).unwrap_or(false)
    }

    pub fn is_paused(&self) -> bool {
        self.inner.lock().map(|s| s.paused).unwrap_or(false)
    }

    pub fn is_exiting(&self) -> bool {
        self.exiting.load(Ordering::SeqCst)
    }
}
