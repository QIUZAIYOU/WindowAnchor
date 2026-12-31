//! 窗口规则 page: list, inspector, live status and location preview.
use crate::app::{self, draft_from_recorded, parse_fields, rule_from_view, rule_input, App, Draft, LiveState};
use crate::commands::{self, EffectiveView, RuleView, Snapshot};
use crate::model::{exe_key, Monitor, MonitorKey, WindowState};
use crate::ui_helpers as h;
use crate::ui_helpers::{wrap_long, muted2};
use cpui::{Color, Font, IconName, Rect, Sizing, Style, Ui};

fn monitor_matches(key: &MonitorKey, m: &Monitor) -> bool {
    match (key.hardware_key.as_deref().filter(|s| !s.is_empty()), m.hardware_key.as_deref().filter(|s| !s.is_empty())) {
        (Some(a), Some(b)) => a == b,
        _ => key.device_path.eq_ignore_ascii_case(&m.device_path),
    }
}

pub fn find_monitor<'a>(monitors: &'a [Monitor], key: &MonitorKey) -> Option<&'a Monitor> {
    monitors.iter().find(|m| monitor_matches(key, m))
}

pub fn ui(app: &mut App, ui: &mut Ui<'_>) {
    let t = ui.theme();
    let rules = app.snapshot.rules.clone();
    if rules.is_empty() {
        onboarding(app, ui);
        return;
    }
    ui.row().fill().children(|ui| {
        // Left pane: rule list
        let pane_bg = if t.is_dark() { Color::hex(0x0F1A16) } else { Color::hex(0xFBFCFA) };
        ui.column().w(372.0).h_fill().bg(pane_bg).border(1.0, t.border).pl(28.0).pr(24.0).pt(24.0).pb(18.0).children(|ui| {
            ui.text("工作台").text_size(11.0).font_semibold().text_color(h::teal(&t)).letter_spacing(1.5);
            ui.text("窗口规则").font_semibold().text_size(26.0).mt(2.0);
            ui.row().w_fill().gap(8.0).pt(12.0).children(|ui| {
                if h::button(ui, "记录窗口", h::Btn::Signal, Some(IconName::Plus), app.rule_busy.is_none()) { app.start_capture(); }
                if h::button(ui, "选择运行中的程序", h::Btn::Outline, Some(IconName::List), app.rule_busy.is_none()) { app.open_picker(); }
            });
            ui.container(Style::row().w_fill().pt(10.0)).children(|ui| {
                ui.text(wrap_long("重新打开程序时，第一扇新窗口回到你安排的位置。最小化或移动现有窗口不会触发。")).text_size(12.0).muted().line_height(18.0).w_fill();
            });
            ui.container(Style::row().w_fill().pt(12.0)).children(|ui| {
                ui.text_input(&mut app.search).w_fill().placeholder("搜索程序或路径").icon(IconName::Search).clearable();
            });
            let enabled_count = rules.iter().filter(|r| r.enabled).count();
            ui.row().w_fill().pt(10.0).pb(4.0).items_center().children(|ui| {
                ui.text(format!("{} 个程序 · {} 条已启用", rules.len(), enabled_count)).text_size(12.0).muted();
                ui.spacer();
                ui.text("最近记录").text_size(12.0).muted();
                let _ = ui.icon(IconName::ChevronDown).size(12.0).text_color(h::muted2(&t));
            });
            let pending = rules.iter().filter(|r| !r.connected).count();
            if pending > 0 {
                let text = format!("{pending} 条规则的目标屏未连接。重新打开时会先适配到当前主屏，原规则不会改写。");
                ui.container(Style::row().w_fill().pb(6.0)).children(|ui| { h::callout(ui, &text, true); });
            }
            let query = app.search.trim().to_lowercase();
            let mut list: Vec<RuleView> = rules.iter().filter(|r| query.is_empty() || r.name.to_lowercase().contains(&query) || r.exe.to_lowercase().contains(&query)).cloned().collect();
            list.sort_by(|a, b| b.recorded_at_ms.cmp(&a.recorded_at_ms));
            ui.scroll().w_fill().h_fill().pt(6.0).children(|ui| {
                ui.column().w_fill().gap(4.0).children(|ui| {
                    if list.is_empty() {
                        h::empty_state(ui, "没有找到匹配的规则", "换一个程序名或路径试试。");
                    }
                    for rule in &list {
                        let selected = app.selected_exe.as_deref() == Some(rule.exe.as_str());
                        if rule_row(app, ui, rule, selected) && !selected { app.select_exe(&rule.exe); }
                    }
                });
            });
            // Capture tip
            ui.container(Style::column().w_fill().gap(5.0).mt(8.0).px(13.0).py(11.0).rounded(11.0).bg(h::pine_soft(&t)).border(1.0, t.border)).children(|ui| {
                ui.row().w_fill().items_center().children(|ui| {
                    ui.text("怎样记录一扇窗口？").text_size(12.0).font_semibold();
                    ui.spacer();
                    h::tag(ui, "3 步", true);
                });
                ui.text(wrap_long("点“记录窗口”后，切到想固定的程序。它在最前面时会出现浮动按钮，点一下才会记录。")).text_size(11.5).muted().w_fill();
                ui.text("1 切到目标应用 → 2 点浮动按钮 → 3 核对并保存").text_size(11.0).text_color(h::teal(&t));
            });
        });
        // Right pane: inspector card fills the page; only the form scrolls.
        ui.column().w_fill().h_fill().pl(22.0).pr(26.0).pt(22.0).pb(24.0).children(|ui| {
            if let Some(rule) = app.selected_rule() {
                inspector(app, ui, &rule);
            } else {
                ui.column().w_fill().h_fill().items_center().justify_center().children(|ui| {
                    h::empty_state(ui, "选择一条规则", "从左侧选择一个程序查看并编辑启动位置。");
                });
            }
        });
    });
}

fn rule_row(app: &mut App, ui: &mut Ui<'_>, rule: &RuleView, selected: bool) -> bool {
    let t = ui.theme();
    let bg = if selected { h::pine_soft(&t) } else { t.surface.alpha(0.0) };
    let hover = h::surface2(&t);
    let border = if selected { t.border_strong } else { t.surface.alpha(0.0) };
    let style = Style::row().w_fill().min_h(58.0).px(10.0).py(7.0).gap(10.0).rounded(10.0).bg(bg).border(1.0, border).items_center();
    let (_, resp) = ui.container(style).hover(move |s| s.bg(if selected { bg } else { hover })).children_with_response(|ui| {
        app::program_tile(ui, &app.icons, &rule.name, &rule.exe, 34.0);
        ui.column().w_fill().gap(2.0).children(|ui| {
            ui.row().w_fill().gap(6.0).items_center().children(|ui| {
                let name_color = if rule.enabled { t.foreground } else { h::muted2(&t) };
                ui.text(wrap_long(&rule.name)).font_medium().text_size(13.0).text_color(name_color).truncate().w_fill();
                if !rule.enabled { h::tag(ui, "已停用", false); }
            });
            ui.row().w_fill().gap(5.0).items_center().children(|ui| {
                let _ = ui.icon(IconName::Monitor).size(12.0).text_color(h::muted2(&t));
                ui.text(h::truncate_mid(&rule.monitor.label, 24)).text_size(11.0).text_color(h::muted2(&t));
                ui.text("·").text_size(11.0).text_color(h::muted2(&t));
                ui.text(if rule.enabled { format!("{} × {}", rule.window.w, rule.window.h) } else { "已停用".into() }).text_size(11.0).text_color(h::muted2(&t));
            });
        });
        let running = app.running_exes.contains(&exe_key(&rule.exe));
        let dot = if !rule.enabled { h::muted2(&t) } else if running { h::teal(&t) } else { h::amber(&t) };
        ui.container(Style::row().w(8.0).h(8.0).rounded(4.0).bg(dot));
        let _ = ui.icon(IconName::ChevronRight).size(14.0).text_color(t.border_strong);
    });
    resp.clicked()
}

struct Ghost { left: f32, top: f32, w: f32, h: f32, name: String, maximized: bool, target_device: String }

fn ghost_colors(i: usize) -> (Color, Color, Color) {
    match i % 3 {
        0 => (Color::hex(0x203937), Color::hex(0x38565D), Color::hex(0xD4E4EF)),
        1 => (Color::hex(0x253429), Color::hex(0x494B3A), Color::hex(0xEADCCF)),
        _ => (Color::hex(0x213730), Color::hex(0x3D534B), Color::hex(0xC9DAD2)),
    }
}

pub fn place_label(p: &cpui::Painter<'_>, rect: (f32, f32, f32, f32), name: &str, blockers: &[(f32, f32, f32, f32)]) -> Option<(f32, f32, String)> {
    let (rx, ry, rw, rh) = rect;
    if rw < 36.0 || rh < 22.0 { return None; }
    let avail = rw - 12.0;
    let positions = [
        (rx + 6.0, ry + 5.0),
        (rx + 6.0, ry + rh - 17.0),
        (rx + 6.0, ry + rh / 2.0 - 6.0),
    ];
    let font = Font::ui(10.0);
    for (px, py) in positions {
        if py < ry + 2.0 || py + 12.0 > ry + rh { continue; }
        let maxc = (avail / 6.0).max(0.0) as usize;
        if maxc < 3 { continue; }
        let label = h::truncate_mid(name, maxc);
        let tw = p.measure(font, &label);
        if tw > avail + 0.5 { continue; }
        for x in [px, rx + rw - 6.0 - tw] {
            let box_ = (x, py, tw, 11.0);
            if blockers.iter().any(|b| overlaps(box_, *b)) { continue; }
            if x < rx + 2.0 || x + tw > rx + rw - 2.0 { continue; }
            return Some((x, py, label));
        }
    }
    None
}

pub fn overlaps(a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)) -> bool {
    a.0 < b.0 + b.2 && a.0 + a.2 > b.0 && a.1 < b.1 + b.3 && a.1 + a.3 > b.1
}

/// Fits text to max_w using a middle ellipsis; empty when fewer than 2 chars fit.
fn fit_text(p: &cpui::Painter<'_>, font: Font, text: &str, max_w: f32) -> String {
    if max_w <= 0.0 { return String::new(); }
    if p.measure(font, text) <= max_w { return text.to_string(); }
    let total = text.chars().count();
    let mut lo = 0usize;
    let mut hi = total;
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let candidate = h::truncate_mid(text, mid);
        if p.measure(font, &candidate) <= max_w { lo = mid; } else { hi = mid - 1; }
    }
    if lo < 2 { String::new() } else { h::truncate_mid(text, lo) }
}

fn draw_window_monogram(p: &mut cpui::Painter<'_>, x: f32, y: f32, name: &str, bg: Color, fg: Color) {
    p.rounded(Rect::new(x, y, 13.0, 13.0), 3.5, bg);
    let font = Font::ui(10.0).bold();
    let mono = h::monogram(name);
    let mw = p.measure(font, &mono);
    p.text(font, (x + (13.0 - mw) / 2.0, y + 1.0), mono, fg);
}

fn draw_ghost_window(p: &mut cpui::Painter<'_>, rect: (f32, f32, f32, f32), name: &str, w: i32, h: i32, idx: usize, blockers: &[(f32, f32, f32, f32)]) {
    let (x, y, cw, ch) = rect;
    let (fill, border, fg) = ghost_colors(idx);
    p.rounded(Rect::new(x, y, cw, ch), 4.0, border);
    p.rounded(Rect::new(x + 1.0, y + 1.0, (cw - 2.0).max(0.0), (ch - 2.0).max(0.0)), 3.0, fill);
    if cw < 44.0 || ch < 20.0 { return; }
    let clear = |r: (f32, f32, f32, f32)| !blockers.iter().any(|b| overlaps(r, *b));
    if clear((x + 6.0, y + 5.0, 13.0, 13.0)) {
        draw_window_monogram(p, x + 6.0, y + 5.0, name, fg.alpha(0.12), fg);
    }
    let name_x = x + 6.0 + 13.0 + 4.0;
    let max_w = (x + cw - 6.0 - name_x).max(0.0);
    let label = fit_text(p, Font::ui(11.0).bold(), name, max_w);
    if !label.is_empty() {
        let tw = p.measure(Font::ui(11.0).bold(), &label);
        if clear((name_x, y + 4.0, tw, 12.0)) {
            p.text(Font::ui(11.0).bold(), (name_x, y + 4.0), &label, fg);
        }
    }
    if ch >= 38.0 {
        let size = format!("{w} × {h}");
        let sw = p.measure(Font::mono(11.0), &size);
        if sw <= cw - 12.0 && clear((x + 6.0, y + 21.0, sw, 12.0)) {
            p.text(Font::mono(11.0), (x + 6.0, y + 21.0), &size, fg.alpha(0.82));
        }
    }
}

fn draw_active_window(p: &mut cpui::Painter<'_>, rect: (f32, f32, f32, f32), name: &str, w: i32, h: i32, maximized: bool) {
    let (x, y, cw, ch) = rect;
    p.rounded(Rect::new(x, y, cw, ch), 4.0, Color::hex(0xE9FCA9));
    p.rounded(Rect::new(x + 1.0, y + 1.0, (cw - 2.0).max(0.0), (ch - 2.0).max(0.0)), 3.0, Color::hex(0xD2F36B));
    if !maximized && cw >= 32.0 && ch >= 32.0 {
        for (hx, hy) in [(x - 2.0, y - 2.0), (x + cw - 3.0, y - 2.0), (x - 2.0, y + ch - 3.0), (x + cw - 3.0, y + ch - 3.0)] {
            p.rounded(Rect::new(hx, hy, 5.0, 5.0), 1.0, Color::hex(0x182B16));
            p.rounded(Rect::new(hx + 1.0, hy + 1.0, 3.0, 3.0), 0.6, Color::hex(0xD2F36B));
        }
    }
    if cw < 40.0 || ch < 18.0 { return; }
    let fg = Color::hex(0x19290F);
    if cw >= 64.0 && ch >= 26.0 {
        draw_window_monogram(p, x + 6.0, y + 5.0, name, Color::hex(0x1C2F12), Color::hex(0xD2F36B));
        let name_x = x + 6.0 + 13.0 + 4.0;
        let max_w = (x + cw - 6.0 - name_x).max(0.0);
        let suffix = if maximized { " · 最大化" } else { "" };
        let font = Font::ui(11.0).bold();
        let full = format!("{name}{suffix}");
        let label = if p.measure(font, &full) <= max_w { full } else { fit_text(p, font, name, max_w) };
        if !label.is_empty() {
            p.text(font, (name_x, y + 4.0), &label, fg);
        }
        if ch >= 42.0 {
            let size = format!("{w} × {h}");
            if p.measure(Font::mono(11.0), &size) <= cw - 12.0 {
                p.text(Font::mono(11.0), (x + 6.0, y + 21.0), &size, fg.alpha(0.86));
            }
        }
        if ch >= 62.0 && cw >= 56.0 {
            p.text(Font::ui(11.0).bold(), (x + 6.0, y + ch - 16.0), "当前规则", fg);
        }
    } else {
        let label = fit_text(p, Font::ui(10.0).bold(), name, cw - 10.0);
        if !label.is_empty() {
            p.text(Font::ui(10.0).bold(), (x + 5.0, y + 4.0), &label, fg);
        }
    }
}

fn draw_offline_window(p: &mut cpui::Painter<'_>, rect: (f32, f32, f32, f32), name: &str, w: i32, h: i32) {
    let (x, y, cw, ch) = rect;
    p.rounded(Rect::new(x, y, cw, ch), 4.0, Color::hex(0xE2AB55));
    p.rounded(Rect::new(x + 1.0, y + 1.0, (cw - 2.0).max(0.0), (ch - 2.0).max(0.0)), 3.0, Color::hex(0x4A3A22));
    if cw < 40.0 || ch < 18.0 { return; }
    let fg = Color::hex(0xFBEFD9);
    if cw >= 64.0 && ch >= 26.0 {
        draw_window_monogram(p, x + 6.0, y + 5.0, name, fg.alpha(0.14), fg);
        let name_x = x + 6.0 + 13.0 + 4.0;
        let max_w = (x + cw - 6.0 - name_x).max(0.0);
        let label = fit_text(p, Font::ui(11.0).bold(), name, max_w);
        if !label.is_empty() {
            p.text(Font::ui(11.0).bold(), (name_x, y + 4.0), &label, fg);
        }
        if ch >= 42.0 {
            let size = format!("{w} × {h}");
            if p.measure(Font::mono(11.0), &size) <= cw - 12.0 {
                p.text(Font::mono(11.0), (x + 6.0, y + 21.0), &size, fg.alpha(0.86));
            }
        }
        if ch >= 60.0 && cw >= 56.0 {
            p.text(Font::ui(11.0).bold(), (x + 6.0, y + ch - 16.0), "临时适配", fg);
        }
    } else {
        let label = fit_text(p, Font::ui(10.0).bold(), name, cw - 10.0);
        if !label.is_empty() {
            p.text(Font::ui(10.0).bold(), (x + 5.0, y + 4.0), &label, fg);
        }
    }
}

fn draw_preview(ui: &mut Ui<'_>, rule: &RuleView, draft: &Draft, monitors: Vec<Monitor>, ghosts: Vec<Ghost>) {
    let name = rule.name.clone();
    let saved = rule.window;
    let draft_state = draft.state;
    let (dx, dy, dw, dh) = (draft.x.clone(), draft.y.clone(), draft.w.clone(), draft.h.clone());
    let draft_key = draft.monitor.clone();
    ui.canvas(Sizing::FILL, Sizing::Fixed(238.0)).paint(move |p| {
        let (w, h) = p.size();
        p.rounded(Rect::new(0.0, 0.0, w, h), 12.0, Color::hex(0x0C201B));
        p.rounded(Rect::new(1.0, 1.0, (w - 2.0).max(0.0), (h - 2.0).max(0.0)), 11.0, Color::hex(0x132922));
        // 16px dot grid, matching the design's dark map surface.
        let dot = Color::hex(0xD3E8DD).alpha(0.16);
        let mut gy = 7.0;
        while gy < h - 5.0 {
            let mut gx = 7.0;
            while gx < w - 5.0 {
                p.rounded(Rect::new(gx, gy, 1.6, 1.6), 0.8, dot);
                gx += 16.0;
            }
            gy += 16.0;
        }
        let cap_left = Color::hex(0x87A598);
        let cap_right = Color::hex(0xC4D8CE);
        let count_label = format!("{} 台显示器在线", monitors.len());
        let count_w = p.measure(Font::ui(11.0), &count_label);
        if monitors.is_empty() {
            p.text(Font::mono(11.0), (15.0, 12.0), "虚拟桌面", cap_left);
            p.text(Font::ui(11.0), (w - 15.0 - count_w, 12.0), &count_label, cap_right);
            let message = "现在没有可用显示器，接上屏幕后再试";
            let mw = p.measure(Font::ui(13.0), message);
            p.text(Font::ui(13.0), ((w - mw) / 2.0, h / 2.0 - 8.0), message, cap_left);
            return;
        }
        let min_x = monitors.iter().map(|m| m.bounds.left).min().unwrap_or(0);
        let min_y = monitors.iter().map(|m| m.bounds.top).min().unwrap_or(0);
        let max_x = monitors.iter().map(|m| m.bounds.right).max().unwrap_or(1);
        let max_y = monitors.iter().map(|m| m.bounds.bottom).max().unwrap_or(1);
        let vw = (max_x - min_x).max(1);
        let vh = (max_y - min_y).max(1);
        p.text(Font::mono(11.0), (15.0, 12.0), format!("虚拟桌面 · {} × {}", vw, vh), cap_left);
        p.text(Font::ui(11.0), (w - 15.0 - count_w, 12.0), &count_label, cap_right);
        let target = monitors.iter().find(|m| monitor_matches(&draft_key, m));
        let pad_x = 20.0;
        let top = 54.0;
        let avail_w = (w - pad_x * 2.0).max(40.0);
        let avail_h = (h - top - 14.0).max(40.0);
        let scale = (avail_w / vw as f32).min(avail_h / vh as f32);
        let total_w = vw as f32 * scale;
        let total_h = vh as f32 * scale;
        let ox = (w - total_w) / 2.0;
        let oy = top + (avail_h - total_h) / 2.0;
        // Screen faces: faint translucent fill; main screen gets the lime border.
        for m in &monitors {
            let mx = ox + (m.bounds.left - min_x) as f32 * scale;
            let my = oy + (m.bounds.top - min_y) as f32 * scale;
            let mw = (m.bounds.width() as f32 * scale).max(4.0);
            let mh = (m.bounds.height() as f32 * scale).max(4.0);
            // Pre-blended opaque colors: 1px border, subtle face, slightly lighter work area.
            let border = if m.primary { Color::hex(0x58723C) } else { Color::hex(0x435951) };
            let fill = if m.primary { Color::hex(0x193024) } else { Color::hex(0x1C322B) };
            let work = if m.primary { Color::hex(0x1F352A) } else { Color::hex(0x223730) };
            p.rounded(Rect::new(mx - 1.0, my - 1.0, mw + 2.0, mh + 2.0), 6.0, border);
            p.rounded(Rect::new(mx, my, mw, mh), 5.0, fill);
            let wx = (m.work.left - m.bounds.left) as f32 * scale;
            let wy = (m.work.top - m.bounds.top) as f32 * scale;
            let ww = m.work.width() as f32 * scale;
            let wh = m.work.height() as f32 * scale;
            if ww > 10.0 && wh > 8.0 {
                p.rounded(Rect::new(mx + wx, my + wy, ww, wh), 3.0, work);
            }
        }
        // Labels sit in the band above the screens, clipped before the next monitor's label.
        let label_y = 34.0;
        let mut ordered: Vec<&Monitor> = monitors.iter().collect();
        ordered.sort_by_key(|m| m.bounds.left);
        let mut prev_right = 15.0;
        for (idx, m) in ordered.iter().enumerate() {
            let mx = ox + (m.bounds.left - min_x) as f32 * scale;
            let next_mx = ordered.get(idx + 1).map(|n| ox + (n.bounds.left - min_x) as f32 * scale).unwrap_or(w - 15.0);
            let mut x = mx.max(prev_right);
            let start_x = x;
            let end = (next_mx - 8.0).min(w - 15.0);
            if end - x < 36.0 { continue; }
            if m.primary {
                p.rounded(Rect::new(x, label_y + 3.0, 4.0, 4.0), 2.0, Color::hex(0xD2F36B));
                x += 9.0;
            }
            let res = format!("{} × {}", m.bounds.width(), m.bounds.height());
            let res_w = p.measure(Font::mono(11.0), &res);
            let name_avail = end - x;
            let name_w = p.measure(Font::ui(11.0), &m.label);
            let show_res = name_w + 6.0 + res_w <= name_avail;
            let max_name = if show_res { name_avail - 6.0 - res_w } else { name_avail };
            let label = fit_text(p, Font::ui(11.0), &m.label, max_name);
            if label.is_empty() { prev_right = start_x; continue; }
            p.text(Font::ui(11.0), (x, label_y), &label, Color::hex(0xC4D8CE));
            let label_w = p.measure(Font::ui(11.0), &label);
            x += label_w;
            if show_res {
                p.text(Font::mono(11.0), (x + 6.0, label_y), &res, Color::hex(0x7F9C8F));
                x += 6.0 + res_w;
            }
            prev_right = x + 8.0;
        }
        if let Some(t) = target {
            // Resolve the edited window first so its rect can occlude ghost labels.
            let maximized = draft_state == WindowState::Maximized;
            let (wx, wy, ww, wh) = if maximized {
                (t.bounds.left as f32, t.bounds.top as f32, t.bounds.width() as f32, t.bounds.height() as f32)
            } else {
                let x = dx.trim().parse::<i32>().unwrap_or(saved.x);
                let y = dy.trim().parse::<i32>().unwrap_or(saved.y);
                let ww = dw.trim().parse::<i32>().unwrap_or(saved.w);
                let wh = dh.trim().parse::<i32>().unwrap_or(saved.h);
                (t.work.left as f32 + x as f32, t.work.top as f32 + y as f32, ww as f32, wh as f32)
            };
            let aw = (ww * scale).max(10.0).min(total_w);
            let ah = (wh * scale).max(10.0).min(total_h);
            let ax = (ox + (wx - min_x as f32) * scale).clamp(ox, (ox + total_w - aw).max(ox));
            let ay = (oy + (wy - min_y as f32) * scale).clamp(oy, (oy + total_h - ah).max(oy));
            let active_rect = (ax, ay, aw, ah);
            // Other enabled rules on the target screen, biggest first; the edited rule is drawn last.
            let mut visible: Vec<&Ghost> = ghosts.iter().filter(|g| g.target_device == t.device_path).collect();
            visible.sort_by(|a, b| (b.w * b.h).partial_cmp(&(a.w * a.h)).unwrap_or(std::cmp::Ordering::Equal));
            let rects: Vec<(f32, f32, f32, f32)> = visible.iter().map(|g| {
                let gw = (g.w * scale).max(8.0);
                let gh = (g.h * scale).max(6.0);
                let gx = (ox + (g.left - min_x as f32) * scale).clamp(ox, (ox + total_w - gw).max(ox));
                let gy = (oy + (g.top - min_y as f32) * scale).clamp(oy, (oy + total_h - gh).max(oy));
                (gx, gy, gw, gh)
            }).collect();
            for (idx, g) in visible.iter().enumerate() {
                let mut blockers: Vec<(f32, f32, f32, f32)> = rects[idx + 1..].to_vec();
                blockers.push(active_rect);
                draw_ghost_window(p, rects[idx], &g.name, g.w as i32, g.h as i32, idx, &blockers);
            }
            draw_active_window(p, active_rect, &name, ww as i32, wh as i32, maximized);
        } else if let Some(t) = monitors.iter().find(|m| m.primary).or_else(|| monitors.first()) {
            // Offline target: preview the temporary primary-screen fit used when applying.
            let work_w = t.work.width().max(1) as f32;
            let work_h = t.work.height().max(1) as f32;
            let fit = (work_w / saved.w.max(1) as f32).min(work_h / saved.h.max(1) as f32).min(1.0);
            let ww = saved.w.max(1) as f32 * fit;
            let wh = saved.h.max(1) as f32 * fit;
            let wx = t.work.left as f32 + (work_w - ww) / 2.0;
            let wy = t.work.top as f32 + (work_h - wh) / 2.0;
            let aw = (ww * scale).max(10.0).min(total_w);
            let ah = (wh * scale).max(10.0).min(total_h);
            let ax = (ox + (wx - min_x as f32) * scale).clamp(ox, (ox + total_w - aw).max(ox));
            let ay = (oy + (wy - min_y as f32) * scale).clamp(oy, (oy + total_h - ah).max(oy));
            draw_offline_window(p, (ax, ay, aw, ah), &name, saved.w, saved.h);
        }
    });
}

fn inspector(app: &mut App, ui: &mut Ui<'_>, rule: &RuleView) {
    let t = ui.theme();
    let mut draft = app.draft.clone().unwrap_or_else(|| app::draft_from_rule(rule));
    let busy = app.rule_busy.is_some();
    let monitors = app.snapshot.monitors.clone();
    // Ghost windows of the other enabled rules.
    let ghosts: Vec<Ghost> = app.snapshot.rules.iter().filter(|r| r.exe != rule.exe && r.enabled && r.connected)
        .filter_map(|r| r.effective.as_ref().map(|e| Ghost { left: e.left as f32, top: e.top as f32, w: e.width as f32, h: e.height as f32, name: r.name.clone(), maximized: e.maximized, target_device: e.target_device_path.clone() }))
        .collect();
    let rule_card = Style::column().w_fill().h_fill().bg(t.surface).border(1.0, t.border).rounded(16.0)
        .shadow(10.0, 1.0, Color::hex(0x0D1E18).alpha(if t.is_dark() { 0.35 } else { 0.05 }))
        .overflow_hidden();
    let mut action: Option<&'static str> = None;
    let mut toggle_enabled = false;
    let mut copy_exe = false;
    let mut recapture = false;
    let mut delete_prompt = false;
    let mut reset_to_recorded = false;
    let mut reset_to_saved = false;
    let mut center_draft = false;
    ui.container(rule_card).children(|ui| {
        // Header: 19/20/15/24 padding, 22px title, single path/record line, no divider below.
        ui.row().w_fill().gap(12.0).pl(24.0).pr(20.0).pt(19.0).pb(15.0).items_center().children(|ui| {
            app::program_tile(ui, &app.icons, &rule.name, &rule.exe, 44.0);
            ui.column().w_fill().gap(1.0).children(|ui| {
                ui.text(wrap_long(&rule.name)).font_semibold().text_size(22.0).letter_spacing(-0.5).truncate().w_fill();
                ui.row().w_fill().gap(6.0).items_center().children(|ui| {
                    ui.text(h::truncate_mid(&h::file_name_of(&rule.exe), 30)).text_size(11.0).mono().muted();
                    ui.text("·").text_size(11.0).muted();
                    ui.text(h::fmt_recorded(rule.recorded_at_ms)).text_size(11.0).muted();
                });
            });
            ui.row().gap(7.0).pl(8.0).items_center().children(|ui| {
                let mut on = rule.enabled;
                let sw = ui.switch(&mut on, "").disabled(app.draft_dirty || busy);
                if sw.changed() { toggle_enabled = true; }
                if h::icon_button(ui, IconName::More, "更多规则操作", !busy) { app.more_menu = !app.more_menu; }
            });
        });
        if app.more_menu {
            ui.column().w_fill().pl(24.0).pr(20.0).pb(10.0).gap(2.0).children(|ui| {
                ui.row().w_fill().gap(8.0).children(|ui| {
                    if ui.button("重新记录这个窗口").small().ghost().icon(IconName::Refresh).disabled(busy).clicked() { recapture = true; }
                    if ui.button("复制程序路径").small().ghost().icon(IconName::Copy).clicked() { copy_exe = true; }
                    ui.spacer();
                    if ui.button("删除规则…").small().danger().icon(IconName::Trash).disabled(busy).clicked() { delete_prompt = true; }
                });
            });
        }
        // Preview map: title/status header line + 238px dotted canvas.
        ui.column().w_fill().pl(24.0).pr(22.0).children(|ui| {
            ui.row().w_fill().min_h(22.0).mb(8.0).items_center().children(|ui| {
                let _ = ui.icon(IconName::Monitor).size(14.0).text_color(h::muted2(&t));
                ui.text("启动位置预览").text_size(11.0).font_semibold().text_color(h::ink2(&t));
                ui.spacer();
                let target_ok = find_monitor(&monitors, &draft.monitor).is_some();
                let (label, ok) = if !rule.enabled { ("规则已停用".to_string(), false) } else if !target_ok { ("目标显示器未连接".to_string(), false) } else if app.draft_dirty { ("预览 · 保存后用于下次打开".to_string(), true) } else if rule.effective.as_ref().map(|e| e.adapted).unwrap_or(false) && rule.connected { ("屏幕布局已变化，将自动适配".to_string(), false) } else { ("与当前布局匹配".to_string(), true) };
                let status_color = if ok { h::teal(&t) } else { h::amber(&t) };
                let _ = ui.icon(if ok { IconName::Success } else { IconName::Warning }).size(13.0).text_color(status_color);
                ui.text(label).text_size(11.0).text_color(status_color);
            });
            draw_preview(ui, rule, &draft, monitors.clone(), ghosts);
        });
        // Live status
        ui.column().w_fill().pl(24.0).pr(24.0).pt(10.0).children(|ui| { live_status(app, ui, rule); });
        // Form scrolls inside the fixed card.
        ui.scroll().w_fill().h_fill().children(|ui| {
            ui.column().w_fill().px(24.0).pt(15.0).pb(10.0).children(|ui| {
                // Target monitor + window state, weighted 1.32 / 0.92.
                ui.row().w_fill().gap(12.0).items_end().children(|ui| {
                    ui.column().w(Sizing::Grow(1.32)).gap(5.0).children(|ui| {
                        ui.text("目标显示器").text_size(11.0).font_semibold().text_color(t.muted_foreground);
                        let mut options: Vec<(crate::model::MonitorKey, String)> = monitors.iter().map(|m| {
                            (m.key(), format!("{} · {}", h::truncate_mid(&m.label, 22), if m.primary { "主显示器" } else { "扩展屏幕" }))
                        }).collect();
                        if !options.iter().any(|(k, _)| k == &draft.monitor) {
                            options.push((draft.monitor.clone(), format!("{} · 未连接", h::truncate_mid(&draft.monitor.label, 22))));
                        }
                        if ui.select(&mut draft.monitor, &options).w_fill().disabled(busy).changed() {
                            app.target_menu = false;
                        }
                    });
                    ui.column().w(Sizing::Grow(0.92)).gap(5.0).children(|ui| {
                        ui.text("窗口状态").text_size(11.0).font_semibold().text_color(t.muted_foreground);
                        let mut state_value = draft.state;
                        let changed = ui.segmented(&mut state_value).w_fill().aria_label("启动时的窗口状态").children(|group| {
                            group.item(WindowState::Normal, "普通窗口");
                            group.item(WindowState::Maximized, "最大化");
                        });
                        if changed && !busy { draft.state = state_value; }
                    });
                });
                // Design has two metric grids: wide = 5 columns, narrow = 4 columns + margin below.
                let wide_metrics = ui.available_width() >= 540.0;
                if wide_metrics {
                    ui.row().w_fill().gap(8.0).pt(11.0).items_start().children(|ui| {
                        ui.column().w(Sizing::Grow(0.82)).children(|ui| { h::metric_box(ui, "X", "距左边", &mut draft.x, app.field_errors.get("x"), busy, false); });
                        ui.column().w(Sizing::Grow(0.82)).children(|ui| { h::metric_box(ui, "Y", "距顶部", &mut draft.y, app.field_errors.get("y"), busy, false); });
                        ui.column().w(Sizing::Grow(0.98)).children(|ui| { h::metric_box(ui, "W", "窗口宽度", &mut draft.w, app.field_errors.get("w"), busy, false); });
                        ui.column().w(Sizing::Grow(0.98)).children(|ui| { h::metric_box(ui, "H", "窗口高度", &mut draft.h, app.field_errors.get("h"), busy, false); });
                        ui.column().w(Sizing::Grow(1.45)).children(|ui| { h::metric_box(ui, "底边距", "距任务栏上沿", &mut draft.bottom_margin, app.field_errors.get("bottomMargin"), busy || draft.state == WindowState::Maximized, true); });
                    });
                } else {
                    ui.row().w_fill().gap(8.0).pt(11.0).items_start().children(|ui| {
                        ui.column().w(Sizing::Grow(0.9)).children(|ui| { h::metric_box(ui, "X", "距左边", &mut draft.x, app.field_errors.get("x"), busy, false); });
                        ui.column().w(Sizing::Grow(0.9)).children(|ui| { h::metric_box(ui, "Y", "距顶部", &mut draft.y, app.field_errors.get("y"), busy, false); });
                        ui.column().w(Sizing::Grow(1.1)).children(|ui| { h::metric_box(ui, "W", "窗口宽度", &mut draft.w, app.field_errors.get("w"), busy, false); });
                        ui.column().w(Sizing::Grow(1.1)).children(|ui| { h::metric_box(ui, "H", "窗口高度", &mut draft.h, app.field_errors.get("h"), busy, false); });
                    });
                    ui.row().w_fill().gap(8.0).pt(8.0).items_start().children(|ui| {
                        ui.column().w(150.0).children(|ui| { h::metric_box(ui, "底边距", "距任务栏上沿", &mut draft.bottom_margin, app.field_errors.get("bottomMargin"), busy || draft.state == WindowState::Maximized, true); });
                    });
                }
                if !app.field_errors.is_empty() {
                    if let Some(first) = app.field_errors.values().next() {
                        ui.container(Style::row().w_fill().pt(6.0)).children(|ui| {
                            ui.text(wrap_long(first)).text_size(11.0).text_color(h::danger(&t)).w_fill();
                        });
                    }
                }
                // Mini-program layout options: two cards side by side (design .layout-options).
                if rule.arrange_supported {
                    let lock_arrange = busy || draft.state == WindowState::Maximized;
                    ui.container(Style::row().w_fill().pt(12.0)).children(|ui| {
                        h::program_layout_cards(ui, &mut draft, &app.field_errors, lock_arrange, busy);
                    });
                }
                // Field meta: note + native link buttons.
                ui.row().w_fill().gap(10.0).pt(7.0).items_center().children(|ui| {
                    let meta = if draft.state == WindowState::Maximized { "最大化时铺满工作区；下方数值是还原窗口时使用的大小。".to_string() } else { "按可见外框相对所选屏幕工作区的左上角计算，不含外侧的透明拖动边框和阴影 · 保存后影响下次重新打开。".to_string() };
                    ui.text(wrap_long(&meta)).text_size(11.0).text_color(t.muted_foreground).w_fill().line_height(15.5);
                    if h::link_button(ui, "居中", !busy && draft.state != WindowState::Maximized) { center_draft = true; }
                    if h::link_button(ui, "恢复记录值", rule.recorded.is_some() && !busy) { reset_to_recorded = true; }
                });
                // Policy note (compact design .policy).
                let target_online = find_monitor(&monitors, &draft.monitor).is_some();
                let (lead, body) = if target_online {
                    ("规则会随屏幕适配。", "显示器不在或布局改变时，窗口会按新屏幕缩放并收进工作区，原规则不会丢。".to_string())
                } else {
                    ("目标屏未连接。", format!("下次打开会先按当前主屏适配。“立即应用”也只使用当前连接的屏幕，原规则仍指向 {}，这里的数值不会被改写。", rule.monitor.label))
                };
                ui.container(Style::row().w_fill().pt(11.0)).children(|ui| { h::policy_note(ui, lead, &body, !target_online); });
            });
        });
        // Footer: pinned to the card bottom, 1px top line, 13/14 padding, 11px note.
        ui.container(Style::row().w_fill().h(1.0).bg(if t.is_dark() { t.border } else { Color::hex(0xE9EFEA) }));
        let footer_wide = ui.available_width() >= 560.0;
        let mut footer_buttons = |ui: &mut Ui<'_>| {
            let mut th = t;
            th.font_size = 12.0;
            ui.with_theme(th, |ui| {
                if h::button(ui, "取消更改", h::Btn::Quiet, None, app.draft_dirty && !busy) { reset_to_saved = true; }
                if h::button(ui, "保存规则", h::Btn::Outline, None, app.draft_dirty && !busy) { action = Some("save"); }
                let running = app.running_exes.contains(&exe_key(&rule.exe));
                let label = if app.rule_busy == Some("apply") { "正在应用…" } else { "立即应用" };
                if h::button(ui, label, h::Btn::Primary, Some(IconName::ArrowRight), running && !busy) { action = Some("apply"); }
            });
        };
        if footer_wide {
            ui.row().w_fill().gap(8.0).pl(24.0).pr(22.0).pt(13.0).pb(14.0).items_center().children(|ui| {
                ui.text(wrap_long("保存只更新规则；“立即应用”会按保存后的规则调整窗口一次。")).text_size(11.0).text_color(t.muted_foreground).w_fill().line_height(16.5);
                footer_buttons(ui);
            });
        } else {
            ui.column().w_fill().gap(8.0).pl(24.0).pr(22.0).pt(12.0).pb(12.0).children(|ui| {
                ui.text(wrap_long("保存只更新规则；“立即应用”会按保存后的规则调整窗口一次。")).text_size(11.0).text_color(t.muted_foreground).w_fill().line_height(16.5);
                ui.row().w_fill().gap(8.0).items_center().children(|ui| {
                    ui.spacer();
                    footer_buttons(ui);
                });
            });
        }
    });
    // Apply draft edits
    let original = app.draft.clone();
    let changed = match &original { Some(orig) => !app::same_draft(orig, &draft), None => true };
    if changed {
        app.draft = Some(draft.clone());
        app.field_errors.clear();
        app.recompute_dirty();
    }
    if center_draft {
        if let Some(m) = find_monitor(&monitors, &draft.monitor) {
            let ww = m.work.width(); let wh = m.work.height();
            let w = draft.w.trim().parse::<i32>().unwrap_or(rule.window.w); let h = draft.h.trim().parse::<i32>().unwrap_or(rule.window.h);
            draft.x = ((ww - w) / 2).max(0).to_string();
            draft.y = ((wh - h) / 2).max(0).to_string();
            app.draft = Some(draft.clone());
            app.recompute_dirty();
        }
    }
    if reset_to_saved {
        app.draft = Some(app::draft_from_rule(rule));
        app.draft_dirty = false;
        app.field_errors.clear();
    }
    if reset_to_recorded {
        app.draft = Some(draft_from_recorded(rule));
        app.recompute_dirty();
        app.field_errors.clear();
    }
    if copy_exe { ui.copy_text(&rule.exe); app.toast("已复制程序路径", false); }
    if recapture { app.more_menu = false; app.start_capture(); }
    if delete_prompt { app.more_menu = false; app.modal = app::Modal::ConfirmDelete { exe: rule.exe.clone() }; }
    if toggle_enabled {
        match commands::set_rule_enabled(rule.exe.clone(), !rule.enabled, &app.shared) {
            Ok(()) => { app.toast(if rule.enabled { format!("已停用 {}", rule.name) } else { format!("已启用 {}", rule.name) }, false); app.refresh_snapshot(); }
            Err(error) => { app.toast(error, true); app.refresh_snapshot(); }
        }
    }
    if action == Some("save") { save_rule(app); }
    if action == Some("apply") { apply_rule(app); }
}

fn live_status(app: &mut App, ui: &mut Ui<'_>, rule: &RuleView) {
    let t = ui.theme();
    let exe = rule.exe.clone();
    let state = match &app.live {
        Some(LiveState::Ready(e, status)) if e == &exe => Some(Some(status.clone())),
        Some(LiveState::None(e)) if e == &exe => Some(None),
        Some(LiveState::Error(e)) if e == &exe => Some(None),
        None => None,
        Some(LiveState::Loading(_)) => None,
        _ => None,
    };
    let error = matches!(&app.live, Some(LiveState::Error(e)) if e == &exe);
    let minimized = matches!(&state, Some(Some(s)) if matches!(s.state, crate::model::TargetWindowState::Minimized));
    let (border, bg) = if minimized || error { (h::amber_border(&t), h::amber_soft(&t)) } else { (t.border, h::surface2(&t)) };
    let mut save_now = false;
    ui.container(Style::column().w_fill().min_h(46.0).gap(5.0).px(11.0).py(8.0).rounded(10.0).bg(bg).border(1.0, border)).justify_center().children(|ui| {
        match state {
            Some(Some(s)) => {
                let maximized = matches!(s.state, crate::model::TargetWindowState::Maximized);
                let state_label = if minimized { if s.restore_maximized { "已最小化 · 还原后最大化" } else { "已最小化" } } else if maximized { "已最大化" } else { "普通窗口" };
                let state_color = if minimized { h::amber(&t) } else { h::teal(&t) };
                let value_color = if minimized { if t.is_dark() { Color::hex(0xE8C08A) } else { Color::hex(0x644B22) } } else { t.foreground };
                let dot_color = if minimized { h::amber(&t) } else { h::teal(&t) };
                let state_icon = if minimized { IconName::Minus } else if maximized { IconName::Expand } else { IconName::Success };
                let main = |ui: &mut Ui<'_>| {
                    ui.row().w_fill().flex_wrap().gap_x(9.0).gap_y(3.0).items_center().children(|ui| {
                        ui.row().gap(5.0).items_center().children(|ui| {
                            ui.container(Style::row().w(6.0).h(6.0).rounded(3.0).bg(dot_color));
                            ui.text("当前状态").text_size(11.0).font_semibold().text_color(t.muted_foreground);
                        });
                        ui.container(Style::row().h(18.0).gap(4.0).items_center()).children(|ui| {
                            let _ = ui.icon(state_icon).size(13.0).text_color(state_color);
                            ui.text(state_label).text_size(12.0).font_semibold().text_color(state_color).line_height(16.0);
                        });
                        let _ = ui.icon(IconName::Monitor).size(13.0).text_color(h::muted2(&t));
                        ui.text(h::truncate_mid(&s.monitor, 20)).text_size(11.0).text_color(t.muted_foreground);
                    });
                };
                let mut actions = |ui: &mut Ui<'_>, fill: bool| {
                    let style = if fill { Style::row().w_fill().flex_wrap().gap_x(8.0).gap_y(5.0).items_center() } else { Style::row().flex_wrap().gap_x(8.0).gap_y(5.0).items_center() };
                    ui.container(style).children(|ui| {
                        if fill { ui.spacer(); }
                        ui.text(if minimized { "还原位置" } else { "当前位置" }).text_size(11.0).text_color(t.muted_foreground);
                        for (label, value) in [("X", s.x), ("Y", s.y), ("W", s.w), ("H", s.h)] {
                            ui.row().gap(3.0).items_center().children(|ui| {
                                ui.text(label).text_size(11.0).mono().text_color(t.muted_foreground);
                                ui.text(value.to_string()).text_size(13.0).mono().font_semibold().tabular_nums(true).text_color(value_color);
                            });
                        }
                        let enabled = app.rule_busy.is_none() && !app.draft_dirty;
                        let label = if app.rule_busy == Some("current") { "正在保存…" } else { "按当前状态保存" };
                        if h::small_outline_button(ui, label, enabled) { save_now = true; }
                    });
                };
                if ui.available_width() >= 560.0 {
                    ui.row().w_fill().gap(12.0).items_center().children(|ui| {
                        ui.container(Style::row().w_fill().min_w(0.0)).children(|ui| main(ui));
                        actions(ui, false);
                    });
                } else {
                    main(ui);
                    actions(ui, true);
                }
                if s.windows > 1 {
                    ui.text(format!("检测到 {} 扇主窗口，这里显示最前方的一扇。", s.windows)).text_size(11.0).text_color(t.muted_foreground).w_fill();
                }
            }
            _ => {
                let (text, is_error) = match &state {
                    Some(None) if error => ("暂时无法读取，稍后自动重试", true),
                    Some(None) => ("未检测到目标的主窗口；程序未运行，或只在托盘中", false),
                    _ => ("正在读取…", false),
                };
                ui.row().w_fill().flex_wrap().gap_x(9.0).gap_y(3.0).items_center().children(|ui| {
                    ui.row().gap(5.0).items_center().children(|ui| {
                        ui.container(Style::row().w(6.0).h(6.0).rounded(3.0).bg(if is_error { h::amber(&t) } else { h::muted2(&t) }));
                        ui.text("当前状态").text_size(11.0).font_semibold().text_color(t.muted_foreground);
                    });
                    ui.text(text).text_size(12.0).font_semibold().text_color(if is_error { h::amber(&t) } else { h::muted2(&t) });
                });
            }
        }
    });
    if save_now { save_current(app); }
}

fn save_rule(app: &mut App) {
    let Some(rule) = app.selected_rule() else { return };
    let Some(draft) = app.draft.clone() else { return };
    let parsed = match parse_fields(&draft) { Ok(p) => p, Err(errors) => { app.field_errors = errors; return; } };
    let owned = rule_from_view(&rule);
    let input = rule_input(&owned, &draft, &parsed);
    app.rule_busy = Some("save");
    app.field_errors.clear();
    match commands::update_rule(rule.exe.clone(), input, &app.shared) {
        Ok(()) => { app.rule_busy = None; app.draft_dirty = false; app.toast("规则已保存，下次重新打开时自动生效", false); app.refresh_snapshot(); }
        Err(error) => { app.rule_busy = None; app.apply_server_error(error); }
    }
}

fn save_current(app: &mut App) {
    let Some(rule) = app.selected_rule() else { return };
    app.rule_busy = Some("current");
    match commands::save_rule_from_status(rule.exe.clone(), &app.shared) {
        Ok(()) => { app.rule_busy = None; app.draft_dirty = false; app.toast("已按当前状态保存规则，下次重新打开时自动生效", false); app.refresh_snapshot(); }
        Err(error) => { app.rule_busy = None; app.apply_server_error(error); app.refresh_snapshot(); }
    }
}

fn apply_rule(app: &mut App) {
    if app.rule_busy.is_some() { return; }
    let Some(rule) = app.selected_rule() else { return };
    if !app.running_exes.contains(&exe_key(&rule.exe)) { app.toast("程序没有在运行，暂时不能立即应用。", false); return; }
    let Some(draft) = app.draft.clone() else { return };
    let parsed = match parse_fields(&draft) { Ok(p) => p, Err(errors) => { app.field_errors = errors; return; } };
    let needs_save = app.draft_dirty;
    app.field_errors.clear();
    if needs_save {
        let owned = rule_from_view(&rule);
        let input = rule_input(&owned, &draft, &parsed);
        match commands::update_rule(rule.exe.clone(), input, &app.shared) {
            Ok(()) => { app.draft_dirty = false; }
            Err(error) => { app.apply_server_error(error); return; }
        }
    }
    app.rule_busy = Some("apply");
    let exe = rule.exe.clone();
    app.bg(move || app::Msg::Apply(commands::apply_rule_now(&exe), needs_save));
}

pub fn onboarding(app: &mut App, ui: &mut Ui<'_>) {
    let t = ui.theme();
    ui.scroll().w_fill().h_fill().children(|ui| {
        ui.column().w_fill().px(44.0).pt(34.0).pb(34.0).children(|ui| {
            ui.row().w_fill().gap(34.0).items_start().children(|ui| {
                ui.column().w_fill().gap(10.0).children(|ui| {
                    ui.text("第一次使用").text_size(11.0).font_semibold().text_color(h::teal(&t)).letter_spacing(1.6);
                    ui.text("把常用的窗口，").font_semibold().text_size(34.0);
                    ui.row().gap(0.0).items_center().children(|ui| {
                        ui.text("放回").font_semibold().text_size(34.0);
                        ui.text("熟悉的位置").font_semibold().text_size(34.0).text_color(h::teal(&t));
                        ui.text("。").font_semibold().text_size(34.0);
                    });
                    ui.text(wrap_long("WindowAnchor 记住应用窗口所在的屏幕、大小和位置。以后重新打开时，它会把新窗口放回你安排的样子。已经打开的窗口和手动还原不会被打扰。")).text_size(14.0).muted().line_height(23.0).w_fill();
                    ui.row().gap(10.0).pt(10.0).children(|ui| {
                        if h::button(ui, "记录第一个窗口", h::Btn::Signal, Some(IconName::Plus), true) { app.start_capture(); }
                        if h::button(ui, "选择运行中的程序", h::Btn::Outline, Some(IconName::List), true) { app.open_picker(); }
                    });
                    ui.row().w_fill().gap(7.0).items_start().pt(4.0).children(|ui| {
                        let _ = ui.icon(IconName::Mouse).size(14.0).text_color(h::muted2(&t));
                        ui.text(wrap_long("点“记录窗口”再切到目标应用，点它上面的浮动按钮就能记录；选择列表则不用切换窗口，直接挑一个正在打开的程序来配置。")).text_size(12.0).muted().w_fill();
                    });
                    ui.column().w_fill().gap(4.0).pt(14.0).children(|ui| {
                        for (num, title, desc) in [
                            ("01", "先把窗口摆好", "把它移到想放的屏幕，拖到舒服的大小和位置。"),
                            ("02", "点一下，让工具看一眼", "点“记录第一个窗口”再切过去，或者直接从运行中的程序列表选择。"),
                            ("03", "重新打开时自动归位", "每扇新打开的主窗口只处理一次。已经合适就不动，最小化或还原也不会再搬动。"),
                        ] {
                            ui.row().w_fill().gap(12.0).py(8.0).items_start().children(|ui| {
                                ui.text(num).text_size(12.0).font_semibold().text_color(h::teal(&t)).w(28.0);
                                ui.column().w_fill().gap(2.0).children(|ui| {
                                    ui.text(title).text_size(13.5).font_semibold();
                                    ui.text(wrap_long(desc)).text_size(12.0).muted().w_fill();
                                });
                            });
                        }
                    });
                });
                // Guide canvas card
                ui.column().w(380.0).gap(0.0).pt(6.0).children(|ui| {
                    ui.container(Style::column().w_fill().gap(12.0).px(20.0).py(18.0).rounded(16.0).bg(Color::hex(0x10241E)).border(1.0, Color::hex(0x1D4338))).children(|ui| {
                        ui.row().w_fill().items_center().children(|ui| {
                            ui.container(Style::row().w(7.0).h(7.0).rounded(2.0).bg(h::lime()));
                            ui.text("你摆好的那一扇窗口").text_size(11.5).text_color(Color::hex(0xC9DDD3));
                            ui.spacer();
                            ui.text("示例 · 规则 01").text_size(11.0).text_color(Color::hex(0x7E9C90));
                        });
                        ui.container(Style::column().w_fill().gap(8.0).px(14.0).py(12.0).rounded(10.0).bg(Color::hex(0x16332A)).border(1.0, Color::hex(0x2A5A4B))).children(|ui| {
                            ui.row().w_fill().items_center().children(|ui| {
                                ui.text("DELL U2723QE").text_size(11.0).font_semibold().text_color(Color::hex(0xE6F1EB));
                                ui.text("主显示器").text_size(10.0).text_color(Color::hex(0x8FA99D));
                                ui.spacer();
                                ui.text("2560 × 1440 · 150%").text_size(10.0).mono().text_color(Color::hex(0x8FA99D));
                            });
                            ui.container(Style::row().w_fill().h(128.0).center()).children(|ui| {
                                ui.container(Style::column().w(250.0).h(104.0).bg(Color::hex(0xFFFFFF)).border(1.0, Color::hex(0xD6E2DB)).rounded(8.0)).children(|ui| {
                                    ui.row().w_fill().gap(6.0).px(9.0).py(7.0).items_center().children(|ui| {
                                        ui.container(Style::row().w(16.0).h(16.0).center().rounded(4.0).bg(Color::hex(0xEAF1ED))).children(|ui| { ui.text("C").text_size(10.0).font_semibold().text_color(Color::hex(0x14231F)); });
                                        ui.text("Google Chrome").text_size(11.0).font_medium().text_color(Color::hex(0x14231F));
                                    });
                                    ui.container(Style::row().w_fill().h(1.0).bg(Color::hex(0xE2EAE6)));
                                    ui.row().w_fill().px(9.0).py(8.0).items_center().children(|ui| {
                                        ui.text("普通窗口").text_size(10.0).text_color(Color::hex(0x6D7E77));
                                        ui.spacer();
                                        ui.text("1500 × 930").text_size(10.0).mono().text_color(Color::hex(0x6D7E77));
                                    });
                                });
                            });
                        });
                        ui.row().w_fill().gap(8.0).items_start().children(|ui| {
                            let _ = ui.icon(IconName::ArrowRight).size(14.0).text_color(h::lime());
                            ui.text(wrap_long("下次重新打开 Chrome 时，新窗口回到这组位置。")).text_size(11.5).text_color(Color::hex(0xB9CEC4)).w_fill();
                        });
                        ui.row().w_fill().gap(8.0).children(|ui| {
                            for (label, value) in [("左边距 X", "160 px"), ("上边距 Y", "170 px"), ("窗口外框", "1500 × 930")] {
                                ui.column().w_fill().gap(2.0).px(9.0).py(7.0).rounded(8.0).bg(Color::hex(0x16332A)).children(|ui| {
                                    ui.text(label).text_size(10.0).text_color(Color::hex(0x8FA99D));
                                    ui.text(value).text_size(11.5).mono().text_color(Color::hex(0xE6F1EB));
                                });
                            }
                        });
                    });
                });
            });
        });
    });
}
