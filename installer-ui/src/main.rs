#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use serde::Serialize;
use std::{fs, mem::{size_of, zeroed}, os::windows::ffi::OsStrExt, os::windows::process::CommandExt, path::PathBuf, process::Command, sync::{atomic::{AtomicBool, Ordering}, Mutex}, thread, time::{Duration, Instant}};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use windows_sys::Win32::{Foundation::CloseHandle, System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS}, System::Threading::{GetExitCodeProcess, WaitForSingleObject}, UI::Shell::{ShellExecuteExW, SHELLEXECUTEINFOW}, UI::WindowsAndMessaging::SW_HIDE};

const VERSION: &str = env!("CARGO_PKG_VERSION");
const TARGET: &str = r"D:\QIAN\WindowAnchor";
const PAYLOAD: &[u8] = include_bytes!("../assets/payload.exe");
static BUSY: AtomicBool = AtomicBool::new(false);
static PROGRESS: Mutex<Option<ProgressView>> = Mutex::new(None);
#[derive(Clone, Serialize)]
struct ProgressView { percent: u32, stage: String, title: String, caption: String, state: String, message: String }

fn wide(text: &str) -> Vec<u16> { std::ffi::OsStr::new(text).encode_wide().chain(Some(0)).collect() }
fn installed() -> Option<String> {
    let root = winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER).open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\WindowAnchor").ok()?;
    let version: String = root.get_value("DisplayVersion").ok()?;
    (!version.trim().is_empty()).then_some(version)
}
fn parts(v: &str) -> (u64, u64, u64) {
    let mut i = v.trim_start_matches('v').split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    (i.next().unwrap_or(0), i.next().unwrap_or(0), i.next().unwrap_or(0))
}
fn running() -> bool {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() { return false; }
        let mut entry: PROCESSENTRY32W = zeroed(); entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut found = false;
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let end = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
                if String::from_utf16_lossy(&entry.szExeFile[..end]).eq_ignore_ascii_case("WindowAnchor.exe") { found = true; break; }
                if Process32NextW(snap, &mut entry) == 0 { break; }
            }
        }
        CloseHandle(snap); found
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SetupState { version: String, target: String, installed_version: Option<String>, mode: String, running: bool }
#[tauri::command]
fn probe() -> SetupState {
    let old = installed(); let mode = match old.as_deref() {
        None => "install", Some(v) if parts(v) < parts(VERSION) => "update", Some(v) if parts(v) == parts(VERSION) => "repair", _ => "downgrade"
    };
    SetupState { version: VERSION.into(), target: TARGET.into(), installed_version: old, mode: mode.into(), running: running() && BUSY.load(Ordering::SeqCst) == false }
}
fn progress(_app: &AppHandle, percent: u32, stage: &str, title: &str, caption: &str) {
    let mut slot = PROGRESS.lock().unwrap_or_else(|e| e.into_inner());
    let old = slot.clone();
    *slot = Some(ProgressView { percent, stage: stage.into(), title: title.into(), caption: caption.into(), state: "running".into(), message: String::new() });
    let _ = old;
}
fn fail(_app: &AppHandle, message: &str) {
    let mut slot = PROGRESS.lock().unwrap_or_else(|e| e.into_inner());
    let mut view = slot.clone().unwrap_or(ProgressView { percent: 0, stage: "failed".into(), title: "安装没有完成".into(), caption: String::new(), state: "failed".into(), message: String::new() });
    view.state = "failed".into(); view.message = message.into(); *slot = Some(view);
}
#[tauri::command]
fn poll_progress() -> Option<ProgressView> { PROGRESS.lock().unwrap_or_else(|e| e.into_inner()).clone() }
#[tauri::command]
fn start_install(app: AppHandle, desktop: bool) -> Result<(), String> {
    if BUSY.swap(true, Ordering::SeqCst) { return Err("安装正在进行中。".into()); }
    let old = installed();
    if old.as_deref().is_some_and(|v| parts(v) > parts(VERSION)) { BUSY.store(false, Ordering::SeqCst); return Err("这台电脑上的版本比安装程序更新，不能降级。".into()); }
    *PROGRESS.lock().unwrap_or_else(|e| e.into_inner()) = Some(ProgressView { percent: 0, stage: "prepare".into(), title: "正在准备安装".into(), caption: "即将请求管理员权限。".into(), state: "running".into(), message: String::new() });
    thread::spawn(move || {
        if let Err(message) = run_backend(&app, desktop) { fail(&app, &message); }
        BUSY.store(false, Ordering::SeqCst);
    });
    Ok(())
}
fn run_backend(app: &AppHandle, desktop: bool) -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!("WindowAnchor-Setup-{}", std::process::id()));
    fs::create_dir_all(&dir).map_err(|e| format!("无法创建临时安装目录：{e}"))?;
    let exe = dir.join(format!("WindowAnchor-{VERSION}-engine.exe"));
    fs::write(&exe, PAYLOAD).map_err(|e| format!("无法准备安装引擎：{e}"))?;
    progress(app, 5, "prepare", "正在准备安装", "即将请求管理员权限，请确认 Windows 提示。");
    let args = if desktop { "/S" } else { "/S /NS" };
    let script = format!("$ErrorActionPreference='Stop'; try {{ $p=Start-Process -FilePath '{}' -ArgumentList '{}' -Verb RunAs -Wait -PassThru -WindowStyle Hidden; exit $p.ExitCode }} catch {{ exit 1223 }}", exe.display(), args);
    let mut child = Command::new("powershell.exe").args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script]).creation_flags(0x08000000).spawn().map_err(|e| format!("无法启动安装引擎：{e}"))?;
    let started = Instant::now();
    progress(app, 14, "close", "正在关闭 WindowAnchor", "正在等待旧的运行实例释放程序文件。");
    let mut last_stage = "close";
    loop {
        let finished = child.try_wait().map_err(|e| format!("无法读取安装引擎状态：{e}"))?.is_some();
        let elapsed = started.elapsed().as_millis() as u32;
        let percent = (16 + elapsed / 45).min(86);
        let stage = if elapsed < 450 { "close" } else if percent < 82 { "replace" } else { "register" };
        if stage != last_stage || stage == "replace" {
            let (title, caption) = match stage { "close" => ("正在关闭 WindowAnchor", "正在等待旧的运行实例释放程序文件。"), "replace" => ("正在替换程序文件", "正在写入新版程序和界面资源。"), _ => ("正在完成安装", "正在更新快捷方式与卸载信息。") };
            progress(app, percent, stage, title, caption); last_stage = stage;
        }
        if finished { break; }
        if elapsed > 45000 { let _ = child.kill(); let _ = fs::remove_dir_all(&dir); return Err("安装引擎等待超时。请关闭可能存在的 UAC 提示后重试。".into()); }
        thread::sleep(Duration::from_millis(100));
    }
    let exit_code = child.wait().map_err(|e| format!("无法读取安装引擎结果：{e}"))?.code().unwrap_or(1) as u32;
    let _ = fs::remove_dir_all(&dir);
    if exit_code != 0 { return Err(if exit_code == 1223 { "已取消管理员确认，没有改动现有安装。".into() } else { format!("安装引擎返回错误 {exit_code}。现有安装没有被替换，可以重试。") }); }
    progress(app, 94, "register", "正在完成安装", "正在核对程序版本和安装位置。");
    thread::sleep(Duration::from_millis(220));
    let now = installed(); if now.as_deref() != Some(VERSION) { return Err(format!("安装引擎已退出，但核对到的版本是 {}，请重试或查看安装诊断日志。", now.unwrap_or_else(|| "未知".into()))); }
    progress(app, 100, "done", "安装完成", "程序文件、快捷方式和卸载信息已更新。");
    if let Some(view) = PROGRESS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() { view.state = "complete".into(); }
    Ok(())
}
#[tauri::command]
fn reset_gate() { BUSY.store(false, Ordering::SeqCst); *PROGRESS.lock().unwrap_or_else(|e| e.into_inner()) = None; }
#[tauri::command]
fn launch_app() -> Result<(), String> {
    let exe = PathBuf::from(TARGET).join("WindowAnchor.exe");
    if !exe.is_file() { return Err("没有找到已安装的 WindowAnchor.exe。".into()); }
    Command::new(exe).current_dir(TARGET).spawn().map(|_| ()).map_err(|e| format!("无法启动 WindowAnchor：{e}"))
}
#[tauri::command]
fn open_folder() { let _ = Command::new("explorer.exe").arg(TARGET).spawn(); }
#[tauri::command]
fn close_setup(app: AppHandle) { app.exit(0); }
#[tauri::command]
fn show_window(app: AppHandle) { if let Some(w) = app.get_webview_window("setup") { let _ = w.show(); let _ = w.set_focus(); } }

fn main() {
    tauri::Builder::default().invoke_handler(tauri::generate_handler![probe, start_install, reset_gate, poll_progress, launch_app, open_folder, close_setup, show_window])
        .setup(|app| {
            let win = WebviewWindowBuilder::new(app, "setup", WebviewUrl::App("index.html".into())).title("WindowAnchor 安装").inner_size(640.0, 440.0).resizable(false).maximizable(false).minimizable(true).decorations(false).center().build()?;
            let _ = win.show();
            let _ = app.get_webview_window("setup").map(|w| w.set_focus());
            Ok(())
        }).run(tauri::generate_context!()).expect("failed to run WindowAnchor Setup");
}
