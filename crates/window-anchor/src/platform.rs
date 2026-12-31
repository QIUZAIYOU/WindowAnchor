use crate::model::{exe_key, Monitor, OpenProgram, Rect, RecordedPlacement, Rule, SavedWindow, TargetStatus, TargetWindowState, WindowState};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::{c_void, OsString};
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::ptr;
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::Devices::Display::*;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, BOOL, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, RECT};

use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DwmSetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromRect, MonitorFromWindow, HDC, HMONITOR,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MONITORINFOEXW,
};
use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Shell::ExtractIconExW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use winreg::enums::HKEY_LOCAL_MACHINE;
use winreg::RegKey;

pub fn enable_per_monitor_dpi_awareness() {
    // A manifest normally does this too. Calling it before any window exists also covers debug builds.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

/// Event hook callback only wakes the watcher. No enumeration or positioning happens on the hook thread.
pub struct EventSignal { signaled: Mutex<bool>, ready: Condvar }

impl EventSignal {
    pub fn wake(&self) {
        if let Ok(mut flag) = self.signaled.lock() { *flag = true; }
        self.ready.notify_all();
    }

    pub fn wait(&self, timeout: Duration) -> bool {
        let Ok(mut flag) = self.signaled.lock() else { return false };
        if !*flag {
            let Ok((guard, _)) = self.ready.wait_timeout(flag, timeout) else { return false };
            flag = guard;
        }
        let woke = *flag;
        *flag = false;
        woke
    }
}

static WINDOW_EVENT_SIGNAL: OnceLock<Arc<EventSignal>> = OnceLock::new();

pub fn window_event_signal() -> Arc<EventSignal> {
    WINDOW_EVENT_SIGNAL.get_or_init(|| Arc::new(EventSignal { signaled: Mutex::new(false), ready: Condvar::new() })).clone()
}

unsafe extern "system" fn on_window_event(_hook: *mut c_void, event: u32, hwnd: HWND, object: i32, child: i32, _thread: u32, _time: u32) {
    if hwnd.is_null() || object != 0 || child != 0 { return; }
    // Top-level window create/destroy/show/hide/cloak/uncloak. Other object events are ignored.
    if matches!(event, 0x8000 | 0x8001 | 0x8002 | 0x8003 | 0x8017 | 0x8018) {
        if let Some(signal) = WINDOW_EVENT_SIGNAL.get() { signal.wake(); }
    }
}

/// Registers an out-of-context hook on its own message-loop thread. If Windows refuses the hook, the
/// watcher still works through its timed reconciliation.
pub fn start_window_event_hook() -> bool {
    let (tx, rx) = mpsc::channel();
    let spawned = std::thread::Builder::new().name("window-events".into()).spawn(move || {
        let mut msg: MSG = unsafe { zeroed() };
        unsafe { PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_NOREMOVE) };
        let hook = unsafe {
            SetWinEventHook(0x8000, 0x8018, ptr::null_mut(), Some(on_window_event), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS)
        };
        if hook.is_null() { let _ = tx.send(false); return; }
        let _ = tx.send(true);
        loop {
            let result = unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) };
            if result <= 0 { break; }
            unsafe { TranslateMessage(&msg); DispatchMessageW(&msg); }
        }
        unsafe { UnhookWinEvent(hook) };
    });
    spawned.is_ok() && rx.recv_timeout(Duration::from_secs(1)).unwrap_or(false)
}

pub fn single_instance_mutex() -> Option<HANDLE> {
    let name: Vec<u16> = "Local\\WindowAnchor.SingleInstance\x00".encode_utf16().collect();
    let handle = unsafe { windows_sys::Win32::System::Threading::CreateMutexW(ptr::null(), 0, name.as_ptr()) };
    if handle.is_null() {
        return None;
    }
    let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if already {
        unsafe { CloseHandle(handle) };
        None
    } else {
        Some(handle)
    }
}

fn wide_string(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

fn rect_from(r: RECT) -> Rect {
    Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
}

struct LiveMonitor {
    info: Monitor,
    gdi_name: String,
}

fn active_paths() -> Vec<DISPLAYCONFIG_PATH_INFO> {
    unsafe {
        // Virtual displays (including virtual display drivers) reject the plain ONLY_ACTIVE query
        // on current Windows. Declaring that we understand virtual modes keeps enumeration valid.
        let flags = QDC_ONLY_ACTIVE_PATHS | QDC_VIRTUAL_MODE_AWARE;
        for _ in 0..4 {
            let mut path_count = 0u32;
            let mut mode_count = 0u32;
            if GetDisplayConfigBufferSizes(flags, &mut path_count, &mut mode_count) != 0 {
                return Vec::new();
            }
            let mut paths: Vec<DISPLAYCONFIG_PATH_INFO> = vec![zeroed(); path_count as usize];
            let mut modes: Vec<DISPLAYCONFIG_MODE_INFO> = vec![zeroed(); mode_count as usize];
            let result = QueryDisplayConfig(
                flags,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                // The topology-out pointer is optional; current Windows rejects a non-null value here.
                ptr::null_mut(),
            );
            if result == 0 {
                paths.truncate(path_count as usize);
                return paths;
            }
            // ERROR_INSUFFICIENT_BUFFER: topology changed between sizing and querying. Try again.
            if result != 122 {
                return Vec::new();
            }
        }
        Vec::new()
    }
}

fn source_name(path: &DISPLAYCONFIG_PATH_INFO) -> Option<String> {
    unsafe {
        let mut info: DISPLAYCONFIG_SOURCE_DEVICE_NAME = zeroed();
        info.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
        info.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
        info.header.adapterId = path.sourceInfo.adapterId;
        info.header.id = path.sourceInfo.id;
        if DisplayConfigGetDeviceInfo(&mut info.header) == 0 {
            Some(wide_string(&info.viewGdiDeviceName))
        } else {
            None
        }
    }
}

fn target_name(path: &DISPLAYCONFIG_PATH_INFO) -> Option<(String, String)> {
    unsafe {
        let mut info: DISPLAYCONFIG_TARGET_DEVICE_NAME = zeroed();
        info.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
        info.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
        info.header.adapterId = path.targetInfo.adapterId;
        info.header.id = path.targetInfo.id;
        if DisplayConfigGetDeviceInfo(&mut info.header) == 0 {
            Some((wide_string(&info.monitorFriendlyDeviceName), wide_string(&info.monitorDevicePath)))
        } else {
            None
        }
    }
}

fn dpi_for(hmonitor: HMONITOR) -> u32 {
    unsafe {
        let mut x = 0u32;
        let mut y = 0u32;
        if GetDpiForMonitor(hmonitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) >= 0 && x > 0 { x } else { 96 }
    }
}

unsafe extern "system" fn collect_monitor(hmonitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    let list = &mut *(data as *mut Vec<HMONITOR>);
    list.push(hmonitor);
    1
}

fn parse_edid(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 128 || bytes[..8] != [0, 255, 255, 255, 255, 255, 255, 0] {
        return None;
    }
    let raw_id = u16::from_be_bytes([bytes[8], bytes[9]]);
    let manufacturer: String = (0..3)
        .map(|i| (((raw_id >> (10 - i * 5)) & 0x1f) as u8 + b'A' - 1) as char)
        .collect();
    if !manufacturer.chars().all(|c| c.is_ascii_uppercase()) {
        return None;
    }
    let product = u16::from_le_bytes([bytes[10], bytes[11]]);
    let numeric_serial = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
    let mut serial = if numeric_serial != 0 && numeric_serial != 0x01010101 && numeric_serial != u32::MAX {
        Some(numeric_serial.to_string())
    } else {
        None
    };
    if serial.is_none() {
        for start in [54usize, 72, 90, 108] {
            let d = &bytes[start..start + 18];
            if d[..5] == [0, 0, 0, 0xff] {
                let value: String = d[5..]
                    .iter()
                    .take_while(|&&b| b != 0 && b != b'\n' && b != b'\r')
                    .map(|&b| b as char)
                    .collect();
                let value = value.trim();
                if !value.is_empty() && !value.chars().all(|c| c == '0' || c == ' ') {
                    serial = Some(value.chars().take(24).collect());
                    break;
                }
            }
        }
    }
    Some(format!("{manufacturer}:{product:04X}:{}", serial?))
}

/// EDID gives identical monitors a chance to keep their identity when they move to another port.
/// It is used only when it contains a non-placeholder serial; duplicates are discarded later.
fn edid_hardware_key(device_path: &str) -> Option<String> {
    let rest = device_path.strip_prefix(r"\\?\DISPLAY#")?;
    let mut parts = rest.split('#');
    let manufacturer = parts.next()?;
    let instance = parts.next()?;
    let key = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(format!(r"SYSTEM\CurrentControlSet\Enum\DISPLAY\{manufacturer}\{instance}\Device Parameters"))
        .ok()?;
    let value = key.get_raw_value("EDID").ok()?;
    parse_edid(&value.bytes)
}

fn enumerate_live() -> Vec<LiveMonitor> {
    let mut raw: Vec<HMONITOR> = Vec::new();
    unsafe {
        EnumDisplayMonitors(ptr::null_mut(), ptr::null(), Some(collect_monitor), &mut raw as *mut _ as LPARAM);
    }
    let paths = active_paths();
    let mut targets: HashMap<String, (String, String)> = HashMap::new();
    for path in &paths {
        if let (Some(source), Some(target)) = (source_name(path), target_name(path)) {
            targets.insert(source.to_lowercase(), target);
        }
    }
    let mut live = Vec::new();
    for (index, hmonitor) in raw.into_iter().enumerate() {
        let mut mi: MONITORINFOEXW = unsafe { zeroed() };
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let ok = unsafe { GetMonitorInfoW(hmonitor, &mut mi.monitorInfo as *mut MONITORINFO) };
        if ok == 0 {
            continue;
        }
        let gdi_name = wide_string(&mi.szDevice);
        let target = targets.get(&gdi_name.to_lowercase()).cloned();
        let device_path = target.as_ref().map(|t| t.1.clone()).unwrap_or_else(|| format!("gdi:{gdi_name}"));
        let label = target
            .as_ref()
            .map(|t| t.0.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("显示器 {}", index + 1));
        let rotation = paths
            .iter()
            .find(|p| source_name(p).map(|s| s.eq_ignore_ascii_case(&gdi_name)).unwrap_or(false))
            .map(|p| p.targetInfo.rotation)
            .unwrap_or(1);
        let info = Monitor {
            hardware_key: edid_hardware_key(&device_path),
            device_path,
            label,
            bounds: rect_from(mi.monitorInfo.rcMonitor),
            work: rect_from(mi.monitorInfo.rcWork),
            dpi: dpi_for(hmonitor),
            rotation,
            primary: mi.monitorInfo.dwFlags & MONITORINFOF_PRIMARY != 0,
        };
        live.push(LiveMonitor { info, gdi_name });
    }
    // A shared EDID serial cannot identify one particular display. Never guess between duplicates.
    let mut counts: HashMap<String, usize> = HashMap::new();
    for m in &live {
        if let Some(key) = &m.info.hardware_key {
            *counts.entry(key.clone()).or_default() += 1;
        }
    }
    for m in &mut live {
        if m.info.hardware_key.as_ref().map(|k| counts.get(k).copied().unwrap_or(0) > 1).unwrap_or(false) {
            m.info.hardware_key = None;
        }
    }
    live.sort_by_key(|m| (m.info.bounds.top, m.info.bounds.left));
    live
}

pub fn enumerate_monitors() -> Vec<Monitor> {
    enumerate_live().into_iter().map(|m| m.info).collect()
}

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

fn hwnd_of(value: isize) -> HWND {
    value as HWND
}

pub fn foreground_window() -> isize {
    unsafe { GetForegroundWindow() as isize }
}

pub fn pid_of_window(hwnd: isize) -> u32 {
    window_pid(hwnd_of(hwnd))
}

pub fn exe_path_of_pid(pid: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut buffer = vec![0u16; 32768];
        let mut len = buffer.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if ok == 0 || len == 0 {
            return None;
        }
        let raw = OsString::from_wide(&buffer[..len as usize]);
        let raw = raw.to_string_lossy().into_owned();
        let full = std::fs::canonicalize(&raw).map(|p| p.to_string_lossy().into_owned()).unwrap_or(raw);
        Some(exe_key(&full))
    }
}

pub fn exe_path_of_window(hwnd: isize) -> Option<String> {
    exe_path_of_pid(window_pid(hwnd_of(hwnd)))
}

fn process_name(entry: &PROCESSENTRY32W) -> String {
    let end = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
    String::from_utf16_lossy(&entry.szExeFile[..end])
}

/// Process-level liveness for saved rules. Only an exact executable-path match counts as running;
/// a same-named process elsewhere is ignored. A background or tray-only process still counts.
pub fn running_executables(exes: &[String]) -> Result<Vec<String>, String> {
    let wanted: HashSet<String> = exes.iter().map(|path| exe_key(path)).filter(|path| !path.is_empty()).collect();
    if wanted.is_empty() { return Ok(Vec::new()); }
    let wanted_names: HashSet<String> = wanted.iter().filter_map(|path| path.rsplit('\\').next()).map(str::to_lowercase).collect();
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE || snapshot.is_null() {
        return Err(format!("无法读取运行中的程序：{}", std::io::Error::last_os_error()));
    }
    let mut entry: PROCESSENTRY32W = unsafe { zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut found = BTreeSet::new();
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) };
    while more != 0 {
        if wanted_names.contains(&process_name(&entry).to_lowercase()) {
            if let Some(path) = exe_path_of_pid(entry.th32ProcessID) {
                let key = exe_key(&path);
                if wanted.contains(&key) { found.insert(key); }
            }
        }
        more = unsafe { Process32NextW(snapshot, &mut entry) };
    }
    unsafe { CloseHandle(snapshot); }
    Ok(found.into_iter().collect())
}

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    let hr = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, &mut cloaked as *mut _ as *mut c_void, size_of::<u32>() as u32) };
    hr >= 0 && cloaked != 0
}

/// Tauri's skip_taskbar only removes the taskbar tab; it does not set WS_EX_TOOLWINDOW.
/// A topmost, non-resizable panel that covers only a small part of its work area is an auxiliary
/// window (update toast, widget, overlay), not a program's main window. Keeping both size bounds
/// and the resize-frame check leaves normal always-on-top application windows eligible.
fn is_auxiliary_panel(h: HWND, r: RECT, style: u32, ex_style: u32) -> bool {
    if ex_style & WS_EX_TOPMOST == 0 || style & WS_THICKFRAME != 0 { return false; }
    unsafe {
        let monitor = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 { return false; }
        let work_w = (info.rcWork.right - info.rcWork.left) as i64;
        let work_h = (info.rcWork.bottom - info.rcWork.top) as i64;
        let width = (r.right - r.left) as i64;
        let height = (r.bottom - r.top) as i64;
        work_w > 0 && work_h > 0 && width * 5 <= work_w * 3 && height * 5 <= work_h * 2
    }
}

fn is_main_window(h: HWND, include_minimized: bool) -> bool {
    unsafe {
        if IsWindow(h) == 0 {
            return false;
        }
        if include_minimized {
            // A minimized window is still an open program. It must not look like a newly launched one
            // when the user restores it.
            if IsWindowVisible(h) == 0 && IsIconic(h) == 0 { return false; }
        } else if IsWindowVisible(h) == 0 || IsIconic(h) != 0 {
            return false;
        }
        if !GetWindow(h, GW_OWNER).is_null() || GetAncestor(h, GA_ROOT) != h { return false; }
        let style = GetWindowLongPtrW(h, GWL_STYLE) as u32;
        let ex_style = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        if ex_style & WS_EX_TOOLWINDOW != 0 || h == GetShellWindow() { return false; }
        let mut r: RECT = zeroed();
        if GetWindowRect(h, &mut r) == 0 || r.right <= r.left || r.bottom <= r.top { return false; }
        if is_auxiliary_panel(h, r, style, ex_style) { return false; }
        !is_cloaked(h)
    }
}

/// A window a user can capture or restore. Minimized windows are deliberately not capturable.
pub fn is_app_window(hwnd: isize) -> bool { is_main_window(hwnd_of(hwnd), false) }

/// A window that represents an open program. Minimized windows are included, but still visible
/// splash/helper windows with an owner or the tool-window style are not.
pub fn is_open_app_window(hwnd: isize) -> bool {
    hwnd != 0 && window_pid(hwnd_of(hwnd)) != std::process::id() && is_main_window(hwnd_of(hwnd), true)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WindowInstance { pub hwnd: isize, pub pid: u32 }

/// Identity includes the owning process so a recycled numeric HWND cannot masquerade as an old window.
pub fn same_window_alive(window: &WindowInstance) -> bool {
    let h = hwnd_of(window.hwnd);
    unsafe { IsWindow(h) != 0 && window_pid(h) == window.pid }
}

unsafe extern "system" fn collect_top_level(hwnd: HWND, data: LPARAM) -> BOOL {
    let list = &mut *(data as *mut Vec<WindowInstance>);
    let pid = window_pid(hwnd);
    if pid != 0 { list.push(WindowInstance { hwnd: hwnd as isize, pid }); }
    1
}

/// All top-level HWNDs, including hidden helpers. Used only to recognise windows that already existed
/// when a baseline was taken; hidden helpers never enter the open-program session.
pub fn top_level_windows() -> Vec<WindowInstance> {
    let mut list = Vec::new();
    unsafe { EnumWindows(Some(collect_top_level), &mut list as *mut _ as LPARAM) };
    list
}

unsafe extern "system" fn collect_open_app(hwnd: HWND, data: LPARAM) -> BOOL {
    let value = hwnd as isize;
    if is_open_app_window(value) {
        let list = &mut *(data as *mut Vec<WindowInstance>);
        list.push(WindowInstance { hwnd: value, pid: window_pid(hwnd) });
    }
    1
}

/// Visible (including minimized) main windows of other programs, in Z order.
pub fn open_app_windows() -> Vec<WindowInstance> {
    let mut list = Vec::new();
    unsafe { EnumWindows(Some(collect_open_app), &mut list as *mut _ as LPARAM) };
    list
}

pub fn window_rect(hwnd: isize) -> Option<Rect> {
    let mut r: RECT = unsafe { zeroed() };
    if unsafe { GetWindowRect(hwnd_of(hwnd), &mut r) } == 0 { return None; }
    Some(rect_from(r))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OverlayGeometry {
    pub visible: Rect,
    pub work: Rect,
    pub dpi: u32,
}

/// Visible target bounds, work area and effective monitor DPI, all in physical pixels.
/// GetDpiForWindow reports 96 for DPI-unaware targets, which is not the scale WebView2 uses.
pub fn capture_overlay_geometry(hwnd: isize) -> Option<OverlayGeometry> {
    let h = hwnd_of(hwnd);
    let visible = visible_frame(hwnd)?;
    unsafe {
        let monitor = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let mut info: MONITORINFO = zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(monitor, &mut info) == 0 { return None; }
        let mut dpi_x = 0u32; let mut dpi_y = 0u32;
        let dpi = if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) == 0 && dpi_x > 0 { dpi_x } else { GetDpiForWindow(h) };
        Some(OverlayGeometry { visible, work: rect_from(info.rcWork), dpi: if dpi == 0 { 96 } else { dpi } })
    }
}

/// The floating prompt is a topmost tool window that must never become the active target.
pub fn prepare_capture_overlay(hwnd: isize) {
    unsafe {
        let h = hwnd_of(hwnd);
        let style = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        SetWindowLongPtrW(h, GWL_EXSTYLE, (style | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize);
    }
}

pub fn show_capture_overlay(hwnd: isize, x: i32, y: i32, width: i32, height: i32) -> bool {
    unsafe {
        SetWindowPos(hwnd_of(hwnd), HWND_TOPMOST, x, y, width, height, SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER) != 0
    }
}

/// Effective DPI of the window's current monitor, 96 when Windows reports no value.
pub fn window_dpi(hwnd: isize) -> u32 {
    let dpi = unsafe { GetDpiForWindow(hwnd_of(hwnd)) };
    if dpi == 0 { 96 } else { dpi }
}

/// Width and height of the window's client area, excluding its frame.
pub fn client_size(hwnd: isize) -> Option<(i32, i32)> {
    let mut r: RECT = unsafe { zeroed() };
    if unsafe { GetClientRect(hwnd_of(hwnd), &mut r) } == 0 { return None; }
    let width = r.right - r.left;
    let height = r.bottom - r.top;
    (width > 0 && height > 0).then_some((width, height))
}

/// Screen position of the window's client area origin, in physical pixels.
pub fn client_origin(hwnd: isize) -> Option<(i32, i32)> {
    let mut point = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
    if unsafe { windows_sys::Win32::Graphics::Gdi::ClientToScreen(hwnd_of(hwnd), &mut point) } == 0 { return None; }
    Some((point.x, point.y))
}

unsafe extern "system" fn collect_renderer_child(hwnd: HWND, data: LPARAM) -> BOOL {
    let found = &mut *(data as *mut Option<isize>);
    if found.is_some() { return 0; }
    let mut class = [0u16; 64];
    let len = unsafe { GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) };
    if len > 0 && wide_string(&class[..len as usize]) == "Chrome_RenderWidgetHostHWND" {
        *found = Some(hwnd as isize);
        return 0;
    }
    1
}

/// The Chromium renderer widget inside a mini-program window. UI Automation rooted here sees only
/// page content; the native frame buttons (menu, minimize, close) are intentionally excluded.
pub fn web_content_child(hwnd: isize) -> Option<isize> {
    let mut found: Option<isize> = None;
    unsafe { EnumChildWindows(hwnd_of(hwnd), Some(collect_renderer_child), &mut found as *mut _ as LPARAM) };
    found
}

/// Post one left click to a client-area point. The window is never activated and the real cursor
/// is never moved, so a background mini program can be clicked while the user keeps working.
/// Coordinates are physical client pixels, the same space `GetClientRect` reports.
pub fn post_click_client(hwnd: isize, x: i32, y: i32) -> bool {
    const MK_LBUTTON: usize = 0x0001;
    let h = hwnd_of(hwnd);
    let lparam = (((y as isize) & 0xffff) << 16) | ((x as isize) & 0xffff);
    unsafe {
        SendMessageW(h, WM_MOUSEMOVE, 0, lparam);
        PostMessageW(h, WM_LBUTTONDOWN, MK_LBUTTON, lparam);
        PostMessageW(h, WM_LBUTTONUP, 0, lparam) != 0
    }
}

pub fn hide_capture_overlay(hwnd: isize) {
    if hwnd != 0 {
        unsafe { ShowWindow(hwnd_of(hwnd), SW_HIDE); }
    }
}

/// Invisible resize borders included by GetWindowRect but not painted by DWM.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct FrameInsets { left: i32, top: i32, right: i32, bottom: i32 }

#[derive(Clone, Copy)]
struct CachedInsets { pid: u32, dpi: u32, value: FrameInsets }

static NORMAL_INSETS: OnceLock<Mutex<HashMap<isize, CachedInsets>>> = OnceLock::new();

fn extended_frame_bounds(hwnd: isize) -> Option<Rect> {
    let mut r: RECT = unsafe { zeroed() };
    let hr = unsafe { DwmGetWindowAttribute(hwnd_of(hwnd), DWMWA_EXTENDED_FRAME_BOUNDS as u32, &mut r as *mut _ as *mut c_void, size_of::<RECT>() as u32) };
    if hr != 0 { return None; }
    let rect = rect_from(r);
    (rect.width() > 0 && rect.height() > 0).then_some(rect)
}

/// The frame the user actually sees. Only valid for a visible, non-minimized window.
fn visible_frame(hwnd: isize) -> Option<Rect> {
    if unsafe { IsWindow(hwnd_of(hwnd)) } == 0 || is_minimized(hwnd) { return None; }
    extended_frame_bounds(hwnd).or_else(|| window_rect(hwnd))
}

fn insets_between(outer: Rect, visible: Rect) -> Option<FrameInsets> {
    let value = FrameInsets { left: visible.left - outer.left, top: visible.top - outer.top, right: outer.right - visible.right, bottom: outer.bottom - visible.bottom };
    (value.left >= 0 && value.top >= 0 && value.right >= 0 && value.bottom >= 0 && visible.width() <= outer.width() && visible.height() <= outer.height()).then_some(value)
}

fn remember_insets(hwnd: isize, value: FrameInsets) {
    let dpi = unsafe { GetDpiForWindow(hwnd_of(hwnd)) };
    if let Ok(mut cache) = NORMAL_INSETS.get_or_init(|| Mutex::new(HashMap::new())).lock() {
        // Destroyed handles stay in this process-lifetime cache only until the next measurement.
        cache.retain(|&cached_hwnd, _| unsafe { IsWindow(hwnd_of(cached_hwnd)) } != 0);
        cache.insert(hwnd, CachedInsets { pid: pid_of_window(hwnd), dpi, value });
    }
}

#[cfg(test)]
fn forget_insets(hwnd: isize) {
    if let Some(cache) = NORMAL_INSETS.get() { if let Ok(mut cache) = cache.lock() { cache.remove(&hwnd); } }
}

fn cached_insets(hwnd: isize) -> Option<FrameInsets> {
    let cache = NORMAL_INSETS.get_or_init(|| Mutex::new(HashMap::new())).lock().ok()?;
    let entry = cache.get(&hwnd)?;
    let dpi = unsafe { GetDpiForWindow(hwnd_of(hwnd)) };
    (entry.pid == pid_of_window(hwnd) && entry.dpi == dpi).then_some(entry.value)
}

/// Measure only while the window is in its ordinary visible state. No window state is changed here.
fn normal_frame_insets(hwnd: isize) -> Option<FrameInsets> {
    if is_minimized(hwnd) || unsafe { IsZoomed(hwnd_of(hwnd)) } != 0 { return None; }
    let outer = window_rect(hwnd)?;
    let visible = extended_frame_bounds(hwnd)?;
    let value = insets_between(outer, visible)?;
    remember_insets(hwnd, value);
    Some(value)
}

fn outer_for_visible(visible: Rect, insets: FrameInsets) -> Rect {
    Rect { left: visible.left - insets.left, top: visible.top - insets.top, right: visible.right + insets.right, bottom: visible.bottom + insets.bottom }
}

fn visible_for_outer(outer: Rect, insets: FrameInsets) -> Rect {
    Rect { left: outer.left + insets.left, top: outer.top + insets.top, right: outer.right - insets.right, bottom: outer.bottom - insets.bottom }
}

fn frames_close(a: Rect, b: Rect) -> bool {
    fn close(x: i32, y: i32) -> bool { (x - y).abs() <= 1 }
    close(a.left, b.left) && close(a.top, b.top) && close(a.right, b.right) && close(a.bottom, b.bottom)
}

#[cfg(test)]
pub fn is_zoomed(hwnd: isize) -> bool {
    unsafe { IsZoomed(hwnd_of(hwnd)) != 0 }
}

pub fn window_alive(hwnd: isize) -> bool {
    unsafe { IsWindow(hwnd_of(hwnd)) != 0 }
}

pub fn is_minimized(hwnd: isize) -> bool {
    unsafe { IsIconic(hwnd_of(hwnd)) != 0 }
}

fn normal_placement(hwnd: isize) -> Option<(SavedWindow, WindowState, RECT)> {
    let h = hwnd_of(hwnd);
    let mut wp: WINDOWPLACEMENT = unsafe { zeroed() };
    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
    if unsafe { GetWindowPlacement(h, &mut wp) } == 0 {
        return None;
    }
    let state = if unsafe { IsZoomed(h) } != 0 { WindowState::Maximized } else { WindowState::Normal };
    let rect = if state == WindowState::Normal {
        let _ = normal_frame_insets(hwnd);
        visible_frame(hwnd)?
    } else {
        visible_for_outer(rect_from(wp.rcNormalPosition), cached_insets(hwnd).unwrap_or_default())
    };
    Some((SavedWindow { x: 0, y: 0, w: rect.width(), h: rect.height() }, state, RECT { left: rect.left, top: rect.top, right: rect.right, bottom: rect.bottom }))
}

fn unsupported_capture_exe(exe: &str) -> Option<&'static str> {
    const HOSTS: [&str; 10] = [
        "applicationframehost.exe", "shellexperiencehost.exe", "startmenuexperiencehost.exe",
        "searchhost.exe", "searchapp.exe", "lockapp.exe", "textinputhost.exe", "systemsettings.exe",
        "shellhost.exe", "monotificationux.exe",
    ];
    let name = exe.rsplit('\\').next().unwrap_or(exe);
    if HOSTS.contains(&name) {
        Some("这是由系统宿主代持的窗口或系统界面，不能记录为普通应用")
    } else {
        None
    }
}

/// The eframe settings window belonging to this process. The tray uses a native window too, so
/// match the title rather than just taking the first top-level window of the process.
pub fn own_main_window() -> isize {
    let wanted = "窗口归位";
    let mut found = 0isize;
    unsafe extern "system" fn find(hwnd: HWND, data: LPARAM) -> BOOL {
        let result = &mut *(data as *mut (u32, &str, isize));
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != result.0 {
            return 1;
        }
        let len = GetWindowTextLengthW(hwnd);
        if len > 0 {
            let mut buffer = vec![0u16; len as usize + 1];
            let copied = GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
            if copied > 0 && wide_string(&buffer[..copied as usize]) == result.1 {
                result.2 = hwnd as isize;
                return 0;
            }
        }
        1
    }
    let mut context = (std::process::id(), wanted, found);
    unsafe { EnumWindows(Some(find), &mut context as *mut _ as LPARAM) };
    found = context.2;
    found
}

/// Loads the executable's embedded icon and sets both big and small window icons. CPUI/winit
/// leaves ICON_BIG unset here, which makes the taskbar fall back to the generic document icon.
pub fn apply_main_window_icon() -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let exe_w: Vec<u16> = exe.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut found: isize = 0;
    unsafe extern "system" fn find(hwnd: HWND, data: LPARAM) -> BOOL {
        let out = &mut *(data as *mut isize);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != std::process::id() { return 1; }
        let len = GetWindowTextLengthW(hwnd);
        if len > 0 {
            let mut buffer = vec![0u16; len as usize + 1];
            let copied = GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
            if copied > 0 && wide_string(&buffer[..copied as usize]) == "WindowAnchor" {
                *out = hwnd as isize;
                return 0;
            }
        }
        1
    }
    unsafe { EnumWindows(Some(find), &mut found as *mut _ as LPARAM) };
    if found == 0 { return false; }
    let mut large: HICON = ptr::null_mut();
    let mut small: HICON = ptr::null_mut();
    let count = unsafe { ExtractIconExW(exe_w.as_ptr(), 0, &mut large, &mut small, 1) };
    if count == 0 { return false; }
    let hwnd = found as HWND;
    unsafe {
        if !large.is_null() { SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, large as isize); }
        if !small.is_null() { SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, small as isize); }
    }
    true
}

/// winit stops delivering repaint requests while its viewport is hidden. Show the native window
/// from the calling thread first; the queued egui commands are then processed on a real repaint.
pub fn show_window_in_front(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    let h = hwnd_of(hwnd);
    unsafe {
        if IsWindow(h) != 0 {
            ShowWindow(h, SW_SHOW);
            SetForegroundWindow(h);
        }
    }
}

/// ViewportBuilder::with_visible(false) is not honoured by every winit backend, so autostart
/// hides the already-created native window explicitly.
pub fn hide_window(hwnd: isize) {
    if hwnd != 0 {
        unsafe { ShowWindow(hwnd_of(hwnd), SW_HIDE) };
    }
}

/// Read-only probe used to decide whether the active window can receive the floating record button.
pub fn probe_capture_target(hwnd: isize) -> Option<Rule> {
    if hwnd == 0 || pid_of_window(hwnd) == std::process::id() { return None; }
    capture_window(hwnd_of(hwnd)).ok()
}

/// Capture the exact window selected while the guide was active, never a replacement foreground.
pub fn capture_selected(window: &WindowInstance) -> Result<Rule, String> {
    if window.pid == std::process::id() {
        return Err("记录到的是本工具，请重新选择目标窗口".into());
    }
    if !same_window_alive(window) {
        return Err("目标窗口已经关闭，请重新选择".into());
    }
    capture_window(hwnd_of(window.hwnd))
}

fn capture_window(hwnd: HWND) -> Result<Rule, String> {
    let value = hwnd as isize;
    if !is_app_window(value) {
        return Err("这个窗口不是可记录的普通应用主窗口，请等它显示完成再试".into());
    }
    let pid = window_pid(hwnd);
    let exe = exe_path_of_pid(pid).ok_or_else(|| "读不到这个应用的路径，它可能以更高权限运行".to_string())?;
    if let Some(reason) = unsupported_capture_exe(&exe) {
        return Err(reason.into());
    }
    if is_minimized(value) {
        return Err("这个窗口处于最小化状态，请先还原再记录".into());
    }
    let (mut window, state, normal) = normal_placement(value).ok_or_else(|| "读不到窗口的摆放状态".to_string())?;
    if window.w <= 0 || window.h <= 0 {
        return Err("窗口没有有效的尺寸".into());
    }
    let live = enumerate_live();
    let gdi = unsafe {
        let hmon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFOEXW = zeroed();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmon, &mut mi.monitorInfo as *mut MONITORINFO) == 0 {
            return Err("找不到窗口所在的显示器".into());
        }
        wide_string(&mi.szDevice)
    };
    let m = live.into_iter().find(|m| m.gdi_name.eq_ignore_ascii_case(&gdi)).ok_or_else(|| "找不到窗口所在的显示器".to_string())?;
    if state == WindowState::Normal {
        let n = rect_from(normal);
        if n.left <= m.info.bounds.left && n.top <= m.info.bounds.top && n.right >= m.info.bounds.right && n.bottom >= m.info.bounds.bottom {
            return Err("全屏或无边框全屏窗口不记录".into());
        }
    }
    window.x = normal.left - m.info.work.left;
    window.y = normal.top - m.info.work.top;
    let placement = RecordedPlacement { monitor: m.info.key(), layout: m.info.layout(), window, state };
    Ok(Rule {
        exe: exe.clone(),
        name: crate::program::display_name(&exe),
        enabled: true,
        monitor: placement.monitor.clone(),
        layout: placement.layout.clone(),
        window,
        state,
        bottom_margin: None,
        arrange: None,
        skip_ads: false,
        recorded: Some(placement),
        recorded_at_ms: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
    })
}

fn normalised_draft(m: &Monitor, raw: Rect, state: WindowState, iconic: bool) -> SavedWindow {
    let max_w = m.work.width().max(1);
    let max_h = m.work.height().max(1);
    let valid_w = raw.width() > 0;
    let valid_h = raw.height() > 0;
    let w = if valid_w { raw.width().min(max_w) } else { (max_w * 3 / 4).max(1) };
    let h = if valid_h { raw.height().min(max_h) } else { (max_h * 3 / 4).max(1) };
    // A maximized window's restore rectangle can belong to another display. Only reuse it when its
    // left/top edge is on the chosen work area; otherwise start with a centred fallback.
    let raw_x = raw.left - m.work.left;
    let raw_y = raw.top - m.work.top;
    let x = if state == WindowState::Normal && !iconic || (valid_w && raw_x >= 0 && raw_x + w <= max_w) {
        raw_x.clamp(0, max_w - w)
    } else { (max_w - w) / 2 };
    let y = if state == WindowState::Normal && !iconic || (valid_h && raw_y >= 0 && raw_y + h <= max_h) {
        raw_y.clamp(0, max_h - h)
    } else { (max_h - h) / 2 };
    SavedWindow { x, y, w, h }
}

fn open_program_from_window(value: isize) -> Option<OpenProgram> {
    if !is_open_app_window(value) { return None; }
    let h = hwnd_of(value);
    let exe = exe_path_of_pid(window_pid(h))?;
    if unsupported_capture_exe(&exe).is_some() { return None; }
    let mut wp: WINDOWPLACEMENT = unsafe { zeroed() };
    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
    if unsafe { GetWindowPlacement(h, &mut wp) } == 0 { return None; }
    let iconic = is_minimized(value);
    let state = if !iconic && unsafe { IsZoomed(h) } != 0 || iconic && wp.flags & WPF_RESTORETOMAXIMIZED != 0 {
        WindowState::Maximized
    } else { WindowState::Normal };
    let gdi = unsafe {
        let hmon = if iconic { MonitorFromRect(&wp.rcNormalPosition, MONITOR_DEFAULTTONEAREST) } else { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) };
        let mut mi: MONITORINFOEXW = zeroed();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmon, &mut mi.monitorInfo as *mut MONITORINFO) == 0 { return None; }
        wide_string(&mi.szDevice)
    };
    let live = enumerate_live();
    let m = live.into_iter().find(|m| m.gdi_name.eq_ignore_ascii_case(&gdi))?;
    let raw = if !iconic && state == WindowState::Normal {
        let _ = normal_frame_insets(value);
        visible_frame(value).unwrap_or_else(|| rect_from(wp.rcNormalPosition))
    } else { visible_for_outer(rect_from(wp.rcNormalPosition), cached_insets(value).unwrap_or_default()) };
    let window = normalised_draft(&m.info, raw, state, iconic);
    Some(OpenProgram { exe: exe.clone(), name: crate::program::display_name(&exe), arrange_supported: crate::program::category(&exe).is_some(), monitor: m.info.key(), layout: m.info.layout(), window, state, minimized: iconic })
}

/// Choose among currently open main windows without touching them. One row per executable; a normal
/// visible window is preferred to a minimized one when both are open.
pub fn list_open_programs() -> Vec<OpenProgram> {
    let mut programs: Vec<OpenProgram> = Vec::new();
    let mut by_exe: HashMap<String, usize> = HashMap::new();
    for item in open_app_windows() {
        let Some(found) = open_program_from_window(item.hwnd) else { continue };
        if let Some(&index) = by_exe.get(&found.exe) {
            if programs[index].minimized && !found.minimized { programs[index] = found; }
        } else {
            by_exe.insert(found.exe.clone(), programs.len());
            programs.push(found);
        }
    }
    programs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.exe.cmp(&b.exe)));
    programs
}

/// Resolve the monitor and effective geometry of one window without writing anything. A maximized
/// window occupies its monitor's work area; a minimized one reports the normal rectangle Windows
/// will restore to, plus whether that restore would be maximized.
fn target_status_from_window(value: isize) -> Option<TargetStatus> {
    let h = hwnd_of(value);
    let mut wp: WINDOWPLACEMENT = unsafe { zeroed() };
    wp.length = size_of::<WINDOWPLACEMENT>() as u32;
    if unsafe { GetWindowPlacement(h, &mut wp) } == 0 { return None; }
    let iconic = unsafe { IsIconic(h) } != 0;
    let zoomed = !iconic && unsafe { IsZoomed(h) } != 0;
    let state = if iconic { TargetWindowState::Minimized } else if zoomed { TargetWindowState::Maximized } else { TargetWindowState::Normal };
    let gdi = unsafe {
        let hmon = if iconic { MonitorFromRect(&wp.rcNormalPosition, MONITOR_DEFAULTTONEAREST) } else { MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) };
        let mut mi: MONITORINFOEXW = zeroed();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmon, &mut mi.monitorInfo as *mut MONITORINFO) == 0 { return None; }
        wide_string(&mi.szDevice)
    };
    let m = enumerate_live().into_iter().find(|m| m.gdi_name.eq_ignore_ascii_case(&gdi))?;
    let (x, y, w, h, restore_maximized) = match state {
        TargetWindowState::Minimized => {
            let raw = visible_for_outer(rect_from(wp.rcNormalPosition), cached_insets(value).unwrap_or_default());
            (raw.left - m.info.work.left, raw.top - m.info.work.top, raw.width(), raw.height(), wp.flags & WPF_RESTORETOMAXIMIZED != 0)
        }
        TargetWindowState::Maximized => (0, 0, m.info.work.width(), m.info.work.height(), false),
        TargetWindowState::Normal => {
            let _ = normal_frame_insets(value);
            let raw = visible_frame(value)?;
            (raw.left - m.info.work.left, raw.top - m.info.work.top, raw.width(), raw.height(), false)
        }
    };
    Some(TargetStatus { state, monitor: m.info.label, x, y, w, h, restore_maximized, windows: 0 })
}

#[cfg(test)]
pub fn target_status_from_window_for_test(value: isize) -> Option<TargetStatus> { target_status_from_window(value) }

/// Read-only snapshot of the same representative main window that an explicit Apply would choose:
/// a visible foreground target first, then the topmost visible target, then the topmost minimized one.
fn representative_target(exe: &str) -> Option<(isize, u32)> {
    let wanted = exe_key(exe);
    let foreground = foreground_window();
    let mut visible = None; let mut foreground_visible = None; let mut minimized = None; let mut windows = 0u32;
    for id in open_app_windows() {
        let Some(path) = exe_path_of_pid(id.pid) else { continue };
        if exe_key(&path) != wanted { continue; }
        windows += 1;
        if is_minimized(id.hwnd) {
            if minimized.is_none() { minimized = Some(id); }
        } else if is_app_window(id.hwnd) {
            if visible.is_none() { visible = Some(id); }
            if id.hwnd == foreground { foreground_visible = Some(id); }
        }
    }
    foreground_visible.or(visible).or(minimized).map(|id| (id.hwnd, windows))
}

/// Read-only snapshot of the same representative main window that an explicit Apply would choose:
/// a visible foreground target first, then the topmost visible target, then the topmost minimized one.
pub fn target_status(exe: &str) -> Option<TargetStatus> {
    let (hwnd, windows) = representative_target(exe)?;
    let mut status = target_status_from_window(hwnd)?;
    status.windows = windows;
    Some(status)
}

/// The selected live target expressed as the same fields shown in its status strip, without
/// moving or restoring it. A currently maximized window saves Maximized with the displayed work
/// area; a minimized window saves its displayed restore rectangle and whether restoring yields Maximized.
pub fn current_target_program(exe: &str) -> Option<OpenProgram> {
    let (hwnd, _) = representative_target(exe)?;
    let mut program = open_program_from_window(hwnd)?;
    let status = target_status_from_window(hwnd)?;
    if status.state == TargetWindowState::Maximized {
        program.state = WindowState::Maximized;
        program.minimized = false;
        program.window = SavedWindow { x: status.x, y: status.y, w: status.w, h: status.h };
    }
    Some(program)
}
fn monitor_matches(hwnd: HWND, target: &Monitor) -> bool {
    let hmon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if hmon.is_null() {
        return false;
    }
    let mut mi: MONITORINFO = unsafe { zeroed() };
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if unsafe { GetMonitorInfoW(hmon, &mut mi) } == 0 {
        return false;
    }
    rect_from(mi.rcMonitor) == target.bounds
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyOutcome { Unchanged, Changed }

fn rect_covers(r: Rect, area: Rect) -> bool {
    r.left <= area.left + 1 && r.top <= area.top + 1 && r.right >= area.right - 1 && r.bottom >= area.bottom - 1
}
/// Temporarily renders a cold-cache target transparent so its ordinary frame can be measured without
/// flashing an intermediate rectangle. The original extended style and DWM transitions are restored
/// on every exit, including errors.
struct TransparentFrameGuard {
    hwnd: isize,
    original_ex: isize,
    layered: bool,
    original_key: u32,
    original_alpha: u8,
    original_layer_flags: u32,
    original_transitions: Option<i32>,
}

impl Drop for TransparentFrameGuard {
    fn drop(&mut self) {
        let h = hwnd_of(self.hwnd);
        unsafe {
            if self.layered {
                SetLayeredWindowAttributes(h, self.original_key, self.original_alpha, self.original_layer_flags);
            } else {
                SetWindowLongPtrW(h, GWL_EXSTYLE, self.original_ex);
                SetWindowPos(h, ptr::null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            }
            if let Some(value) = self.original_transitions {
                DwmSetWindowAttribute(h, 3, &value as *const i32 as *const c_void, size_of::<i32>() as u32);
            }
        }
    }
}

fn transparent_frame_guard(hwnd: isize) -> Option<TransparentFrameGuard> {
    let h = hwnd_of(hwnd);
    unsafe {
        let original_ex = GetWindowLongPtrW(h, GWL_EXSTYLE);
        let layered = original_ex & WS_EX_LAYERED as isize != 0;
        let mut key = 0u32;
        let mut alpha = 0u8;
        let mut flags = 0u32;
        if layered && GetLayeredWindowAttributes(h, &mut key, &mut alpha, &mut flags) == 0 { return None; }
        if !layered {
            SetWindowLongPtrW(h, GWL_EXSTYLE, original_ex | WS_EX_LAYERED as isize);
            if GetWindowLongPtrW(h, GWL_EXSTYLE) & WS_EX_LAYERED as isize == 0 { return None; }
        }
        if SetLayeredWindowAttributes(h, 0, 0, LWA_ALPHA) == 0 {
            if !layered {
                SetWindowLongPtrW(h, GWL_EXSTYLE, original_ex);
                SetWindowPos(h, ptr::null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            }
            return None;
        }
        let mut transitions = 0i32;
        let size = size_of::<i32>() as u32;
        let readable = DwmGetWindowAttribute(h, 3, &mut transitions as *mut i32 as *mut c_void, size) == 0;
        let forced = 1i32;
        let disabled = DwmSetWindowAttribute(h, 3, &forced as *const i32 as *const c_void, size) == 0;
        Some(TransparentFrameGuard {
            hwnd,
            original_ex,
            layered,
            original_key: key,
            original_alpha: alpha,
            original_layer_flags: flags,
            original_transitions: disabled.then_some(if readable { transitions } else { 0 }),
        })
    }
}

/// Windows may round a minimized WINDOWPLACEMENT's restore rectangle by a pixel or two at some
/// DPI scales. Search only nearby equivalent rectangles and keep the canonical value Windows
/// actually stores. This remains invisible: every candidate uses the minimized show command.
fn settle_minimized_placement(hwnd: isize, base: &WINDOWPLACEMENT, target: RECT) -> Option<()> {
    let h = hwnd_of(hwnd);
    let mut candidates: Vec<(i32, i32, i32, i32)> = Vec::new();
    for l in -2..=2 { for t in -2..=2 { for r in -2..=2 { for b in -2..=2 { candidates.push((l, t, r, b)); } } } }
    candidates.sort_by_key(|&(l, t, r, b)| l.abs() + t.abs() + r.abs() + b.abs());
    let mut stored: WINDOWPLACEMENT = unsafe { zeroed() };
    stored.length = size_of::<WINDOWPLACEMENT>() as u32;
    for (l, t, r, b) in candidates {
        let mut requested = *base;
        requested.rcNormalPosition = RECT { left: target.left + l, top: target.top + t, right: target.right + r, bottom: target.bottom + b };
        if unsafe { SetWindowPlacement(h, &requested) } == 0 { continue; }
        if unsafe { GetWindowPlacement(h, &mut stored) } == 0 || unsafe { IsIconic(h) } == 0 { return None; }
        if frames_close(rect_from(stored.rcNormalPosition), rect_from(target)) { return Some(()); }
    }
    None
}

/// Put an ordinary or maximized window at the requested visible-frame rectangle. A minimized target
/// stays minimized: its restore placement and restore-to-maximized flag are updated in place. A cold
/// target is measured transparent rather than restored to an obsolete visible position first.
fn apply_placement_with(hwnd: isize, placement: &crate::model::Placement, allow_restore: bool) -> Result<ApplyOutcome, String> {
    let h = hwnd_of(hwnd);
    unsafe {
        if IsWindow(h) == 0 { return Err("窗口已经不在了".into()); }
        if IsWindowVisible(h) == 0 || is_cloaked(h) { return Ok(ApplyOutcome::Unchanged); }
        let iconic = IsIconic(h) != 0;
        if iconic && !allow_restore { return Ok(ApplyOutcome::Unchanged); }
        if !iconic && placement_matches(hwnd, placement) { return Ok(ApplyOutcome::Unchanged); }
        let mut original: WINDOWPLACEMENT = zeroed();
        original.length = size_of::<WINDOWPLACEMENT>() as u32;
        if GetWindowPlacement(h, &mut original) == 0 { return Err("读不到窗口状态，无法设置位置".into()); }
        let originally_zoomed = !iconic && IsZoomed(h) != 0;
        let originally_restores_maximized = original.flags & WPF_RESTORETOMAXIMIZED != 0;

        // Minimized windows never need to leave the minimized state. With a measured frame this is
        // one invisible placement write; without one, measure transparently and return to minimized.
        if iconic {
            let mut guard = None;
            let insets = if let Some(value) = cached_insets(hwnd) {
                value
            } else {
                let Some(frame_guard) = transparent_frame_guard(hwnd) else {
                    return Err("这扇窗口暂时无法在不可见的情况下量出外框，未调整位置。让它先以普通窗口显示一次，之后就能直接应用".into());
                };
                guard = Some(frame_guard);
                if let Err(reason) = normalize_for_measurement(hwnd) {
                    let _ = SetWindowPlacement(h, &original);
                    drop(guard);
                    return Err(reason);
                }
                normal_frame_insets(hwnd).unwrap_or_default()
            };
            let target_outer = outer_for_visible(placement.normal, insets);
            let unchanged = originally_restores_maximized == placement.maximized
                && frames_close(rect_from(original.rcNormalPosition), target_outer);
            if unchanged && guard.is_none() { return Ok(ApplyOutcome::Unchanged); }
            let mut final_wp = original;
            final_wp.rcNormalPosition = RECT { left: target_outer.left, top: target_outer.top, right: target_outer.right, bottom: target_outer.bottom };
            final_wp.showCmd = SW_SHOWMINIMIZED as u32;
            if placement.maximized { final_wp.flags |= WPF_RESTORETOMAXIMIZED; } else { final_wp.flags &= !WPF_RESTORETOMAXIMIZED; }
            let target_rect = final_wp.rcNormalPosition;
            if SetWindowPlacement(h, &final_wp) == 0 {
                let _ = SetWindowPlacement(h, &original);
                return Err(format!("系统没有允许调整窗口：{}", std::io::Error::last_os_error()));
            }
            if settle_minimized_placement(hwnd, &final_wp, target_rect).is_none() {
                let _ = SetWindowPlacement(h, &original);
                return Err("系统把最小化窗口的还原位置取整到超出一像素误差，未保留本次调整".into());
            }
            drop(guard);
            return Ok(if unchanged { ApplyOutcome::Unchanged } else { ApplyOutcome::Changed });
        }

        let ordinary = !originally_zoomed;
        let mut guard = None;
        let mut normalized = ordinary;
        let insets = if ordinary {
            normal_frame_insets(hwnd).unwrap_or_default()
        } else if let Some(value) = cached_insets(hwnd) {
            value
        } else {
            let Some(frame_guard) = transparent_frame_guard(hwnd) else {
                return Err("这扇窗口暂时无法在不可见的情况下量出外框，未调整位置。让它先以普通窗口显示一次，之后就能直接应用".into());
            };
            guard = Some(frame_guard);
            if let Err(reason) = normalize_for_measurement(hwnd) {
                let _ = SetWindowPlacement(h, &original);
                drop(guard);
                return Err(reason);
            }
            normalized = true;
            normal_frame_insets(hwnd).unwrap_or_default()
        };
        let target_outer = outer_for_visible(placement.normal, insets);
        if placement.maximized {
            let mut final_wp = original;
            final_wp.rcNormalPosition = RECT { left: target_outer.left, top: target_outer.top, right: target_outer.right, bottom: target_outer.bottom };
            final_wp.showCmd = SW_SHOWMAXIMIZED as u32;
            final_wp.flags &= !WPF_RESTORETOMAXIMIZED;
            if SetWindowPlacement(h, &final_wp) == 0 {
                if normalized { let _ = SetWindowPlacement(h, &original); }
                return Err(format!("系统没有允许调整窗口：{}", std::io::Error::last_os_error()));
            }
            drop(guard);
            return Ok(ApplyOutcome::Changed);
        }
        // A visible maximized window with a measured frame goes straight to the target ordinary
        // rectangle. This path never restores it to its old normal rectangle first.
        if originally_zoomed && !normalized {
            let mut final_wp = original;
            final_wp.rcNormalPosition = RECT { left: target_outer.left, top: target_outer.top, right: target_outer.right, bottom: target_outer.bottom };
            final_wp.showCmd = SW_SHOWNORMAL as u32;
            final_wp.flags &= !WPF_RESTORETOMAXIMIZED;
            if SetWindowPlacement(h, &final_wp) == 0 { return Err(format!("系统没有允许把窗口还原到目标位置：{}", std::io::Error::last_os_error())); }
            return Ok(ApplyOutcome::Changed);
        }
        let already_visibly_there = normalized && visible_frame(hwnd).map(|r| frames_close(r, placement.normal)).unwrap_or(false);
        if !already_visibly_there {
            let r = target_outer;
            let moved = SetWindowPos(h, ptr::null_mut(), r.left, r.top, r.width(), r.height(), SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
            if moved == 0 {
                if normalized && !ordinary { let _ = SetWindowPlacement(h, &original); }
                return Err(format!("系统没有允许移动窗口：{}", std::io::Error::last_os_error()));
            }
        }
        drop(guard);
        Ok(ApplyOutcome::Changed)
    }
}

/// Restore into an ordinary visible state only to measure frame insets. The final placement follows.
fn normalize_for_measurement(hwnd: isize) -> Result<(), String> {
    let h = hwnd_of(hwnd);
    if is_minimized(hwnd) || unsafe { IsZoomed(h) } != 0 {
        let mut wp: WINDOWPLACEMENT = unsafe { zeroed() };
        wp.length = size_of::<WINDOWPLACEMENT>() as u32;
        if unsafe { GetWindowPlacement(h, &mut wp) } == 0 { return Err("读不到窗口状态，无法还原".into()); }
        wp.showCmd = SW_SHOWNORMAL as u32;
        wp.flags &= !WPF_RESTORETOMAXIMIZED;
        if unsafe { SetWindowPlacement(h, &wp) } == 0 {
            return Err(format!("系统没有允许把窗口还原到可调整的普通状态：{}", std::io::Error::last_os_error()));
        }
        // Framed dialogs with custom window procedures may accept SetWindowPlacement yet remain
        // hidden and still report maximized. The transparent guard is already active, so asking
        // Windows to display the ordinary frame cannot flash an intermediate position.
        unsafe { ShowWindow(h, SW_SHOWNORMAL); }
    }
    let deadline = Instant::now() + Duration::from_millis(600);
    loop {
        let ordinary = unsafe { IsWindow(hwnd_of(hwnd)) != 0 && IsWindowVisible(hwnd_of(hwnd)) != 0 && !is_minimized(hwnd) && IsZoomed(hwnd_of(hwnd)) == 0 };
        if ordinary && (normal_frame_insets(hwnd).is_some() || Instant::now() >= deadline) { return Ok(()); }
        if Instant::now() >= deadline { return Err("窗口没有回到可调整的普通状态，未再次干预".into()); }
        thread::sleep(Duration::from_millis(15));
    }
}

/// Automatic placement never restores minimized windows. Manual apply also keeps them minimized;
/// the explicit flag remains for the watcher's manual call path and backwards-compatible tests.
pub fn apply_placement(hwnd: isize, placement: &crate::model::Placement) -> Result<ApplyOutcome, String> {
    apply_placement_with(hwnd, placement, false)
}

pub fn restore_and_apply_placement(hwnd: isize, placement: &crate::model::Placement) -> Result<ApplyOutcome, String> {
    apply_placement_with(hwnd, placement, true)
}

/// Verify the stored restore placement of a window that stayed minimized during a manual apply.
pub fn minimized_placement_matches(hwnd: isize, placement: &crate::model::Placement) -> bool {
    let h = hwnd_of(hwnd);
    unsafe {
        if IsWindow(h) == 0 || IsWindowVisible(h) == 0 || IsIconic(h) == 0 { return false; }
        let mut wp: WINDOWPLACEMENT = zeroed();
        wp.length = size_of::<WINDOWPLACEMENT>() as u32;
        if GetWindowPlacement(h, &mut wp) == 0 { return false; }
        let restores_max = wp.flags & WPF_RESTORETOMAXIMIZED != 0;
        if restores_max != placement.maximized { return false; }
        let Some(insets) = cached_insets(hwnd) else { return false; };
        frames_close(rect_from(wp.rcNormalPosition), outer_for_visible(placement.normal, insets))
    }
}

pub fn placement_matches(hwnd: isize, placement: &crate::model::Placement) -> bool {
    let h = hwnd_of(hwnd);
    unsafe {
        if IsWindow(h) == 0 || IsWindowVisible(h) == 0 || IsIconic(h) != 0 || is_cloaked(h) { return false; }
        if !monitor_matches(h, &placement.target) { return false; }
        if placement.maximized {
            // Borderless/full-screen windows also already fill the target work area. Downgrading
            // them to a maximized window would visibly shrink the user's window for no gain.
            IsZoomed(h) != 0 || visible_frame(hwnd).map(|r| rect_covers(r, placement.target.work)).unwrap_or(false)
        } else {
            if IsZoomed(h) != 0 { return false; }
            let Some(rect) = visible_frame(hwnd) else { return false };
            frames_close(rect, placement.normal)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{compute_placement, WindowState};

    #[test]
    fn running_executables_matches_live_path_and_ignores_same_named_elsewhere() {
        let live = std::env::current_exe().unwrap();
        let live = std::fs::canonicalize(live).unwrap().to_string_lossy().into_owned();
        let same_name = format!(r"C:\not-this-install\{}", live.rsplit('\\').next().unwrap());
        let found = running_executables(&[live.clone(), same_name, live.to_uppercase(), String::new()]).unwrap();
        assert_eq!(found, vec![exe_key(&live)], "only the exact living executable, once, is running");
        assert_eq!(running_executables(&[]).unwrap(), Vec::<String>::new());
        assert!(!found.contains(&"c:\\not-this-install\\missing.exe".to_string()));
    }

    #[test]
    fn compact_topmost_non_resizable_panel_is_not_a_main_window() {
        enable_per_monitor_dpi_awareness();
        let normal = create_test_window();
        assert!(is_app_window(normal.0));
        // A Tauri/Wry toast: always on top, resizable(false), no native resize frame, small panel.
        let notification = create_test_window_with(
            WS_CAPTION | WS_SYSMENU | WS_VISIBLE,
            WS_EX_TOPMOST | WS_EX_APPWINDOW | WS_EX_WINDOWEDGE,
            372, 118,
        );
        assert!(!is_main_window(hwnd_of(notification.0), true), "an update toast must not be mistaken for a program window");
        let plain_small = create_test_window_with(WS_CAPTION | WS_SYSMENU | WS_VISIBLE, 0, 372, 118);
        assert!(is_app_window(plain_small.0), "a small window that is not topmost remains a valid target");
        let topmost_resizable = create_test_window_with(WS_OVERLAPPEDWINDOW | WS_VISIBLE, WS_EX_TOPMOST, 520, 360);
        assert!(is_app_window(topmost_resizable.0), "an always-on-top resizable application window remains eligible");
    }

    #[test]
    fn system_notification_hosts_are_not_capture_targets() {
        assert!(unsupported_capture_exe(r"c:\windows\system32\shellhost.exe").is_some());
        assert!(unsupported_capture_exe(r"c:\windows\system32\monotificationux.exe").is_some());
        assert!(unsupported_capture_exe(r"c:\apps\stackdeck.exe").is_none());
    }

    struct TestWindow(isize);
    impl Drop for TestWindow {
        fn drop(&mut self) {
            unsafe { DestroyWindow(hwnd_of(self.0)) };
        }
    }

    fn create_test_window_with(style: u32, ex_style: u32, width: i32, height: i32) -> TestWindow {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let title: Vec<u16> = "WindowAnchor platform test\0".encode_utf16().collect();
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                class.as_ptr(),
                title.as_ptr(),
                style,
                80, 80, width, height,
                ptr::null_mut(), ptr::null_mut(), ptr::null_mut(), ptr::null(),
            )
        };
        assert!(!hwnd.is_null(), "could not create a Win32 test window");
        TestWindow(hwnd as isize)
    }

    fn create_test_window() -> TestWindow {
        create_test_window_with(WS_OVERLAPPEDWINDOW | WS_VISIBLE, 0, 520, 360)
    }

    fn sample_rule(m: &Monitor) -> Rule {
        let w = 640.min(m.work.width() - 160).max(220);
        let h = 460.min(m.work.height() - 140).max(180);
        Rule {
            exe: "c:\\apps\\test.exe".into(), name: "test.exe".into(), enabled: true,
            monitor: m.key(), layout: m.layout(),
            window: SavedWindow { x: 70, y: 45, w, h }, state: WindowState::Normal,
            recorded: Some(RecordedPlacement { monitor: m.key(), layout: m.layout(), window: SavedWindow { x: 70, y: 45, w, h }, state: WindowState::Normal }),
            recorded_at_ms: 1_700_000_000_000,
            bottom_margin: None,
            arrange: None,
            skip_ads: false,
        }
    }

    #[test]
    fn connected_displays_have_usable_geometry() {
        enable_per_monitor_dpi_awareness();
        let monitors = enumerate_monitors();
        assert!(!monitors.is_empty());
        assert!(monitors.iter().any(|m| m.primary), "one display must be primary");
        for m in &monitors {
            eprintln!("display: {} | {} | {:?} | work={:?} | dpi={} | key={:?}", m.label, m.device_path, m.bounds, m.work, m.dpi, m.hardware_key);
            assert!(m.bounds.width() > 0 && m.bounds.height() > 0);
            assert!(m.work.width() > 0 && m.work.height() > 0);
            assert!(m.dpi >= 72);
        }
    }

    #[test]
    fn normal_and_maximized_windows_round_trip_through_real_win32() {
        enable_per_monitor_dpi_awareness();
        let monitors = enumerate_monitors();
        let m = monitors.iter().find(|m| m.primary).or_else(|| monitors.first()).expect("test display").clone();
        assert!(m.work.width() >= 400 && m.work.height() >= 300, "test display is too small");
        let window = create_test_window();
        assert!(is_app_window(window.0), "test window should be a normal top-level application window");
        let mut rule = sample_rule(&m);
        let placement = compute_placement(&rule, &monitors).unwrap();
        assert_eq!(apply_placement(window.0, &placement).unwrap(), ApplyOutcome::Changed);
        assert!(placement_matches(window.0, &placement));
        assert_eq!(apply_placement(window.0, &placement).unwrap(), ApplyOutcome::Unchanged, "a matching window must not be written again");

        let captured = capture_window(hwnd_of(window.0)).unwrap();
        assert_eq!(captured.exe, exe_key(&std::fs::canonicalize(std::env::current_exe().unwrap()).unwrap().to_string_lossy()));
        assert_eq!(captured.state, WindowState::Normal);
        assert_eq!(captured.monitor.device_path, m.device_path);
        assert_eq!(captured.window, rule.window);
        assert_eq!(captured.layout, m.layout());

        rule.state = WindowState::Maximized;
        let maximized = compute_placement(&rule, &monitors).unwrap();
        assert_eq!(apply_placement(window.0, &maximized).unwrap(), ApplyOutcome::Changed);
        assert!(placement_matches(window.0, &maximized), "window should be maximized on the target monitor");
        assert_eq!(apply_placement(window.0, &maximized).unwrap(), ApplyOutcome::Unchanged, "already maximized on target is a no-op");
        let captured_max = capture_window(hwnd_of(window.0)).unwrap();
        assert_eq!(captured_max.state, WindowState::Maximized);
        assert_eq!(captured_max.window, rule.window);

        rule.state = WindowState::Normal;
        let restored = compute_placement(&rule, &monitors).unwrap();
        apply_placement(window.0, &restored).unwrap();
        assert!(placement_matches(window.0, &restored), "maximized window should return to its normal rectangle");
        assert!(!is_zoomed(window.0));
    }

    #[test]
    fn a_rule_for_a_second_connected_display_moves_the_real_window_there() {
        enable_per_monitor_dpi_awareness();
        let monitors = enumerate_monitors();
        let Some(other) = monitors.iter().find(|m| !m.primary) else { return };
        let window = create_test_window();
        let rule = sample_rule(other);
        let placement = compute_placement(&rule, &monitors).unwrap();
        assert!(!placement.fallback_to_primary);
        assert_eq!(placement.target.bounds, other.bounds);
        apply_placement(window.0, &placement).unwrap();
        assert!(placement_matches(window.0, &placement));
    }

    #[test]
    fn matching_maximized_and_minimized_windows_are_never_touched() {
        enable_per_monitor_dpi_awareness();
        let monitors = enumerate_monitors();
        let m = monitors.iter().find(|m| m.primary).or_else(|| monitors.first()).expect("test display").clone();
        let window = create_test_window();
        let mut rule = sample_rule(&m); rule.state = WindowState::Maximized;
        let maximized = compute_placement(&rule, &monitors).unwrap();
        assert_eq!(apply_placement(window.0, &maximized).unwrap(), ApplyOutcome::Changed);
        // A different saved restore rectangle must not rewrite a window which is already maximized
        // on the target display.
        let mut other_restore = rule.clone();
        other_restore.window.x += 13; other_restore.window.y += 9; other_restore.window.w = other_restore.window.w.min(m.work.width());
        other_restore.window.h = other_restore.window.h.min(m.work.height());
        let another = compute_placement(&other_restore, &monitors).unwrap();
        let before: WINDOWPLACEMENT = unsafe { let mut wp: WINDOWPLACEMENT = zeroed(); wp.length = size_of::<WINDOWPLACEMENT>() as u32; assert!(GetWindowPlacement(hwnd_of(window.0), &mut wp) != 0); wp };
        assert!(placement_matches(window.0, &another));
        assert_eq!(apply_placement(window.0, &another).unwrap(), ApplyOutcome::Unchanged);
        let after: WINDOWPLACEMENT = unsafe { let mut wp: WINDOWPLACEMENT = zeroed(); wp.length = size_of::<WINDOWPLACEMENT>() as u32; assert!(GetWindowPlacement(hwnd_of(window.0), &mut wp) != 0); wp };
        assert_eq!(rect_from(before.rcNormalPosition), rect_from(after.rcNormalPosition), "no-op must not rewrite the restore rectangle");
        assert!(is_zoomed(window.0));

        // Minimizing is the user's decision. Even a plain apply call must not restore the window.
        unsafe { ShowWindow(hwnd_of(window.0), SW_MINIMIZE) };
        assert!(is_minimized(window.0));
        assert!(!placement_matches(window.0, &maximized));
        assert_eq!(apply_placement(window.0, &maximized).unwrap(), ApplyOutcome::Unchanged);
        assert!(is_minimized(window.0), "minimized window must stay minimized");
        unsafe { ShowWindow(hwnd_of(window.0), SW_RESTORE) };
    }

    #[test]
    fn explicit_restore_applies_normal_or_maximized_and_snapshot_is_read_only() {
        enable_per_monitor_dpi_awareness();
        let monitors = enumerate_monitors();
        let m = monitors.iter().find(|m| m.primary).or_else(|| monitors.first()).expect("test display").clone();
        let window = create_test_window();
        forget_insets(window.0);
        let mut rule = sample_rule(&m);
        let normal = compute_placement(&rule, &monitors).unwrap();
        unsafe { ShowWindow(hwnd_of(window.0), SW_MINIMIZE) };
        assert!(is_minimized(window.0));
        let status = target_status_from_window(window.0).unwrap();
        assert_eq!(status.state, TargetWindowState::Minimized);
        assert!(!status.restore_maximized);
        assert!(is_minimized(window.0), "reading status must not restore the window");
        // Cold minimized target: measurement happens transparently. The call returns with it still minimized.
        assert_eq!(restore_and_apply_placement(window.0, &normal).unwrap(), ApplyOutcome::Changed);
        assert!(is_minimized(window.0), "manual apply updates the restore placement without leaving minimized");
        assert!(minimized_placement_matches(window.0, &normal));
        let status = target_status_from_window(window.0).unwrap();
        assert_eq!(status.state, TargetWindowState::Minimized);
        assert_eq!((status.x, status.y, status.w, status.h), (rule.window.x, rule.window.y, rule.window.w, rule.window.h));
        // The user's own restore is the first time the new visible frame is displayed.
        unsafe { ShowWindow(hwnd_of(window.0), SW_RESTORE) };
        assert!(!is_minimized(window.0) && !is_zoomed(window.0));
        assert!(placement_matches(window.0, &normal));
        let raw = visible_frame(window.0).unwrap();
        assert!(frames_close(raw, normal.normal), "the DWM-visible frame must land on the saved rule");
        let live = target_status_from_window(window.0).unwrap();
        assert_eq!(live.state, TargetWindowState::Normal);
        assert_eq!(live.monitor, m.label);
        assert_eq!((live.x, live.y, live.w, live.h), (raw.left - m.work.left, raw.top - m.work.top, raw.width(), raw.height()));
        assert_eq!(restore_and_apply_placement(window.0, &normal).unwrap(), ApplyOutcome::Unchanged, "a visible matching window stays untouched");

        rule.state = WindowState::Maximized;
        let maximized = compute_placement(&rule, &monitors).unwrap();
        assert_eq!(apply_placement(window.0, &maximized).unwrap(), ApplyOutcome::Changed);
        assert!(is_zoomed(window.0));
        let live = target_status_from_window(window.0).unwrap();
        assert_eq!(live.state, TargetWindowState::Maximized);
        assert_eq!((live.x, live.y, live.w, live.h), (0, 0, m.work.width(), m.work.height()));
        unsafe { ShowWindow(hwnd_of(window.0), SW_MINIMIZE) };
        let gone = target_status_from_window(window.0).unwrap();
        assert_eq!(gone.state, TargetWindowState::Minimized);
        assert!(gone.restore_maximized, "Windows remembers that this minimized window restores to maximized");
        assert_eq!((gone.x, gone.y, gone.w, gone.h), (rule.window.x, rule.window.y, rule.window.w, rule.window.h), "minimized status uses the cached insets to report the visible restore rectangle");
        assert!(is_minimized(window.0), "snapshot still never writes");
        assert_eq!(restore_and_apply_placement(window.0, &maximized).unwrap(), ApplyOutcome::Unchanged, "a minimized window already restoring to this visible maximized placement needs no write");
        assert!(is_minimized(window.0), "an already matching minimized target is left untouched");
        assert!(minimized_placement_matches(window.0, &maximized));
        unsafe { ShowWindow(hwnd_of(window.0), SW_RESTORE) };
        assert!(is_zoomed(window.0));
        assert!(placement_matches(window.0, &maximized));
        unsafe { ShowWindow(hwnd_of(window.0), SW_MINIMIZE) };
        // A normal rule must win over the previous maximized flag without a visible normal preview.
        assert_eq!(restore_and_apply_placement(window.0, &normal).unwrap(), ApplyOutcome::Changed);
        assert!(is_minimized(window.0));
        assert!(minimized_placement_matches(window.0, &normal));
        let status = target_status_from_window(window.0).unwrap();
        assert_eq!(status.state, TargetWindowState::Minimized);
        assert!(!status.restore_maximized);
        assert_eq!((status.x, status.y, status.w, status.h), (rule.window.x, rule.window.y, rule.window.w, rule.window.h));
        unsafe { ShowWindow(hwnd_of(window.0), SW_RESTORE) };
        assert!(!is_minimized(window.0) && !is_zoomed(window.0));
        assert!(placement_matches(window.0, &normal));
    }

    #[test]
    fn cold_maximized_window_goes_straight_to_the_visible_normal_target_and_restores_its_styles() {
        enable_per_monitor_dpi_awareness();
        let monitors = enumerate_monitors();
        let m = monitors.iter().find(|m| m.primary).or_else(|| monitors.first()).expect("test display").clone();
        let window = create_test_window();
        forget_insets(window.0);
        let original_ex = unsafe { GetWindowLongPtrW(hwnd_of(window.0), GWL_EXSTYLE) };
        unsafe { ShowWindow(hwnd_of(window.0), SW_MAXIMIZE) };
        thread::sleep(Duration::from_millis(120));
        assert!(is_zoomed(window.0));
        let rule = sample_rule(&m);
        let normal = compute_placement(&rule, &monitors).unwrap();
        assert_eq!(restore_and_apply_placement(window.0, &normal).unwrap(), ApplyOutcome::Changed);
        assert!(!is_minimized(window.0) && !is_zoomed(window.0), "the only visible result is the requested ordinary window");
        assert!(placement_matches(window.0, &normal));
        let outer = window_rect(window.0).unwrap();
        let insets = cached_insets(window.0).expect("cold measurement remembers the frame");
        assert_eq!(outer, outer_for_visible(normal.normal, insets));
        assert_eq!(unsafe { GetWindowLongPtrW(hwnd_of(window.0), GWL_EXSTYLE) } & WS_EX_LAYERED as isize, original_ex & WS_EX_LAYERED as isize, "layered style is restored");
        assert_eq!(restore_and_apply_placement(window.0, &normal).unwrap(), ApplyOutcome::Unchanged);
    }

    #[test]
    fn cold_minimized_window_keeps_its_minimized_state_then_restores_to_the_visible_rule() {
        enable_per_monitor_dpi_awareness();
        let monitors = enumerate_monitors();
        let m = monitors.iter().find(|m| m.primary).or_else(|| monitors.first()).expect("test display").clone();
        let window = create_test_window();
        forget_insets(window.0);
        let original_ex = unsafe { GetWindowLongPtrW(hwnd_of(window.0), GWL_EXSTYLE) };
        unsafe { ShowWindow(hwnd_of(window.0), SW_MINIMIZE) };
        assert!(is_minimized(window.0));
        let rule = sample_rule(&m);
        let normal = compute_placement(&rule, &monitors).unwrap();
        assert_eq!(restore_and_apply_placement(window.0, &normal).unwrap(), ApplyOutcome::Changed);
        assert!(is_minimized(window.0), "still minimized on return; no visible normal intermediate");
        assert!(minimized_placement_matches(window.0, &normal));
        assert_eq!(unsafe { GetWindowLongPtrW(hwnd_of(window.0), GWL_EXSTYLE) } & WS_EX_LAYERED as isize, original_ex & WS_EX_LAYERED as isize, "temporary transparency was undone while still minimized");
        unsafe { ShowWindow(hwnd_of(window.0), SW_RESTORE) };
        assert!(placement_matches(window.0, &normal));
    }

    #[test]
    fn visible_frame_conversions_handle_asymmetric_and_zero_insets() {
        let desired = Rect { left: 230, top: 120, right: 1650, bottom: 980 };
        let insets = FrameInsets { left: 10, top: 0, right: 10, bottom: 10 };
        let outer = outer_for_visible(desired, insets);
        assert_eq!(outer, Rect { left: 220, top: 120, right: 1660, bottom: 990 });
        assert_eq!(visible_for_outer(outer, insets), desired);
        assert_eq!(outer_for_visible(desired, FrameInsets::default()), desired);
        assert_eq!(insets_between(outer, desired), Some(insets));
        assert_eq!(insets_between(desired, outer), None, "a visible frame cannot be larger than its Win32 outer rect");
    }

    #[test]
    fn ordinary_rules_anchor_the_dwm_visible_frame_and_exclude_invisible_resize_borders() {
        enable_per_monitor_dpi_awareness();
        let monitors = enumerate_monitors();
        let m = monitors.iter().find(|m| m.primary).or_else(|| monitors.first()).expect("test display").clone();
        let window = create_test_window();
        let rule = sample_rule(&m);
        let placement = compute_placement(&rule, &monitors).unwrap();
        assert_eq!(apply_placement(window.0, &placement).unwrap(), ApplyOutcome::Changed);
        let visible = visible_frame(window.0).unwrap();
        let outer = window_rect(window.0).unwrap();
        assert!(frames_close(visible, placement.normal));
        if let Some(insets) = normal_frame_insets(window.0) {
            assert_eq!(visible_for_outer(outer, insets), visible);
            assert_eq!(outer_for_visible(placement.normal, insets), outer, "the Win32 target compensates for every invisible border");
        }
        let captured = capture_window(hwnd_of(window.0)).unwrap();
        assert_eq!((captured.window.x, captured.window.y, captured.window.w, captured.window.h), (rule.window.x, rule.window.y, rule.window.w, rule.window.h));
        let live = target_status_from_window(window.0).unwrap();
        assert_eq!((live.x, live.y, live.w, live.h), (rule.window.x, rule.window.y, rule.window.w, rule.window.h));
        assert_eq!(apply_placement(window.0, &placement).unwrap(), ApplyOutcome::Unchanged);
    }

    #[test]
    fn a_fullscreen_like_window_already_filling_the_work_area_is_left_alone() {
        enable_per_monitor_dpi_awareness();
        let monitors = enumerate_monitors();
        let m = monitors.iter().find(|m| m.primary).or_else(|| monitors.first()).expect("test display").clone();
        let window = create_test_window();
        let mut rule = sample_rule(&m);
        rule.window = SavedWindow { x: 0, y: 0, w: m.work.width(), h: m.work.height() }; rule.state = WindowState::Normal;
        let normal = compute_placement(&rule, &monitors).unwrap();
        assert_eq!(apply_placement(window.0, &normal).unwrap(), ApplyOutcome::Changed);
        rule.state = WindowState::Maximized;
        let maximized = compute_placement(&rule, &monitors).unwrap();
        assert!(placement_matches(window.0, &maximized), "work-area coverage is already equivalent to maximized");
        assert_eq!(apply_placement(window.0, &maximized).unwrap(), ApplyOutcome::Unchanged);
    }

    #[test]
    fn picked_program_geometry_is_normalised_into_the_work_area() {
        let m = Monitor { device_path: "s".into(), hardware_key: Some("hw".into()), label: "Screen".into(), bounds: Rect { left: 100, top: 50, right: 1100, bottom: 750 }, work: Rect { left: 100, top: 50, right: 1100, bottom: 700 }, dpi: 96, rotation: 1, primary: false };
        // A normal window on the work area keeps its relative coordinates.
        let normal = normalised_draft(&m, Rect { left: 150, top: 90, right: 750, bottom: 490 }, WindowState::Normal, false);
        assert_eq!(normal, SavedWindow { x: 50, y: 40, w: 600, h: 400 });
        // A maximized window whose restore rectangle belonged to another screen gets a valid,
        // centred fallback that the existing create_rule validation accepts.
        let restored = normalised_draft(&m, Rect { left: -1900, top: -200, right: 0, bottom: 1000 }, WindowState::Maximized, false);
        assert!(restored.x >= 0 && restored.y >= 0 && restored.w <= m.work.width() && restored.h <= m.work.height());
        assert!(restored.x + restored.w <= m.work.width() && restored.y + restored.h <= m.work.height());
        // Minimized windows with a last normal placement on this screen keep it too.
        let tiny = normalised_draft(&m, Rect { left: 100, top: 50, right: 101, bottom: 51 }, WindowState::Normal, true);
        assert_eq!((tiny.x, tiny.y, tiny.w, tiny.h), (0, 0, 1, 1));
    }
}
