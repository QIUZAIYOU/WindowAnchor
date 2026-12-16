use crate::activity::{ActivityEvent, Outcome};
use crate::model::{compute_placement, Rule};
use crate::platform::{self, WindowInstance};
use crate::state::{now_ms, Shared};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const SWEEP: Duration = Duration::from_secs(2);
const SETTLE_TICK: Duration = Duration::from_millis(120);
const SETTLE_LIMIT: Duration = Duration::from_millis(1200);

pub fn spawn(shared: Arc<Shared>) {
    let _ = thread::Builder::new().name("window-watcher".into()).spawn(move || run(shared));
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

fn run(shared: Arc<Shared>) {
    let signal = platform::window_event_signal();
    let _event_hook = platform::start_window_event_hook();
    let mut tracker: Option<Tracker> = None;
    let mut exe_cache: HashMap<WindowInstance, String> = HashMap::new();
    loop {
        if shared.inner.lock().map(|s| s.paused).unwrap_or(false) {
            tracker = None;
            exe_cache.clear();
            signal.wait(Duration::from_millis(500));
            continue;
        }
        if tracker.is_none() {
            tracker = Some(build_baseline(&mut exe_cache));
        }
        // Window events wake this immediately; the timed sweep also covers a missed/blocked hook.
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

fn handle_candidate(hwnd: isize, rule: &Rule, shared: &Shared) {
    let outcome = position_candidate(hwnd, rule, shared);
    if let Err(message) = outcome {
        let event = ActivityEvent::new(now_ms(), &rule.exe, &rule.name, Outcome::Failed, None, None, None, message.clone());
        crate::store::log_line(&format!("{} -> failed: {message}", rule.exe));
        shared.record_event(event);
    }
}

enum PositionResult { Placed, Unchanged, Abandoned }

fn position_candidate(hwnd: isize, rule: &Rule, shared: &Shared) -> Result<PositionResult, String> {
    // Only a newly opened window waits briefly for its own startup layout to settle. Known windows
    // never enter this path, so restoring or moving them costs no waits and no Win32 writes.
    let settle_started = Instant::now();
    let mut previous_rect = None;
    let mut stable_ticks = 0u8;
    loop {
        if !platform::is_app_window(hwnd) {
            crate::store::log_line(&format!("{} -> abandoned before placement: hidden, minimized or closed", rule.exe));
            return Ok(PositionResult::Abandoned);
        }
        let Some(rect) = platform::window_rect(hwnd) else { return Ok(PositionResult::Abandoned) };
        if previous_rect == Some(rect) { stable_ticks += 1; } else { previous_rect = Some(rect); stable_ticks = 0; }
        if stable_ticks >= 2 || settle_started.elapsed() >= SETTLE_LIMIT { break; }
        thread::sleep(SETTLE_TICK);
    }

    let monitors = platform::enumerate_monitors();
    let Some(placement) = compute_placement(rule, &monitors) else {
        return Err("当前没有可用的显示器，或规则里的窗口大小无效".into());
    };
    // If the user minimized or closed it while startup settled, do not bring it back.
    if !platform::is_app_window(hwnd) {
        crate::store::log_line(&format!("{} -> abandoned before placement: window is no longer available", rule.exe));
        return Ok(PositionResult::Abandoned);
    }
    match platform::apply_placement(hwnd, &placement) {
        Ok(platform::ApplyOutcome::Unchanged) => {
            crate::store::log_line(&format!("{} -> already matches; left untouched", rule.exe));
            Ok(PositionResult::Unchanged)
        }
        Ok(platform::ApplyOutcome::Changed) => {
            thread::sleep(Duration::from_millis(220));
            if !platform::placement_matches(hwnd, &placement) {
                return Err("应用保留了自己的位置或大小，未再次干预".into());
            }
            let how = if placement.fallback_to_primary {
                "目标显示器未连接，已放到主屏并收进工作区"
            } else if placement.adapted {
                "显示器布局已变化，已换算并收进工作区"
            } else if placement.maximized {
                "已放到目标显示器并最大化"
            } else {
                "已放到目标显示器和原大小"
            };
            let message = format!("{how}：{}", placement.target.label);
            crate::store::log_line(&format!("{} -> {} [{}x{} @ {},{}]", rule.exe, message, placement.normal.width(), placement.normal.height(), placement.normal.left, placement.normal.top));
            let outcome = if placement.fallback_to_primary { Outcome::Degraded } else if placement.adapted { Outcome::Adapted } else { Outcome::Placed };
            let event = ActivityEvent::new(now_ms(), &rule.exe, &rule.name, outcome, Some(placement.target.label.clone()), Some(placement.normal.width()), Some(placement.normal.height()), message);
            shared.record_event(event);
            Ok(PositionResult::Placed)
        }
        Err(reason) => Err(format!("未能还原：{reason}")),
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
    fn paused_rebaseline_ignores_windows_opened_during_the_pause() {
        let before = id(500, 6); let during = id(501, 7);
        let mut t = Tracker::new(vec![before]); t.prime(vec![seen(before, "first.exe")]);
        // The watcher drops its tracker while paused. On resume this is a fresh baseline.
        let mut resumed = Tracker::new(vec![before, during]);
        resumed.prime(vec![seen(before, "first.exe"), seen(during, "second.exe")]);
        assert!(resumed.observe(vec![seen(before, "first.exe"), seen(during, "second.exe")], &alive(&[before, during])).is_empty());
    }
}
