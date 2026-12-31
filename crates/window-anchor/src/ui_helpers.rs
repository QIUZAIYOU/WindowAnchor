//! Shared CPUI widgets and color helpers for WindowAnchor.
use base64::Engine as _;
use cpui::{Bitmap, Color, IconName, Sizing, Style, Theme, Ui};
use windows::Win32::System::SystemInformation::GetLocalTime;

pub fn ink2(t: &Theme) -> Color { if t.is_dark() { Color::hex(0xC3D3CB) } else { Color::hex(0x324640) } }
pub fn muted2(t: &Theme) -> Color { if t.is_dark() { Color::hex(0x7E9389) } else { Color::hex(0x6D7E77) } }
pub fn surface2(t: &Theme) -> Color { if t.is_dark() { Color::hex(0x17261F) } else { Color::hex(0xF6F8F5) } }
pub fn surface3(t: &Theme) -> Color { if t.is_dark() { Color::hex(0x1C2D26) } else { Color::hex(0xE7EEE9) } }
pub fn line_soft(t: &Theme) -> Color { if t.is_dark() { Color::hex(0xFFFFFF).alpha(0.07) } else { Color::hex(0x14231F).alpha(0.07) } }
pub fn pine(t: &Theme) -> Color { if t.is_dark() { Color::hex(0x2A6654) } else { Color::hex(0x173D33) } }
pub fn pine_hover(t: &Theme) -> Color { if t.is_dark() { Color::hex(0x32735F) } else { Color::hex(0x1F4D41) } }
pub fn pine_soft(t: &Theme) -> Color { if t.is_dark() { Color::hex(0x16332A) } else { Color::hex(0xE2EEE8) } }
pub fn lime() -> Color { Color::hex(0xD2F36B) }
pub fn lime_hover() -> Color { Color::hex(0xC4EA54) }
pub fn lime_soft(t: &Theme) -> Color { if t.is_dark() { Color::hex(0x25331A) } else { Color::hex(0xF0F8D3) } }
pub fn teal(t: &Theme) -> Color { if t.is_dark() { Color::hex(0x5FC6AB) } else { Color::hex(0x1F836A) } }
pub fn amber(t: &Theme) -> Color { if t.is_dark() { Color::hex(0xF0B45F) } else { Color::hex(0x965713) } }
pub fn amber_soft(t: &Theme) -> Color { if t.is_dark() { Color::hex(0x2E2313) } else { Color::hex(0xFFF0D8) } }
pub fn amber_border(t: &Theme) -> Color { if t.is_dark() { Color::hex(0x57431F) } else { Color::hex(0xE9D1A8) } }
pub fn danger(t: &Theme) -> Color { if t.is_dark() { Color::hex(0xF28B7F) } else { Color::hex(0xA43B33) } }
pub fn danger_soft(t: &Theme) -> Color { if t.is_dark() { Color::hex(0x33201C) } else { Color::hex(0xFBEAE7) } }
pub fn danger_solid() -> Color { Color::hex(0xA43B33) }

/// Inserts zero-width break opportunities so long paths, file names and URLs wrap inside cards.
pub fn wrap_long(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 24);
    let mut run = 0usize;
    for c in s.chars() {
        out.push(c);
        if matches!(c, '\\' | '/' | '_' | '-' | '.' | ',' | ';' | ':' | '&' | '?' | '=' | '#' | '@' | '|') {
            out.push('\u{200B}');
            run = 0;
        } else {
            run += 1;
            if run >= 20 { out.push('\u{200B}'); run = 0; }
        }
    }
    out
}

/// Shortens an unstoppable token (hash, long file name) while keeping both ends readable.
pub fn truncate_mid(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars { return s.to_string(); }
    if max_chars <= 4 { return s.chars().take(max_chars).collect(); }
    let left = (max_chars - 1) / 2;
    let right = max_chars - 1 - left;
    let head: String = s.chars().take(left).collect();
    let tail: String = s.chars().rev().take(right).collect::<Vec<_>>().into_iter().rev().collect();
    format!("{head}…{tail}")
}

pub fn file_name_of(exe: &str) -> &str { exe.rsplit(|c| c == '\\' || c == '/').next().unwrap_or(exe) }

pub fn monogram(name: &str) -> String {
    name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into())
}

// ── buttons ────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Btn { Primary, Signal, Outline, Quiet, Danger }

fn primary_theme(t: Theme) -> Theme {
    let mut th = t;
    if t.is_dark() {
        th.accent = Color::hex(0x2A6654);
        th.accent_hover = Color::hex(0x32735F);
        th.accent_active = Color::hex(0x24594A);
        th.accent_foreground = Color::hex(0xF5FAF7);
    } else {
        th.accent = Color::hex(0x173D33);
        th.accent_hover = Color::hex(0x1F4D41);
        th.accent_active = Color::hex(0x12352C);
        th.accent_foreground = Color::hex(0xF5FAF7);
    }
    th
}

fn signal_theme(t: Theme) -> Theme {
    let mut th = t;
    th.accent = Color::hex(0xD2F36B);
    th.accent_hover = Color::hex(0xC4EA54);
    th.accent_active = Color::hex(0xB6DD48);
    th.accent_foreground = Color::hex(0x14231F);
    th.foreground = Color::hex(0x14231F);
    th.ring = Color::hex(0x173D33).alpha(0.25);
    th
}

/// Native CPUI buttons keep focus, keyboard activation and accessibility.
pub fn button(ui: &mut Ui<'_>, label: impl AsRef<str>, kind: Btn, icon: Option<IconName>, enabled: bool) -> bool {
    let label = label.as_ref();
    let t = ui.theme();
    let clicked = match kind {
        Btn::Primary => ui.with_theme(primary_theme(t), |ui| {
            let mut b = ui.button(label).primary();
            if let Some(ic) = icon { b = b.icon(ic); }
            b.disabled(!enabled).clicked()
        }),
        Btn::Signal => ui.with_theme(signal_theme(t), |ui| {
            let mut b = ui.button(label).primary();
            if let Some(ic) = icon { b = b.icon(ic); }
            b.disabled(!enabled).clicked()
        }),
        Btn::Outline => {
            let mut b = ui.button(label).outline();
            if let Some(ic) = icon { b = b.icon(ic); }
            b.disabled(!enabled).clicked()
        }
        Btn::Quiet => {
            let mut b = ui.button(label).ghost();
            if let Some(ic) = icon { b = b.icon(ic); }
            b.disabled(!enabled).clicked()
        }
        Btn::Danger => {
            let mut b = ui.button(label).danger();
            if let Some(ic) = icon { b = b.icon(ic); }
            b.disabled(!enabled).clicked()
        }
    };
    clicked && enabled
}

pub fn icon_button(ui: &mut Ui<'_>, icon: IconName, tooltip: &str, enabled: bool) -> bool {
    let clicked = ui.button("").icon(icon).icon_only().ghost().small().aria_label(tooltip).disabled(!enabled).clicked();
    clicked && enabled
}

/// The rail version button: shows download progress and the new-version dot.
pub fn rail_version_button(ui: &mut Ui<'_>, version: &str, view: &crate::updater::UpdateView) -> bool {
    use crate::updater::UpdatePhase;
    let latest = view.version.as_deref().unwrap_or("");
    let downloading = view.phase == UpdatePhase::Downloading;
    let offer = matches!(view.phase, UpdatePhase::Available | UpdatePhase::Downloaded) || (view.phase == UpdatePhase::Error && view.version.is_some());
    let checking = view.phase == UpdatePhase::Checking;
    let color = Color::hex(0x94B0A4);
    let bright = Color::hex(0xE6F1EB);
    let mut title = format!("v{version}：点击检查更新");
    if checking { title = "正在检查更新…".into(); }
    if offer { title = if view.phase == UpdatePhase::Downloaded { format!("v{latest} 已下载完成，点击查看") } else if view.phase == UpdatePhase::Available { format!("发现新版本 v{latest}，点击查看") } else { "更新没有完成，点击查看".into() }; }
    if downloading { title = match view.progress { Some(p) => format!("正在下载 v{latest}：{p}%"), None => format!("正在下载 v{latest}…") }; }
    let style = Style::column().min_w(74.0).px(6.0).py(3.0).rounded(6.0).gap(3.0);
    let (_, resp) = ui.container(style).hover(|s| s.bg(Color::hex(0xFFFFFF).alpha(0.06))).children_with_response(|ui| {
        ui.row().w_fill().gap(5.0).items_center().children(|ui| {
            let ic = if downloading { IconName::Download } else if checking { IconName::Loader } else if offer { if view.phase == UpdatePhase::Error { IconName::Warning } else { IconName::Download } } else { IconName::Refresh };
            let _ = ui.icon(ic).size(13.0).text_color(if offer { lime() } else { color });
            ui.text(format!("v{version}")).text_size(11.0).mono().text_color(if offer { bright } else { color });
            if downloading { if let Some(p) = view.progress { ui.text(format!("{p}%")).text_size(10.0).text_color(bright); } }
            if offer { ui.container(Style::row().w(6.0).h(6.0).rounded(3.0).bg(lime())); }
        });
        if downloading {
            let track = Style::row().w_fill().h(3.0).rounded(2.0).bg(Color::hex(0xFFFFFF).alpha(0.10));
            ui.container(track).children(|ui| {
                if let Some(p) = view.progress {
                    ui.container(Style::row().w(Sizing::Percent((p as f32 / 100.0).clamp(0.02, 1.0))).h(3.0).rounded(2.0).bg(lime()));
                } else {
                    ui.container(Style::row().w(Sizing::Percent(0.4)).h(3.0).rounded(2.0).bg(lime()));
                }
            });
        }
    });
    resp.clicked()
}

// ── containers ─────────────────────────────────────────────────────────────

pub fn card(ui: &mut Ui<'_>, title: &str, note: &str, f: impl FnOnce(&mut Ui<'_>)) {
    let t = ui.theme();
    let has_head = !title.is_empty() || !note.is_empty();
    let style = Style::column().w_fill().bg(t.surface).border(1.0, t.border).rounded(13.0)
        .shadow(10.0, 1.0, Color::hex(0x0D1E18).alpha(if t.is_dark() { 0.35 } else { 0.05 }));
    ui.container(style).children(|ui| {
        if has_head {
            ui.row().w_fill().gap(10.0).items_center().px(18.0).pt(14.0).pb(12.0).children(|ui| {
                if !title.is_empty() { ui.text(title).font_semibold().text_size(14.0).truncate(); }
                ui.spacer();
                if !note.is_empty() { ui.text(wrap_long(note)).text_size(12.0).muted(); }
            });
        }
        ui.container(Style::row().w_fill().h(1.0).bg(if has_head { t.border } else { t.surface.alpha(0.0) }));
        ui.column().w_fill().gap(10.0).px(18.0).pt(if has_head { 14.0 } else { 16.0 }).pb(16.0).children(f);
    });
}

pub fn page_header(ui: &mut Ui<'_>, eyebrow: &str, title: &str, lede: &str, actions: impl FnOnce(&mut Ui<'_>)) {
    let t = ui.theme();
    ui.column().w_fill().gap(0.0).children(|ui| {
        ui.row().w_fill().gap(20.0).items_end().children(|ui| {
            ui.column().w_fill().gap(3.0).children(|ui| {
                ui.text(eyebrow).text_size(11.0).font_semibold().text_color(teal(&t)).letter_spacing(1.4);
                ui.text(wrap_long(title)).font_semibold().text_size(26.0).w_fill();
            });
            ui.row().gap(8.0).items_center().children(actions);
        });
        if !lede.is_empty() {
            ui.container(Style::row().w_fill().pt(8.0)).children(|ui| { ui.text(wrap_long(lede)).text_size(13.0).muted().w_fill(); });
        }
    });
}

pub fn callout(ui: &mut Ui<'_>, text: &str, warn: bool) {
    let t = ui.theme();
    let (bg, border, fg, ic) = if warn {
        (amber_soft(&t), amber_border(&t), amber(&t), IconName::Warning)
    } else {
        (pine_soft(&t), t.border, ink2(&t), IconName::Info)
    };
    ui.container(Style::row().w_fill().gap(10.0).items_start().px(14.0).py(12.0).bg(bg).border(1.0, border).rounded(10.0)).children(|ui| {
        ui.container(Style::row().pt(1.0)).children(|ui| { let _ = ui.icon(ic).size(17.0).text_color(if warn { amber(&t) } else { teal(&t) }); });
        ui.text(wrap_long(text)).text_size(13.0).text_color(fg).w_fill();
    });
}

pub fn empty_state(ui: &mut Ui<'_>, title: &str, desc: &str) {
    ui.column().w_fill().p(26.0).gap(6.0).items_center().children(|ui| {
        ui.text(title).font_semibold().text_size(13.0);
        if !desc.is_empty() { ui.text(wrap_long(desc)).text_size(12.0).muted().w_fill(); }
    });
}

pub fn progress_bar(ui: &mut Ui<'_>, percent: Option<u8>, height: f32) {
    let t = ui.theme();
    let track = Style::row().w_fill().h(height).rounded(height * 0.5).bg(if t.is_dark() { Color::hex(0x22342C) } else { Color::hex(0xE2E9E4) });
    ui.container(track).children(|ui| {
        let frac = percent.map(|p| (p as f32 / 100.0).clamp(0.0, 1.0)).unwrap_or(0.35);
        ui.container(Style::row().w(Sizing::Percent(frac)).h(height).rounded(height * 0.5).bg(if t.is_dark() { teal(&t) } else { Color::hex(0x1F836A) }));
    });
}

pub fn tag(ui: &mut Ui<'_>, text: &str, ok: bool) {
    let t = ui.theme();
    let (bg, fg) = if ok { (pine_soft(&t), teal(&t)) } else { (amber_soft(&t), amber(&t)) };
    ui.container(Style::row().px(8.0).py(2.0).rounded(999.0).bg(bg).items_center()).children(|ui| { ui.text(text).text_size(11.0).font_medium().text_color(fg); });
}

pub fn version_chip(ui: &mut Ui<'_>, version: &str) {
    let t = ui.theme();
    ui.container(Style::row().px(7.0).py(1.0).rounded(6.0).bg(surface3(&t)).items_center()).children(|ui| {
        ui.text(format!("v{version}")).text_size(11.0).mono().text_color(ink2(&t));
    });
}

// ── inspector widgets (design: Calm Instrument) ─────────────────────────────

/// Native small outline button for the live-status "save current state" action.
pub fn small_outline_button(ui: &mut Ui<'_>, label: &str, enabled: bool) -> bool {
    let mut th = ui.theme();
    th.font_size_sm = 11.0;
    ui.with_theme(th, |ui| ui.button(label).outline().small().disabled(!enabled).clicked()) && enabled
}

/// Native small link-style button for the inspector meta row.
pub fn link_button(ui: &mut Ui<'_>, label: &str, enabled: bool) -> bool {
    let mut th = ui.theme();
    th.font_size_sm = 11.0;
    ui.with_theme(th, |ui| ui.button(label).link().small().disabled(!enabled).clicked()) && enabled
}

/// Boxed metric input (design .metric: 52px high, mono label/value, px unit).
pub fn metric_box(ui: &mut Ui<'_>, label: &str, sub: &str, value: &mut String, error: Option<&String>, disabled: bool, is_margin: bool) {
    let t = ui.theme();
    let dark = t.is_dark();
    let invalid = error.is_some();
    let bg = if dark { Color::hex(0x15231D) } else { Color::hex(0xF7F9F6) };
    let border = if invalid { danger(&t) } else if dark { t.border } else { Color::hex(0xDAE3DD) };
    let label_color = if invalid { danger(&t) } else if dark { Color::hex(0x9FB4AA) } else { Color::hex(0x52665D) };
    let sub_color = if dark { Color::hex(0x879C92) } else { Color::hex(0x56695F) };
    let focus_bg = if dark { Color::hex(0x18271F) } else { t.surface };
    let focus_border = if dark { teal(&t) } else { Color::hex(0x4D9583) };
    ui.container(Style::column().w_fill().h(52.0).px(9.0).pt(4.0).pb(3.0).gap(1.0).justify_center().rounded(8.0).bg(bg).border(1.0, border))
        .focus_within(move |s| s.bg(focus_bg).border(1.0, focus_border))
        .children(|ui| {
            ui.row().w_fill().gap(6.0).items_center().children(|ui| {
                ui.text(label).text_size(11.0).mono().text_color(label_color);
                ui.spacer();
                ui.text(sub).text_size(11.0).text_color(sub_color).truncate();
            });
            ui.row().w_fill().gap(3.0).items_center().children(|ui| {
                let mut th = t;
                th.font_size = if is_margin { 14.0 } else { 15.0 };
                ui.with_theme(th, |ui| {
                    ui.text_input(value).unframed().w_fill().mono().disabled(disabled);
                });
                ui.text("px").text_size(11.0).mono().text_color(sub_color);
            });
        });
    if let Some(err) = error {
        ui.text(wrap_long(err)).text_size(11.0).text_color(danger(&t)).w_fill();
    }
}

/// Compact policy note (design .policy: 14px icon, 11px text, 8/10 padding).
pub fn policy_note(ui: &mut Ui<'_>, lead: &str, text: &str, warn: bool) {
    let t = ui.theme();
    let dark = t.is_dark();
    let (bg, border, fg, lead_color, icon_color, icon) = if warn {
        (
            if dark { Color::hex(0x2E2313) } else { Color::hex(0xFFF6E6) },
            if dark { Color::hex(0x57431F) } else { Color::hex(0xEAD3AB) },
            if dark { Color::hex(0xE8C08A) } else { Color::hex(0x704510) },
            if dark { Color::hex(0xF0D3A4) } else { Color::hex(0x6A400F) },
            amber(&t),
            IconName::Warning,
        )
    } else {
        (
            if dark { Color::hex(0x16261F) } else { Color::hex(0xF3F7F3) },
            if dark { t.border } else { Color::hex(0xE2EBE4) },
            if dark { Color::hex(0xA9BDB3) } else { Color::hex(0x586D64) },
            if dark { Color::hex(0xDDE9E3) } else { Color::hex(0x344B43) },
            if dark { teal(&t) } else { Color::hex(0x21826C) },
            IconName::Info,
        )
    };
    ui.container(Style::row().w_fill().gap(7.0).items_start().px(10.0).py(8.0).rounded(8.0).bg(bg).border(1.0, border)).children(|ui| {
        ui.container(Style::row().pt(1.0)).children(|ui| { let _ = ui.icon(icon).size(14.0).text_color(icon_color); });
        ui.row().w_fill().gap(4.0).items_start().children(|ui| {
            if !lead.is_empty() {
                ui.text(lead).text_size(11.0).font_semibold().text_color(lead_color);
            }
            ui.text(wrap_long(text)).text_size(11.0).text_color(fg).w_fill().line_height(17.0);
        });
    });
}

/// Mini-program-only layout cards (design .layout-options + .layout-option).
pub fn program_layout_cards(ui: &mut Ui<'_>, draft: &mut crate::app::Draft, field_errors: &std::collections::HashMap<String, String>, lock_arrange: bool, lock_ads: bool) {
    let t = ui.theme();
    let dark = t.is_dark();
    let card_bg = |on: bool| if dark { if on { Color::hex(0x16332A) } else { Color::hex(0x17261F) } } else if on { Color::hex(0xF1F8F3) } else { Color::hex(0xF7FAF7) };
    let card_border = |on: bool| if dark { if on { Color::hex(0x2A6654) } else { t.border } } else if on { Color::hex(0xB5D6C6) } else { Color::hex(0xDEE9E1) };
    let badge_bg = |on: bool| if dark { if on { Color::hex(0x1E3B30) } else { Color::hex(0x1C2D26) } } else if on { Color::hex(0xD9EFE1) } else { Color::hex(0xE8F0EA) };
    let badge_fg = |on: bool| if dark { if on { Color::hex(0x7FD8BF) } else { Color::hex(0x93A79D) } } else if on { Color::hex(0x185E4A) } else { Color::hex(0x315C4D) };
    let help_color = if dark { Color::hex(0xA9BDB3) } else { Color::hex(0x566B61) };
    ui.row().w_fill().gap(8.0).items_stretch().children(|ui| {
        let arrange_on = draft.arrange_enabled;
        ui.container(Style::column().w(Sizing::Grow(1.0)).gap(8.0).px(11.0).pt(10.0).pb(11.0).rounded(10.0).bg(card_bg(arrange_on)).border(1.0, card_border(arrange_on))).children(|ui| {
            ui.row().w_fill().gap(6.0).items_center().children(|ui| {
                ui.text("自动排列").text_size(12.0).font_semibold().text_color(t.foreground);
                ui.container(Style::row().px(6.0).py(1.0).rounded(99.0).bg(badge_bg(arrange_on)).items_center()).children(|ui| {
                    ui.text("仅微信小程序").text_size(11.0).font_semibold().text_color(badge_fg(arrange_on));
                });
                ui.spacer();
                let mut on = draft.arrange_enabled;
                if ui.switch(&mut on, "").disabled(lock_arrange).changed() && !lock_arrange { draft.arrange_enabled = on; }
            });
            ui.text(wrap_long("打开多个小程序时，按配置大小和间距排开。数量超过容量才整组等比缩小补位，最多到基准大小的 50%。")).text_size(11.0).text_color(help_color).w_fill().line_height(17.0);
            if draft.arrange_enabled {
                ui.container(Style::column().w_fill().gap(5.0).pt(1.0)).children(|ui| {
                    ui.text("窗口间距").text_size(11.0).text_color(help_color);
                    ui.text_input(&mut draft.gap).w_fill();
                    if let Some(err) = field_errors.get("gap") {
                        ui.text(wrap_long(err)).text_size(11.0).text_color(danger(&t)).w_fill();
                    }
                });
            }
        });
        let ads_on = draft.skip_ads_enabled;
        ui.container(Style::column().w(Sizing::Grow(1.0)).gap(8.0).px(11.0).pt(10.0).pb(11.0).rounded(10.0).bg(card_bg(ads_on)).border(1.0, card_border(ads_on))).children(|ui| {
            ui.row().w_fill().gap(6.0).items_center().children(|ui| {
                ui.text("跳过广告").text_size(12.0).font_semibold().text_color(t.foreground);
                ui.container(Style::row().px(6.0).py(1.0).rounded(99.0).bg(badge_bg(ads_on)).items_center()).children(|ui| {
                    ui.text("仅微信小程序").text_size(11.0).font_semibold().text_color(badge_fg(ads_on));
                });
                ui.spacer();
                let mut on = draft.skip_ads_enabled;
                if ui.switch(&mut on, "").disabled(lock_ads).changed() && !lock_ads { draft.skip_ads_enabled = on; }
            });
            ui.text(wrap_long("开启后后台持续读取这个程序的页面内容：“跳过”出现立即点；“关闭”要等同一行广告倒计时结束、页面显示已获得奖励后才点。只发送后台鼠标消息，不移动真实光标，也不抢焦点。")).text_size(11.0).text_color(help_color).w_fill().line_height(17.0);
        });
    });
}

// ── time formatting ────────────────────────────────────────────────────────

pub fn now_ms() -> u64 { crate::state::now_ms() }

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    ((y + if m <= 2 { 1 } else { 0 }) as i32, m as u32, d as u32)
}

fn local_offset_ms() -> i64 {
    let now_utc = now_ms() as i64;
    let st = unsafe { GetLocalTime() };
    let y = st.wYear as i64;
    let m = st.wMonth as i64;
    let d = st.wDay as i64;
    // Days from civil date (Howard Hinnant's algorithm).
    let y2 = y - if m <= 2 { 1 } else { 0 };
    let era = if y2 >= 0 { y2 } else { y2 - 399 } / 400;
    let yoe = y2 - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let local_secs = days * 86_400 + st.wHour as i64 * 3600 + st.wMinute as i64 * 60 + st.wSecond as i64;
    let offset = local_secs - now_utc / 1000;
    // Round to the nearest 15 minutes to drop the sampling error between the two clock reads.
    ((offset + 450) / 900) * 900 * 1000
}

pub fn local_parts(ms: u64) -> (i32, u32, u32, u32, u32, u32) {
    let local = (ms as i64) + local_offset_ms();
    let secs = local.div_euclid(1000);
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    (y, m, d, (rem / 3600) as u32, ((rem % 3600) / 60) as u32, (rem % 60) as u32)
}

pub fn fmt_hm(ms: u64) -> String { let (_, _, _, h, m, _) = local_parts(ms); format!("{h:02}:{m:02}") }
pub fn fmt_clock(ms: u64) -> String { let (_, _, _, h, m, s) = local_parts(ms); format!("{h:02}:{m:02}:{s:02}") }
pub fn fmt_day(ms: u64) -> String { let (y, m, d, _, _, _) = local_parts(ms); format!("{y} 年 {m} 月 {d} 日") }
pub fn fmt_duration(secs: i64) -> String { let s = secs.max(0); format!("{:02}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60) }
pub fn day_key(ms: u64) -> (i32, u32, u32) { let (y, m, d, _, _, _) = local_parts(ms); (y, m, d) }

pub fn fmt_short(ms: u64) -> String {
    if ms == 0 { return "—".into(); }
    let today = day_key(now_ms());
    let (y, m, d, _, _, _) = local_parts(ms);
    if (y, m, d) == today { format!("今天 {}", fmt_hm(ms)) } else { format!("{m} 月 {d} 日 {}", fmt_hm(ms)) }
}

pub fn fmt_recorded(ms: u64) -> String {
    if ms == 0 { return "较早记录".into(); }
    let today = day_key(now_ms());
    let yesterday = day_key(now_ms().saturating_sub(86_400_000));
    let (y, m, d, _, _, _) = local_parts(ms);
    let hm = fmt_hm(ms);
    if (y, m, d) == today { format!("今天 {hm} 记录") }
    else if (y, m, d) == yesterday { format!("昨天 {hm} 记录") }
    else { format!("{m} 月 {d} 日 {hm} 记录") }
}


pub fn bitmap_from_data_url(data_url: &str) -> Option<Bitmap> {
    let encoded = data_url.strip_prefix("data:image/png;base64,").unwrap_or(data_url);
    let bytes = base64::engine::general_purpose::STANDARD.decode(encoded).ok()?;
    Bitmap::from_png(&bytes).ok()
}
