#![windows_subsystem = "windows"]

mod config;
mod monitors;
mod overlay;

use config::{data_dir, load_config, save_config, AppConfig};
use monitors::{enumerate_monitors, MonitorInfo};
use overlay::CrosshairOverlay;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::WindowBuilder;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIconBuilder};
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, POINT};
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
    KEY_SET_VALUE, REG_SZ,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LBUTTON, VK_LEFT, VK_MENU, VK_RBUTTON,
    VK_RIGHT, VK_SHIFT, VK_UP,
};
use windows::Win32::UI::Shell::{IsUserAnAdmin, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetCursorPos, GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible, SW_SHOWNORMAL,
};
use wry::WebViewBuilder;

const APP_VERSION: &str = "1.0.1";
const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Debug, Clone)]
enum UserEvent {
    Ipc(String),
    ToggleEnabled,
    CycleProfile,
    CycleStyle,
    CycleColor,
    ToggleCapture,
    ToggleArrowNudge,
    StepSize(i32),
    VisibilitySuppressed(bool),
    ArrowNudge(i32, i32),
    ArrowNudgeDone,
    PickedPosition(i32, i32),
    CapturedHotkey(String, u32, u32, String),
    UpdateResult(String),
    UpdateFailed(String),
    TrayMenu(String),
}

#[derive(Deserialize)]
#[serde(tag = "cmd")]
enum IpcMsg {
    #[serde(rename = "ready")]
    Ready,
    #[serde(rename = "win_min")]
    WinMin,
    #[serde(rename = "win_hide")]
    WinHide,
    #[serde(rename = "win_drag")]
    WinDrag,
    #[serde(rename = "save_config")]
    SaveConfig { config: AppConfig },
    #[serde(rename = "switch_profile")]
    SwitchProfile { index: usize },
    #[serde(rename = "list_apps")]
    ListApps,
    #[serde(rename = "refresh_monitors")]
    RefreshMonitors,
    #[serde(rename = "pick_pos")]
    PickPos,
    #[serde(rename = "pick_custom_image")]
    PickCustomImage,
    #[serde(rename = "capture_hotkey")]
    CaptureHotkey { target: String },
    #[serde(rename = "clear_hotkey")]
    ClearHotkey { target: String },
    #[serde(rename = "restart_as_admin")]
    RestartAsAdmin,
    #[serde(rename = "open_url")]
    OpenUrl { url: String },
    #[serde(rename = "check_update")]
    CheckUpdate,
    #[serde(rename = "download_update")]
    DownloadUpdate { url: String },
    #[serde(rename = "quit")]
    Quit,
}

#[derive(Serialize)]
struct UiStatePayload {
    config: AppConfig,
    monitors: Vec<MonitorInfo>,
    is_admin: bool,
}

fn create_app_icon_rgba() -> (Vec<u8>, u32, u32) {
    (include_bytes!("../assets/logo_32.rgba").to_vec(), 32, 32)
}

fn create_tray_icon_rgba() -> Icon {
    let (rgba, w, h) = create_app_icon_rgba();
    Icon::from_rgba(rgba, w, h).expect("valid tray icon")
}

fn vk_to_label(vk: u32) -> String {
    match vk {
        0x70..=0x7B => format!("F{}", vk - 0x6F),
        0x2D => "Insert".to_string(),
        0x2E => "Delete".to_string(),
        0x24 => "Home".to_string(),
        0x23 => "End".to_string(),
        0x21 => "PgUp".to_string(),
        0x22 => "PgDn".to_string(),
        0x20 => "Space".to_string(),
        0x09 => "Tab".to_string(),
        0xC0 => "`".to_string(),
        0x30..=0x39 => format!("{}", (vk as u8) as char),
        0x41..=0x5A => format!("{}", (vk as u8) as char),
        _ => format!("VK_{:02X}", vk),
    }
}

fn format_hotkey_label(mods: u32, vk: u32) -> String {
    let mut parts = Vec::new();
    if (mods & 1) != 0 {
        parts.push("Ctrl".to_string());
    }
    if (mods & 2) != 0 {
        parts.push("Alt".to_string());
    }
    if (mods & 4) != 0 {
        parts.push("Shift".to_string());
    }
    parts.push(vk_to_label(vk));
    parts.join("+")
}

fn current_mods_mask() -> u32 {
    let mut m = 0u32;
    unsafe {
        if (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 {
            m |= 1;
        }
        if (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 {
            m |= 2;
        }
        if (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 {
            m |= 4;
        }
    }
    m
}

fn parse_ver_tuple(v: &str) -> Vec<u32> {
    v.trim()
        .trim_start_matches(['v', 'V'])
        .split('.')
        .map(|s| s.parse::<u32>().unwrap_or(0))
        .collect()
}

fn is_newer_version(remote: &str, local: &str) -> bool {
    let r = parse_ver_tuple(remote);
    let l = parse_ver_tuple(local);
    let len = r.len().max(l.len());
    for i in 0..len {
        let rv = *r.get(i).unwrap_or(&0);
        let lv = *l.get(i).unwrap_or(&0);
        if rv > lv {
            return true;
        }
        if rv < lv {
            return false;
        }
    }
    false
}

fn is_running_as_admin() -> bool {
    unsafe { IsUserAnAdmin().as_bool() }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn restart_as_admin(start_in_tray: bool) {
    if let Ok(exe) = std::env::current_exe() {
        let exe_w = to_wide_null(&exe.to_string_lossy());
        let args_w = to_wide_null(if start_in_tray { "--tray" } else { "" });
        unsafe {
            let _ = ShellExecuteW(
                None,
                w!("runas"),
                PCWSTR(exe_w.as_ptr()),
                PCWSTR(args_w.as_ptr()),
                None,
                SW_SHOWNORMAL,
            );
        }
    }
}

fn sync_autostart(enable: bool) {
    let mut hkey = HKEY::default();
    let open_res = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        )
    };
    if open_res.is_ok() {
        if enable {
            if let Ok(exe) = std::env::current_exe() {
                let val = format!("\"{}\" --tray", exe.to_string_lossy());
                let val_w = to_wide_null(&val);
                let bytes = unsafe {
                    std::slice::from_raw_parts(val_w.as_ptr() as *const u8, val_w.len() * 2)
                };
                unsafe {
                    let _ = RegSetValueExW(hkey, w!("SlabsCrosshair"), 0, REG_SZ, Some(bytes));
                }
            }
        } else {
            unsafe {
                let _ = RegDeleteValueW(hkey, w!("SlabsCrosshair"));
            }
        }
        unsafe {
            let _ = RegCloseKey(hkey);
        }
    }
}

fn get_hwnd_exe(hwnd: HWND) -> Option<String> {
    if hwnd.0 == std::ptr::null_mut() {
        return None;
    }
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return None;
    }
    unsafe {
        if let Ok(hproc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            let mut buf = vec![0u16; 512];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(
                hproc,
                PROCESS_NAME_WIN32,
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok();
            let _ = windows::Win32::Foundation::CloseHandle(hproc);
            if ok && len > 0 {
                let full = String::from_utf16_lossy(&buf[..len as usize]);
                if let Some(name) = PathBuf::from(&full).file_name().and_then(|n| n.to_str()) {
                    return Some(name.to_string());
                }
            }
        }
    }
    None
}

#[derive(Serialize)]
struct RunningApp {
    exe: String,
    title: String,
}

unsafe extern "system" fn enum_apps_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }
    let tlen = GetWindowTextLengthW(hwnd);
    if tlen <= 0 {
        return BOOL(1);
    }
    let mut tbuf = vec![0u16; (tlen + 1) as usize];
    let copied = GetWindowTextW(hwnd, &mut tbuf);
    if copied <= 0 {
        return BOOL(1);
    }
    let title = String::from_utf16_lossy(&tbuf[..copied as usize]);
    if let Some(exe) = get_hwnd_exe(hwnd) {
        let low = exe.to_lowercase();
        if low != "crosshair.exe" && low != "slabs_crosshair.exe" && low != "slabscrosshair.exe" && low != "explorer.exe" {
            let map = &mut *(lparam.0 as *mut BTreeMap<String, String>);
            map.entry(exe).or_insert(title);
        }
    }
    BOOL(1)
}

fn list_running_apps() -> Vec<RunningApp> {
    let mut map: BTreeMap<String, String> = BTreeMap::new();
    unsafe {
        let _ = EnumWindows(Some(enum_apps_proc), LPARAM(&mut map as *mut _ as isize));
    }
    map.into_iter()
        .map(|(exe, title)| RunningApp { exe, title })
        .collect()
}

fn open_image_dialog() -> Option<PathBuf> {
    let mut file_buf = vec![0u16; 1024];
    let filter: Vec<u16> = "Gambar Crosshair (*.png;*.jpg;*.webp;*.bmp;*.gif;*.ico)\0*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif;*.ico\0Semua File (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title = to_wide_null("Pilih Gambar Crosshair");

    let mut ofn = OPENFILENAMEW::default();
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.lpstrFilter = PCWSTR(filter.as_ptr());
    ofn.lpstrFile = PWSTR(file_buf.as_mut_ptr());
    ofn.nMaxFile = file_buf.len() as u32;
    ofn.lpstrTitle = PCWSTR(title.as_ptr());
    ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;

    let ok = unsafe { GetOpenFileNameW(&mut ofn).as_bool() };
    if ok {
        let len = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
        let path_str = String::from_utf16_lossy(&file_buf[..len]);
        if !path_str.is_empty() {
            return Some(PathBuf::from(path_str));
        }
    }
    None
}

fn main() {
    let start_in_tray = std::env::args().any(|a| a == "--tray");
    let initial_cfg = load_config();
    if initial_cfg.run_as_admin && !is_running_as_admin() {
        restart_as_admin(start_in_tray);
        return;
    }

    let config = Arc::new(Mutex::new(initial_cfg));
    let capturing_hotkey = Arc::new(AtomicBool::new(false));
    let picking_pos = Arc::new(AtomicBool::new(false));

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let monitors = Arc::new(Mutex::new(enumerate_monitors()));
    let proxy: EventLoopProxy<UserEvent> = event_loop.create_proxy();

    let (icon_rgba, icon_w, icon_h) = create_app_icon_rgba();
    let win_icon = tao::window::Icon::from_rgba(icon_rgba, icon_w, icon_h).ok();

    let window = WindowBuilder::new()
        .with_title("Slabs Crosshair")
        .with_inner_size(LogicalSize::new(904.0, 522.0))
        .with_decorations(false)
        .with_resizable(false)
        .with_visible(!start_in_tray)
        .with_window_icon(win_icon)
        .build(&event_loop)
        .expect("Failed to create window");

    let cfg_proto = config.clone();
    let html = include_str!("../ui/index.html");
    let proxy_ipc = proxy.clone();
    let webview = WebViewBuilder::new()
        .with_custom_protocol("app".into(), move |_id, req| {
            let path = req.uri().path();
            if path == "/custom.png" {
                let p = cfg_proto.lock().unwrap().custom_image_path.clone();
                if !p.is_empty() {
                    if let Ok(data) = fs::read(&p) {
                        return wry::http::Response::builder()
                            .status(200)
                            .header("Content-Type", "image/png")
                            .header("Cache-Control", "no-store")
                            .header("Access-Control-Allow-Origin", "*")
                            .body(std::borrow::Cow::Owned(data))
                            .unwrap();
                    }
                }
            }
            let (bytes, mime): (&'static [u8], &str) = match path {
                "/logo.png" => (include_bytes!("../assets/logo.png"), "image/png"),
                "/silentialabs.png" => (include_bytes!("../assets/silentialabs.png"), "image/png"),
                _ => (b"", "application/octet-stream"),
            };
            let status = if bytes.is_empty() { 404 } else { 200 };
            wry::http::Response::builder()
                .status(status)
                .header("Content-Type", mime)
                .header("Access-Control-Allow-Origin", "*")
                .body(std::borrow::Cow::Borrowed(bytes))
                .unwrap()
        })
        .with_html(html)
        .with_ipc_handler(move |req| {
            let _ = proxy_ipc.send_event(UserEvent::Ipc(req.body().to_string()));
        })
        .build(&window)
        .expect("Failed to build WebView2");

    // System Tray
    let tray_menu = Menu::new();
    let item_show = MenuItem::with_id("show", "Buka", true, None);
    let item_toggle = MenuItem::with_id("toggle", "Tampilkan / Sembunyikan", true, None);
    let item_about = MenuItem::with_id("about", "Tentang", true, None);
    let item_sep = PredefinedMenuItem::separator();
    let item_quit = MenuItem::with_id("quit", "Keluar", true, None);
    let _ = tray_menu.append_items(&[&item_show, &item_toggle, &item_about, &item_sep, &item_quit]);

    let tray_icon = TrayIconBuilder::new()
        .with_menu(Box::new(tray_menu))
        .with_tooltip("Slabs Crosshair — Aktif")
        .with_icon(create_tray_icon_rgba())
        .build()
        .ok();

    let proxy_tray = proxy.clone();
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let _ = proxy_tray.send_event(UserEvent::TrayMenu(event.id.0));
    }));

    // Global Hotkey + Optional Arrow-Key Nudge + Hide-on-RMB + Foreground App Filter Thread
    {
        let cfg_hk = config.clone();
        let cap_hk = capturing_hotkey.clone();
        let pick_hk = picking_pos.clone();
        let proxy_hk = proxy.clone();

        thread::spawn(move || {
            let mut was_down = [false; 8];
            let mut arrow_cd = [0u8; 4];
            let mut was_nudging = false;
            let mut last_suppressed = false;
            let mut fg_tick: u8 = 0;
            let mut fg_matches = true;
            loop {
                thread::sleep(Duration::from_millis(20));
                if cap_hk.load(Ordering::SeqCst) || pick_hk.load(Ordering::SeqCst) {
                    was_down = [false; 8];
                    continue;
                }
                let (binds, shortcuts_on, arrow_on, hide_rmb, target_exe) = {
                    let c = cfg_hk.lock().unwrap();
                    (
                        [
                            (c.hotkey_vk as i32, c.hotkey_mods),
                            (c.hk_profile_vk as i32, c.hk_profile_mods),
                            (c.hk_style_vk as i32, c.hk_style_mods),
                            (c.hk_color_vk as i32, c.hk_color_mods),
                            (c.hk_capture_vk as i32, c.hk_capture_mods),
                            (c.hk_arrow_vk as i32, c.hk_arrow_mods),
                            (c.hk_size_up_vk as i32, c.hk_size_up_mods),
                            (c.hk_size_down_vk as i32, c.hk_size_down_mods),
                        ],
                        c.shortcuts_enabled,
                        c.arrow_nudge,
                        c.hide_on_rmb,
                        c.target_exe.clone(),
                    )
                };
                if shortcuts_on {
                    let cur_mods = current_mods_mask();
                    for (i, &(vk, req_mods)) in binds.iter().enumerate() {
                        if vk <= 0 {
                            was_down[i] = false;
                            continue;
                        }
                        let key_down = unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 };
                        let is_down = key_down && (cur_mods == req_mods);
                        if is_down && !was_down[i] {
                            let ev = match i {
                                0 => UserEvent::ToggleEnabled,
                                1 => UserEvent::CycleProfile,
                                2 => UserEvent::CycleStyle,
                                3 => UserEvent::CycleColor,
                                4 => UserEvent::ToggleCapture,
                                5 => UserEvent::ToggleArrowNudge,
                                6 => UserEvent::StepSize(1),
                                _ => UserEvent::StepSize(-1),
                            };
                            let _ = proxy_hk.send_event(ev);
                        }
                        was_down[i] = is_down;
                    }
                } else {
                    was_down = [false; 8];
                }

                let rmb_down =
                    hide_rmb && unsafe { (GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16 & 0x8000) != 0 };

                if target_exe.is_empty() {
                    fg_matches = true;
                } else {
                    fg_tick = fg_tick.wrapping_add(1);
                    if fg_tick % 8 == 1 {
                        let fg = unsafe { GetForegroundWindow() };
                        if let Some(exe) = get_hwnd_exe(fg) {
                            let low = exe.to_lowercase();
                            fg_matches = low == target_exe.to_lowercase()
                                || low == "crosshair.exe"
                                || low == "slabs_crosshair.exe"
                                || low == "slabscrosshair.exe";
                        } else {
                            fg_matches = false;
                        }
                    }
                }

                let suppressed = rmb_down || !fg_matches;
                if suppressed != last_suppressed {
                    last_suppressed = suppressed;
                    let _ = proxy_hk.send_event(UserEvent::VisibilitySuppressed(suppressed));
                }

                if arrow_on {
                    let step = if unsafe { (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 } {
                        8
                    } else {
                        1
                    };
                    let dirs = [
                        (VK_LEFT.0 as i32, -step, 0),
                        (VK_RIGHT.0 as i32, step, 0),
                        (VK_UP.0 as i32, 0, -step),
                        (VK_DOWN.0 as i32, 0, step),
                    ];
                    let mut any_down = false;
                    for (i, &(avk, dx, dy)) in dirs.iter().enumerate() {
                        let down = unsafe { (GetAsyncKeyState(avk) as u16 & 0x8000) != 0 };
                        if down {
                            any_down = true;
                            if arrow_cd[i] == 0 || arrow_cd[i] > 10 {
                                let _ = proxy_hk.send_event(UserEvent::ArrowNudge(dx, dy));
                            }
                            arrow_cd[i] = arrow_cd[i].saturating_add(1).min(11);
                        } else {
                            arrow_cd[i] = 0;
                        }
                    }
                    if was_nudging && !any_down {
                        let _ = proxy_hk.send_event(UserEvent::ArrowNudgeDone);
                    }
                    was_nudging = any_down;
                } else if was_nudging {
                    was_nudging = false;
                    arrow_cd = [0; 4];
                    let _ = proxy_hk.send_event(UserEvent::ArrowNudgeDone);
                }
            }
        });
    }

    let mut overlay = CrosshairOverlay::new();
    {
        let c = config.lock().unwrap().clone();
        let m = monitors.lock().unwrap().clone();
        overlay.update(&c, &m);
    }

    let is_admin = is_running_as_admin();
    let push_state = move |wv: &wry::WebView, cfg: &Arc<Mutex<AppConfig>>, mons: &Arc<Mutex<Vec<MonitorInfo>>>| {
        let payload = UiStatePayload {
            config: cfg.lock().unwrap().clone(),
            monitors: mons.lock().unwrap().clone(),
            is_admin,
        };
        if let Ok(json) = serde_json::to_string(&payload) {
            let _ = wv.evaluate_script(&format!(
                "window.__onRustState && window.__onRustState({});",
                json
            ));
        }
    };

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                window.set_visible(false);
            }
            Event::UserEvent(ue) => match ue {
                UserEvent::Ipc(body) => {
                    if let Ok(msg) = serde_json::from_str::<IpcMsg>(&body) {
                        match msg {
                            IpcMsg::Ready => {
                                push_state(&webview, &config, &monitors);
                            }
                            IpcMsg::WinMin => window.set_minimized(true),
                            IpcMsg::WinHide => window.set_visible(false),
                            IpcMsg::WinDrag => {
                                let _ = window.drag_window();
                            }
                            IpcMsg::SaveConfig { config: new_cfg } => {
                                let (autostart_changed, saved_cfg) = {
                                    let mut guard = config.lock().unwrap();
                                    let changed = guard.autostart != new_cfg.autostart;
                                    *guard = new_cfg;
                                    guard.sync_active_to_profile();
                                    save_config(&guard);
                                    (changed, guard.clone())
                                };
                                if autostart_changed {
                                    sync_autostart(saved_cfg.autostart);
                                }
                                let mons = monitors.lock().unwrap().clone();
                                overlay.update(&saved_cfg, &mons);
                                if let Some(ref ti) = tray_icon {
                                    let tip = if saved_cfg.enabled {
                                        "Slabs Crosshair — Aktif"
                                    } else {
                                        "Slabs Crosshair — Nonaktif"
                                    };
                                    let _ = ti.set_tooltip(Some(tip));
                                }
                            }
                            IpcMsg::SwitchProfile { index } => {
                                let c = {
                                    let mut guard = config.lock().unwrap();
                                    guard.load_profile(index);
                                    save_config(&guard);
                                    guard.clone()
                                };
                                let mons = monitors.lock().unwrap().clone();
                                overlay.invalidate_custom_cache();
                                overlay.update(&c, &mons);
                                push_state(&webview, &config, &monitors);
                            }
                            IpcMsg::ListApps => {
                                let apps = list_running_apps();
                                if let Ok(json) = serde_json::to_string(&apps) {
                                    let _ = webview.evaluate_script(&format!(
                                        "window.__onRustApps && window.__onRustApps({});",
                                        json
                                    ));
                                }
                            }
                            IpcMsg::RefreshMonitors => {
                                let new_mons = enumerate_monitors();
                                *monitors.lock().unwrap() = new_mons.clone();
                                let c = config.lock().unwrap().clone();
                                overlay.update(&c, &new_mons);
                                push_state(&webview, &config, &monitors);
                            }
                            IpcMsg::PickPos => {
                                if picking_pos.swap(true, Ordering::SeqCst) {
                                    return;
                                }
                                window.set_minimized(true);
                                let pick_flag = picking_pos.clone();
                                let p = proxy.clone();
                                thread::spawn(move || {
                                    while unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 } {
                                        thread::sleep(Duration::from_millis(15));
                                    }
                                    loop {
                                        thread::sleep(Duration::from_millis(15));
                                        if unsafe { (GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16 & 0x8000) != 0 } {
                                            pick_flag.store(false, Ordering::SeqCst);
                                            let _ = p.send_event(UserEvent::PickedPosition(i32::MIN, i32::MIN));
                                            break;
                                        }
                                        if unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 } {
                                            let mut pt = POINT::default();
                                            unsafe {
                                                let _ = GetCursorPos(&mut pt);
                                            }
                                            pick_flag.store(false, Ordering::SeqCst);
                                            let _ = p.send_event(UserEvent::PickedPosition(pt.x, pt.y));
                                            break;
                                        }
                                    }
                                });
                            }
                            IpcMsg::PickCustomImage => {
                                if let Some(src_path) = open_image_dialog() {
                                    let dest_dir = data_dir();
                                    let _ = fs::create_dir_all(&dest_dir);
                                    let dest = dest_dir.join("custom_crosshair.png");
                                    if let Ok(img) = image::open(&src_path) {
                                        if img.save(&dest).is_ok() {
                                            let c = {
                                                let mut guard = config.lock().unwrap();
                                                guard.style = "custom".to_string();
                                                guard.enabled = true;
                                                guard.custom_image_path = dest.to_string_lossy().to_string();
                                                save_config(&guard);
                                                guard.clone()
                                            };
                                            let mons = monitors.lock().unwrap().clone();
                                            overlay.invalidate_custom_cache();
                                            overlay.update(&c, &mons);
                                            push_state(&webview, &config, &monitors);
                                        }
                                    }
                                }
                            }
                            IpcMsg::CaptureHotkey { target } => {
                                if capturing_hotkey.swap(true, Ordering::SeqCst) {
                                    return;
                                }
                                let cap_flag = capturing_hotkey.clone();
                                let p = proxy.clone();
                                thread::spawn(move || {
                                    let candidates: Vec<u32> = (0x70..=0x7B)
                                        .chain(0x41..=0x5A)
                                        .chain(0x30..=0x39)
                                        .chain([0x2D, 0x2E, 0x24, 0x23, 0x21, 0x22, 0x20, 0x09, 0xC0])
                                        .collect();
                                    thread::sleep(Duration::from_millis(180));
                                    'outer: loop {
                                        thread::sleep(Duration::from_millis(15));
                                        if unsafe { (GetAsyncKeyState(VK_ESCAPE.0 as i32) as u16 & 0x8000) != 0 } {
                                            cap_flag.store(false, Ordering::SeqCst);
                                            let _ = p.send_event(UserEvent::CapturedHotkey(target, 0, 0, String::new()));
                                            break;
                                        }
                                        for &vk in &candidates {
                                            if unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 } {
                                                let mods = current_mods_mask();
                                                cap_flag.store(false, Ordering::SeqCst);
                                                let _ = p.send_event(UserEvent::CapturedHotkey(
                                                    target,
                                                    vk,
                                                    mods,
                                                    format_hotkey_label(mods, vk),
                                                ));
                                                break 'outer;
                                            }
                                        }
                                    }
                                });
                            }
                            IpcMsg::ClearHotkey { target } => {
                                {
                                    let mut guard = config.lock().unwrap();
                                    match target.as_str() {
                                        "profile" => { guard.hk_profile_vk = 0; guard.hk_profile_mods = 0; guard.hk_profile_label.clear(); }
                                        "style" => { guard.hk_style_vk = 0; guard.hk_style_mods = 0; guard.hk_style_label.clear(); }
                                        "color" => { guard.hk_color_vk = 0; guard.hk_color_mods = 0; guard.hk_color_label.clear(); }
                                        "capture" => { guard.hk_capture_vk = 0; guard.hk_capture_mods = 0; guard.hk_capture_label.clear(); }
                                        "arrow" => { guard.hk_arrow_vk = 0; guard.hk_arrow_mods = 0; guard.hk_arrow_label.clear(); }
                                        "size_up" => { guard.hk_size_up_vk = 0; guard.hk_size_up_mods = 0; guard.hk_size_up_label.clear(); }
                                        "size_down" => { guard.hk_size_down_vk = 0; guard.hk_size_down_mods = 0; guard.hk_size_down_label.clear(); }
                                        _ => {}
                                    }
                                    save_config(&guard);
                                }
                                push_state(&webview, &config, &monitors);
                            }
                            IpcMsg::RestartAsAdmin => {
                                overlay.destroy();
                                restart_as_admin(false);
                                *control_flow = ControlFlow::Exit;
                            }
                            IpcMsg::OpenUrl { url } => {
                                if url.starts_with("https://") {
                                    let url_w = to_wide_null(&url);
                                    unsafe {
                                        let _ = ShellExecuteW(
                                            None,
                                            w!("open"),
                                            PCWSTR(url_w.as_ptr()),
                                            None,
                                            None,
                                            SW_SHOWNORMAL,
                                        );
                                    }
                                }
                            }
                            IpcMsg::CheckUpdate => {
                                let p = proxy.clone();
                                thread::spawn(move || {
                                    let out = Command::new("curl.exe")
                                        .args([
                                            "-fsSL",
                                            "--max-time",
                                            "8",
                                            "https://silentialabs.my.id/software/SlabsCrosshair/version.json",
                                        ])
                                        .creation_flags(CREATE_NO_WINDOW)
                                        .output();
                                    match out {
                                        Ok(res) if res.status.success() => {
                                            let body = String::from_utf8_lossy(&res.stdout);
                                            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&body) {
                                                let remote_ver = val.get("version").and_then(|v| v.as_str()).unwrap_or(APP_VERSION);
                                                let newer = is_newer_version(remote_ver, APP_VERSION);
                                                let payload = serde_json::json!({
                                                    "ok": true,
                                                    "hasUpdate": newer,
                                                    "version": remote_ver,
                                                    "current": APP_VERSION,
                                                    "url": val.get("url").and_then(|v| v.as_str()).unwrap_or("https://silentialabs.my.id/software/SlabsCrosshair/"),
                                                    "downloadUrl": val.get("downloadUrl").and_then(|v| v.as_str()).unwrap_or(""),
                                                    "notes": val.get("notes").and_then(|v| v.as_str()).unwrap_or("")
                                                });
                                                let _ = p.send_event(UserEvent::UpdateResult(payload.to_string()));
                                            } else {
                                                let _ = p.send_event(UserEvent::UpdateResult(
                                                    serde_json::json!({"ok": false}).to_string(),
                                                ));
                                            }
                                        }
                                        _ => {
                                            let _ = p.send_event(UserEvent::UpdateResult(
                                                serde_json::json!({"ok": false}).to_string(),
                                            ));
                                        }
                                    }
                                });
                            }
                            IpcMsg::DownloadUpdate { url } => {
                                if !url.starts_with("https://") {
                                    return;
                                }
                                let p = proxy.clone();
                                thread::spawn(move || {
                                    let tmp = std::env::temp_dir().join("SlabsCrosshair-Setup-Update.exe");
                                    let out = Command::new("curl.exe")
                                        .args(["-fsSL", "--max-time", "45", "-o"])
                                        .arg(&tmp)
                                        .arg(&url)
                                        .creation_flags(CREATE_NO_WINDOW)
                                        .output();
                                    match out {
                                        Ok(res) if res.status.success() && tmp.exists() => {
                                            let exe_w = to_wide_null(&tmp.to_string_lossy());
                                            let args_w = to_wide_null("/autoupdate");
                                            unsafe {
                                                let _ = ShellExecuteW(
                                                    None,
                                                    w!("open"),
                                                    PCWSTR(exe_w.as_ptr()),
                                                    PCWSTR(args_w.as_ptr()),
                                                    None,
                                                    SW_SHOWNORMAL,
                                                );
                                            }
                                            let _ = p.send_event(UserEvent::TrayMenu("quit".to_string()));
                                        }
                                        _ => {
                                            let _ = p.send_event(UserEvent::UpdateFailed(
                                                "Gagal mengunduh file installer update.".to_string(),
                                            ));
                                        }
                                    }
                                });
                            }
                            IpcMsg::Quit => {
                                overlay.destroy();
                                *control_flow = ControlFlow::Exit;
                            }
                        }
                    }
                }
                UserEvent::ToggleEnabled => {
                    let c = {
                        let mut guard = config.lock().unwrap();
                        guard.enabled = !guard.enabled;
                        save_config(&guard);
                        guard.clone()
                    };
                    let mons = monitors.lock().unwrap().clone();
                    overlay.update(&c, &mons);
                    if let Some(ref ti) = tray_icon {
                        let tip = if c.enabled {
                            "Slabs Crosshair — Aktif"
                        } else {
                            "Slabs Crosshair — Nonaktif"
                        };
                        let _ = ti.set_tooltip(Some(tip));
                    }
                    push_state(&webview, &config, &monitors);
                }
                UserEvent::CycleProfile => {
                    let c = {
                        let mut guard = config.lock().unwrap();
                        let next = (guard.active_profile + 1) % 3;
                        guard.load_profile(next);
                        save_config(&guard);
                        guard.clone()
                    };
                    let mons = monitors.lock().unwrap().clone();
                    overlay.invalidate_custom_cache();
                    overlay.update(&c, &mons);
                    push_state(&webview, &config, &monitors);
                }
                UserEvent::CycleStyle => {
                    const STYLES: [&str; 7] = ["cross", "dot", "circle", "circle_cross", "t_shape", "x_mark", "bracket"];
                    let c = {
                        let mut guard = config.lock().unwrap();
                        let cur = STYLES.iter().position(|&s| s == guard.style).unwrap_or(0);
                        guard.style = STYLES[(cur + 1) % STYLES.len()].to_string();
                        guard.sync_active_to_profile();
                        save_config(&guard);
                        guard.clone()
                    };
                    let mons = monitors.lock().unwrap().clone();
                    overlay.update(&c, &mons);
                    push_state(&webview, &config, &monitors);
                }
                UserEvent::CycleColor => {
                    const COLORS: [&str; 6] = ["#00FF88", "#00E5FF", "#FFFFFF", "#FF3B5C", "#FFE600", "#FF4DFF"];
                    let c = {
                        let mut guard = config.lock().unwrap();
                        let cur = COLORS.iter().position(|&col| col.eq_ignore_ascii_case(&guard.color)).unwrap_or(0);
                        guard.color = COLORS[(cur + 1) % COLORS.len()].to_string();
                        guard.sync_active_to_profile();
                        save_config(&guard);
                        guard.clone()
                    };
                    let mons = monitors.lock().unwrap().clone();
                    overlay.update(&c, &mons);
                    push_state(&webview, &config, &monitors);
                }
                UserEvent::ToggleCapture => {
                    let c = {
                        let mut guard = config.lock().unwrap();
                        guard.show_in_capture = !guard.show_in_capture;
                        save_config(&guard);
                        guard.clone()
                    };
                    let mons = monitors.lock().unwrap().clone();
                    overlay.update(&c, &mons);
                    push_state(&webview, &config, &monitors);
                }
                UserEvent::ToggleArrowNudge => {
                    {
                        let mut guard = config.lock().unwrap();
                        guard.arrow_nudge = !guard.arrow_nudge;
                        save_config(&guard);
                    }
                    push_state(&webview, &config, &monitors);
                }
                UserEvent::StepSize(delta) => {
                    let c = {
                        let mut guard = config.lock().unwrap();
                        let next = (guard.size as i32 + delta).clamp(2, 42) as u32;
                        guard.size = next;
                        guard.sync_active_to_profile();
                        save_config(&guard);
                        guard.clone()
                    };
                    let mons = monitors.lock().unwrap().clone();
                    overlay.update(&c, &mons);
                    push_state(&webview, &config, &monitors);
                }
                UserEvent::VisibilitySuppressed(suppressed) => {
                    let c = config.lock().unwrap().clone();
                    overlay.set_suppressed(suppressed, &c);
                }
                UserEvent::ArrowNudge(dx, dy) => {
                    let c = {
                        let mut guard = config.lock().unwrap();
                        guard.offset_x += dx;
                        guard.offset_y += dy;
                        guard.clone()
                    };
                    let mons = monitors.lock().unwrap().clone();
                    overlay.move_position(&c, &mons);
                    let _ = webview.evaluate_script(&format!(
                        "window.__onRustPos && window.__onRustPos({}, {});",
                        c.offset_x, c.offset_y
                    ));
                }
                UserEvent::ArrowNudgeDone => {
                    let guard = config.lock().unwrap();
                    save_config(&guard);
                }
                UserEvent::PickedPosition(x, y) => {
                    window.set_minimized(false);
                    window.set_focus();
                    if x != i32::MIN {
                        let mons = monitors.lock().unwrap().clone();
                        let mon_idx = mons
                            .iter()
                            .position(|m| {
                                x >= m.left
                                    && x < m.left + m.width
                                    && y >= m.top
                                    && y < m.top + m.height
                            })
                            .unwrap_or(0);
                        let m = &mons[mon_idx];
                        let c = {
                            let mut guard = config.lock().unwrap();
                            guard.monitor_index = mon_idx;
                            guard.offset_x = x - m.center_x;
                            guard.offset_y = y - m.center_y;
                            save_config(&guard);
                            guard.clone()
                        };
                        overlay.update(&c, &mons);
                    }
                    push_state(&webview, &config, &monitors);
                }
                UserEvent::CapturedHotkey(target, vk, mods, label) => {
                    if vk > 0 {
                        let mut guard = config.lock().unwrap();
                        match target.as_str() {
                            "profile" => { guard.hk_profile_vk = vk; guard.hk_profile_mods = mods; guard.hk_profile_label = label; }
                            "style" => { guard.hk_style_vk = vk; guard.hk_style_mods = mods; guard.hk_style_label = label; }
                            "color" => { guard.hk_color_vk = vk; guard.hk_color_mods = mods; guard.hk_color_label = label; }
                            "capture" => { guard.hk_capture_vk = vk; guard.hk_capture_mods = mods; guard.hk_capture_label = label; }
                            "arrow" => { guard.hk_arrow_vk = vk; guard.hk_arrow_mods = mods; guard.hk_arrow_label = label; }
                            "size_up" => { guard.hk_size_up_vk = vk; guard.hk_size_up_mods = mods; guard.hk_size_up_label = label; }
                            "size_down" => { guard.hk_size_down_vk = vk; guard.hk_size_down_mods = mods; guard.hk_size_down_label = label; }
                            _ => { guard.hotkey_vk = vk; guard.hotkey_mods = mods; guard.hotkey_label = label; }
                        }
                        save_config(&guard);
                    }
                    push_state(&webview, &config, &monitors);
                }
                UserEvent::UpdateResult(json) => {
                    let _ = webview.evaluate_script(&format!(
                        "window.__onRustUpdateResult && window.__onRustUpdateResult({});",
                        json
                    ));
                }
                UserEvent::UpdateFailed(msg) => {
                    let _ = webview.evaluate_script(&format!(
                        "window.__onRustUpdateFailed && window.__onRustUpdateFailed({});",
                        serde_json::to_string(&msg).unwrap_or_else(|_| "\"Error\"".into())
                    ));
                }
                UserEvent::TrayMenu(id) => match id.as_str() {
                    "show" => {
                        window.set_visible(true);
                        window.set_minimized(false);
                        window.set_focus();
                    }
                    "toggle" => {
                        let _ = proxy.send_event(UserEvent::ToggleEnabled);
                    }
                    "about" => {
                        window.set_visible(true);
                        window.set_minimized(false);
                        window.set_focus();
                        let _ = webview.evaluate_script("window.__onRustNav && window.__onRustNav('about');");
                    }
                    "quit" => {
                        overlay.destroy();
                        *control_flow = ControlFlow::Exit;
                    }
                    _ => {}
                },
            },
            _ => {}
        }
    });
}
