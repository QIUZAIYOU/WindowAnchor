//! Dialogs: modal forms (capture, picker, replace, delete, help, storage), capture guide and updater.
use crate::app::{draft_from_placement, draft_from_program, parse_fields, rule_from_program, App, DiscardNext, Modal, Page, PickerState};
use crate::commands::Snapshot;
use crate::model::WindowState;
use crate::program;
use crate::ui_helpers as h;
use crate::ui_helpers::{wrap_long, muted2};
use crate::updater::{self, UpdatePhase};
use cpui::{Color, IconName, Style, Ui};

enum Action {
    None,
    CancelModal,
    RefreshPicker,
    PickProgram(String),
    SaveCapture(bool),
    Recapture,
    OpenPicker,
    ReplaceConfirm,
    DeleteConfirm(String),
    DiscardConfirm,
    StorageConfirm,
    ReleaseNotesClose,
}

pub fn ui(app: &mut App, ui: &mut Ui<'_>) {
    let capture = app.shared.capture.view_current();
    let capture_active = capture.phase != "inactive";
    if capture_active {
        ui.open_dialog("wa-guide");
        guide_dialog(app, ui, &capture);
        if ui.dialog_dismissed("wa-guide") { app.cancel_capture(); }
    } else {
        ui.close_dialog("wa-guide");
    }
    let modal_open = !app.modal.is_none() && !capture_active;
    if modal_open {
        ui.open_dialog("wa-modal");
        modal_dialog(app, ui);
        if ui.dialog_dismissed("wa-modal") { app.discard_modal(); }
    } else {
        ui.close_dialog("wa-modal");
    }
    let phase = &app.update_view.phase;
    let show_update = app.prompt_update && app.modal.is_none() && !capture_active
        && (matches!(phase, UpdatePhase::Available | UpdatePhase::Downloading | UpdatePhase::Downloaded | UpdatePhase::Installing)
            || (*phase == UpdatePhase::Error && app.update_view.version.is_some()));
    if show_update {
        ui.open_dialog("wa-update");
        update_dialog(app, ui);
        if ui.dialog_dismissed("wa-update") { app.prompt_update = false; }
    } else {
        ui.close_dialog("wa-update");
    }
}

fn guide_dialog(app: &mut App, ui: &mut Ui<'_>, view: &crate::capture::CaptureView) {
    let ready = view.phase == "ready";
    let target_name = view.target_name.clone();
    let t = ui.theme();
    let mut cancel = false;
    let _ = ui.dialog("wa-guide").title("记录窗口").children(|ui| {
        ui.text("跟着步骤操作，准备好了再记录。").text_size(12.5).muted();
        ui.row().w_fill().gap(8.0).pt(6.0).items_center().children(|ui| {
            for (num, title, hint, active, done) in [
                ("1", "切到目标应用", "点一下想记录的程序", !ready, false),
                ("2", "点浮窗“记录窗口”", "目标在最前面时出现", ready, false),
                ("3", "核对并保存", "检查位置、大小和状态", false, false),
            ] {
                let on = active || (ready && num == "2");
                ui.column().w_fill().gap(3.0).px(10.0).py(8.0).rounded(9.0).bg(if on { h::pine_soft(&t) } else { t.surface })
                    .border(1.0, if on { t.border_strong } else { t.border }).children(|ui| {
                        ui.text(format!("{num}  {title}")).text_size(12.0).font_semibold().text_color(if on { h::teal(&t) } else { t.foreground }).truncate();
                        ui.text(hint).text_size(11.0).muted().truncate();
                    });
                let _ = done;
            }
        });
        ui.column().w_fill().gap(4.0).pt(10.0).px(12.0).py(10.0).rounded(10.0).bg(h::surface2(&t)).children(|ui| {
            ui.text(if ready { "目标已找到" } else { "切到想记录的应用" }).text_size(13.0).font_semibold().text_color(if ready { h::teal(&t) } else { t.foreground });
            let desc = if ready {
                format!("“{}” 已经成为活动窗口。点它右下角的“记录窗口”浮动按钮，就会带回位置和大小。", target_name.unwrap_or_else(|| "目标窗口".into()))
            } else {
                "点一下想记录的程序窗口，或用 Alt+Tab 切过去。它在最前面时，步骤会往前走，窗口上也会出现浮动按钮。".to_string()
            };
            ui.text(wrap_long(&desc)).text_size(12.5).muted().line_height(19.0).w_fill();
        });
        ui.row().w_fill().gap(10.0).pt(12.0).items_center().children(|ui| {
            ui.text("没有倒计时，只有点击“记录窗口”才会读取窗口。").text_size(11.5).muted().w_fill();
            if h::button(ui, "取消记录", h::Btn::Outline, None, true) { cancel = true; }
        });
    });
    if cancel { app.cancel_capture(); }
}

fn modal_metric(ui: &mut Ui<'_>, label: &str, sub: &str, value: &mut String, error: Option<&String>, disabled: bool) {
    h::metric_box(ui, label, sub, value, error, disabled, label == "底边距");
}

fn monitor_options(ui: &mut Ui<'_>, draft_monitor: &mut crate::model::MonitorKey, monitors: &[crate::model::Monitor]) -> bool {
    let t = ui.theme();
    let mut picked = false;
    ui.container(Style::column().w_fill().gap(2.0).p(6.0).rounded(9.0).bg(t.surface).border(1.0, t.border_strong)).children(|ui| {
        for m in monitors {
            let selected = match (draft_monitor.hardware_key.as_deref().filter(|s| !s.is_empty()), m.hardware_key.as_deref().filter(|s| !s.is_empty())) {
                (Some(a), Some(b)) => a == b,
                _ => draft_monitor.device_path.eq_ignore_ascii_case(&m.device_path),
            };
            let row_hover = h::surface2(&t);
            let (_, r) = ui.container(Style::row().w_fill().min_h(32.0).px(8.0).gap(6.0).rounded(6.0).bg(if selected { h::pine_soft(&t) } else { t.surface }).items_center())
                .hover(move |s| s.bg(row_hover))
                .children_with_response(|ui| {
                    ui.text(wrap_long(&format!("{} · {} · {}×{}", m.label, if m.primary { "主显示器" } else { "扩展屏幕" }, m.bounds.width(), m.bounds.height()))).text_size(12.0).truncate().w_fill();
                    if selected { let _ = ui.icon(IconName::Check).size(14.0).text_color(h::teal(&t)); }
                });
            if r.clicked() { *draft_monitor = m.key(); picked = true; }
        }
    });
    picked
}

fn layout_options(ui: &mut Ui<'_>, draft: &mut crate::app::Draft, arrange_supported: bool, field_errors: &std::collections::HashMap<String, String>) {
    if !arrange_supported { return; }
    h::program_layout_cards(ui, draft, field_errors, false, false);
}

fn modal_dialog(app: &mut App, ui: &mut Ui<'_>) {
    let title = match &app.modal {
        Modal::Capture { picked, .. } => if *picked { "设置启动规则".to_string() } else { "窗口已记录".to_string() },
        Modal::Picker(_) => "选择运行中的程序".to_string(),
        Modal::Replace { old, .. } => format!("更新 {} 的规则？", old.name),
        Modal::ConfirmDelete { exe } => format!("删除 {} 的规则？", exe.rsplit(|c| c == '\\' || c == '/').next().unwrap_or(exe)),
        Modal::Discard { .. } => "放弃未保存的更改？".to_string(),
        Modal::Help => "使用说明".to_string(),
        Modal::StorageMove { kind, .. } => format!("把{}移到新位置？", storage_label(kind)),
        Modal::ReleaseNotes { version, .. } => format!("已更新到 v{version}"),
        Modal::None => return,
    };
    let mut action = Action::None;
    let monitors_snapshot = app.snapshot.monitors.clone();
    let existing_rules: std::collections::HashSet<String> = app.snapshot.rules.iter().map(|r| r.exe.clone()).collect();
    let paths = app.snapshot.paths.clone();
    let _ = ui.dialog("wa-modal").title(title).children(|ui| {
        let App { modal, icons, field_errors, .. } = app;
        match modal {
            Modal::Capture { rule, draft, picked, target_menu } => {
                let t = ui.theme();
                let intro = if *picked {
                    format!("为 {} 安排打开时的位置。保存后，下次重新打开时自动应用，也可以立即应用一次。", rule.name)
                } else {
                    format!("确认要固定的位置。保存后，下次打开 {} 时自动归位，也可以立即应用一次。", rule.name)
                };
                ui.text(wrap_long(&intro)).text_size(12.5).muted().w_fill();
                ui.row().w_fill().gap(10.0).pt(8.0).items_center().children(|ui| {
                    crate::app::program_tile(ui, icons, &rule.name, &rule.exe, 42.0);
                    ui.column().w_fill().gap(1.0).children(|ui| {
                        ui.text(wrap_long(&rule.name)).font_semibold().text_size(15.0).truncate().w_fill();
                        ui.text(wrap_long(&h::file_name_of(&rule.exe))).text_size(12.0).mono().muted().truncate().w_fill();
                        ui.text(if *picked { "从运行中的程序选择".to_string() } else { format!("刚刚 {} 记录", h::fmt_hm(rule.recorded_at_ms.max(1))) }).text_size(11.5).muted();
                    });
                });
                ui.column().w_fill().gap(4.0).pt(8.0).children(|ui| {
                    ui.text("目标显示器").text_size(12.0).font_semibold();
                    let mut options: Vec<(crate::model::MonitorKey, String)> = monitors_snapshot.iter().map(|m| {
                        (m.key(), format!("{} · {}", h::truncate_mid(&m.label, 22), if m.primary { "主显示器" } else { "扩展屏幕" }))
                    }).collect();
                    if !options.iter().any(|(k, _)| k == &draft.monitor) {
                        options.push((draft.monitor.clone(), format!("{} · 未连接", h::truncate_mid(&draft.monitor.label, 22))));
                    }
                    ui.select(&mut draft.monitor, &options).w_fill();
                });
                ui.column().w_fill().gap(4.0).pt(8.0).children(|ui| {
                    ui.text("窗口状态").text_size(12.0).font_semibold();
                    let mut state_value = draft.state;
                    let changed = ui.segmented(&mut state_value).w_fill().aria_label("启动时的窗口状态").children(|group| {
                        group.item(WindowState::Normal, "普通窗口");
                        group.item(WindowState::Maximized, "最大化");
                    });
                    if changed { draft.state = state_value; }
                });
                ui.row().w_fill().gap(9.0).pt(8.0).items_start().children(|ui| {
                    modal_metric(ui, "X", "距左边", &mut draft.x, field_errors.get("x"), false);
                    modal_metric(ui, "Y", "距顶部", &mut draft.y, field_errors.get("y"), false);
                    modal_metric(ui, "W", "宽度", &mut draft.w, field_errors.get("w"), false);
                    modal_metric(ui, "H", "高度", &mut draft.h, field_errors.get("h"), false);
                });
                ui.row().w_fill().gap(9.0).items_start().children(|ui| {
                    ui.container(Style::row().w(150.0)).children(|ui| {
                        modal_metric(ui, "底边距", "任务栏上方", &mut draft.bottom_margin, field_errors.get("bottomMargin"), draft.state == WindowState::Maximized);
                    });
                });
                if let Some(first) = field_errors.values().next() {
                    ui.text(wrap_long(first)).text_size(12.0).text_color(h::danger(&t)).w_fill();
                }
                if program::category(&rule.exe).is_some() { layout_options(ui, draft, true, field_errors); }
                ui.container(Style::row().w_fill().pt(6.0)).children(|ui| {
                    h::callout(ui, if *picked { "“保存规则”只写入配置，不会移动已经打开的窗口；“立即应用”会保存后调整当前窗口一次，目标最小化时保持最小化并更新还原位置。" } else { "“保存规则”只写入配置，不会移动已经打开的窗口；“立即应用”会保存后调整当前窗口一次，目标最小化时保持最小化并更新还原位置。" }, false);
                });
                ui.row().w_fill().gap(8.0).pt(12.0).items_center().children(|ui| {
                    if h::button(ui, if *picked { "换一个程序" } else { "重新记录" }, h::Btn::Quiet, if *picked { Some(IconName::List) } else { Some(IconName::Refresh) }, true) { action = if *picked { Action::OpenPicker } else { Action::Recapture }; }
                    ui.spacer();
                    if h::button(ui, "暂不保存", h::Btn::Quiet, None, true) { action = Action::CancelModal; }
                    if h::button(ui, "保存规则", h::Btn::Outline, None, true) { action = Action::SaveCapture(false); }
                    if h::button(ui, "立即应用", h::Btn::Primary, Some(IconName::ArrowRight), true) { action = Action::SaveCapture(true); }
                });
            }
            Modal::Picker(state) => {
                let t = ui.theme();
                ui.text("挑一个当前打开的程序。已有规则的会打开现有设置；新的程序可以马上安排位置。").text_size(12.5).muted().w_fill();
                let (query, loading, error) = match &mut *state {
                    PickerState::Loading { query, error } => (query, true, error.clone()),
                    PickerState::Loaded { query, .. } => (query, false, None),
                };
                ui.row().w_fill().gap(8.0).pt(8.0).items_center().children(|ui| {
                    ui.text_input(query).w_fill().placeholder("搜索程序名、文件名或路径").icon(IconName::Search).clearable();
                    if h::button(ui, "刷新", h::Btn::Outline, Some(IconName::Refresh), true) { action = Action::RefreshPicker; }
                });
                ui.column().w_fill().gap(4.0).pt(8.0).min_h(140.0).max_h(360.0).children(|ui| {
                    if loading {
                        ui.row().w_fill().gap(8.0).items_center().py(18.0).children(|ui| {
                            let _ = ui.spinner();
                            ui.text(if error.is_some() { "没能读取运行中的程序" } else { "正在读取打开的程序…" }).text_size(12.5).muted();
                        });
                        if let Some(err) = error { ui.text(wrap_long(&err)).text_size(12.0).text_color(h::danger(&t)).w_fill(); }
                    } else if let PickerState::Loaded { query, items } = &mut *state {
                        let q = query.trim().to_lowercase();
                        let pool: Vec<_> = items.iter().filter(|p| q.is_empty() || p.name.to_lowercase().contains(&q) || p.exe.to_lowercase().contains(&q)).cloned().collect();
                        if pool.is_empty() {
                            h::empty_state(ui, if items.is_empty() { "没有其他打开的程序" } else { "没有找到匹配的程序" }, if items.is_empty() { "先打开想配置的浏览器、编辑器或其他程序，再点刷新。" } else { "换一个程序名、文件名或路径里的词试试。" });
                        } else {
                            ui.scroll().w_fill().max_h(340.0).children(|ui| {
                                ui.column().w_fill().gap(3.0).children(|ui| {
                                    for p in &pool {
                                        let existing = existing_rules.contains(&p.exe);
                                        let name = if p.name.trim().is_empty() { h::file_name_of(&p.exe).to_string() } else { p.name.clone() };
                                        let state_text = if p.minimized { "已最小化" } else if p.state == WindowState::Maximized { "已最大化" } else { "普通窗口" };
                                        let (_, row) = ui.container(Style::row().w_fill().min_h(54.0).px(10.0).py(6.0).gap(10.0).rounded(9.0).items_center())
                                            .hover(|s| s.bg(h::surface2(&t)))
                                            .children_with_response(|ui| {
                                                crate::app::program_tile(ui, icons, &name, &p.exe, 34.0);
                                                ui.column().w_fill().gap(2.0).children(|ui| {
                                                    ui.text(wrap_long(&name)).text_size(13.0).font_medium().truncate().w_fill();
                                                    ui.text(wrap_long(&p.exe)).text_size(10.5).mono().muted().truncate().w_fill();
                                                });
                                                ui.text(state_text).text_size(11.5).muted();
                                                if existing { h::tag(ui, "已有规则", true); }
                                            });
                                        if row.clicked() { action = Action::PickProgram(p.exe.clone()); }
                                    }
                                });
                            });
                        }
                    }
                });
                ui.row().w_fill().gap(8.0).pt(10.0).items_center().children(|ui| {
                    ui.text(wrap_long("只列出可配置的主窗口；最小化或缩放它们都不会触发规则。")).text_size(11.5).muted().w_fill();
                    if h::button(ui, "关闭", h::Btn::Quiet, None, true) { action = Action::CancelModal; }
                });
            }
            Modal::Replace { old, rule, .. } => {
                let t = ui.theme();
                ui.text(wrap_long(&format!("已经为 {} 保存过一条规则。继续会用这次记录替换原来的屏幕、位置、大小和状态。", rule.exe))).text_size(12.5).muted().w_fill();
                ui.row().w_fill().gap(10.0).pt(8.0).children(|ui| {
                    ui.column().w_fill().gap(4.0).px(12.0).py(10.0).rounded(10.0).bg(t.surface).border(1.0, t.border).children(|ui| {
                        ui.text("原规则").text_size(11.5).font_semibold().text_color(h::muted2(&t));
                        spec_line(ui, "目标屏幕", &format!("{}", old.monitor.label));
                        spec_line(ui, "窗口外框", &format!("{} × {}", old.window.w, old.window.h));
                        spec_line(ui, "左上角", &format!("X {} · Y {}", old.window.x, old.window.y));
                        spec_line(ui, "窗口状态", if old.state == WindowState::Maximized { "最大化" } else { "普通窗口" });
                    });
                    ui.column().w_fill().gap(4.0).px(12.0).py(10.0).rounded(10.0).bg(h::pine_soft(&t)).border(1.0, h::teal(&t)).children(|ui| {
                        ui.text("本次记录").text_size(11.5).font_semibold().text_color(h::teal(&t));
                        spec_line(ui, "目标屏幕", &rule.monitor.label);
                        spec_line(ui, "窗口外框", &format!("{} × {}", rule.window.w, rule.window.h));
                        spec_line(ui, "左上角", &format!("X {} · Y {}", rule.window.x, rule.window.y));
                        spec_line(ui, "窗口状态", if rule.state == WindowState::Maximized { "最大化" } else { "普通窗口" });
                    });
                });
                h::callout(ui, "覆盖后无法从界面撤销。原规则的位置和屏幕会被这次记录替换；已经打开的窗口不会移动。", true);
                ui.row().w_fill().gap(8.0).pt(12.0).items_center().children(|ui| {
                    if h::button(ui, "重新记录", h::Btn::Quiet, Some(IconName::Refresh), true) { action = Action::Recapture; }
                    ui.spacer();
                    if h::button(ui, "保留原规则", h::Btn::Outline, None, true) { action = Action::CancelModal; }
                    if h::button(ui, "覆盖为新规则", h::Btn::Danger, None, true) { action = Action::ReplaceConfirm; }
                });
            }
            Modal::ConfirmDelete { exe } => {
                let t = ui.theme();
                let name = exe.rsplit(|c| c == '\\' || c == '/').next().unwrap_or(exe).to_string();
                ui.text(wrap_long(&format!("WindowAnchor 以后不再摆放 {} 这个程序的窗口。已经放在桌面上的窗口不会移动。", name))).text_size(13.0).muted().w_fill();
                ui.container(Style::row().w_fill().gap(10.0).p(10.0).rounded(9.0).bg(h::surface2(&t)).border(1.0, t.border)).children(|ui| {
                    crate::app::program_tile(ui, icons, &name, exe, 32.0);
                    ui.column().w_fill().gap(2.0).children(|ui| {
                        ui.text(wrap_long(&name)).text_size(13.0).font_medium().truncate().w_fill();
                        ui.text(wrap_long(exe)).text_size(11.0).mono().muted().w_fill();
                    });
                });
                ui.row().w_fill().gap(8.0).pt(12.0).items_center().children(|ui| {
                    ui.text("删除后无法从界面恢复。").text_size(11.5).muted().w_fill();
                    if h::button(ui, "留着这条规则", h::Btn::Quiet, None, true) { action = Action::CancelModal; }
                    if h::button(ui, "删除规则", h::Btn::Danger, None, true) { action = Action::DeleteConfirm(exe.clone()); }
                });
            }
            Modal::Discard { .. } => {
                ui.text("右侧的屏幕、位置或窗口状态还没有写入规则。离开后，这些修改会丢失。原来的规则没有被改动，你仍可以回去继续编辑。").text_size(13.0).muted().w_fill();
                ui.row().w_fill().gap(8.0).pt(12.0).items_center().children(|ui| {
                    ui.text("只有“保存规则”才会写入。").text_size(11.5).muted().w_fill();
                    if h::button(ui, "继续编辑", h::Btn::Quiet, None, true) { action = Action::CancelModal; }
                    if h::button(ui, "放弃更改", h::Btn::Danger, None, true) { action = Action::DiscardConfirm; }
                });
            }
            Modal::Help => {
                let sections: [(&str, &str); 5] = [
                    ("记录一扇窗口", "先把程序窗口移到想要的屏幕，拖到合适的大小和位置。回到规则页点“记录窗口”，按引导切到目标应用。目标成为活动窗口后，它上面会出现“记录窗口”浮动按钮，点一下才会读取位置和大小；没有倒计时，可以先调整好再记录。核对屏幕、窗口状态和 X/Y/W/H 后再保存规则。只支持可见、无所有者的普通 Win32 或 Electron 主窗口；最小化、独占全屏、由系统宿主代持的界面不记录。"),
                    ("什么时候归位", "WindowAnchor 默认只在你打开新窗口时立即检查：程序没有打开的主窗口时，第一扇新打开的主窗口会按规则摆放一次；同一会话里的后续窗口、已经打开的窗口以及最小化或还原都不会触发定位。在设置里开启「启动时立即应用已有规则」后，每次启动还会把当时已经打开、有已启用规则的窗口按规则应用一次，之后仍只处理新开的窗口。窗口最小化时会直接更新还原位置，全程留在任务栏。"),
                    ("屏幕不在或布局变了", "目标显示器在线且布局未变时，恢复记录的像素位置和大小。分辨率、缩放或排列改变时，按新布局换算并收进工作区。目标屏离线时先临时摆到当前主屏，原规则继续指向原来的屏幕，不会写回，也不会在屏幕回来后追回已经打开的窗口。"),
                    ("暂停、托盘与开机启动", "暂停只影响本次运行，继续后只处理之后出现的窗口。开启“关闭窗口后留在托盘”时，点关闭只是隐藏窗口，要从托盘菜单选择“退出”才会停止监听。开机启动只写入当前用户的 Windows 启动项。"),
                    ("数据与更新", "配置、备份、活动记录和日志默认放在安装目录下的 data、config、logs。可以在“设置 → 数据与日志”里分别更改保存位置。检查更新会访问 GitHub Releases：默认每约 24 小时在后台查一次（失败后约 2 小时重试）；可选的“自动下载更新”会在后台下载并校验签名，但不会在按流量计费的网络上自动下载；安装前仍会询问你。点击左侧底部的版本号也可以检查更新。"),
                ];
                ui.scroll().w_fill().max_h(420.0).children(|ui| {
                    ui.column().w_fill().gap(6.0).children(|ui| {
                        for (title, body) in sections {
                            ui.text(title).text_size(13.0).font_semibold().mt(6.0);
                            ui.text(wrap_long(body)).text_size(12.5).muted().line_height(20.0).w_fill();
                        }
                    });
                });
                ui.row().w_fill().justify_end().pt(10.0).children(|ui| {
                    if h::button(ui, "知道了", h::Btn::Primary, None, true) { action = Action::CancelModal; }
                });
            }
            Modal::StorageMove { kind, target, busy, error } => {
                let label = storage_label(kind);
                let t = ui.theme();
                ui.text(wrap_long(&format!("确认后只迁移{label}的文件，再把这一类的读写位置切过去。新位置需要是一个空的独立文件夹。其他两类文件夹不受影响，也不需要重新设置规则。"))).text_size(12.5).muted().w_fill();
                ui.column().w_fill().gap(6.0).pt(8.0).children(|ui| {
                    ui.column().w_fill().gap(2.0).px(12.0).py(9.0).rounded(9.0).bg(t.surface).border(1.0, t.border).children(|ui| {
                        ui.text("现在").text_size(11.0).muted();
                        ui.text(wrap_long(&path_for_kind(&paths, kind))).text_size(11.5).mono().w_fill();
                    });
                    ui.column().w_fill().gap(2.0).px(12.0).py(9.0).rounded(9.0).bg(h::pine_soft(&t)).border(1.0, t.border_strong).children(|ui| {
                        ui.text("新位置").text_size(11.0).text_color(h::teal(&t));
                        ui.text(wrap_long(target)).text_size(11.5).mono().w_fill();
                    });
                });
                if let Some(err) = error {
                    h::callout(ui, &format!("还没有迁移：{err}"), true);
                }
                if *busy { ui.text("正在复制并核对，请稍候…").text_size(12.0).muted(); }
                ui.row().w_fill().gap(8.0).pt(12.0).items_center().children(|ui| {
                    ui.text(if *busy { "迁移期间请不要关闭程序。" } else { "确认前不会改动原位置。" }).text_size(11.5).muted().w_fill();
                    if h::button(ui, "先不移动", h::Btn::Quiet, None, !*busy) { action = Action::CancelModal; }
                    if h::button(ui, if *busy { "正在迁移…" } else { "确认并迁移" }, h::Btn::Primary, Some(IconName::Folder), !*busy) { action = Action::StorageConfirm; }
                });
            }
            Modal::ReleaseNotes { version, notes } => {
                ui.text(wrap_long(&format!("这一版的更新内容 · v{version}"))).text_size(12.0).muted().w_fill();
                ui.scroll().w_fill().max_h(340.0).children(|ui| {
                    ui.column().w_fill().gap(4.0).children(|ui| {
                        for line in notes.lines() {
                            if line.trim().is_empty() { ui.container(Style::row().w_fill().h(4.0)); }
                            else { ui.text(wrap_long(line)).text_size(12.5).line_height(20.0).w_fill(); }
                        }
                    });
                });
                ui.row().w_fill().justify_end().pt(10.0).children(|ui| {
                    if h::button(ui, "知道了", h::Btn::Primary, None, true) { action = Action::ReleaseNotesClose; }
                });
            }
            Modal::None => {}
        }
    });
    match action {
        Action::None => {}
        Action::CancelModal => app.modal = Modal::None,
        Action::RefreshPicker => { app.picker_in_flight = false; app.open_picker(); }
        Action::PickProgram(exe) => app.pick_program(&exe),
        Action::SaveCapture(apply) => app.commit_capture(apply),
        Action::Recapture => { app.modal = Modal::None; app.start_capture(); }
        Action::OpenPicker => { app.picker_in_flight = false; app.open_picker(); }
        Action::ReplaceConfirm => app.confirm_replace(),
        Action::DeleteConfirm(exe) => {
            match crate::commands::delete_rule(exe, &app.shared) {
                Ok(()) => { app.modal = Modal::None; app.draft_dirty = false; app.refresh_snapshot(); app.toast("规则已删除", false); }
                Err(error) => { app.toast(error, true); }
            }
        }
        Action::DiscardConfirm => {
            let next = match std::mem::replace(&mut app.modal, Modal::None) { Modal::Discard { next } => next, _ => return };
            app.draft_dirty = false;
            app.field_errors.clear();
            match next {
                DiscardNext::Route(page) => {
                    if app.page == Page::Rules { app.draft = None; }
                    app.page = page;
                    app.target_menu = false; app.more_menu = false;
                    if page == Page::Rules { if let Some(exe) = app.selected_exe.clone() { app.select_exe(&exe); } }
                }
                DiscardNext::Capture => app.start_capture(),
            }
        }
        Action::StorageConfirm => {
            if let Modal::StorageMove { kind, target, busy, error } = &mut app.modal {
                if !*busy {
                    *busy = true; *error = None;
                    let (kind, target) = (kind.clone(), target.clone());
                    app.storage_busy = true;
                    let shared = app.shared.clone();
                    app.bg(move || crate::app::Msg::Storage(crate::commands::migrate_storage_folder(kind.clone(), target.clone(), &shared)));
                }
            }
        }
        Action::ReleaseNotesClose => app.modal = Modal::None,
    }
}

fn spec_line(ui: &mut Ui<'_>, label: &str, value: &str) {
    let t = ui.theme();
    ui.row().w_fill().gap(8.0).items_start().children(|ui| {
        ui.text(label).text_size(11.5).muted().w(62.0);
        ui.text(wrap_long(value)).text_size(12.0).font_medium().text_color(h::ink2(&t)).w_fill();
    });
}

fn path_for_kind(paths: &crate::commands::PathsView, kind: &str) -> String {
    match kind {
        "data" => paths.data_dir.clone(),
        "config" => paths.config_dir.clone(),
        "logs" => paths.log_dir.clone(),
        _ => String::new(),
    }
}

fn storage_label(kind: &str) -> &'static str {
    match kind { "data" => "运行数据", "config" => "配置文件", "logs" => "运行日志", _ => "文件" }
}

fn update_dialog(app: &mut App, ui: &mut Ui<'_>) {
    let view = app.update_view.clone();
    let current = app.snapshot.version.clone();
    let mut action: Option<&'static str> = None;
    let phase = view.phase.clone();
    let title = match phase {
        UpdatePhase::Downloading => format!("正在下载 v{}", view.version.clone().unwrap_or_default()),
        UpdatePhase::Downloaded => format!("v{} 已下载完成", view.version.clone().unwrap_or_default()),
        UpdatePhase::Installing => "正在安装更新".to_string(),
        UpdatePhase::Error => "更新没有完成".to_string(),
        _ => format!("发现新版本 v{}", view.version.clone().unwrap_or_default()),
    };
    let version = view.version.clone().unwrap_or_default();
    let notes = view.notes.clone().unwrap_or_default();
    let _ = ui.dialog("wa-update").title(title).children(|ui| {
        let t = ui.theme();
        ui.text("来自 GitHub Releases 的稳定版本，安装前会校验发布签名。").text_size(12.0).muted();
        ui.row().w_fill().gap(8.0).pt(8.0).items_center().children(|ui| {
            h::version_chip(ui, &current);
            let _ = ui.icon(IconName::ArrowRight).size(14.0).text_color(h::muted2(&t));
            h::version_chip(ui, &version);
        });
        if !notes.trim().is_empty() {
            ui.scroll().w_fill().max_h(220.0).pt(6.0).children(|ui| {
                ui.column().w_fill().gap(4.0).px(12.0).py(10.0).rounded(10.0).bg(h::surface2(&t)).border(1.0, t.border).children(|ui| {
                    for line in notes.lines() {
                        if !line.trim().is_empty() { ui.text(wrap_long(line)).text_size(12.0).line_height(19.0).w_fill(); }
                    }
                });
            });
        }
        match phase {
            UpdatePhase::Downloading => {
                ui.column().w_fill().gap(5.0).pt(8.0).children(|ui| {
                    h::progress_bar(ui, view.progress, 7.0);
                    ui.row().w_fill().items_center().children(|ui| {
                        let downloaded_mb = view.downloaded as f64 / (1024.0 * 1024.0);
                        let line = match view.total { Some(total) if total > 0 => format!("{:.1} / {:.1} MB", downloaded_mb, total as f64 / (1024.0 * 1024.0)), _ => format!("已下载 {:.1} MB", downloaded_mb) };
                        ui.text(line).text_size(11.5).tabular_nums(true).text_color(h::muted2(&t));
                        ui.spacer();
                        ui.text(match view.progress { Some(p) => format!("{p}%"), None => "正在下载".to_string() }).text_size(11.5).tabular_nums(true).text_color(h::muted2(&t));
                    });
                });
            }
            UpdatePhase::Downloaded => {
                ui.text("安装包已通过签名校验，可以开始安装。安装程序会替换程序文件并重新打开 WindowAnchor，规则和运行历史会保留。").text_size(12.5).muted().w_fill();
            }
            UpdatePhase::Installing => {
                h::progress_bar(ui, Some(100), 7.0);
                ui.text("更新包已经下载并通过签名校验。安装程序会替换程序文件并重新打开 WindowAnchor，规则和运行历史会保留。").text_size(12.5).muted().w_fill();
            }
            UpdatePhase::Error => {
                ui.text(wrap_long(view.error.as_deref().unwrap_or("请稍后重试。"))).text_size(12.5).text_color(h::danger(&t)).w_fill();
                ui.text(format!("当前 v{current} 仍可继续使用。{}", if version.is_empty() { "" } else { "下载好的安装包会再次经过签名校验。" })).text_size(12.0).muted().w_fill();
            }
            _ => {
                ui.text("下载与安装需要网络。安装程序会短暂关闭并重新打开 WindowAnchor，不会改动你的规则。").text_size(12.5).muted().w_fill();
            }
        }
        ui.row().w_fill().gap(8.0).pt(12.0).items_center().children(|ui| {
            match phase {
                UpdatePhase::Available => {
                    ui.spacer();
                    if h::button(ui, "稍后", h::Btn::Quiet, None, true) { action = Some("later"); }
                    if h::button(ui, "下载并安装", h::Btn::Primary, Some(IconName::Download), true) { action = Some("download"); }
                }
                UpdatePhase::Downloading => {
                    ui.text("隐藏这个窗口不会取消下载，可以在设置里看进度。").text_size(11.5).muted().w_fill();
                    if h::button(ui, "后台下载", h::Btn::Quiet, None, true) { action = Some("later"); }
                }
                UpdatePhase::Downloaded => {
                    ui.spacer();
                    if h::button(ui, "稍后", h::Btn::Quiet, None, true) { action = Some("later"); }
                    if h::button(ui, "立即安装", h::Btn::Primary, Some(IconName::ArrowRight), true) { action = Some("install"); }
                }
                UpdatePhase::Installing => { ui.text("请稍等，不用关闭程序。").text_size(11.5).muted(); }
                UpdatePhase::Error => {
                    ui.spacer();
                    if h::button(ui, "关闭", h::Btn::Quiet, None, true) { action = Some("later"); }
                    if version.is_empty() {
                        if h::button(ui, "重新检查", h::Btn::Primary, Some(IconName::Refresh), true) { action = Some("check"); }
                    } else if h::button(ui, "重试安装", h::Btn::Primary, Some(IconName::Download), true) { action = Some("install"); }
                }
                _ => {}
            }
        });
    });
    match action {
        Some("later") => app.prompt_update = false,
        Some("download") => { app.prompt_update = true; updater::spawn_download(&app.update, &app.shared); }
        Some("install") => { app.prompt_update = true; updater::spawn_install(&app.update, &app.shared); }
        Some("check") => { app.check_update(true); }
        _ => {}
    }
}
