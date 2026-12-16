use crate::model::{exe_display_name, exe_key, Monitor, Rect, RecordedPlacement, Rule, SavedWindow, WindowState};
use std::collections::HashMap;
use std::ffi::{c_void, OsString};
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStringExt;
use std::ptr;
use windows_sys::Win32::Devices::Display::*;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, BOOL, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, MonitorFromWindow, HDC, HMONITOR,
    MONITOR_DEFAULTTONEAREST, MONITORINFO, MONITORINFOEXW,
};
use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use winreg::enums::HKEY_LOCAL_MACHINE;
use winreg::RegKey;

pub fn enable_per_monitor_dpi_awareness() {
    // A manifest normally does this too. Calling it before any window exists also covers debug builds.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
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

fn is_cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    let hr = unsafe { DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, &mut cloaked as *mut _ as *mut c_void, size_of::<u32>() as u32) };
    hr >= 0 && cloaked != 0
}

pub fn is_app_window(hwnd: isize) -> bool {
    let h = hwnd_of(hwnd);
    unsafe {
        if IsWindow(h) == 0 || IsWindowVisible(h) == 0 || IsIconic(h) != 0 {
            return false;
        }
        if !GetWindow(h, GW_OWNER).is_null() {
            return false;
        }
        if GetAncestor(h, GA_ROOT) != h {
            return false;
        }
        let ex_style = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32;
        if ex_style & WS_EX_TOOLWINDOW != 0 {
            return false;
        }
        if h == GetShellWindow() {
            return false;
        }
        let mut r: RECT = zeroed();
        if GetWindowRect(h, &mut r) == 0 || r.right <= r.left || r.bottom <= r.top {
            return false;
        }
    }
    !is_cloaked(h)
}

unsafe extern "system" fn collect_window(hwnd: HWND, data: LPARAM) -> BOOL {
    let list = &mut *(data as *mut Vec<isize>);
    let value = hwnd as isize;
    if is_app_window(value) {
        list.push(value);
    }
    1
}

/// Every currently visible, unowned, non-tool top-level window. Dialogs with an owner are excluded.
pub fn eligible_windows() -> Vec<isize> {
    let mut list: Vec<isize> = Vec::new();
    unsafe { EnumWindows(Some(collect_window), &mut list as *mut _ as LPARAM) };
    list
}

pub fn window_rect(hwnd: isize) -> Option<Rect> {
    let mut r: RECT = unsafe { zeroed() };
    if unsafe { GetWindowRect(hwnd_of(hwnd), &mut r) } == 0 {
        return None;
    }
    Some(rect_from(r))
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
    let normal = if state == WindowState::Maximized { wp.rcNormalPosition } else {
        let mut r: RECT = unsafe { zeroed() };
        if unsafe { GetWindowRect(h, &mut r) } == 0 {
            return None;
        }
        r
    };
    Some((
        SavedWindow { x: 0, y: 0, w: normal.right - normal.left, h: normal.bottom - normal.top },
        state,
        normal,
    ))
}

fn unsupported_capture_exe(exe: &str) -> Option<&'static str> {
    const HOSTS: [&str; 8] = [
        "applicationframehost.exe", "shellexperiencehost.exe", "startmenuexperiencehost.exe",
        "searchhost.exe", "searchapp.exe", "lockapp.exe", "textinputhost.exe", "systemsettings.exe",
    ];
    let name = exe.rsplit('\\').next().unwrap_or(exe);
    if HOSTS.contains(&name) {
        Some("这是由系统宿主代持的窗口或系统界面，不能记录为普通应用")
    } else {
        None
    }
}

/// Capture the foreground window's executable, display, normal outer rectangle and maximized state.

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

pub fn capture_foreground() -> Result<Rule, String> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return Err("没有取得前台窗口，请重新试一次".into());
    }
    if window_pid(hwnd) == std::process::id() {
        return Err("记录到的是本工具。倒计时期间请切换到目标应用".into());
    }
    capture_window(hwnd)
}

fn capture_window(hwnd: HWND) -> Result<Rule, String> {
    let value = hwnd as isize;
    if !is_app_window(value) {
        return Err("前台窗口不是可记录的普通应用主窗口，请等它显示完成再试".into());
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
        name: exe_display_name(&exe),
        enabled: true,
        monitor: placement.monitor.clone(),
        layout: placement.layout.clone(),
        window,
        state,
        recorded: Some(placement),
        recorded_at_ms: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
    })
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

/// Position the normal window without activating it; for a maximized rule, maximize after placing.
pub fn apply_placement(hwnd: isize, placement: &crate::model::Placement) -> Result<(), String> {
    let h = hwnd_of(hwnd);
    unsafe {
        if IsWindow(h) == 0 {
            return Err("窗口已经不在了".into());
        }
        if IsZoomed(h) != 0 || IsIconic(h) != 0 {
            ShowWindow(h, SW_SHOWNOACTIVATE);
        }
        let n = placement.normal;
        let moved = SetWindowPos(
            h,
            ptr::null_mut(),
            n.left,
            n.top,
            n.width(),
            n.height(),
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
        if moved == 0 {
            return Err(format!("系统没有允许移动窗口：{}", std::io::Error::last_os_error()));
        }
        if placement.maximized {
            let mut wp: WINDOWPLACEMENT = zeroed();
            wp.length = size_of::<WINDOWPLACEMENT>() as u32;
            if GetWindowPlacement(h, &mut wp) == 0 {
                return Err("读不到窗口状态，无法最大化".into());
            }
            wp.rcNormalPosition = RECT { left: n.left, top: n.top, right: n.right, bottom: n.bottom };
            wp.showCmd = SW_SHOWMAXIMIZED as u32;
            wp.flags &= !WPF_RESTORETOMAXIMIZED;
            if SetWindowPlacement(h, &wp) == 0 {
                return Err(format!("系统没有允许最大化窗口：{}", std::io::Error::last_os_error()));
            }
        }
    }
    Ok(())
}

pub fn placement_matches(hwnd: isize, placement: &crate::model::Placement) -> bool {
    let h = hwnd_of(hwnd);
    unsafe {
        if IsWindow(h) == 0 || IsWindowVisible(h) == 0 {
            return false;
        }
        if placement.maximized {
            IsZoomed(h) != 0 && !is_cloaked(h) && monitor_matches(h, &placement.target)
        } else {
            if IsZoomed(h) != 0 {
                return false;
            }
            let Some(rect) = window_rect(hwnd) else { return false };
            let close = |a: i32, b: i32| (a - b).abs() <= 1;
            close(rect.left, placement.normal.left)
                && close(rect.top, placement.normal.top)
                && close(rect.width(), placement.normal.width())
                && close(rect.height(), placement.normal.height())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{compute_placement, WindowState};

    struct TestWindow(isize);
    impl Drop for TestWindow {
        fn drop(&mut self) {
            unsafe { DestroyWindow(hwnd_of(self.0)) };
        }
    }

    fn create_test_window() -> TestWindow {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let title: Vec<u16> = "WindowAnchor platform test\0".encode_utf16().collect();
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                80, 80, 520, 360,
                ptr::null_mut(), ptr::null_mut(), ptr::null_mut(), ptr::null(),
            )
        };
        assert!(!hwnd.is_null(), "could not create a Win32 test window");
        TestWindow(hwnd as isize)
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
        apply_placement(window.0, &placement).unwrap();
        assert!(placement_matches(window.0, &placement));

        let captured = capture_window(hwnd_of(window.0)).unwrap();
        assert_eq!(captured.exe, exe_key(&std::fs::canonicalize(std::env::current_exe().unwrap()).unwrap().to_string_lossy()));
        assert_eq!(captured.state, WindowState::Normal);
        assert_eq!(captured.monitor.device_path, m.device_path);
        assert_eq!(captured.window, rule.window);
        assert_eq!(captured.layout, m.layout());

        rule.state = WindowState::Maximized;
        let maximized = compute_placement(&rule, &monitors).unwrap();
        apply_placement(window.0, &maximized).unwrap();
        assert!(placement_matches(window.0, &maximized), "window should be maximized on the target monitor");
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
}
