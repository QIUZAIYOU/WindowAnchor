//! 运行记录 page: activity log, session summary and rule hits.
use crate::activity::{ActivityEvent, Outcome};
use crate::app::App;
use crate::commands::Snapshot;
use crate::ui_helpers as h;
use crate::ui_helpers::{wrap_long, muted2};
use cpui::{Color, IconName, Sizing, Style, Ui};
use std::collections::HashMap;

fn outcome_label(o: &Outcome) -> &'static str {
    match o { Outcome::Placed => "已归位", Outcome::Adapted => "已适配", Outcome::Degraded => "需留意", Outcome::Failed => "失败", Outcome::Skipped => "已跳过广告" }
}

fn outcome_good(o: &Outcome) -> bool { matches!(o, Outcome::Placed | Outcome::Adapted | Outcome::Skipped) }

fn describe(e: &ActivityEvent) -> String {
    let monitor = e.monitor_label.clone().unwrap_or_default();
    let size = match (e.width, e.height) { (Some(w), Some(h)) => format!("{w} × {h}"), _ => String::new() };
    match e.outcome {
        Outcome::Placed => format!("放到 {monitor} · {size} · 位置误差 1 px"),
        Outcome::Adapted => format!("显示器布局有变化，已换算并收进工作区 · {monitor} · {size}"),
        Outcome::Degraded => format!("{} · 原规则保留", e.message),
        Outcome::Skipped => format!("{} · 只发送后台点击，窗口位置不变", e.message),
        Outcome::Failed => e.message.clone(),
    }
}

pub fn ui(app: &mut App, ui: &mut Ui<'_>) {
    let t = ui.theme();
    let snapshot: Snapshot = app.snapshot.clone();
    let mut all: Vec<ActivityEvent> = snapshot.activity.clone();
    all.sort_by(|a, b| b.at_ms.cmp(&a.at_ms));
    let success: Vec<&ActivityEvent> = all.iter().filter(|e| matches!(e.outcome, Outcome::Placed | Outcome::Adapted)).collect();
    let attention: Vec<&ActivityEvent> = all.iter().filter(|e| matches!(e.outcome, Outcome::Degraded | Outcome::Failed)).collect();
    let skips: Vec<&ActivityEvent> = all.iter().filter(|e| matches!(e.outcome, Outcome::Skipped)).collect();
    let paused = snapshot.paused;
    h::page_header(ui, "活动", "运行记录", "每次归位、适配和失败，都会留下一条能看懂的记录。", |ui| {
        h::tag(ui, if paused { "已暂停" } else { "监听中" }, !paused);
        if h::button(ui, "查看原始日志", h::Btn::Outline, Some(IconName::ArrowRight), true) { app.open_log(); }
    });
    let pool: Vec<&ActivityEvent> = match app.activity_filter {
        1 => success.clone(),
        2 => attention.clone(),
        3 => skips.clone(),
        _ => all.iter().collect(),
    };
    let shown: Vec<&ActivityEvent> = if app.activity_expanded { pool.clone() } else { pool.iter().take(5).cloned().collect() };
    let counts = [all.len(), success.len(), attention.len(), skips.len()];
    ui.row().w_fill().gap(16.0).items_start().children(|ui| {
        // Left: log card
        ui.column().w_fill().gap(0.0).rounded(13.0).bg(t.surface).border(1.0, t.border).shadow(10.0, 1.0, Color::hex(0x0D1E18).alpha(if t.is_dark() { 0.3 } else { 0.05 })).children(|ui| {
            ui.row().w_fill().gap(4.0).px(16.0).pt(13.0).pb(10.0).items_center().children(|ui| {
                let tabs = [("全部", 0u8), ("已归位", 1), ("需留意", 2), ("已跳过广告", 3)];
                for (label, value) in tabs {
                    let active = app.activity_filter == value;
                    let (bg, fg) = if active { (h::pine_soft(&t), h::teal(&t)) } else { (t.surface.alpha(0.0), h::muted2(&t)) };
                    let (_, r) = ui.container(Style::row().min_h(30.0).px(10.0).gap(5.0).rounded(8.0).bg(bg).items_center()).children_with_response(|ui| {
                        ui.text(label).text_size(12.0).font_medium().text_color(fg);
                        ui.text(counts[value as usize].to_string()).text_size(11.0).text_color(if active { h::teal(&t) } else { h::muted2(&t) });
                    });
                    if r.clicked() { app.activity_filter = value; app.activity_expanded = false; }
                }
                ui.spacer();
                ui.text("本地时间 · 新的在前").text_size(11.0).muted().truncate();
            });
            ui.container(Style::row().w_fill().h(1.0).bg(t.border));
            if shown.is_empty() {
                ui.column().w_fill().p(26.0).gap(5.0).items_center().children(|ui| {
                    ui.text(if all.is_empty() { "还没有运行记录" } else { "这一类暂时没有记录" }).font_semibold().text_size(13.0);
                    ui.text(wrap_long(if all.is_empty() { "保持监听。WindowAnchor 下次把新出现的窗口放回规则位置时，会在这里留下一条看得懂的记录，失败的尝试也会记下来。" } else { "换一个筛选看看。" })).text_size(12.0).muted().w_fill();
                });
            } else {
                ui.column().w_fill().px(14.0).py(8.0).children(|ui| {
                    let mut last_day: Option<(i32, u32, u32)> = None;
                    for e in &shown {
                        let day = h::day_key(e.at_ms);
                        if last_day != Some(day) {
                            last_day = Some(day);
                            ui.text(h::fmt_day(e.at_ms)).text_size(11.0).font_semibold().text_color(h::muted2(&t)).mt(8.0).mb(2.0);
                        }
                        log_row(ui, app, e);
                    }
                });
            }
            ui.row().w_fill().px(16.0).py(11.0).gap(8.0).items_center().children(|ui| {
                if pool.len() > 5 {
                    if h::button(ui, if app.activity_expanded { "收起到最近 5 条".to_string() } else { format!("显示全部 {} 条", pool.len()) }, h::Btn::Outline, None, true) { app.activity_expanded = !app.activity_expanded; }
                } else {
                    ui.text(if all.is_empty() { "暂无记录".to_string() } else { format!("显示最近 {} 条", pool.len()) }).text_size(11.5).muted();
                }
                ui.spacer();
                ui.text(format!("共 {} 条", counts[app.activity_filter as usize])).text_size(11.5).muted();
            });
        });
        // Right: summary
        ui.column().w(320.0).gap(14.0).children(|ui| {
            session_card(ui, &snapshot, &all, &t);
            hits_card(ui, &all, &t);
        });
    });
}

fn log_row(ui: &mut Ui<'_>, app: &App, e: &ActivityEvent) {
    let t = ui.theme();
    let good = outcome_good(&e.outcome);
    let node_color = match e.outcome { Outcome::Failed => h::danger(&t), Outcome::Degraded => h::amber(&t), _ => h::teal(&t) };
    ui.row().w_fill().gap(10.0).items_start().py(8.0).children(|ui| {
        ui.text(h::fmt_clock(e.at_ms)).text_size(11.0).mono().muted().w(58.0).mt(2.0);
        ui.container(Style::row().w(26.0).h(26.0).center().rounded(8.0).bg(if matches!(e.outcome, Outcome::Failed) { h::danger_soft(&t) } else if matches!(e.outcome, Outcome::Degraded) { h::amber_soft(&t) } else { h::pine_soft(&t) })).children(|ui| {
            let icon = match e.outcome { Outcome::Placed => IconName::Success, Outcome::Adapted => IconName::Refresh, Outcome::Degraded | Outcome::Failed => IconName::Warning, Outcome::Skipped => IconName::Play };
            let _ = ui.icon(icon).size(14.0).text_color(node_color);
        });
        ui.column().w_fill().gap(3.0).children(|ui| {
            ui.row().w_fill().gap(7.0).items_center().children(|ui| {
                crate::app::program_tile(ui, &app.icons, &e.name, &e.exe, 22.0);
                ui.text(wrap_long(&e.name)).font_medium().text_size(13.0).truncate().w_fill();
                h::tag(ui, outcome_label(&e.outcome), good);
            });
            ui.text(wrap_long(&describe(e))).text_size(11.5).muted().w_fill();
        });
    });
}

fn session_card(ui: &mut Ui<'_>, snapshot: &Snapshot, all: &[ActivityEvent], t: &cpui::Theme) {
    let now = h::now_ms();
    let started = snapshot.started_at_ms;
    let today_key = h::day_key(now);
    let today: Vec<&ActivityEvent> = all.iter().filter(|e| h::day_key(e.at_ms) == today_key).collect();
    let session_count = all.iter().filter(|e| e.at_ms >= started).count();
    let attention_today = today.iter().filter(|e| matches!(e.outcome, Outcome::Degraded | Outcome::Failed)).count();
    let (_, _, _, hour, _, _) = h::local_parts(now);
    let start_hour = hour.saturating_sub(5);
    let mut hours: Vec<(u32, usize)> = Vec::new();
    for hh in start_hour..=hour {
        let count = today.iter().filter(|e| { let (_, _, _, eh, _, _) = h::local_parts(e.at_ms); eh == hh }).count();
        hours.push((hh, count));
    }
    let max_count = hours.iter().map(|x| x.1).max().unwrap_or(0).max(1);
    let card = Style::column().w_fill().gap(9.0).px(16.0).pt(14.0).pb(14.0).rounded(13.0).bg(Color::hex(0x10241E)).border(1.0, Color::hex(0x1D4338));
    ui.container(card).children(|ui| {
        ui.row().w_fill().items_center().children(|ui| {
            ui.text("本次运行").text_size(11.0).font_semibold().text_color(Color::hex(0x8FA99D)).letter_spacing(1.4);
            ui.spacer();
            let paused = snapshot.paused;
            ui.container(Style::row().w(7.0).h(7.0).rounded(4.0).bg(if paused { Color::hex(0xE2AB55) } else { Color::hex(0xD2F36B) }));
            ui.text(if paused { "已暂停" } else { "监听中" }).text_size(11.5).text_color(Color::hex(0xC9DDD3));
        });
        ui.text(h::fmt_duration((now.saturating_sub(started) / 1000) as i64)).font_semibold().text_size(34.0).text_color(Color::hex(0xF2FAF6)).tabular_nums(true);
        ui.text(format!("自 {} 启动 · 已处理 {} 次", h::fmt_hm(started), session_count)).text_size(11.5).text_color(Color::hex(0x9BB8AC));
        ui.container(Style::row().w_fill().h(1.0).bg(Color::hex(0xFFFFFF).alpha(0.07))).pt(2.0);
        ui.row().w_fill().items_center().children(|ui| {
            ui.text("今日处理 · 按小时").text_size(11.5).text_color(Color::hex(0x8FA99D));
            ui.spacer();
            ui.text(format!("{} 次", today.len())).text_size(11.5).font_semibold().text_color(Color::hex(0xE6F1EB));
        });
        ui.row().w_fill().h(72.0).gap(5.0).items_end().children(|ui| {
            for (hh, count) in &hours {
                let bar_h = if *count > 0 { (8.0 + (*count as f32 / max_count as f32) * 46.0).max(8.0) } else { 3.0 };
                ui.column().w_fill().h_fill().justify_end().items_center().gap(4.0).children(|ui| {
                    ui.container(Style::row().w_fill().max_w(18.0).h(bar_h).rounded(3.0).bg(if *hh == hour { Color::hex(0xD2F36B) } else { Color::hex(0x3A6A5C) }));
                    ui.text(format!("{hh:02}")).text_size(10.0).text_color(Color::hex(0x7E9C90));
                });
            }
        });
        ui.row().w_fill().gap(8.0).pt(4.0).children(|ui| {
            for (value, unit, label) in [("按需".to_string(), "唤醒", "监听方式"), ("1".to_string(), "px", "位置容差"), (attention_today.to_string(), "", "今日需留意")] {
                ui.column().w_fill().gap(2.0).px(9.0).py(8.0).rounded(9.0).bg(Color::hex(0x16332A)).children(|ui| {
                    ui.row().gap(2.0).items_baseline().children(|ui| {
                        ui.text(value).font_semibold().text_size(14.0).text_color(Color::hex(0xE6F1EB));
                        if !unit.is_empty() { ui.text(unit).text_size(10.0).text_color(Color::hex(0x9BB8AC)); }
                    });
                    ui.text(label).text_size(10.5).text_color(Color::hex(0x8FA99D));
                });
            }
        });
    });
    let _ = t;
}

fn hits_card(ui: &mut Ui<'_>, all: &[ActivityEvent], t: &cpui::Theme) {
    let today_key = h::day_key(h::now_ms());
    let today: Vec<&ActivityEvent> = all.iter().filter(|e| h::day_key(e.at_ms) == today_key).collect();
    let mut groups: HashMap<String, (String, usize)> = HashMap::new();
    for e in &today {
        let entry = groups.entry(e.exe.clone()).or_insert((e.name.clone(), 0));
        entry.1 += 1; entry.0 = e.name.clone();
    }
    let mut hits: Vec<(String, String, usize)> = groups.into_iter().map(|(exe, (name, count))| (exe, name, count)).collect();
    hits.sort_by(|a, b| b.2.cmp(&a.2));
    hits.truncate(6);
    let max_hit = hits.iter().map(|h| h.2).max().unwrap_or(0).max(1);
    let card = Style::column().w_fill().gap(8.0).px(16.0).pt(14.0).pb(14.0).rounded(13.0).bg(t.surface).border(1.0, t.border);
    ui.container(card).children(|ui| {
        ui.row().w_fill().items_center().children(|ui| {
            ui.text("规则命中").font_semibold().text_size(13.0);
            ui.spacer();
            ui.text(format!("今日 · 共 {} 次", today.len())).text_size(11.5).muted();
        });
        if hits.is_empty() {
            ui.text(wrap_long("今天还没有命中规则。有窗口成功归位后，这里会按程序计数。")).text_size(12.0).muted().w_fill();
        } else {
            for (exe, name, count) in &hits {
                ui.row().w_fill().gap(8.0).items_center().children(|ui| {
                    crate::app::program_tile(ui, &HashMap::new(), name, exe, 22.0);
                    ui.text(h::truncate_mid(name, 12)).text_size(12.0).w(86.0);
                    ui.container(Style::row().w_fill().h(6.0).rounded(3.0).bg(h::surface3(t))).children(|ui| {
                        let frac = (*count as f32 / max_hit as f32).clamp(0.06, 1.0);
                        ui.container(Style::row().w(Sizing::Percent(frac)).h(6.0).rounded(3.0).bg(h::teal(t)));
                    });
                    ui.text(count.to_string()).text_size(11.5).tabular_nums(true).text_color(h::muted2(t)).w(22.0);
                });
            }
        }
    });
}
