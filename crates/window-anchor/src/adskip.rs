//! Automatic ad skip for WeChat mini programs.
//!
//! Mini programs render inside `WeChatAppEx.exe`; the countdown "跳过" / "关闭" controls live in
//! the page content, not in native windows. While a rule has the switch on, a background thread
//! keeps watching every visible mini-program window through UI Automation and, whenever an ad
//! control appears anywhere in the page, posts one background click at its measured position. The
//! real cursor is never moved and the window is never activated.
//!
//! A "跳过" button is clicked as soon as it appears. A "关闭" button is only clicked on positive
//! proof that the reward is safe: either the page reports the reward ("已获得奖励"), or a running
//! countdown stayed gone for a settle window. The countdown node is briefly dropped while its text
//! updates, so one poll without it proves nothing - clicking on such a glitch pops a "give up the
//! reward?" confirmation, which pauses the countdown forever.

use crate::activity::{ActivityEvent, Outcome};
use crate::program::{self, ProgramCategory};
use crate::state::{now_ms, Shared};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use windows::core::{IUnknown, Interface};
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::UI::Accessibility::{CUIAutomation, IUIAutomation, IUIAutomation2, TreeScope_Descendants};

/// Poll cadence while no rule wants ad skipping, and while one does.
const IDLE_POLL: Duration = Duration::from_millis(1200);
const POLL: Duration = Duration::from_millis(450);
/// Minimum time between two clicks posted to the same window.
const CLICK_COOLDOWN: Duration = Duration::from_millis(1500);
/// A hanging page provider must never block the watcher for long.
const CONNECTION_TIMEOUT_MS: u32 = 500;
const TRANSACTION_TIMEOUT_MS: u32 = 1500;

/// One visible accessible node measured in screen pixels.
#[derive(Clone, Debug)]
pub struct Node {
    pub name: String,
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Node {
    /// Two controls belong to the same bar when their vertical centres are close relative to the
    /// smaller height. The ad label, countdown and close button all sit on one such bar.
    #[optimize(speed)]
    pub fn same_row(&self, other: &Node) -> bool {
        let self_height = self.bottom - self.top;
        let other_height = other.bottom - other.top;
        if self_height <= 0 || other_height <= 0 { return false; }
        let self_center = (self.top + self.bottom) / 2;
        let other_center = (other.top + other.bottom) / 2;
        (self_center - other_center).abs() <= (self_height.min(other_height) / 2).max(12)
    }
}

/// One ad control found in a mini program page.
struct SkipTarget { rank: u8, x: i32, y: i32, label: String }

/// What one window has shown about its current ad bar. It exists so a bar is never closed on a
/// guess: the countdown node is briefly dropped while its text updates, so a single poll without
/// it must never be taken for the end of the countdown. Closing needs positive proof that the
/// reward was handed out.
#[derive(Default)]
pub struct Watch {
    /// The page printed the granted reward (or reached 0) on this ad bar.
    reward_safe: bool,
    last_counting: bool,
    last_zero: bool,
    last_finished: bool,
}

impl Watch {
    /// Feed one poll's view of this window: is there an ad bar with a control, is a positive
    /// countdown visible on it, is it showing 0, and does the page already report the reward.
    pub fn observe(&mut self, ad_bar: bool, counting: bool, zero: bool, finished: bool) {
        self.last_counting = counting;
        self.last_zero = zero;
        self.last_finished = finished;
        if !ad_bar {
            self.reward_safe = false;
            return;
        }
        if zero || finished { self.reward_safe = true; }
    }

    /// True only on positive proof that the reward was handed out: the countdown printed 0, or the
    /// page shows the granted reward. Time alone never unlocks closing: a bar whose countdown is
    /// still loading, whose video failed, or whose timer is paused behind the "give up the reward?"
    /// dialog must not be abandoned.
    pub fn ready(&self) -> bool {
        self.reward_safe
    }

    /// Short human readable state for the diagnostic log line written with every click.
    pub fn describe(&self) -> String {
        format!(
            "counting={} zero={} finished={} reward_safe={}",
            self.last_counting, self.last_zero, self.last_finished, self.reward_safe
        )
    }
}

/// Start the continuous mini-program ad watcher. It only reads the rules and never blocks the
/// caller, so it can run for the whole lifetime of the process.
pub fn spawn(shared: Arc<Shared>) {
    let _ = thread::Builder::new().name("ad-skip".into()).spawn(move || run(shared));
}

/// Rank of an accessible name that means "skip this ad"; smaller wins when several appear at once.
/// Anything else is never clicked, so ordinary page controls and window buttons stay untouched.
#[optimize(speed)]
pub fn skip_rank(name: &str) -> Option<u8> {
    let label = name.trim();
    if label.is_empty() { return None; }
    if label.contains("跳过") { return Some(0); }
    if label.contains("关闭广告") { return Some(1); }
    if label == "关闭" { return Some(2); }
    None
}

/// Remaining seconds shown by a countdown label such as "23", "5秒后领取" or "跳过 5s".
/// `None` when the label carries no countdown at all.
#[optimize(speed)]
pub fn countdown_value(name: &str) -> Option<u32> {
    let label = name.trim();
    if label.is_empty() { return None; }
    if label.chars().all(|c| c.is_ascii_digit()) {
        return label.parse::<u32>().ok().filter(|value| *value <= 999);
    }
    let mentions_time = label.contains('秒') || label.contains("倒计时") || label.ends_with('s') || label.ends_with('S')
        || label.starts_with("跳过") || label.starts_with("关闭");
    if !mentions_time { return None; }
    let digits: String = label.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() { return None; }
    digits.parse::<u32>().ok().filter(|value| *value <= 999)
}

/// A label telling that the ad already paid out, such as "已获得奖励". "秒获得奖励" only announces
/// the reward and is not a finished marker.
#[optimize(speed)]
fn is_reward_label(name: &str) -> bool {
    let label = name.trim();
    label.contains("已获得") || label.contains("已领取") || label.contains("已完成")
}

/// For one control: is it on an ad bar, is a positive countdown running there, and does the page
/// already report the finished reward.
#[optimize(speed)]
fn row_state(nodes: &[Node], target: &Node) -> (bool, bool, bool, bool) {
    let ad = nodes.iter().any(|node| node.name.contains("广告") && node.same_row(target));
    let counting = nodes.iter().any(|node| node.same_row(target) && countdown_value(&node.name).map(|value| value > 0).unwrap_or(false));
    let zero = nodes.iter().any(|node| node.same_row(target) && countdown_value(&node.name) == Some(0));
    let finished = nodes.iter().any(|node| node.same_row(target) && is_reward_label(&node.name));
    (ad, counting, zero, finished)
}

/// Pick the best control to click right now, if any. `watch` carries what this window already
/// showed, so a bar is never closed while its countdown may still load or is still running.
#[optimize(speed)]
pub fn choose_target(nodes: &[Node], origin: (i32, i32), client: (i32, i32), watch: &mut Watch, _now: Instant) -> Option<(u8, i32, i32, String)> {
    let mut candidates: Vec<(&Node, u8, bool, bool)> = Vec::new();
    for node in nodes {
        let Some(rank) = skip_rank(&node.name) else { continue };
        let (ad, counting, _zero, _finished) = row_state(nodes, node);
        // A plain "关闭" is only an ad control when an "广告" label sits on the same bar; a game
        // dialog with its own close button is never touched.
        if rank >= 2 && !ad { continue; }
        candidates.push((node, rank, ad, counting));
    }
    let ad_bar = candidates.iter().any(|(_, _, ad, _)| *ad);
    let counting = candidates.iter().any(|(_, _, ad, active)| *ad && *active);
    // `zero` and `finished` only count next to an "广告" label on the same bar.
    let ad_nodes: Vec<&Node> = nodes.iter().filter(|node| node.name.contains("广告")).collect();
    let any_zero = ad_nodes.iter().any(|ad_node| nodes.iter().any(|node| node.same_row(ad_node) && countdown_value(&node.name) == Some(0)));
    let any_finished = ad_nodes.iter().any(|ad_node| nodes.iter().any(|node| node.same_row(ad_node) && is_reward_label(&node.name)));
    watch.observe(ad_bar, counting, any_zero, any_finished);
    let ready = watch.ready();
    let mut best: Option<SkipTarget> = None;
    for (node, rank, _ad, active) in candidates {
        if rank >= 1 && (active || !ready) { continue; }
        let Some((x, y)) = click_point((node.left, node.top, node.right, node.bottom), origin, client) else { continue };
        let better = match &best {
            None => true,
            Some(current) => rank < current.rank || (rank == current.rank && (y, x) < (current.y, current.x)),
        };
        if better { best = Some(SkipTarget { rank, x, y, label: node.name.trim().to_string() }); }
    }
    best.map(|target| (target.rank, target.x, target.y, target.label))
}

/// Centre of a control in client pixels; `None` when it is not safely inside the client area.
#[optimize(speed)]
pub fn click_point(rect: (i32, i32, i32, i32), origin: (i32, i32), client: (i32, i32)) -> Option<(i32, i32)> {
    let (left, top, right, bottom) = rect;
    if right <= left || bottom <= top { return None; }
    let x = (left + right) / 2 - origin.0;
    let y = (top + bottom) / 2 - origin.1;
    let (width, height) = client;
    (x >= 2 && y >= 2 && x < width - 2 && y < height - 2).then_some((x, y))
}

fn create_automation() -> Result<IUIAutomation, String> {
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if hr.is_err() && hr.0 != 0x80010106u32 as i32 {
        return Err(format!("COM init failed: {hr:?}"));
    }
    let automation: IUIAutomation = unsafe { CoCreateInstance(&CUIAutomation, None::<&IUnknown>, CLSCTX_INPROC_SERVER) }
        .map_err(|error| format!("CoCreateInstance failed: {error:?}"))?;
    // The timeouts are an optional upgrade: some systems refuse IUIAutomation2 and then the
    // reader simply waits for the system default instead of giving up entirely.
    match automation.cast::<IUIAutomation2>() {
        Ok(upgraded) => unsafe {
            let _ = upgraded.SetConnectionTimeout(CONNECTION_TIMEOUT_MS);
            let _ = upgraded.SetTransactionTimeout(TRANSACTION_TIMEOUT_MS);
        },
        Err(error) => crate::store::log_line(&format!(
            "wechat mini program ad skip: IUIAutomation2 unavailable ({error:?}); reading with default timeouts"
        )),
    }
    Ok(automation)
}

/// Read the page content of one mini-program window and collect the visible accessible nodes with
/// a measured rectangle. The window frame (menu, minimize, close) is deliberately excluded by
/// starting at the renderer child.
#[optimize(speed)]
fn collect_nodes(automation: &IUIAutomation, hwnd: isize) -> Option<Vec<Node>> {
    let content = crate::platform::web_content_child(hwnd)?;
    let root = unsafe { automation.ElementFromHandle(HWND(content as *mut c_void)) }.ok()?;
    let condition = unsafe { automation.CreateTrueCondition() }.ok()?;
    let elements = unsafe { root.FindAll(TreeScope_Descendants, &condition) }.ok()?;
    let count = unsafe { elements.Length() }.unwrap_or(0);
    let mut nodes = Vec::new();
    for index in 0..count {
        let Ok(element) = (unsafe { elements.GetElement(index) }) else { continue };
        if unsafe { element.CurrentIsOffscreen() }.map(|value| value.0 != 0).unwrap_or(true) { continue; }
        let Ok(name) = (unsafe { element.CurrentName() }) else { continue };
        let Ok(rect) = (unsafe { element.CurrentBoundingRectangle() }) else { continue };
        if rect.right <= rect.left || rect.bottom <= rect.top { continue; }
        nodes.push(Node { name: name.to_string(), left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom });
    }
    Some(nodes)
}

fn scan_window(automation: &IUIAutomation, hwnd: isize, watch: &mut Watch, now: Instant) -> Option<(i32, i32, String)> {
    let client = crate::platform::client_size(hwnd)?;
    let origin = crate::platform::client_origin(hwnd)?;
    let nodes = collect_nodes(automation, hwnd)?;
    choose_target(&nodes, origin, client, watch, now).map(|(_, x, y, label)| (x, y, label))
}

fn run(shared: Arc<Shared>) {
    let mut automation: Option<IUIAutomation> = None;
    let mut exes: HashMap<u32, Option<String>> = HashMap::new();
    let mut last_click: HashMap<isize, Instant> = HashMap::new();
    let mut watches: HashMap<isize, Watch> = HashMap::new();
    let mut reported_unavailable = false;
    loop {
        // Pausing the watcher also stops ad skipping; every check is repeated on each poll so a
        // rule switched off mid-way is honoured immediately.
        if !shared.any_rule_skips_ads() || shared.is_paused() {
            automation = None;
            last_click.clear();
            watches.clear();
            thread::sleep(IDLE_POLL);
            continue;
        }
        if automation.is_none() {
            automation = match create_automation() {
                Ok(value) => Some(value),
                Err(error) => {
                    if !reported_unavailable {
                        crate::store::log_line(&format!("wechat mini program ad skip: UI Automation is unavailable, nothing will be clicked: {error}"));
                        reported_unavailable = true;
                    }
                    thread::sleep(Duration::from_secs(30));
                    continue;
                }
            };
            reported_unavailable = false;
        }
        if exes.len() > 512 { exes.clear(); }
        let mut seen = HashSet::new();
        let now = Instant::now();
        if let Some(automation) = automation.as_ref() {
            for window in crate::platform::open_app_windows() {
                if !crate::platform::is_app_window(window.hwnd) { continue; }
                let exe = exes.entry(window.pid).or_insert_with(|| crate::platform::exe_path_of_pid(window.pid)).clone();
                let Some(exe) = exe else { continue };
                if program::category(&exe) != Some(ProgramCategory::WeChatMiniProgram) { continue; }
                seen.insert(window.hwnd);
                if !shared.rule_skips_ads(&exe) { continue; }
                if last_click.get(&window.hwnd).map(|at| at.elapsed() < CLICK_COOLDOWN).unwrap_or(false) { continue; }
                let watch = watches.entry(window.hwnd).or_default();
                let Some((x, y, label)) = scan_window(automation, window.hwnd, watch, now) else { continue };
                if crate::platform::post_click_client(window.hwnd, x, y) {
                    last_click.insert(window.hwnd, Instant::now());
                    crate::store::log_line(&format!(
                        "wechat mini program ad skip: clicked [{}] at ({},{}) in window {:#x} ({})",
                        label, x, y, window.hwnd, watch.describe()
                    ));
                    // A clicked bar is finished: the next ad on this window starts from scratch.
                    watch.observe(false, false, false, false);
                    let name = program::display_name(&exe);
                    shared.record_event(ActivityEvent::new(
                        now_ms(), &exe, &name, Outcome::Skipped, None, None, None,
                        format!("广告跳过：点击了“{}”，窗口 {:#x}", label, window.hwnd),
                    ));
                }
            }
        }
        last_click.retain(|hwnd, _| seen.contains(hwnd));
        watches.retain(|hwnd, _| seen.contains(hwnd));
        thread::sleep(POLL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(name: &str, left: i32, top: i32, right: i32, bottom: i32) -> Node {
        Node { name: name.into(), left, top, right, bottom }
    }

    #[test]
    fn only_ad_skip_labels_are_clicked() {
        assert_eq!(skip_rank("跳过"), Some(0));
        assert_eq!(skip_rank(" 跳过广告 5s "), Some(0));
        assert_eq!(skip_rank("点击跳过"), Some(0));
        assert_eq!(skip_rank("关闭广告"), Some(1));
        assert_eq!(skip_rank("关闭"), Some(2));
        assert_eq!(skip_rank(""), None);
        assert_eq!(skip_rank("关闭窗口"), None);
        assert_eq!(skip_rank("广告"), None);
        assert_eq!(skip_rank("最小化"), None);
        assert_eq!(skip_rank("前往"), None);
        assert_eq!(skip_rank("松开使用 怪奇传说 打开"), None);
    }

    #[test]
    fn countdown_labels_report_the_remaining_seconds() {
        assert_eq!(countdown_value("23"), Some(23));
        assert_eq!(countdown_value(" 5 "), Some(5));
        assert_eq!(countdown_value("0"), Some(0));
        assert_eq!(countdown_value("5秒后领取奖励"), Some(5));
        assert_eq!(countdown_value("跳过 12s"), Some(12));
        assert_eq!(countdown_value("关闭 3 秒"), Some(3));
        assert_eq!(countdown_value("倒计时 8"), Some(8));
        assert_eq!(countdown_value("秒获得奖励"), None);
        assert_eq!(countdown_value("广告"), None);
        assert_eq!(countdown_value("关闭"), None);
        assert_eq!(countdown_value("前往"), None);
        assert_eq!(countdown_value("1000"), None);
    }

    #[test]
    fn the_click_point_is_the_centre_of_the_control_inside_the_client_area() {
        let origin = (3850, 20);
        let client = (1105, 2036);
        // Measured "关闭" of a live ad bar on a 1105x2036 client area.
        assert_eq!(click_point((4869, 118, 4918, 150), origin, client), Some((1043, 114)));
        assert_eq!(click_point((3700, 118, 3800, 150), origin, client), None, "left of the client area");
        assert_eq!(click_point((4869, 118, 4869, 150), origin, client), None, "empty rectangle");
        assert_eq!(click_point((4900, 118, 5200, 150), origin, client), None, "centre past the right edge of the client area");
        assert_eq!(click_point((3850, -100, 4000, -80), origin, client), None, "centre above the client area");
        assert_eq!(click_point((3850, 20, 4955, 2056), origin, client), Some((552, 1018)), "a control covering the whole client area centres on it");
    }

    fn live_ad_bar(seconds: &str) -> Vec<Node> {
        vec![
            node("广告", 3880, 138, 3930, 170),
            node("试玩", 4030, 138, 4080, 170),
            node(seconds, 4080, 138, 4110, 170),
            node("秒获得奖励", 4110, 138, 4230, 170),
            node("关闭", 4869, 138, 4918, 170),
            node("前往", 4870, 1800, 4920, 1832),
        ]
    }
    fn ad_bar_without_countdown() -> Vec<Node> {
        vec![
            node("广告", 3880, 138, 3930, 170),
            node("试玩", 4030, 138, 4080, 170),
            node("秒获得奖励", 4110, 138, 4230, 170),
            node("关闭", 4869, 138, 4918, 170),
        ]
    }
    fn ad_bar_rewarded() -> Vec<Node> {
        vec![
            node("广告", 3880, 138, 3930, 170),
            node("已获得奖励", 4110, 138, 4230, 170),
            node("关闭", 4869, 138, 4918, 170),
        ]
    }
    const ORIGIN: (i32, i32) = (3850, 20);
    const CLIENT: (i32, i32) = (1105, 2036);

    #[test]
    fn a_bar_whose_countdown_never_showed_is_never_closed() {
        let start = Instant::now();
        let mut watch = Watch::default();
        // The bar just loaded, the countdown has not been rendered yet.
        assert!(choose_target(&ad_bar_without_countdown(), ORIGIN, CLIENT, &mut watch, start).is_none());
        assert!(choose_target(&ad_bar_without_countdown(), ORIGIN, CLIENT, &mut watch, start + Duration::from_millis(300)).is_none());
        // No countdown ever appeared on this bar, so there is no proof the reward is safe: it is
        // never closed on elapsed time alone, no matter how long it stays.
        assert!(choose_target(&ad_bar_without_countdown(), ORIGIN, CLIENT, &mut watch, start + Duration::from_secs(120)).is_none());
        // A countdown that shows up late still counts, and its end is detected.
        let mut slow = Watch::default();
        assert!(choose_target(&ad_bar_without_countdown(), ORIGIN, CLIENT, &mut slow, start).is_none());
        assert!(choose_target(&live_ad_bar("23"), ORIGIN, CLIENT, &mut slow, start + Duration::from_millis(300)).is_none());
        assert!(choose_target(&live_ad_bar("23"), ORIGIN, CLIENT, &mut slow, start + Duration::from_secs(20)).is_none(), "the running countdown blocks the click");
        assert_eq!(choose_target(&live_ad_bar("0"), ORIGIN, CLIENT, &mut slow, start + Duration::from_secs(20)).expect("zero allows close").3, "关闭");
    }

    #[test]
    fn a_running_countdown_blocks_close_and_zero_or_reward_allows_it() {
        let start = Instant::now();
        let mut watch = Watch::default();
        assert!(choose_target(&live_ad_bar("23"), ORIGIN, CLIENT, &mut watch, start).is_none());
        // Even a long-running countdown keeps blocking.
        assert!(choose_target(&live_ad_bar("23"), ORIGIN, CLIENT, &mut watch, start + Duration::from_secs(60)).is_none());
        // Reaching 0 allows the close.
        let zero = choose_target(&live_ad_bar("0"), ORIGIN, CLIENT, &mut watch, start + Duration::from_secs(61)).expect("close is offered");
        assert_eq!((zero.0, zero.3.as_str()), (2, "关闭"));
        // The reward label allows the close even when no countdown node was ever seen.
        let mut rewarded = Watch::default();
        assert_eq!(choose_target(&ad_bar_rewarded(), ORIGIN, CLIENT, &mut rewarded, start).unwrap().3, "关闭");
        // A game dialog "关闭" without any ad label is never touched.
        let dialog = vec![node("设置", 3880, 138, 3930, 170), node("关闭", 4869, 138, 4918, 170)];
        let mut settled = Watch::default();
        assert!(choose_target(&dialog, ORIGIN, CLIENT, &mut settled, start + Duration::from_secs(60)).is_none());
        // A countdown on a different row neither blocks nor ends the ad bar.
        let mut rows = live_ad_bar("23");
        rows.push(node("0", 3880, 800, 3910, 832));
        let mut other = Watch::default();
        assert!(choose_target(&rows, ORIGIN, CLIENT, &mut other, start).is_none(), "the bar's own 23 still runs");
    }

    #[test]
    fn a_missing_countdown_tick_is_never_taken_for_the_end_of_the_ad() {
        let start = Instant::now();
        let mut seen = Watch::default();
        assert!(choose_target(&live_ad_bar("8"), ORIGIN, CLIENT, &mut seen, start).is_none());
        let gone: Vec<Node> = live_ad_bar("8").into_iter().filter(|n| n.name != "8").collect();
        // The node blips away while its text repaints: that is not proof of anything.
        assert!(choose_target(&gone, ORIGIN, CLIENT, &mut seen, start + Duration::from_millis(450)).is_none(), "a single missing tick is a glitch");
        assert!(choose_target(&live_ad_bar("7"), ORIGIN, CLIENT, &mut seen, start + Duration::from_millis(900)).is_none(), "the countdown is back");
        // Even when the countdown is gone for good, no amount of time opens the close: only the
        // reward label or a printed 0 does. This is what protects a paused or stuck timer.
        assert!(choose_target(&gone, ORIGIN, CLIENT, &mut seen, start + Duration::from_millis(1350)).is_none());
        assert!(choose_target(&gone, ORIGIN, CLIENT, &mut seen, start + Duration::from_secs(120)).is_none(), "elapsed time alone proves nothing");
        // The reward label finally unlocks it.
        let rewarded = ad_bar_rewarded();
        assert_eq!(choose_target(&rewarded, ORIGIN, CLIENT, &mut seen, start + Duration::from_secs(121)).unwrap().3, "关闭");
    }

    #[test]
    fn the_next_ad_starts_from_scratch() {
        let start = Instant::now();
        let mut watch = Watch::default();
        assert!(choose_target(&live_ad_bar("5"), ORIGIN, CLIENT, &mut watch, start).is_none());
        // The page clears: nothing left to click and the countdown memory is dropped.
        let page = vec![node("前往", 4870, 1800, 4920, 1832)];
        assert!(choose_target(&page, ORIGIN, CLIENT, &mut watch, start + Duration::from_millis(500)).is_none());
        // A second ad appears with its own fresh countdown: it must run down again before closing.
        let later = start + Duration::from_secs(12);
        assert!(choose_target(&live_ad_bar("20"), ORIGIN, CLIENT, &mut watch, later).is_none());
        assert!(choose_target(&live_ad_bar("20"), ORIGIN, CLIENT, &mut watch, later + Duration::from_secs(3)).is_none());
        assert_eq!(choose_target(&live_ad_bar("0"), ORIGIN, CLIENT, &mut watch, later + Duration::from_secs(20)).expect("the new ad can be closed once it reaches zero").3, "关闭");
    }

    #[test]
    fn skip_buttons_win_over_close_and_are_clicked_immediately() {
        let start = Instant::now();
        let mut nodes = live_ad_bar("23");
        nodes.push(node("跳过", 4800, 40, 4860, 72));
        let mut watch = Watch::default();
        let chosen = choose_target(&nodes, ORIGIN, CLIENT, &mut watch, start).expect("skip is clicked right away");
        assert_eq!((chosen.0, chosen.3.as_str()), (0, "跳过"));
        // A skip button outside the client area (behind the frame) is never clicked.
        let mut outside = ad_bar_rewarded();
        outside.push(node("跳过", 3700, 40, 3720, 72));
        let mut second = Watch::default();
        assert_eq!(choose_target(&outside, ORIGIN, CLIENT, &mut second, start).unwrap().3, "关闭");
    }

    #[test]
    fn automation_can_be_created_on_this_machine() {
        if let Err(error) = create_automation() {
            panic!("UI Automation must be available for the ad watcher: {error}");
        }
    }
}
