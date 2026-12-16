use crate::activity::{ActivityEvent, Outcome};
use crate::model::{compute_placement, Rule};
use crate::platform;
use crate::state::{now_ms, Shared};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(250);

pub fn spawn(shared: Arc<Shared>) {
    let _ = thread::Builder::new().name("window-watcher".into()).spawn(move || run(shared));
}

fn run(shared: Arc<Shared>) {
    // hwnds that existed at the previous scan, grouped by process.
    let mut previous: Option<HashMap<u32, HashSet<isize>>> = None;
    loop {
        thread::sleep(POLL);
        let paused = shared.inner.lock().map(|s| s.paused).unwrap_or(false);
        if paused {
            previous = None;
            continue;
        }
        let current = group_by_pid(platform::eligible_windows());
        let Some(old) = previous.take() else {
            previous = Some(current);
            continue;
        };

        let old_all: HashSet<isize> = old.values().flat_map(|set| set.iter().copied()).collect();
        let mut chosen: HashSet<u32> = HashSet::new();
        let mut candidates: Vec<(isize, u32)> = Vec::new();
        for (pid, windows) in &current {
            if *pid == std::process::id() || old.get(pid).map(|s| !s.is_empty()).unwrap_or(false) {
                continue;
            }
            for hwnd in windows {
                if !old_all.contains(hwnd) && chosen.insert(*pid) {
                    candidates.push((*hwnd, *pid));
                    break;
                }
            }
        }

        // Every window currently visible is now part of the baseline, including windows that
        // appeared while a previous candidate was being positioned.
        let mut baseline = current;
        let mut changed = false;
        for (hwnd, pid) in candidates {
            let Some(exe) = platform::exe_path_of_window(hwnd) else { continue };
            let rule = shared.inner.lock().ok().and_then(|state| {
                state.config.rules.iter().find(|r| r.enabled && r.exe == exe).cloned()
            });
            let Some(rule) = rule else { continue };
            handle_candidate(hwnd, pid, &rule, &shared);
            if !platform::window_alive(hwnd) {
                if let Some(set) = baseline.get_mut(&pid) {
                    set.remove(&hwnd);
                }
                changed = true;
            }
        }
        previous = Some(baseline);
        let _ = changed;
    }
}

fn group_by_pid(windows: Vec<isize>) -> HashMap<u32, HashSet<isize>> {
    let mut map: HashMap<u32, HashSet<isize>> = HashMap::new();
    for hwnd in windows {
        let pid = platform::pid_of_window(hwnd);
        map.entry(pid).or_default().insert(hwnd);
    }
    map
}

fn handle_candidate(hwnd: isize, _pid: u32, rule: &Rule, shared: &Shared) {
    if let Err(message) = position_candidate(hwnd, rule, shared) {
        let event = ActivityEvent::new(now_ms(), &rule.exe, &rule.name, Outcome::Failed, None, None, None, message.clone());
        crate::store::log_line(&format!("{} -> failed: {message}", rule.exe));
        shared.record_event(event);
    }
}

fn position_candidate(hwnd: isize, rule: &Rule, shared: &Shared) -> Result<(), String> {
    // Let the application finish creating its window. Moving during the first repaint is commonly
    // undone by the application's own startup code.
    let settle_started = Instant::now();
    let mut previous_rect = None;
    let mut stable_ticks = 0u8;
    loop {
        if !platform::is_app_window(hwnd) {
            return Err("窗口还没稳定就关闭或隐藏了".into());
        }
        let Some(rect) = platform::window_rect(hwnd) else { return Err("读不到窗口位置".into()) };
        if previous_rect == Some(rect) {
            stable_ticks += 1;
        } else {
            previous_rect = Some(rect);
            stable_ticks = 0;
        }
        if stable_ticks >= 2 {
            break;
        }
        if settle_started.elapsed() >= Duration::from_millis(1400) {
            break;
        }
        thread::sleep(Duration::from_millis(180));
    }

    let monitors = platform::enumerate_monitors();
    let Some(placement) = compute_placement(rule, &monitors) else {
        return Err("当前没有可用的显示器，或规则里的窗口大小无效".into());
    };
    let started = Instant::now();
    let mut attempts = 0u8;
    let last_reason = loop {
        if !platform::window_alive(hwnd) {
            return Err("窗口在还原过程中关闭了".into());
        }
        attempts += 1;
        let reason = match platform::apply_placement(hwnd, &placement) {
            Ok(()) => {
                thread::sleep(Duration::from_millis(220));
                if platform::placement_matches(hwnd, &placement) {
                    let how = if placement.fallback_to_primary {
                        "目标显示器未连接，已放到主屏并收进工作区"
                    } else if placement.adapted {
                        "显示器布局已变化，已换算并收进工作区"
                    } else if placement.maximized {
                        "已还原到目标显示器并最大化"
                    } else {
                        "已还原到目标显示器和原大小"
                    };
                    let message = format!("{how}：{}", placement.target.label);
                    crate::store::log_line(&format!("{} -> {} [{}x{} @ {},{}]", rule.exe, message, placement.normal.width(), placement.normal.height(), placement.normal.left, placement.normal.top));
                    let outcome = if placement.fallback_to_primary { Outcome::Degraded } else if placement.adapted { Outcome::Adapted } else { Outcome::Placed };
                    let event = ActivityEvent::new(now_ms(), &rule.exe, &rule.name, outcome, Some(placement.target.label.clone()), Some(placement.normal.width()), Some(placement.normal.height()), message);
                    shared.record_event(event);
                    return Ok(());
                }
                "应用改回了自己的位置或大小".to_string()
            }
            Err(reason) => reason,
        };
        if attempts >= 3 || started.elapsed() >= Duration::from_secs(2) {
            break reason;
        }
        thread::sleep(Duration::from_millis(200));
    };
    Err(format!("未能还原：{last_reason}"))
}
