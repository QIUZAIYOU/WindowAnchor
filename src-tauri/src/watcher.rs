use crate::activity::{ActivityEvent, Outcome};
use crate::model::{compute_placement, exe_key, Rule};
use crate::platform::{self, WindowInstance};
use crate::state::{now_ms, Shared};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const SWEEP: Duration = Duration::from_secs(2);
const SETTLE_TICK: Duration = Duration::from_millis(120);
const SETTLE_LIMIT: Duration = Duration::from_millis(1200);

static MANUAL_TX: OnceLock<Mutex<mpsc::Sender<ManualRequest>>> = OnceLock::new();

struct ManualRequest { exe: String, reply: mpsc::Sender<Result<ApplyReport, String>> }

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ApplyResult { Placed, Adapted, Degraded, Unchanged }

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApplyReport { pub outcome: ApplyResult, pub message: String, pub restored: bool, pub reminimized: bool }

pub fn spawn(shared: Arc<Shared>) {
    let (tx, rx) = mpsc::channel();
    let _ = MANUAL_TX.set(Mutex::new(tx));
    let _ = thread::Builder::new().name("window-watcher".into()).spawn(move || run(shared, rx));
}

/// Ask the watcher thread to apply the saved rule once. Sharing its queue with automatic placement
/// keeps every Win32 write on one thread and lets the tracker claim the chosen window first.
pub fn apply_rule_now(exe: &str) -> Result<ApplyReport, String> {
    let sender = MANUAL_TX.get().ok_or_else(|| "监听尚未准备好，请稍后再试。".to_string())?
        .lock().map_err(|_| "监听暂时不可用，请稍后再试。".to_string())?
        .clone();
    let (reply, response) = mpsc::channel();
    sender.send(ManualRequest { exe: exe_key(exe), reply }).map_err(|_| "监听线程已停止，请重新打开 WindowAnchor。".to_string())?;
    platform::window_event_signal().wake();
    response.recv_timeout(Duration::from_secs(30)).map_err(|_| "等待窗口应用结果超时，请重试。".to_string())?
}

#[derive(Clone, Debug)]
struct Observed { id: WindowInstance, exe: String }

#[derive(Clone, Debug, PartialEq, Eq)]
struct Candidate { id: WindowInstance, exe: String }

/// Pure lifetime tracking. A window is evaluated only when its first visible main window is new to
/// this executable's session. Hiding, minimizing or restoring a known window never makes it new.
#[derive(Default)]
struct Tracker {
    seen: HashSet<WindowInstance>,
    live: HashMap<String, HashSet<WindowInstance>>,
}

impl Tracker {
    fn new(initial: Vec<WindowInstance>) -> Self {
        Self { seen: initial.into_iter().collect(), live: HashMap::new() }
    }

    fn add_live(&mut self, id: WindowInstance, exe: String) {
        self.live.entry(exe).or_default().insert(id);
    }

    fn prime(&mut self, active: Vec<Observed>) {
        for item in active {
            self.seen.insert(item.id);
            self.add_live(item.id, item.exe);
        }
    }

    /// An explicit apply owns this window. Registering it as seen and live prevents the next
    /// observation from treating it as a fresh automatic candidate or starting a session twice.
    fn claim_manual(&mut self, id: WindowInstance, exe: String) {
        self.seen.insert(id);
        self.add_live(id, exe);
    }

    fn tracked_ids(&self) -> Vec<WindowInstance> {
        self.seen.iter().copied().collect()
    }

    fn observe(&mut self, active: Vec<Observed>, alive: &HashSet<WindowInstance>) -> Vec<Candidate> {
        self.seen.retain(|id| alive.contains(id));
        for set in self.live.values_mut() { set.retain(|id| alive.contains(id)); }
        self.live.retain(|_, set| !set.is_empty());
        let mut candidates = Vec::new();
        for item in active {
            if !alive.contains(&item.id) { continue; }
            if self.seen.contains(&item.id) {
                // A window that existed at baseline but was hidden can become visible later. It joins
                // the live session so it is not handled, and neither is a second window of that app.
                if !self.live.get(&item.exe).map(|set| set.contains(&item.id)).unwrap_or(false) {
                    self.add_live(item.id, item.exe);
                }
                continue;
            }
            self.seen.insert(item.id);
            let starts_session = self.live.get(&item.exe).map(|set| set.is_empty()).unwrap_or(true);
            self.add_live(item.id, item.exe.clone());
            if starts_session { candidates.push(Candidate { id: item.id, exe: item.exe }); }
        }
        candidates
    }
}

fn observed_active(cache: &mut HashMap<WindowInstance, String>) -> Vec<Observed> {
    let mut list = Vec::new();
    for id in platform::open_app_windows() {
        if !cache.contains_key(&id) {
            if let Some(exe) = platform::exe_path_of_pid(id.pid) { cache.insert(id, exe); }
        }
        if let Some(exe) = cache.get(&id) { list.push(Observed { id, exe: exe.clone() }); }
    }
    list
}

fn build_baseline(cache: &mut HashMap<WindowInstance, String>) -> Tracker {
    cache.clear();
    let mut tracker = Tracker::new(platform::top_level_windows());
    let active = observed_active(cache);
    tracker.prime(active);
    tracker
}

fn run(shared: Arc<Shared>, manual: mpsc::Receiver<ManualRequest>) {
    let signal = platform::window_event_signal();
    let _event_hook = platform::start_window_event_hook();
    let mut tracker: Option<Tracker> = None;
    let mut exe_cache: HashMap<WindowInstance, String> = HashMap::new();
    loop {
        // Manual requests are handled even while paused and before observing new windows, so a
        // just-opened target can be claimed without the automatic path also applying to it.
        for request in manual.try_iter() {
            let result = fulfill_manual(&request.exe, tracker.as_mut(), &shared);
            let _ = request.reply.send(result);
        }
        if shared.inner.lock().map(|s| s.paused).unwrap_or(false) {
            tracker = None;
            exe_cache.clear();
            signal.wait(Duration::from_millis(500));
            continue;
        }
        if tracker.is_none() {
            tracker = Some(build_baseline(&mut exe_cache));
        }
        // Window events and manual requests wake this immediately; the timed sweep covers a missed hook.
        signal.wait(SWEEP);
        if shared.inner.lock().map(|s| s.paused).unwrap_or(false) { tracker = None; continue; }
        let Some(state) = tracker.as_mut() else { continue };
        let active = observed_active(&mut exe_cache);
        let alive: HashSet<WindowInstance> = state.tracked_ids().into_iter().chain(active.iter().map(|o| o.id))
            .filter(platform::same_window_alive).collect();
        exe_cache.retain(|id, _| alive.contains(id));
        for candidate in state.observe(active, &alive) {
            let rule = shared.inner.lock().ok().and_then(|s| {
                s.config.rules.iter().find(|r| r.enabled && r.exe == candidate.exe).cloned()
            });
            if let Some(rule) = rule { handle_candidate(candidate.id.hwnd, &rule, &shared); }
        }
    }
}

fn fulfill_manual(exe: &str, tracker: Option<&mut Tracker>, shared: &Shared) -> Result<ApplyReport, String> {
    let rule = shared.inner.lock().map_err(|_| "程序状态暂时不可用，请重试。".to_string())?
        .config.rules.iter().find(|r| r.exe == exe).cloned()
        .ok_or_else(|| "这条规则已经不在列表里，请刷新后重试。".to_string())?;
    let target = select_manual_target(exe)?;
    if let Some(tracker) = tracker { tracker.claim_manual(target, exe.to_string()); }
    if !platform::same_window_alive(&target) {
        return Err("目标窗口在应用前已经关闭或隐藏，没有进行调整。".into());
    }
    match apply_window_once(target.hwnd, &rule, shared, true) {
        Err(message) => { record_failure(&rule, &message, shared); Err(message) }
        Ok(Some(report)) => Ok(report),
        Ok(None) => Err("目标窗口在应用前已经关闭或隐藏，没有进行调整。".into()),
    }
}

/// Explicit Apply prefers a visible target (foreground first). If only minimized main windows exist,
/// it takes the first one in Z order; showing status or automatic capture never does this.
struct ManualCandidate { id: WindowInstance, exe: String, minimized: bool, eligible: bool }

fn choose_manual_target(exe: &str, foreground: isize, candidates: Vec<ManualCandidate>) -> Result<WindowInstance, String> {
    let mut first_visible = None;
    let mut first_minimized = None;
    for candidate in candidates {
        if candidate.exe != exe { continue; }
        if candidate.minimized {
            if first_minimized.is_none() { first_minimized = Some(candidate.id); }
            continue;
        }
        if !candidate.eligible { continue; }
        if candidate.id.hwnd == foreground { return Ok(candidate.id); }
        if first_visible.is_none() { first_visible = Some(candidate.id); }
    }
    if let Some(id) = first_visible.or(first_minimized) { return Ok(id); }
    let name = exe.rsplit('\\').next().unwrap_or(exe);
    Err(format!("没有找到 {name} 已打开的主窗口。请先启动程序，再点“立即应用”。"))
}

fn select_manual_target(exe: &str) -> Result<WindowInstance, String> {
    let candidates = platform::open_app_windows().into_iter().filter_map(|id| {
        let path = platform::exe_path_of_pid(id.pid)?;
        Some(ManualCandidate { id, exe: exe_key(&path), minimized: platform::is_minimized(id.hwnd), eligible: platform::is_app_window(id.hwnd) })
    }).collect();
    choose_manual_target(exe, platform::foreground_window(), candidates)
}

fn handle_candidate(hwnd: isize, rule: &Rule, shared: &Shared) {
    if let Err(message) = position_candidate(hwnd, rule, shared) {
        record_failure(rule, &message, shared);
    }
}

fn record_failure(rule: &Rule, message: &str, shared: &Shared) {
    crate::store::log_line(&format!("{} -> failed: {message}", rule.exe));
    shared.record_event(ActivityEvent::new(now_ms(), &rule.exe, &rule.name, Outcome::Failed, None, None, None, message.to_string()));
}

fn position_candidate(hwnd: isize, rule: &Rule, shared: &Shared) -> Result<Option<ApplyReport>, String> {
    // Only a newly opened window waits briefly for its own startup layout to settle. Known windows
    // never enter this path, so restoring or moving them costs no waits and no Win32 writes.
    let settle_started = Instant::now();
    let mut previous_rect = None;
    let mut stable_ticks = 0u8;
    loop {
        if !platform::is_app_window(hwnd) {
            crate::store::log_line(&format!("{} -> abandoned before placement: hidden, minimized or closed", rule.exe));
            return Ok(None);
        }
        let Some(rect) = platform::window_rect(hwnd) else { return Ok(None) };
        if previous_rect == Some(rect) { stable_ticks += 1; } else { previous_rect = Some(rect); stable_ticks = 0; }
        if stable_ticks >= 2 || settle_started.elapsed() >= SETTLE_LIMIT { break; }
        thread::sleep(SETTLE_TICK);
    }

    // If the user minimized or closed it while startup settled, do not bring it back.
    apply_window_once(hwnd, rule, shared, false)
}

/// Apply a saved rule to one existing window at most once. The same state-aware decision serves
/// automatic starts and explicit requests; verification never writes and nothing is retried.
fn apply_window_once(hwnd: isize, rule: &Rule, shared: &Shared, restore_minimized: bool) -> Result<Option<ApplyReport>, String> {
    let available = platform::is_app_window(hwnd) || (restore_minimized && platform::is_minimized(hwnd));
    if !available {
        crate::store::log_line(&format!("{} -> abandoned before placement: window is no longer available", rule.exe));
        return Ok(None);
    }
    let monitors = platform::enumerate_monitors();
    let Some(placement) = compute_placement(rule, &monitors) else {
        return Err("当前没有可用的显示器，或规则里的窗口大小无效".into());
    };
    let was_minimized = restore_minimized && platform::is_minimized(hwnd);
    let written = if restore_minimized { platform::restore_and_apply_placement(hwnd, &placement) } else { platform::apply_placement(hwnd, &placement) };
    match written {
        Ok(platform::ApplyOutcome::Unchanged) if was_minimized => {
            if !platform::is_minimized(hwnd) { return Err("窗口的位置已经符合规则，但没有保持最小化".into()); }
            crate::store::log_line(&format!("{} -> minimized restore placement already matches; left untouched and minimized", rule.exe));
            Ok(Some(ApplyReport { outcome: ApplyResult::Unchanged, message: "窗口的还原位置已符合规则，保持最小化".into(), restored: false, reminimized: true }))
        }
        Ok(platform::ApplyOutcome::Unchanged) => {
            if !platform::is_app_window(hwnd) { return Ok(None); }
            crate::store::log_line(&format!("{} -> already matches; left untouched", rule.exe));
            Ok(Some(ApplyReport { outcome: ApplyResult::Unchanged, message: "窗口已经符合规则，无需移动".into(), restored: false, reminimized: false }))
        }
        Ok(platform::ApplyOutcome::Changed) => {
            thread::sleep(Duration::from_millis(220));
            if was_minimized {
                // The window never left the minimized state. Verify the stored restore geometry and
                // whether Windows will restore it ordinary or maximized instead of flashing it first.
                if !platform::minimized_placement_matches(hwnd, &placement) {
                    return Err("应用保存了窗口位置，但核对时窗口已不保持最小化或还原状态不符".into());
                }
            } else if !platform::placement_matches(hwnd, &placement) {
                return Err("应用保留了自己的位置或大小，未再次干预".into());
            }
            let (result, outcome, how) = if placement.fallback_to_primary {
                (ApplyResult::Degraded, Outcome::Degraded, "目标显示器未连接，已放到主屏并收进工作区")
            } else if placement.adapted {
                (ApplyResult::Adapted, Outcome::Adapted, "显示器布局已变化，已换算并收进工作区")
            } else if placement.maximized {
                (ApplyResult::Placed, Outcome::Placed, "已放到目标显示器并最大化")
            } else {
                (ApplyResult::Placed, Outcome::Placed, "已放到目标显示器和原大小")
            };
            let message = if was_minimized {
                let action = if placement.fallback_to_primary {
                    "目标显示器未连接，已按主屏工作区保存还原位置，窗口保持最小化"
                } else if placement.adapted {
                    "显示器布局已变化，已换算并收进工作区，窗口保持最小化"
                } else if placement.maximized {
                    "已按最大化规则更新还原位置，窗口保持最小化"
                } else {
                    "已按规则更新还原位置和大小，窗口保持最小化"
                };
                format!("{action}：{}", placement.target.label)
            } else {
                format!("{how}：{}", placement.target.label)
            };
            crate::store::log_line(&format!("{} -> {} [{}x{} @ {},{}]", rule.exe, message, placement.normal.width(), placement.normal.height(), placement.normal.left, placement.normal.top));
            let event = ActivityEvent::new(now_ms(), &rule.exe, &rule.name, outcome, Some(placement.target.label.clone()), Some(placement.normal.width()), Some(placement.normal.height()), message.clone());
            shared.record_event(event);
            Ok(Some(ApplyReport { outcome: result, message, restored: false, reminimized: was_minimized }))
        }
        Err(reason) => Err(format!("未能应用：{reason}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(hwnd: isize, pid: u32) -> WindowInstance { WindowInstance { hwnd, pid } }
    fn seen(id: WindowInstance, exe: &str) -> Observed { Observed { id, exe: exe.into() } }
    fn alive(ids: &[WindowInstance]) -> HashSet<WindowInstance> { ids.iter().copied().collect() }

    #[test]
    fn existing_windows_are_baseline_and_are_never_candidates() {
        let note = id(10, 100); let browser = id(20, 200);
        let mut t = Tracker::new(vec![note, browser, id(30, 300)]);
        t.prime(vec![seen(note, "notepad.exe"), seen(browser, "browser.exe")]);
        let all = alive(&[note, browser, id(30, 300)]);
        assert!(t.observe(vec![seen(note, "notepad.exe"), seen(browser, "browser.exe")], &all).is_empty());
    }

    #[test]
    fn minimize_restore_move_or_uncloak_of_same_hwnd_is_never_new() {
        let note = id(10, 100);
        let mut t = Tracker::new(vec![note]); t.prime(vec![seen(note, "notepad.exe")]);
        // Hidden/minimized: not in active scan but still alive.
        assert!(t.observe(vec![], &alive(&[note])).is_empty());
        // Restored to the visible list with the same identity.
        assert!(t.observe(vec![seen(note, "notepad.exe")], &alive(&[note])).is_empty());
        assert!(t.observe(vec![seen(note, "notepad.exe")], &alive(&[note])).is_empty());
    }

    #[test]
    fn only_the_first_new_window_of_a_session_is_a_candidate() {
        let mut t = Tracker::new(vec![]);
        let first = id(100, 1); let second = id(101, 1);
        assert_eq!(t.observe(vec![seen(first, "browser.exe"), seen(second, "browser.exe")], &alive(&[first, second])), vec![Candidate { id: first, exe: "browser.exe".into() }]);
        assert!(t.observe(vec![seen(first, "browser.exe"), seen(second, "browser.exe")], &alive(&[first, second])).is_empty());
    }

    #[test]
    fn program_must_lose_all_windows_before_a_new_session_can_apply() {
        let first = id(200, 2); let second = id(201, 2); let reopened = id(202, 3);
        let mut t = Tracker::new(vec![]);
        assert_eq!(t.observe(vec![seen(first, "browser.exe")], &alive(&[first])).len(), 1);
        // A second window in the same running program is ignored.
        assert!(t.observe(vec![seen(first, "browser.exe"), seen(second, "browser.exe")], &alive(&[first, second])).is_empty());
        // Closing one of two still leaves the session active.
        assert!(t.observe(vec![seen(second, "browser.exe")], &alive(&[second])).is_empty());
        // All old windows are destroyed; even a different PID (or the same exe kept resident) starts fresh.
        assert!(t.observe(vec![], &alive(&[])).is_empty());
        assert_eq!(t.observe(vec![seen(reopened, "browser.exe")], &alive(&[reopened])), vec![Candidate { id: reopened, exe: "browser.exe".into() }]);
    }

    #[test]
    fn a_known_hidden_window_becoming_visible_suppresses_the_whole_session() {
        let hidden = id(300, 3); let extra = id(301, 3);
        let mut t = Tracker::new(vec![hidden]);
        assert!(t.observe(vec![seen(hidden, "notes.exe")], &alive(&[hidden])).is_empty());
        assert!(t.observe(vec![seen(hidden, "notes.exe"), seen(extra, "notes.exe")], &alive(&[hidden, extra])).is_empty());
    }

    #[test]
    fn destroyed_ids_are_removed_and_reused_handles_are_new_windows() {
        let old = id(400, 4); let replacement = id(400, 5);
        let mut t = Tracker::new(vec![]);
        assert_eq!(t.observe(vec![seen(old, "app.exe")], &alive(&[old])).len(), 1);
        assert!(t.observe(vec![], &alive(&[])).is_empty());
        assert!(t.tracked_ids().is_empty());
        assert_eq!(t.observe(vec![seen(replacement, "app.exe")], &alive(&[replacement])).len(), 1);
    }

    #[test]
    fn manual_claim_suppresses_the_first_auto_candidate_and_keeps_followups_ignored() {
        let first = id(600, 8); let second = id(601, 8);
        let mut t = Tracker::new(vec![]);
        // The explicit apply claims the freshly opened window before automatic observation.
        t.claim_manual(first, "notes.exe".into());
        assert!(t.observe(vec![seen(first, "notes.exe"), seen(second, "notes.exe")], &alive(&[first, second])).is_empty());
        // Hiding/restoring or moving the claimed window can never make it new again.
        assert!(t.observe(vec![seen(second, "notes.exe")], &alive(&[first, second])).is_empty());
        assert!(t.observe(vec![seen(first, "notes.exe")], &alive(&[first, second])).is_empty());
        // A genuinely new session after all windows are gone still works automatically.
        assert!(t.observe(vec![], &alive(&[])).is_empty());
        let reopened = id(602, 9);
        assert_eq!(t.observe(vec![seen(reopened, "notes.exe")], &alive(&[reopened])), vec![Candidate { id: reopened, exe: "notes.exe".into() }]);
    }

    struct TempData { dir: std::path::PathBuf, previous: Option<std::ffi::OsString> }
    impl TempData {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("window-anchor-watcher-test-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let previous = std::env::var_os("WINDOWANCHOR_DATA_DIR");
            std::env::set_var("WINDOWANCHOR_DATA_DIR", &dir);
            Self { dir, previous }
        }
    }
    impl Drop for TempData {
        fn drop(&mut self) {
            match self.previous.take() { Some(value) => std::env::set_var("WINDOWANCHOR_DATA_DIR", value), None => std::env::remove_var("WINDOWANCHOR_DATA_DIR") }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    struct TestWindow(isize);
    impl Drop for TestWindow { fn drop(&mut self) { unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(self.0 as _) }; } }
    fn create_test_window() -> TestWindow {
        use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, WS_OVERLAPPEDWINDOW, WS_VISIBLE};
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let title: Vec<u16> = "WindowAnchor immediate apply test\0".encode_utf16().collect();
        let hwnd = unsafe { CreateWindowExW(0, class.as_ptr(), title.as_ptr(), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 80, 80, 520, 360, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null()) };
        assert!(!hwnd.is_null());
        TestWindow(hwnd as isize)
    }
    fn sample_rule(m: &crate::model::Monitor) -> Rule {
        let w = 640.min(m.work.width() - 160).max(220);
        let h = 460.min(m.work.height() - 140).max(180);
        let window = crate::model::SavedWindow { x: 70, y: 45, w, h };
        Rule { exe: "c:\\apps\\manual-test.exe".into(), name: "manual-test.exe".into(), enabled: true, monitor: m.key(), layout: m.layout(), window, state: crate::model::WindowState::Normal, recorded: None, recorded_at_ms: 1_700_000_000_000 }
    }

    #[test]
    fn one_off_apply_changes_state_once_then_leaves_a_matching_window_untouched() {
        use crate::model::WindowState;
        let _data = TempData::new("manual-once");
        platform::enable_per_monitor_dpi_awareness();
        let monitors = platform::enumerate_monitors();
        let m = monitors.iter().find(|m| m.primary).or_else(|| monitors.first()).expect("test display").clone();
        assert!(m.work.width() >= 400 && m.work.height() >= 300);
        let window = create_test_window();
        let mut rule = sample_rule(&m);
        let shared = Shared::new(crate::model::Config::default(), None, vec![]);
        let first = apply_window_once(window.0, &rule, &shared, false).unwrap().unwrap();
        assert_eq!(first.outcome, ApplyResult::Placed);
        assert!(!first.restored && !first.reminimized);
        assert!(platform::placement_matches(window.0, &compute_placement(&rule, &monitors).unwrap()));
        assert_eq!(shared.activity.lock().unwrap().len(), 1);
        let again = apply_window_once(window.0, &rule, &shared, false).unwrap().unwrap();
        assert_eq!(again.outcome, ApplyResult::Unchanged);
        assert_eq!(shared.activity.lock().unwrap().len(), 1);
        rule.state = WindowState::Maximized;
        let maximized = apply_window_once(window.0, &rule, &shared, false).unwrap().unwrap();
        assert_eq!(maximized.outcome, ApplyResult::Placed);
        assert!(platform::is_zoomed(window.0));
        assert_eq!(shared.activity.lock().unwrap().len(), 2);
        assert_eq!(apply_window_once(window.0, &rule, &shared, false).unwrap().unwrap().outcome, ApplyResult::Unchanged);
        assert_eq!(shared.activity.lock().unwrap().len(), 2);
        rule.state = WindowState::Normal;
        assert_eq!(apply_window_once(window.0, &rule, &shared, false).unwrap().unwrap().outcome, ApplyResult::Placed);
        assert!(!platform::is_zoomed(window.0));
        assert_eq!(shared.activity.lock().unwrap().len(), 3);
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(window.0 as _, windows_sys::Win32::UI::WindowsAndMessaging::SW_MINIMIZE); }
        assert!(platform::is_minimized(window.0));
        assert!(apply_window_once(window.0, &rule, &shared, false).unwrap().is_none(), "automatic capture never restores a minimized window");
        assert!(platform::is_minimized(window.0));
        assert_eq!(shared.activity.lock().unwrap().len(), 3);

        // Explicit apply while already at the target stays minimized and writes no event.
        let already_min = apply_window_once(window.0, &rule, &shared, true).unwrap().unwrap();
        assert_eq!(already_min.outcome, ApplyResult::Unchanged);
        assert!(!already_min.restored && already_min.reminimized);
        assert!(platform::is_minimized(window.0), "an already matching minimized window is left minimized");
        assert_eq!(shared.activity.lock().unwrap().len(), 3);

        // A minimized window with an outdated position gets its stored restore geometry updated in place.
        rule.window.x += 40; rule.window.y += 20;
        let moved_placement = compute_placement(&rule, &monitors).unwrap();
        let moved = apply_window_once(window.0, &rule, &shared, true).unwrap().unwrap();
        assert_eq!(moved.outcome, ApplyResult::Placed);
        assert!(!moved.restored && moved.reminimized);
        assert!(platform::is_minimized(window.0), "manual apply never unveils an intermediate window");
        assert_eq!(shared.activity.lock().unwrap().len(), 4);
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(window.0 as _, windows_sys::Win32::UI::WindowsAndMessaging::SW_RESTORE); }
        assert!(!platform::is_minimized(window.0) && !platform::is_zoomed(window.0));
        assert!(platform::placement_matches(window.0, &moved_placement), "manual restore reveals the applied visible frame");

        // While minimized, a maximized rule records restore-to-maximized without leaving the taskbar.
        rule.state = WindowState::Maximized;
        let max_placement = compute_placement(&rule, &monitors).unwrap();
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(window.0 as _, windows_sys::Win32::UI::WindowsAndMessaging::SW_MINIMIZE); }
        let max_applied = apply_window_once(window.0, &rule, &shared, true).unwrap().unwrap();
        assert_eq!(max_applied.outcome, ApplyResult::Placed);
        assert!(!max_applied.restored && max_applied.reminimized);
        assert!(platform::is_minimized(window.0));
        assert_eq!(shared.activity.lock().unwrap().len(), 5);
        let gone = platform::target_status_from_window_for_test(window.0).unwrap();
        assert!(gone.restore_maximized);
        assert_eq!((gone.x, gone.y, gone.w, gone.h), (rule.window.x, rule.window.y, rule.window.w, rule.window.h));
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(window.0 as _, windows_sys::Win32::UI::WindowsAndMessaging::SW_RESTORE); }
        assert!(platform::is_zoomed(window.0), "restoring the window reveals the maximized state that the rule requested");
        assert!(platform::placement_matches(window.0, &max_placement));
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(window.0 as _, windows_sys::Win32::UI::WindowsAndMessaging::SW_MINIMIZE); }
        let already_max = apply_window_once(window.0, &rule, &shared, true).unwrap().unwrap();
        assert_eq!(already_max.outcome, ApplyResult::Unchanged);
        assert!(!already_max.restored && already_max.reminimized);
        assert!(platform::is_minimized(window.0));
        assert!(platform::target_status_from_window_for_test(window.0).unwrap().restore_maximized);
        assert_eq!(shared.activity.lock().unwrap().len(), 5);
    }

    #[test]
    fn manual_target_choice_uses_foreground_visible_then_minimized_and_reports_missing() {
        let exe = "c:\\apps\\notes.exe";
        let first = id(1, 1); let second = id(2, 1); let other_exe = id(3, 2); let minimized = id(4, 1); let ineligible = id(5, 1);
        let make = |id, exe: &str, minimized, eligible| ManualCandidate { id, exe: exe.into(), minimized, eligible };
        let candidates = || vec![make(other_exe, "c:\\apps\\other.exe", false, true), make(first, exe, false, true), make(second, exe, false, true), make(minimized, exe, true, false), make(ineligible, exe, false, false)];
        assert_eq!(choose_manual_target(exe, 999, candidates()).unwrap(), first, "topmost eligible target when no target is foreground");
        assert_eq!(choose_manual_target(exe, second.hwnd, candidates()).unwrap(), second, "the foreground target wins over z-order");
        let only_minimized = vec![make(minimized, exe, true, false), make(other_exe, "c:\\apps\\other.exe", false, true)];
        assert_eq!(choose_manual_target(exe, minimized.hwnd, only_minimized).unwrap(), minimized, "an explicitly requested apply may restore the only minimized target");
        assert_eq!(choose_manual_target(exe, 999, candidates()).unwrap(), first, "minimized windows never displace an available visible target");
        assert!(choose_manual_target(exe, 999, vec![make(ineligible, exe, false, false)]).unwrap_err().contains("没有找到"));
    }

    #[test]
    fn paused_rebaseline_ignores_windows_opened_during_the_pause() {
        let before = id(500, 6); let during = id(501, 7);
        let mut t = Tracker::new(vec![before]); t.prime(vec![seen(before, "first.exe")]);
        // The watcher drops its tracker while paused. On resume this is a fresh baseline.
        let mut resumed = Tracker::new(vec![before, during]);
        resumed.prime(vec![seen(before, "first.exe"), seen(during, "second.exe")]);
        assert!(resumed.observe(vec![seen(before, "first.exe"), seen(during, "second.exe")], &alive(&[before, during])).is_empty());
    }
}
