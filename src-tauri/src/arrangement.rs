//! Pure geometry for the miniature-program grid. Native writes stay in `platform`/`watcher`.
use crate::model::{compute_placement, ArrangementPlan, Monitor, Placement, Rect, Rule, WindowState, MIN_ARRANGE_SCALE};

/// The gap is active only for a normal, enabled WeChat mini-program rule with arrangement on.
pub fn arrangement_gap(rule: &Rule) -> Option<i32> {
    if rule.state != WindowState::Normal || crate::program::category(&rule.exe).is_none() { return None; }
    rule.arrange.map(|options| options.gap)
}

/// Plan all visible/minimized members of one mini-program rule. The preferred tile is the rule's
/// own single-window placement, including exact bottom fitting. When that size cannot hold every
/// member, all tiles shrink together (never the gap). No shape below 50% is accepted.
pub fn plan_arrangement(rule: &Rule, monitors: &[Monitor], count: usize) -> Result<ArrangementPlan, String> {
    let gap = arrangement_gap(rule).ok_or_else(|| "这条规则没有启用普通窗口的小程序自动排列".to_string())?;
    if count == 0 || count > 4096 { return Err("没有可排列的小程序窗口".into()); }
    if gap < 0 || gap > crate::model::MAX_ARRANGE_GAP { return Err("排列间距必须在 0 到 1000 px 之间".into()); }
    let preferred = compute_placement(rule, monitors).ok_or_else(|| "当前显示器或底边距下没有可用的窗口尺寸".to_string())?;
    if preferred.maximized { return Err("最大化的小程序不参与固定大小的自动排列".into()); }
    let work = preferred.target.work;
    let margin = rule.bottom_margin.unwrap_or(0);
    let area_w = work.width();
    let area_h = work.height() - margin;
    if area_w <= 0 || area_h <= 0 || preferred.normal.width() <= 0 || preferred.normal.height() <= 0 {
        return Err("底边距留出的可用区域不足，无法排列窗口".into());
    }
    let pw = preferred.normal.width();
    let ph = preferred.normal.height();
    let n = count as i32;
    let mut best: Option<(f64, i32, i32, i32, i32)> = None;
    for rows in 1..=n {
        let cols = (n + rows - 1) / rows;
        let gaps_w = (cols - 1).saturating_mul(gap);
        let gaps_h = (rows - 1).saturating_mul(gap);
        if gaps_w >= area_w || gaps_h >= area_h { continue; }
        let max_w = (area_w - gaps_w) / cols;
        let max_h = (area_h - gaps_h) / rows;
        if max_w <= 0 || max_h <= 0 { continue; }
        let scale = (max_w as f64 / pw as f64).min(max_h as f64 / ph as f64).min(1.0);
        if scale + 1e-9 < MIN_ARRANGE_SCALE { continue; }
        let tile_w = ((pw as f64 * scale).round() as i32).clamp(1, max_w);
        let tile_h = ((ph as f64 * scale).round() as i32).clamp(1, max_h);
        let better = match best {
            None => true,
            Some((old_scale, old_rows, _, _, _)) => scale > old_scale + 1e-9 || ((scale - old_scale).abs() <= 1e-9 && rows < old_rows),
        };
        if better { best = Some((scale, rows, cols, tile_w, tile_h)); }
    }
    let Some((_, rows, cols, tile_w, tile_h)) = best else {
        return Err(format!("{count} 个窗口即使等比缩小到基准大小的 50% 也排不下；请减小间距、调小窗口配置或减少同时打开的小程序。没有移动任何窗口。"));
    };
    let total_w = cols * tile_w + (cols - 1) * gap;
    let total_h = rows * tile_h + (rows - 1) * gap;
    let scaled = tile_w < pw || tile_h < ph;
    let mut placements = Vec::with_capacity(count);
    for index in 0..n {
        let (left, top) = if rule.bottom_margin.is_some() {
            // The lowest row is the exact bottom-margin line. Further rows stack upward.
            let bottom = work.bottom - margin;
            let row_from_bottom = index / cols;
            let col = index % cols;
            let x_max = work.right - total_w;
            let x0 = preferred.normal.left.min(x_max).max(work.left);
            (x0 + col * (tile_w + gap), bottom - tile_h - row_from_bottom * (tile_h + gap))
        } else {
            let x0 = preferred.normal.left.clamp(work.left, work.right - total_w);
            let y0 = preferred.normal.top.clamp(work.top, work.bottom - total_h);
            let row = index / cols;
            let col = index % cols;
            (x0 + col * (tile_w + gap), y0 + row * (tile_h + gap))
        };
        let mut placement: Placement = preferred.clone();
        placement.normal = Rect { left, top, right: left + tile_w, bottom: top + tile_h };
        placement.arrangement_scaled = scaled;
        placements.push(placement);
    }
    Ok(ArrangementPlan { placements, rows, cols, tile_w, tile_h, gap, scaled })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ArrangeOptions, Placement, Rect, SavedWindow};
    const RUNTIME: &str = r"C:\Users\aiide\AppData\Roaming\Tencent\xwechat\XPlugin\Plugins\RadiumWMPF\WeChatAppEx.exe";
    fn monitor(w: i32, work_h: i32) -> Monitor {
        let bounds = Rect { left: 0, top: 0, right: w, bottom: work_h + 84 };
        Monitor { device_path: "test-display".into(), hardware_key: Some("TEST:DISPLAY".into()), label: "Test".into(), bounds, work: Rect { left: 0, top: 0, right: w, bottom: work_h }, dpi: 96, rotation: 1, primary: true }
    }
    fn rule_on(m: &Monitor, x: i32, y: i32, w: i32, h: i32) -> Rule {
        Rule {
            exe: RUNTIME.into(), name: "微信小程序".into(), enabled: true, monitor: m.key(), layout: m.layout(),
            window: SavedWindow { x, y, w, h }, state: WindowState::Normal, recorded: None, recorded_at_ms: 1,
            bottom_margin: None, arrange: None, skip_ads: false,
        }
    }
    fn with_arrange(mut r: Rule, gap: i32) -> Rule { r.arrange = Some(ArrangeOptions { gap }); r }
    fn rect(p: &Placement) -> (i32, i32, i32, i32) { let r = p.normal; (r.left, r.top, r.width(), r.height()) }
    fn assert_grid(plan: &ArrangementPlan) {
        assert_eq!(plan.placements.len(), (plan.rows * plan.cols) as usize, "the chosen rectangle of cells holds the whole group");
        for (i, p) in plan.placements.iter().enumerate() {
            let r = p.normal;
            assert_eq!(r.width(), plan.tile_w, "uniform tile width");
            assert_eq!(r.height(), plan.tile_h, "uniform tile height");
            assert!(r.left >= plan.placements[0].target.work.left && r.right <= plan.placements[0].target.work.right, "horizontally on-screen: {r:?}");
            assert!(r.top >= plan.placements[0].target.work.top && r.bottom <= plan.placements[0].target.work.bottom, "vertically on-screen: {r:?}");
            let col = i as i32 % plan.cols;
            if col + 1 < plan.cols && i + 1 < plan.placements.len() { assert_eq!(plan.placements[i + 1].normal.left - r.right, plan.gap, "horizontal gap after {i}"); }
            if i as i32 + plan.cols < plan.placements.len() as i32 { let below = plan.placements[i + plan.cols as usize].normal; let gap = if below.top >= r.bottom { below.top - r.bottom } else { r.top - below.bottom }; assert_eq!(gap, plan.gap, "vertical gap after {i}"); }
        }
    }

    #[test]
    fn bottom_margin_can_grow_or_shrink_and_always_lands_exactly_on_the_line() {
        let m = monitor(3840, 2076);
        let mut r = rule_on(&m, 400, 120, 950, 1300);
        assert!(!compute_placement(&r, &[m.clone()]).unwrap().bottom_adjusted);
        for (margin, w, h) in [(20, 1415, 1936), (800, 845, 1156), (0, 1429, 1956)] {
            r.bottom_margin = Some(margin);
            let p = compute_placement(&r, std::slice::from_ref(&m)).unwrap();
            assert!(p.bottom_adjusted);
            assert_eq!(rect(&p), (400, 120, w, h), "margin {margin}");
            assert_eq!(p.target.work.bottom - p.normal.bottom, margin, "actual distance above taskbar");
        }
        r.bottom_margin = Some(1956);
        assert!(compute_placement(&r, &[m]).is_none(), "no positive height remains above the line");
    }

    #[test]
    fn bottom_growth_shifts_left_only_when_needed_and_maximized_ignores_the_margin() {
        let m = monitor(3840, 2076);
        let mut r = rule_on(&m, 2800, 120, 950, 1300);
        r.bottom_margin = Some(20);
        let p = compute_placement(&r, std::slice::from_ref(&m)).unwrap();
        assert_eq!(rect(&p), (2425, 120, 1415, 1936));
        assert_eq!(p.target.work.bottom - p.normal.bottom, 20);
        r.state = WindowState::Maximized;
        let p = compute_placement(&r, &[m]).unwrap();
        assert!(p.maximized && !p.bottom_adjusted);
        assert_eq!((p.normal.width(), p.normal.height()), (950, 1300), "restore geometry is not enlarged under maximized state");
    }

    #[test]
    fn topology_that_would_overflow_width_caps_width_but_keeps_exact_bottom_visible() {
        let m = monitor(3840, 2076);
        let mut r = rule_on(&m, 0, 0, 3000, 500);
        r.bottom_margin = Some(20);
        let p = compute_placement(&r, &[m]).unwrap();
        assert_eq!(rect(&p), (0, 0, 3840, 2056));
        assert!(p.adapted && p.bottom_adjusted);
    }

    #[test]
    fn mini_programs_fill_configured_cells_rightward_and_keep_every_gap_exact() {
        let m = monitor(3840, 2076);
        let r = with_arrange(rule_on(&m, 400, 120, 950, 1300), 20);
        let one = plan_arrangement(&r, std::slice::from_ref(&m), 1).unwrap();
        assert_eq!((one.rows, one.cols, one.tile_w, one.tile_h, one.scaled), (1, 1, 950, 1300, false));
        assert_eq!(rect(&one.placements[0]), (400, 120, 950, 1300));
        let two = plan_arrangement(&r, std::slice::from_ref(&m), 2).unwrap();
        assert_eq!((two.rows, two.cols, two.tile_w, two.tile_h, two.scaled), (1, 2, 950, 1300, false));
        assert_eq!(rect(&two.placements[0]), (400, 120, 950, 1300));
        assert_eq!(rect(&two.placements[1]), (1370, 120, 950, 1300));
        assert_grid(&two);
        let three = plan_arrangement(&r, std::slice::from_ref(&m), 3).unwrap();
        assert_eq!((three.rows, three.cols, three.tile_w, three.tile_h, three.scaled), (1, 3, 950, 1300, false));
        assert_eq!(three.placements.iter().map(|p| p.normal.left).collect::<Vec<_>>(), vec![400, 1370, 2340]);
        assert_grid(&three);
    }

    #[test]
    fn over_capacity_shrinks_the_whole_group_but_never_the_gap() {
        let m = monitor(3840, 2076);
        let r = with_arrange(rule_on(&m, 400, 120, 950, 1300), 20);
        let four = plan_arrangement(&r, std::slice::from_ref(&m), 4).unwrap();
        assert_eq!((four.rows, four.cols, four.tile_w, four.tile_h, four.scaled), (1, 4, 945, 1293, true));
        assert_eq!(four.placements.iter().map(|p| rect(p)).collect::<Vec<_>>(), vec![(0,120,945,1293),(965,120,945,1293),(1930,120,945,1293),(2895,120,945,1293)]);
        assert_grid(&four);
        let six = plan_arrangement(&r, std::slice::from_ref(&m), 6).unwrap();
        assert_eq!((six.rows, six.cols, six.tile_w, six.tile_h, six.scaled), (2, 3, 751, 1028, true));
        assert_grid(&six);
        let five = plan_arrangement(&r, std::slice::from_ref(&m), 5).unwrap();
        assert_eq!((five.rows, five.cols, five.tile_w, five.tile_h, five.scaled), (1, 5, 752, 1029, true));
        assert_grid(&five);
        // Relative proportions survive pixel rounding to within one pixel.
        let aspect_error = (six.tile_w as f64 / 950.0 - six.tile_h as f64 / 1300.0).abs();
        assert!(aspect_error < 0.001, "{aspect_error}");
    }

    #[test]
    fn right_side_anchor_is_translated_only_as_far_as_the_grid_requires() {
        let m = monitor(3840, 2076);
        let r = with_arrange(rule_on(&m, 2800, 120, 950, 1300), 20);
        let plan = plan_arrangement(&r, std::slice::from_ref(&m), 2).unwrap();
        assert_eq!(plan.placements.iter().map(|p| p.normal.left).collect::<Vec<_>>(), vec![1920, 2890]);
        assert_eq!(plan.placements[1].normal.right, 3840);
        assert_grid(&plan);
    }

    #[test]
    fn zero_gap_keeps_configured_size_and_touches_edges_exactly() {
        let m = monitor(3840, 2076);
        let r = with_arrange(rule_on(&m, 400, 120, 950, 1300), 0);
        let plan = plan_arrangement(&r, &[m], 2).unwrap();
        assert_eq!(plan.placements[1].normal.left - plan.placements[0].normal.right, 0);
        assert_eq!(rect(&plan.placements[1]), (1350, 120, 950, 1300));
        assert!(!plan.scaled);
    }

    #[test]
    fn bottom_margin_is_exact_for_the_bottom_row_and_rows_stack_upward_without_changing_gaps() {
        let m = monitor(3840, 2076);
        let mut r = with_arrange(rule_on(&m, 400, 120, 950, 1300), 20);
        r.bottom_margin = Some(20);
        let single = compute_placement(&r, std::slice::from_ref(&m)).unwrap();
        assert_eq!(rect(&single), (400, 120, 1415, 1936));
        let one = plan_arrangement(&r, std::slice::from_ref(&m), 1).unwrap();
        assert_eq!(rect(&one.placements[0]), rect(&single), "automatic mode alone matches the single-window result");
        let two = plan_arrangement(&r, std::slice::from_ref(&m), 2).unwrap();
        assert_eq!((two.rows, two.cols, two.tile_w, two.tile_h, two.scaled), (1, 2, 1415, 1936, false));
        assert_eq!(two.placements.iter().map(|p| p.normal.left).collect::<Vec<_>>(), vec![400, 1835]);
        assert!(two.placements.iter().all(|p| p.normal.bottom == 2056));
        assert_grid(&two);
        let six = plan_arrangement(&r, std::slice::from_ref(&m), 6).unwrap();
        assert_eq!((six.rows, six.cols, six.tile_w, six.tile_h, six.scaled), (2, 3, 744, 1018, true));
        assert!(six.placements[..3].iter().all(|p| p.normal.top == 1038 && p.normal.bottom == 2056), "bottom row keeps the exact 20 px line");
        assert!(six.placements[3..].iter().all(|p| p.normal.top == 0 && p.normal.bottom == 1018), "the extra row stacks upward, farther from the taskbar");
        assert_grid(&six);
    }

    #[test]
    fn more_than_the_half_scale_capacity_fails_before_any_placement_is_returned() {
        let m = monitor(3840, 2076);
        let r = with_arrange(rule_on(&m, 400, 120, 950, 1300), 20);
        let error = plan_arrangement(&r, &[m], 200).err().expect("capacity is finite");
        assert!(error.contains("50%") && error.contains("没有移动任何窗口"), "{error}");
        let tiny = monitor(1000, 500);
        let r = with_arrange(rule_on(&tiny, 0, 0, 400, 300), 20);
        assert!(plan_arrangement(&r, &[tiny], 15).is_err());
    }

    #[test]
    fn only_normal_wechat_mini_programs_can_activate_arrangement() {
        let m = monitor(3840, 2076);
        let mut r = with_arrange(rule_on(&m, 400, 120, 950, 1300), 20);
        assert_eq!(arrangement_gap(&r), Some(20));
        r.state = WindowState::Maximized;
        assert_eq!(arrangement_gap(&r), None);
        let mut ordinary = with_arrange(rule_on(&m, 400, 120, 950, 1300), 20);
        ordinary.state = WindowState::Normal;
        ordinary.exe = r"c:\apps\ordinary.exe".into();
        assert_eq!(arrangement_gap(&ordinary), None);
    }
}
