//! 显示设备 page: topology preview and display cards.
use crate::app::{App, Page};
use crate::model::{Monitor, Rect};
use crate::ui_helpers as h;
use crate::ui_helpers::{wrap_long, muted2};
use cpui::{Color, Font, IconName, Sizing, Style, Ui};

#[derive(Clone)]
struct TopoWin { device: String, left: f32, top: f32, w: f32, h: f32, name: String, maximized: bool, active: bool }

pub fn ui(app: &mut App, ui: &mut Ui<'_>) {
    let monitors = app.snapshot.monitors.clone();
    let rules = app.snapshot.rules.clone();
    let paused = app.snapshot.paused;
    let latest_success = app.snapshot.activity.iter().rev().find(|e| matches!(e.outcome, crate::activity::Outcome::Placed | crate::activity::Outcome::Adapted)).cloned();
    h::page_header(ui, "硬件身份", "显示设备", "每块屏幕有自己的位置与缩放；窗口跟着屏幕身份走，而不是接口编号。", |ui| {
        h::tag(ui, &format!("{} 台在线", monitors.len()), !monitors.is_empty());
        if h::button(ui, "重新检测", h::Btn::Outline, Some(IconName::Refresh), true) { app.recheck_displays(); }
    });
    let vb = if monitors.is_empty() { None } else {
        let min_x = monitors.iter().map(|m| m.bounds.left).min().unwrap_or(0);
        let min_y = monitors.iter().map(|m| m.bounds.top).min().unwrap_or(0);
        let max_x = monitors.iter().map(|m| m.bounds.right).max().unwrap_or(1);
        let max_y = monitors.iter().map(|m| m.bounds.bottom).max().unwrap_or(1);
        Some((min_x, min_y, max_x - min_x, max_y - min_y))
    };
    let topo_wins: Vec<TopoWin> = rules.iter().filter(|r| r.enabled).filter_map(|r| {
        let e = r.effective.as_ref()?;
        let active = latest_success.as_ref().map(|ev| ev.exe == r.exe).unwrap_or(false);
        Some(TopoWin { device: e.target_device_path.clone(), left: e.left as f32, top: e.top as f32, w: e.width as f32, h: e.height as f32, name: r.name.clone(), maximized: e.maximized, active })
    }).collect();
    let ms_canvas = monitors.clone();
    let tf = ui.theme();
    let card = Style::column().w_fill().gap(10.0).px(18.0).pt(14.0).pb(14.0).rounded(14.0).bg(Color::hex(0x10241E)).border(1.0, Color::hex(0x1D4338));
    ui.container(card).children(|ui| {
        ui.row().w_fill().items_center().children(|ui| {
            let _ = ui.icon(IconName::Monitor).size(15.0).text_color(h::lime());
            let title = match vb { Some((_, _, w, h)) => format!("桌面部署预览 · {w} × {h} px"), None => "桌面部署预览".to_string() };
            ui.text(title).text_size(12.5).font_semibold().text_color(Color::hex(0xE6F1EB));
            ui.spacer();
            ui.row().gap(5.0).items_center().children(|ui| {
                ui.container(Style::row().w(8.0).h(8.0).rounded(2.0).bg(Color::hex(0xD2F36B)));
                ui.text("最近归位的窗口").text_size(11.0).text_color(Color::hex(0x8FA99D));
            });
            ui.container(Style::row().w(10.0));
            ui.row().gap(5.0).items_center().children(|ui| {
                ui.container(Style::row().w(8.0).h(8.0).rounded(2.0).bg(Color::hex(0x4E8FC0)));
                ui.text("其他已安排窗口").text_size(11.0).text_color(Color::hex(0x8FA99D));
            });
        });
        let mut wins = topo_wins.clone();
        // Bigger windows are drawn first; the most recently placed window is drawn last and on top.
        wins.sort_by(|a, b| (b.w * b.h).partial_cmp(&(a.w * a.h)).unwrap_or(std::cmp::Ordering::Equal));
        let active_index = wins.iter().position(|w| w.active);
        let nonactive: Vec<usize> = (0..wins.len()).filter(|i| Some(*i) != active_index).collect();
        ui.canvas(Sizing::FILL, Sizing::Fixed(244.0)).paint(move |p| {
            let (w, h) = p.size();
            p.rounded(cpui::Rect::new(0.0, 0.0, w, h), 10.0, Color::hex(0x1C352D));
            p.rounded(cpui::Rect::new(1.0, 1.0, (w - 2.0).max(0.0), (h - 2.0).max(0.0)), 9.0, Color::hex(0x0B1B15));
            if ms_canvas.is_empty() {
                let msg = "没有检测到显示器";
                let tw = p.measure(Font::ui(13.0), msg);
                p.text(Font::ui(13.0), ((w - tw) / 2.0, h / 2.0 - 8.0), msg, Color::hex(0x8FA99D));
                return;
            }
            let min_x = ms_canvas.iter().map(|m| m.bounds.left).min().unwrap_or(0);
            let min_y = ms_canvas.iter().map(|m| m.bounds.top).min().unwrap_or(0);
            let max_x = ms_canvas.iter().map(|m| m.bounds.right).max().unwrap_or(1);
            let max_y = ms_canvas.iter().map(|m| m.bounds.bottom).max().unwrap_or(1);
            let vw = (max_x - min_x).max(1) as f32;
            let vh = (max_y - min_y).max(1) as f32;
            let pad = 16.0;
            let scale = ((w - pad * 2.0) / vw).min((h - pad * 2.0) / vh).max(0.001);
            let total_w = vw * scale;
            let total_h = vh * scale;
            let ox = (w - total_w) / 2.0;
            let oy = (h - total_h) / 2.0;
            let map_x = |x: f32| ox + (x - min_x as f32) * scale;
            let map_y = |y: f32| oy + (y - min_y as f32) * scale;
            // Screens: bezel, screen, and a slightly brighter work area inside the taskbar.
            for m in &ms_canvas {
                let mx = map_x(m.bounds.left as f32);
                let my = map_y(m.bounds.top as f32);
                let mw = (m.bounds.width() as f32 * scale).max(4.0);
                let mh = (m.bounds.height() as f32 * scale).max(4.0);
                p.rounded(cpui::Rect::new(mx - 2.0, my - 2.0, mw + 4.0, mh + 4.0), 8.0, if m.primary { Color::hex(0x2F5648) } else { Color::hex(0x214036) });
                p.rounded(cpui::Rect::new(mx, my, mw, mh), 6.0, if m.primary { Color::hex(0x10251D) } else { Color::hex(0x0E1F19) });
                let wxo = (m.work.left - m.bounds.left) as f32 * scale;
                let wyo = (m.work.top - m.bounds.top) as f32 * scale;
                let wwo = m.work.width() as f32 * scale;
                let who = m.work.height() as f32 * scale;
                if wwo > 10.0 && who > 8.0 {
                    p.rounded(cpui::Rect::new(mx + wxo, my + wyo, wwo, who), 4.0, if m.primary { Color::hex(0x152E25) } else { Color::hex(0x122720) });
                }
            }
            // Reserve the monitor name chips first so window labels never sit underneath them.
            let mut chips: Vec<(f32, f32, String, f32)> = Vec::new();
            for m in &ms_canvas {
                let mx = map_x(m.bounds.left as f32);
                let my = map_y(m.bounds.top as f32);
                let mw = (m.bounds.width() as f32 * scale).max(4.0);
                let maxc = ((mw - 16.0) / 6.0).max(0.0) as usize;
                if maxc < 3 { continue; }
                let role = if m.primary { " · 主显示器" } else { " · 扩展屏幕" };
                let res = format!(" · {}×{} · {}%", m.bounds.width(), m.bounds.height(), (m.dpi.max(1) as f32 / 96.0 * 100.0).round() as i32);
                let full = format!("{}{}{}", m.label, role, res);
                let label = if full.chars().count() <= maxc {
                    full
                } else if m.label.chars().count() + role.chars().count() <= maxc {
                    format!("{}{}", m.label, role)
                } else {
                    h::truncate_mid(&m.label, maxc)
                };
                let tw = p.measure(Font::ui(10.0), &label);
                chips.push((mx + 4.0, my + 4.0, label, tw));
            }
            let mut rects: Vec<(f32, f32, f32, f32)> = vec![(0.0, 0.0, 0.0, 0.0); wins.len()];
            let mut text_colors: Vec<Color> = vec![Color::hex(0xE6F0F5); wins.len()];
            let mut palette = 0usize;
            let mut draw_window = |p: &mut cpui::Painter<'_>, idx: usize, palette: &mut usize, rects: &mut Vec<(f32, f32, f32, f32)>, text_colors: &mut Vec<Color>| {
                let win = &wins[idx];
                let Some(m) = ms_canvas.iter().find(|m| m.device_path.eq_ignore_ascii_case(&win.device)) else { return };
                let (wx, wy, ww, wh) = if win.maximized {
                    (m.bounds.left as f32, m.bounds.top as f32, m.bounds.width() as f32, m.bounds.height() as f32)
                } else {
                    (win.left, win.top, win.w, win.h)
                };
                let cw = (ww * scale).max(8.0).min(total_w);
                let ch = (wh * scale).max(6.0).min(total_h);
                let x = map_x(wx).clamp(ox, (ox + total_w - cw).max(ox));
                let y = map_y(wy).clamp(oy, (oy + total_h - ch).max(oy));
                let (fill, border, header, fg) = if win.active {
                    (Color::hex(0x2F735E), Color::hex(0x8BE8B8), Color::hex(0x3A846C), Color::hex(0xF4FBF8))
                } else {
                    let c = match *palette % 5 {
                        0 => (Color::hex(0x1E4560), Color::hex(0x5E9FD0), Color::hex(0x2A5C7E), Color::hex(0xD8ECF9)),
                        1 => (Color::hex(0x4A3820), Color::hex(0xC08A45), Color::hex(0x634B2A), Color::hex(0xF5DDB8)),
                        2 => (Color::hex(0x3A2E55), Color::hex(0x9580CF), Color::hex(0x4E3F72), Color::hex(0xE2D8FA)),
                        3 => (Color::hex(0x1B4B46), Color::hex(0x4FA595), Color::hex(0x28675F), Color::hex(0xCFF0E8)),
                        _ => (Color::hex(0x2A3B44), Color::hex(0x7EA0B0), Color::hex(0x384F5B), Color::hex(0xDAE8EE)),
                    };
                    *palette += 1;
                    c
                };
                p.rounded(cpui::Rect::new(x, y, cw, ch), 5.0, border);
                p.rounded(cpui::Rect::new(x + 1.0, y + 1.0, (cw - 2.0).max(0.0), (ch - 2.0).max(0.0)), 4.0, fill);
                if cw > 34.0 && ch > 20.0 {
                    let header_h = 16.0_f32.min(ch - 3.0);
                    p.rounded(cpui::Rect::new(x + 2.0, y + 2.0, (cw - 4.0).max(0.0), header_h), 3.0, header);
                }
                rects[idx] = (x, y, cw, ch);
                text_colors[idx] = fg;
            };
            for idx in &nonactive { draw_window(p, *idx, &mut palette, &mut rects, &mut text_colors); }
            if let Some(idx) = active_index { draw_window(p, idx, &mut palette, &mut rects, &mut text_colors); }
            let mut placed_labels: Vec<(f32, f32, f32, f32)> = chips.iter().map(|(cx, cy, _, tw)| (*cx, *cy + 2.0, *tw + 8.0, 14.0)).collect();
            let active_rect = active_index.map(|i| rects[i]);
            if let Some(idx) = active_index {
                let win = &wins[idx];
                if let Some((tx, ty, label)) = crate::page_rules::place_label(p, rects[idx], &win.name, &placed_labels) {
                    let tw = p.measure(Font::ui(10.0), &label);
                    placed_labels.push((tx, ty, tw, 11.0));
                    p.text(Font::ui(10.0), (tx, ty), label, Color::hex(0xF4FBF8));
                }
            }
            for idx in nonactive.iter().rev() {
                let win = &wins[*idx];
                let mut blockers = placed_labels.clone();
                if let Some(area) = active_rect { blockers.push(area); }
                if let Some((tx, ty, label)) = crate::page_rules::place_label(p, rects[*idx], &win.name, &blockers) {
                    let tw = p.measure(Font::ui(10.0), &label);
                    placed_labels.push((tx, ty, tw, 11.0));
                    p.text(Font::ui(10.0), (tx, ty), label, text_colors[*idx]);
                }
            }
            // Monitor name chips on top of everything.
            for (cx, cy, label, tw) in &chips {
                p.rounded(cpui::Rect::new(*cx - 4.0, *cy - 2.0, *tw + 8.0, 14.0), 4.0, Color::hex(0x0B1B15).alpha(0.86));
                p.text(Font::ui(10.0), (*cx, *cy), label, Color::hex(0xD9E7E0));
            }
        });
        ui.row().w_fill().gap(8.0).items_center().children(|ui| {
            ui.container(Style::row().w(7.0).h(7.0).rounded(4.0).bg(if paused { Color::hex(0xE2AB55) } else { Color::hex(0xD2F36B) }));
            ui.text(if paused { "已暂停监听 · 新窗口暂时不会自动摆放" } else { "正在监听 · 新打开的主窗口只摆放一次" }).text_size(11.5).text_color(Color::hex(0xB9CEC4));
            ui.spacer();
            let enabled: Vec<_> = rules.iter().filter(|r| r.enabled).collect();
            let offline = enabled.iter().filter(|r| !r.connected).count();
            let mut text = format!("已启用 {} 条规则", enabled.len());
            if offline > 0 { text.push_str(&format!(" · {offline} 条目标屏离线")); }
            ui.text(text).text_size(11.5).text_color(Color::hex(0x8FA99D));
        });
    });
    if monitors.is_empty() {
        ui.container(Style::column().w_fill().p(24.0).gap(4.0).rounded(13.0).bg(tf.surface).border(1.0, tf.border)).children(|ui| {
            h::empty_state(ui, "没有检测到显示器", "接上屏幕后点“重新检测”。");
        });
    } else {
        let primary = monitors.iter().find(|m| m.primary).cloned();
        ui.container(Style::grid(300.0).w_fill().gap(12.0)).children(|ui| {
            for m in &monitors {
                display_card(ui, m, primary.as_ref(), &rules);
            }
        });
    }
    let _ = Page::Displays;
    ui.container(Style::row().w_fill().gap(9.0).items_start()).children(|ui| {
        let _ = ui.icon(IconName::MapPin).size(15.0).text_color(h::muted2(&tf));
        ui.text(wrap_long("显示器身份优先取自 EDID 的厂商、型号与序列号；没有唯一序列号时使用 Windows 设备路径。换一个接口仍是同一块屏幕；拔掉屏幕时，规则只作临时适配，不会被改写。工作区已扣除任务栏等系统占用区域。")).text_size(12.0).muted().w_fill();
    });
}

fn display_card(ui: &mut Ui<'_>, m: &Monitor, primary: Option<&Monitor>, rules: &[crate::commands::RuleView]) {
    let t = ui.theme();
    let w = m.bounds.width(); let h = m.bounds.height();
    let pos = if m.primary { format!("原点 ({}, {})", m.bounds.left, m.bounds.top) }
        else if let Some(p) = primary {
            if m.bounds.right <= p.bounds.left { "位于主屏左侧".into() }
            else if m.bounds.left >= p.bounds.right { "位于主屏右侧".into() }
            else if m.bounds.bottom <= p.bounds.top { "位于主屏上方".into() }
            else if m.bounds.top >= p.bounds.bottom { "位于主屏下方".into() }
            else { "与主屏部分重叠".into() }
        } else { format!("原点 ({}, {})", m.bounds.left, m.bounds.top) };
    let count = rules.iter().filter(|r| r.enabled && r.connected && r.effective.as_ref().map(|e| e.target_device_path.eq_ignore_ascii_case(&m.device_path)).unwrap_or(false)).count();
    let color = if m.primary { h::teal(&t) } else { h::muted2(&t) };
    let style = Style::row().w_fill().gap(12.0).px(16.0).py(14.0).rounded(13.0).bg(t.surface)
        .border(1.0, if m.primary { t.border_strong } else { t.border }).items_center().shadow(8.0, 1.0, Color::hex(0x0D1E18).alpha(if t.is_dark() { 0.3 } else { 0.05 }));
    ui.container(style).children(|ui| {
        ui.container(Style::row().w(38.0).h(38.0).center().rounded(10.0).bg(h::pine_soft(&t))).children(|ui| {
            let _ = ui.icon(IconName::Monitor).size(19.0).text_color(color);
        });
        ui.column().w_fill().gap(3.0).children(|ui| {
            ui.row().w_fill().gap(8.0).items_center().children(|ui| {
                ui.text(wrap_long(&m.label)).font_semibold().text_size(14.0).truncate().w_fill();
                h::tag(ui, if m.primary { "主显示器" } else { "扩展屏幕" }, m.primary);
            });
            ui.text(wrap_long(&format!("{w} × {h} · {}% · {pos}{}", (m.dpi.max(1) as f32 / 96.0 * 100.0).round() as i32, if m.rotation != 1 { format!(" · {}° 旋转", m.rotation) } else { String::new() }))).text_size(11.5).muted().w_fill();
        });
        ui.column().gap(0.0).items_end().children(|ui| {
            ui.text(count.to_string()).font_semibold().text_size(20.0).tabular_nums(true);
            ui.text("条规则").text_size(11.0).muted();
        });
    });
}

pub fn virtual_bounds(monitors: &[Monitor]) -> Option<(i32, i32, i32, i32)> {
    if monitors.is_empty() { return None; }
    let min_x = monitors.iter().map(|m| m.bounds.left).min().unwrap_or(0);
    let min_y = monitors.iter().map(|m| m.bounds.top).min().unwrap_or(0);
    let max_x = monitors.iter().map(|m| m.bounds.right).max().unwrap_or(1);
    let max_y = monitors.iter().map(|m| m.bounds.bottom).max().unwrap_or(1);
    Some((min_x, min_y, max_x - min_x, max_y - min_y))
}

#[allow(dead_code)]
fn _unused(_: Rect) {}
