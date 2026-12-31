//! 设置 page: autostart, runtime behavior, updates, appearance, storage and about.
use crate::app::{App, Modal, Page};
use crate::commands::{self, Snapshot};
use crate::model::ThemePreference;
use crate::ui_helpers as h;
use crate::ui_helpers::{wrap_long, muted2};
use crate::updater::{self, UpdatePhase};
use cpui::{Color, IconName, Sizing, Style, Ui};
use cpui::FileDialogOutcome;

pub fn ui(app: &mut App, ui: &mut Ui<'_>) {
    // Folder picker result for storage moves.
    if let Some(outcome) = ui.file_dialog_outcome("storage-folder") {
        if let FileDialogOutcome::Chosen(paths) = outcome {
            if let (Some(kind), Some(path)) = (app.pending_folder_kind.clone(), paths.first()) {
                app.modal = Modal::StorageMove { kind, target: path.to_string_lossy().to_string(), busy: false, error: None };
            }
        }
        app.pending_folder_kind = None;
    }
    let t = ui.theme();
    let s: Snapshot = app.snapshot.clone();
    let paused = s.paused;
    h::page_header(ui, "首选项", "设置", "决定它何时开始工作，以及规则和记录放在哪里。", |ui| {
        h::tag(ui, if paused { "已暂停监听" } else { "运行正常" }, !paused);
    });
    ui.row().w_fill().gap(16.0).items_start().children(|ui| {
        ui.column().w_fill().gap(16.0).children(|ui| {
            autostart_card(app, ui, &s);
            runtime_card(app, ui, &s);
            update_card(app, ui, &s);
        });
        ui.column().w_fill().gap(16.0).children(|ui| {
            appearance_card(app, ui, &s);
            data_card(app, ui, &s);
            about_card(app, ui, &s);
        });
    });
    let _ = (t, Page::Settings);
}

fn setting_row(ui: &mut Ui<'_>, icon: IconName, title: &str, desc: &str, trailing: impl FnOnce(&mut Ui<'_>)) {
    let t = ui.theme();
    ui.row().w_fill().gap(12.0).items_center().py(9.0).children(|ui| {
        ui.container(Style::row().w(32.0).h(32.0).center().rounded(8.0).bg(h::surface2(&t))).children(|ui| {
            let _ = ui.icon(icon).size(16.0).text_color(h::muted2(&t));
        });
        ui.column().w_fill().gap(2.0).children(|ui| {
            ui.text(title).text_size(13.0).font_semibold().w_fill();
            ui.text(wrap_long(desc)).text_size(11.5).muted().line_height(18.0).w_fill();
        });
        trailing(ui);
    });
}

fn autostart_card(app: &mut App, ui: &mut Ui<'_>, s: &Snapshot) {
    let dark = Color::hex(0x10241E);
    let card = Style::column().w_fill().gap(10.0).px(20.0).pt(16.0).pb(16.0).rounded(14.0).bg(dark).border(1.0, Color::hex(0x1D4338));
    ui.container(card).children(|ui| {
        ui.text("启动选项").text_size(11.0).font_semibold().text_color(Color::hex(0x8FA99D)).letter_spacing(1.4);
        ui.row().w_fill().gap(12.0).items_center().children(|ui| {
            ui.text("登录 Windows 后，自动守候。").font_semibold().text_size(19.0).text_color(Color::hex(0xF2FAF6)).truncate().w_fill();
            ui.text(if s.autostart { "已开启" } else { "已关闭" }).text_size(12.0).text_color(if s.autostart { Color::hex(0xD2F36B) } else { Color::hex(0x9BB8AC) });
            let mut on = s.autostart;
            if ui.switch(&mut on, "").changed() {
                match commands::set_autostart(on, &app.shared) {
                    Ok(()) => app.toast(if on { "已开启登录后自动开始监听" } else { "已关闭开机启动" }, false),
                    Err(error) => { app.toast(error, true); app.refresh_snapshot(); }
                }
            }
        });
        ui.text(wrap_long("开启后，电脑登录时会以管理员身份在后台启动，只驻留系统托盘，不弹出设置窗口。Windows 显示确认时请允许，之后出现的新窗口会按规则放到你安排的位置。")).text_size(12.5).text_color(Color::hex(0xB9CEC4)).line_height(19.0).w_fill();
        let step_style = Style::row().min_h(30.0).px(12.0).gap(6.0).rounded(999.0).bg(Color::hex(0x16332A)).border(1.0, Color::hex(0x2C5548)).items_center();
        ui.row().w_fill().gap(8.0).items_center().children(|ui| {
            ui.container(step_style).children(|ui| { ui.text("01  Windows 登录").text_size(11.5).text_color(Color::hex(0xC9DDD3)); });
            let _ = ui.icon(IconName::ArrowRight).size(13.0).text_color(Color::hex(0x6E8C7F));
            ui.container(step_style).children(|ui| {
                ui.container(Style::row().w(6.0).h(6.0).rounded(3.0).bg(Color::hex(0xD2F36B)));
                ui.text("静默驻留托盘").text_size(11.5).text_color(Color::hex(0xE6F1EB));
            });
            let _ = ui.icon(IconName::ArrowRight).size(13.0).text_color(Color::hex(0x6E8C7F));
            ui.container(step_style).children(|ui| { ui.text("03  开始监听").text_size(11.5).text_color(Color::hex(0xC9DDD3)); });
        });
        ui.text("程序以管理员身份运行，登录启动时 Windows 也可能请求确认；随时可以关闭。").text_size(11.0).text_color(Color::hex(0x7E9C90));
        if let Some(err) = &s.autostart_error {
            ui.text(wrap_long(&format!("开机启动设置没有保存：{err}"))).text_size(11.5).text_color(Color::hex(0xF0B45F)).w_fill();
        }
    });
}

fn runtime_card(app: &mut App, ui: &mut Ui<'_>, s: &Snapshot) {
    let paused = s.paused;
    let note = if s.settings.apply_rules_on_startup { "启动时先应用已有规则" } else { "只处理新打开的主窗口" };
    let mut toggle_pause = false;
    let mut toggle_tray = false;
    let mut toggle_startup = false;
    h::card(ui, "运行时行为", note, |ui| {
        setting_row(ui, if paused { IconName::Play } else { IconName::Pause }, if paused { "已暂停监听" } else { "正在监听" },
            if paused { "暂停期间新打开的窗口不会应用规则。继续监听后，只处理那之后新打开的窗口。" } else { "有新窗口时立即检查，空闲时安静等待。最小化、还原或移动现有窗口不会触发。" },
            |ui| { if h::button(ui, if paused { "继续监听" } else { "暂停监听" }, h::Btn::Outline, Some(if paused { IconName::Play } else { IconName::Pause }), true) { toggle_pause = true; } });
        ui.container(Style::row().w_fill().h(1.0).bg(ui.theme().border));
        setting_row(ui, IconName::Inbox, "关闭窗口后留在托盘",
            if s.settings.close_to_tray { "关闭这个设置窗口不会退出监听。要停止程序，请从任务栏托盘菜单选择“退出”。" } else { "关闭这个设置窗口会退出程序，之后出现的窗口不会再自动归位。" },
            |ui| { let mut on = s.settings.close_to_tray; if ui.switch(&mut on, "").changed() { toggle_tray = !on; } });
        ui.container(Style::row().w_fill().h(1.0).bg(ui.theme().border));
        setting_row(ui, IconName::Refresh, "启动时立即应用已有规则", "开启后，每次启动会先把已经打开、有已启用规则的窗口按规则摆好一次；关闭时只处理之后新开的窗口。",
            |ui| { let mut on = s.settings.apply_rules_on_startup; if ui.switch(&mut on, "").changed() { toggle_startup = !on; } });
        ui.container(Style::row().w_fill().h(1.0).bg(ui.theme().border));
        setting_row(ui, IconName::Expand, "窗口位置容差", "还原后允许 1 px 误差；每扇新窗口只调整一次，不反复争抢。", |ui| { ui.text("1 px").text_size(12.5).mono().muted(); });
    });
    if toggle_pause { app.toggle_pause(); }
    if toggle_tray {
        let next = !s.settings.close_to_tray;
        match commands::set_close_to_tray(next, &app.shared) { Ok(()) => app.toast(if next { "关闭窗口后会留在托盘" } else { "关闭窗口会退出程序" }, false), Err(e) => app.toast(e, true) }
        app.refresh_snapshot();
    }
    if toggle_startup {
        let next = !s.settings.apply_rules_on_startup;
        match commands::set_apply_rules_on_startup(next, &app.shared) { Ok(()) => app.toast(if next { "已开启：启动时会立即应用已有规则" } else { "已关闭启动时立即应用已有规则" }, false), Err(e) => app.toast(e, true) }
        app.refresh_snapshot();
    }
}

fn update_card(app: &mut App, ui: &mut Ui<'_>, s: &Snapshot) {
    let u = app.update_view.clone();
    let checked = u.checked_at_ms.or(s.settings.last_update_check_ms);
    let mut action: Option<&'static str> = None;
    let mut toggle: Option<&'static str> = None;
    h::card(ui, "更新", "安装前校验发布签名", |ui| {
        let t = ui.theme();
        let (icon, title, sub) = match u.phase {
            UpdatePhase::Checking => (IconName::Refresh, "正在检查更新".to_string(), "正在向 GitHub Releases 查询最新版本…".to_string()),
            UpdatePhase::UpToDate => (IconName::Success, format!("已是最新版本 · v{}", s.version), format!("当前没有可用更新{}。更新包来自 GitHub Releases，安装时校验签名后重启。", checked.map(|c| format!(" · 上次检查 {}", h::fmt_short(c))).unwrap_or_default())),
            UpdatePhase::Available => (IconName::Download, format!("发现新版本 v{}", u.version.clone().unwrap_or_default()), format!("当前 v{} · 下载并安装后会自动重启。", s.version)),
            UpdatePhase::Downloading => (IconName::Download, format!("正在下载 v{}", u.version.clone().unwrap_or_default()), "下载完成后会校验发布签名，再交给你确认安装。".to_string()),
            UpdatePhase::Downloaded => (IconName::Download, format!("v{} 已下载完成", u.version.clone().unwrap_or_default()), "安装包已通过签名校验，可以开始安装。".to_string()),
            UpdatePhase::Installing => (IconName::Refresh, "正在安装，应用会重新启动".to_string(), "更新包已经下载并通过签名校验，请稍候。".to_string()),
            UpdatePhase::Error => (IconName::Warning, "更新没有完成".to_string(), u.error.clone().unwrap_or_else(|| "请稍后重试。".to_string())),
            UpdatePhase::Idle => (IconName::Refresh, "检查更新".to_string(), checked.map(|c| format!("上次检查：{}. 更新包来自 GitHub Releases，安装时校验签名后重启。", h::fmt_short(c))).unwrap_or_else(|| "从 GitHub Releases 获取新版本；安装时校验签名后重启。".to_string())),
        };
        let action_button = match u.phase {
            UpdatePhase::Checking => Some(("检查中", false, "")),
            UpdatePhase::UpToDate | UpdatePhase::Idle => Some(("重新检查", false, "check")),
            UpdatePhase::Available | UpdatePhase::Downloaded => Some(("下载并安装", true, "install")),
            UpdatePhase::Installing => None,
            UpdatePhase::Error => Some((if u.version.is_some() { "重试安装" } else { "重试" }, true, "install")),
            UpdatePhase::Downloading => None,
        };
        setting_row(ui, icon, &title, &sub, |ui| {
            if let Some((label, primary, key)) = action_button {
                let enabled = u.phase != UpdatePhase::Checking;
                if h::button(ui, label, if primary { h::Btn::Primary } else { h::Btn::Outline }, if key == "install" { Some(IconName::Download) } else { Some(IconName::Refresh) }, enabled) { action = Some(key); }
            }
        });
        if matches!(u.phase, UpdatePhase::Downloading | UpdatePhase::Installing) {
            h::progress_bar(ui, if u.phase == UpdatePhase::Installing { Some(100) } else { u.progress }, 6.0);
            if u.phase == UpdatePhase::Downloading {
                let downloaded_mb = u.downloaded as f64 / (1024.0 * 1024.0);
                let line = match u.total { Some(total) if total > 0 => format!("下载完成后会校验发布签名 · {:.1} / {:.1} MB", downloaded_mb, total as f64 / (1024.0 * 1024.0)), _ => format!("已下载 {:.1} MB · 正在下载", downloaded_mb) };
                ui.row().w_fill().items_center().children(|ui| { ui.text(line).text_size(11.5).muted(); ui.spacer(); if let Some(p) = u.progress { ui.text(format!("{p}%")).text_size(11.5).tabular_nums(true).muted(); } });
            }
        }
        ui.container(Style::row().w_fill().h(1.0).bg(t.border));
        setting_row(ui, IconName::Clock, "自动检查更新", "约每 24 小时在后台查询一次新版本，只提示，不自动安装。", |ui| { let mut on = s.settings.auto_check_updates; if ui.switch(&mut on, "").changed() { toggle = Some(if on { "auto_check_on" } else { "auto_check_off" }); } });
        ui.container(Style::row().w_fill().h(1.0).bg(t.border));
        setting_row(ui, IconName::Download, "自动下载更新", "发现新版本后在后台下载并校验；按流量计费的网络不会自动下载。", |ui| { let mut on = s.settings.auto_download_updates; if ui.switch(&mut on, "").changed() { toggle = Some(if on { "auto_download_on" } else { "auto_download_off" }); } });
        ui.container(Style::row().w_fill().h(1.0).bg(t.border));
        setting_row(ui, IconName::Bell, "显示更新通知", "发现新版本或下载完成时通过系统通知提醒。", |ui| { let mut on = s.settings.show_update_notification; if ui.switch(&mut on, "").changed() { toggle = Some(if on { "notify_on" } else { "notify_off" }); } });
        ui.container(Style::row().w_fill().h(1.0).bg(t.border));
        setting_row(ui, IconName::FileText, "更新后显示更新内容", "更新到新版本后，自动打开一次更新内容。", |ui| { let mut on = s.settings.show_release_notes_after_update; if ui.switch(&mut on, "").changed() { toggle = Some(if on { "notes_on" } else { "notes_off" }); } });
    });
    match action {
        Some("check") => app.check_update(true),
        Some("install") => { app.prompt_update = true; updater::spawn_install(&app.update, &app.shared); }
        _ => {}
    }
    if let Some(key) = toggle {
        let on = key.ends_with("_on");
        match key {
            "auto_check_on" | "auto_check_off" => { let _ = commands::set_auto_check_updates(on, &app.shared); app.toast(if on { "会自动检查更新" } else { "已关闭自动检查更新" }, false); }
            "auto_download_on" | "auto_download_off" => { let _ = commands::set_auto_download_updates(on, &app.shared); app.toast(if on { "发现新版本后会自动在后台下载" } else { "已关闭自动下载更新" }, false); }
            "notify_on" | "notify_off" => { let _ = commands::set_show_update_notification(on, &app.shared); app.toast(if on { "发现新版本会弹出系统通知" } else { "已关闭更新通知" }, false); }
            "notes_on" | "notes_off" => { let _ = commands::set_show_release_notes_after_update(on, &app.shared); app.toast(if on { "更新后会自动打开更新内容" } else { "已关闭更新后显示更新内容" }, false); }
            _ => {}
        }
        app.refresh_snapshot();
    }
}

fn appearance_card(app: &mut App, ui: &mut Ui<'_>, s: &Snapshot) {
    let current = s.settings.theme;
    let note = match current { ThemePreference::Light => "浅色", ThemePreference::Dark => "深色", ThemePreference::System => "跟随系统" };
    let mut picked: Option<ThemePreference> = None;
    h::card(ui, "外观", note, |ui| {
        let mut pref = current;
        let changed = ui.segmented(&mut pref).w_fill().aria_label("界面主题").children(|group| {
            group.item(ThemePreference::System, "跟随系统");
            group.item(ThemePreference::Light, "浅色");
            group.item(ThemePreference::Dark, "深色");
        });
        if changed { picked = Some(pref); }
    });
    if let Some(pref) = picked {
        if pref != current {
            match commands::set_theme(pref, &app.shared) {
                Ok(()) => app.toast(format!("界面主题：{}", match pref { ThemePreference::Light => "浅色", ThemePreference::Dark => "深色", ThemePreference::System => "跟随系统" }), false),
                Err(error) => app.toast(error, true),
            }
            app.refresh_snapshot();
        }
    }
}

fn data_card(app: &mut App, ui: &mut Ui<'_>, s: &Snapshot) {
    h::card(ui, "数据与日志", "仅保存在本机", |ui| {
        let t = ui.theme();
        let kinds: [(&str, &str, IconName, &str, &str); 3] = [
            ("data", "运行数据", IconName::Folder, &s.paths.data_dir, "活动记录保存在这里，坏行会被跳过。更改位置时只迁移这一类文件，其他两类留在原处。"),
            ("config", "配置文件", IconName::FileConfig, &s.paths.config_dir, "规则、显示器身份和窗口位置都在 config.json；保存前留一份 .bak，主文件损坏时从备份读取。"),
            ("logs", "运行日志", IconName::FileText, &s.paths.log_dir, "只记程序路径、显示器名称和落位结果，不含窗口标题、文档正文或屏幕内容。超过 512 KB 自动轮换。"),
        ];
        for (kind, label, icon, path, desc) in kinds {
            ui.column().w_fill().gap(5.0).py(8.0).children(|ui| {
                ui.row().w_fill().gap(8.0).items_center().children(|ui| {
                    let _ = ui.icon(icon).size(15.0).text_color(h::teal(&t));
                    ui.text(label).text_size(13.0).font_semibold().w_fill();
                    if kind == "config" {
                        if h::icon_button(ui, IconName::Copy, "复制配置文件路径", true) { if let Ok(path) = commands::copy_path("config") { ui.copy_text(&path); } app.toast("已复制配置文件路径", false); }
                    } else if kind == "logs" {
                        if h::icon_button(ui, IconName::FileText, "打开日志文件", true) { app.open_log(); }
                        if h::icon_button(ui, IconName::Copy, "复制日志文件路径", true) { if let Ok(path) = commands::copy_path("log") { ui.copy_text(&path); } app.toast("已复制日志文件路径", false); }
                    } else if h::icon_button(ui, IconName::Copy, "复制运行数据文件夹路径", true) { if let Ok(path) = commands::copy_path("data") { ui.copy_text(&path); } app.toast("已复制运行数据文件夹路径", false); }
                });
                ui.row().w_fill().gap(8.0).items_center().children(|ui| {
                    if h::button(ui, "更改位置…", h::Btn::Outline, Some(IconName::Folder), true) {
                        app.pending_folder_kind = Some(kind.to_string());
                        let title = match kind { "data" => "选择 WindowAnchor 运行数据的保存位置", "config" => "选择 WindowAnchor 配置文件的保存位置", _ => "选择 WindowAnchor 运行日志的保存位置" };
                        ui.show_file_dialog("storage-folder", cpui::FileDialog::open_folder().title(title));
                    }
                    if h::button(ui, "打开文件夹", h::Btn::Quiet, Some(IconName::FolderOpen), true) { app.open_storage_folder(kind); }
                });
                ui.container(Style::row().w_fill().px(10.0).py(6.0).rounded(7.0).bg(h::surface2(&t)).border(1.0, t.border)).children(|ui| {
                    ui.text(wrap_long(path)).text_size(11.5).mono().muted().w_fill().selectable();
                });
                ui.text(wrap_long(desc)).text_size(11.5).muted().w_fill();
            });
        }
        ui.container(Style::row().w_fill().pt(4.0)).children(|ui| {
            h::callout(ui, "规则、活动记录和日志只在本机。只有检查更新时会连接 GitHub，不会上传规则、窗口信息或日志。", false);
        });
    });
    let _ = s;
}

const REPO_URL: &str = "https://github.com/QIUZAIYOU/WindowAnchor";
const RELEASES_URL: &str = "https://github.com/QIUZAIYOU/WindowAnchor/releases/latest";

fn about_card(app: &mut App, ui: &mut Ui<'_>, s: &Snapshot) {
    let mut copy_version = false;
    let mut open_help = false;
    let mut open_repo = false;
    let mut open_release = false;
    h::card(ui, "", "", |ui| {
        let t = ui.theme();
        // About header: compact mark, clickable repository title, tagline + license, copy version.
        ui.row().w_fill().gap(10.0).items_center().pt(1.0).children(|ui| {
            ui.container(Style::row().w(32.0).h(32.0).center().rounded(9.0).bg(h::lime())).children(|ui| {
                let _ = ui.icon(IconName::FloatingWindow).size(21.0).text_color(Color::hex(0x14231F));
            });
            ui.column().w_fill().gap(2.0).children(|ui| {
                ui.row().w_fill().gap(8.0).items_center().children(|ui| {
                    let mut th = t;
                    th.font_size_sm = 15.0;
                    if ui.with_theme(th, |ui| ui.button("WindowAnchor").link().small().icon_end(IconName::ExternalLink).clicked()) {
                        open_repo = true;
                    }
                    h::version_chip(ui, &s.version);
                });
                ui.text("一个只做窗口归位的本地工具。").text_size(11.0).muted();
                ui.text("开发者 QIUZAIYOU · MIT 许可").text_size(11.0).muted();
            });
            if h::icon_button(ui, IconName::Copy, "复制版本号", true) { copy_version = true; }
        });
        // Facts: top divider + three weighted columns (design .about-facts).
        ui.container(Style::row().w_fill().pt(14.0)).children(|ui| {
            ui.container(Style::row().w_fill().h(1.0).bg(if t.is_dark() { t.border } else { Color::hex(0xE8EEE9) }));
        });
        ui.row().w_fill().gap(8.0).pt(12.0).items_start().children(|ui| {
            let value_color = if t.is_dark() { t.foreground } else { Color::hex(0x30483E) };
            for (weight, label, value) in [(1.15_f32, "平台", "Windows 10/11 · x64"), (1.25_f32, "分发", "安装版"), (1.0_f32, "数据", "仅当前用户")] {
                ui.column().w(Sizing::Grow(weight)).gap(3.0).children(|ui| {
                    ui.text(label).text_size(11.0).muted();
                    ui.text(value).text_size(11.0).font_semibold().text_color(value_color).w_fill();
                });
            }
        });
        // Footer: caption with inline release link + help link, stacked when narrow.
        let caption_color = if t.is_dark() { Color::hex(0x93A79D) } else { Color::hex(0x586E64) };
        let icon_color = if t.is_dark() { h::teal(&t) } else { Color::hex(0x457161) };
        let mut caption = |ui: &mut Ui<'_>| {
            ui.row().w_fill().gap(4.0).items_center().children(|ui| {
                let _ = ui.icon(IconName::Info).size(14.0).text_color(icon_color);
                ui.text("更新包来自").text_size(11.0).text_color(caption_color);
                let mut th = t;
                th.font_size_sm = 11.0;
                if ui.with_theme(th, |ui| ui.button("GitHub Releases").link().small().icon_end(IconName::ExternalLink).clicked()) {
                    open_release = true;
                }
                ui.text("，并校验发布签名。").text_size(11.0).text_color(caption_color);
            });
        };
        let mut help_link = |ui: &mut Ui<'_>| {
            let mut th = t;
            th.font_size_sm = 11.0;
            if ui.with_theme(th, |ui| ui.button("查看使用说明").link().small().icon_end(IconName::ArrowRight).clicked()) {
                open_help = true;
            }
        };
        let wide_foot = ui.available_width() >= 400.0;
        if wide_foot {
            ui.row().w_fill().gap(10.0).pt(12.0).items_center().children(|ui| {
                ui.container(Style::row().w_fill()).children(|ui| caption(ui));
                help_link(ui);
            });
        } else {
            ui.column().w_fill().gap(1.0).pt(12.0).children(|ui| {
                caption(ui);
                help_link(ui);
            });
        }
    });
    if copy_version { ui.copy_text(format!("v{}", s.version)); app.toast("已复制版本号", false); }
    if open_repo {
        if let Err(error) = commands::open_url(REPO_URL) { app.toast(error, true); }
    }
    if open_release {
        if let Err(error) = commands::open_url(RELEASES_URL) { app.toast(error, true); }
    }
    if open_help { app.modal = Modal::Help; }
}
