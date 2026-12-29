use serde::Serialize;
use windows::Win32::Foundation::{BOOL, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};

#[derive(Debug, Clone, Serialize)]
pub struct MonitorInfo {
    pub index: usize,
    pub name: String,
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
    pub center_x: i32,
    pub center_y: i32,
    pub is_primary: bool,
}

unsafe extern "system" fn enum_proc(
    hmon: HMONITOR,
    _hdc: HDC,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<MonitorInfo>);
    let mut mi = MONITORINFOEXW::default();
    mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmon, &mut mi as *mut _ as *mut _).as_bool() {
        let r = mi.monitorInfo.rcMonitor;
        let w = r.right - r.left;
        let h = r.bottom - r.top;
        let is_primary = (mi.monitorInfo.dwFlags & 1) != 0;
        let idx = list.len();
        list.push(MonitorInfo {
            index: idx,
            name: format!("Monitor {} ({}×{})", idx + 1, w, h),
            left: r.left,
            top: r.top,
            width: w,
            height: h,
            center_x: r.left + w / 2,
            center_y: r.top + h / 2,
            is_primary,
        });
    }
    BOOL(1)
}

pub fn enumerate_monitors() -> Vec<MonitorInfo> {
    let mut list: Vec<MonitorInfo> = Vec::new();
    unsafe {
        let ptr = &mut list as *mut Vec<MonitorInfo>;
        let _ = EnumDisplayMonitors(None, None, Some(enum_proc), LPARAM(ptr as isize));
    }
    if list.is_empty() {
        list.push(MonitorInfo {
            index: 0,
            name: "Monitor 1 (1920×1080)".to_string(),
            left: 0,
            top: 0,
            width: 1920,
            height: 1080,
            center_x: 960,
            center_y: 540,
            is_primary: true,
        });
    }
    list
}
