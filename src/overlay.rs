use crate::config::AppConfig;
use crate::monitors::MonitorInfo;
use image::{imageops::FilterType, RgbaImage};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, AC_SRC_ALPHA,
    AC_SRC_OVER, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DIB_RGB_COLORS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SetWindowDisplayAffinity,
    SetWindowPos, ShowWindow, UpdateLayeredWindow, HTTRANSPARENT, HWND_NOTOPMOST, HWND_TOPMOST,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA,
    WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WM_NCHITTEST, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

const CANVAS_SIZE: i32 = 260;

pub struct CrosshairOverlay {
    hwnd: HWND,
    class_registered: bool,
    cached_custom: Option<(String, RgbaImage)>,
    cached_resized: Option<(String, u32, RgbaImage)>,
    suppressed: bool,
}

impl CrosshairOverlay {
    pub fn new() -> Self {
        Self {
            hwnd: HWND::default(),
            class_registered: false,
            cached_custom: None,
            cached_resized: None,
            suppressed: false,
        }
    }

    pub fn set_suppressed(&mut self, suppressed: bool, cfg: &AppConfig) {
        if self.suppressed == suppressed {
            return;
        }
        self.suppressed = suppressed;
        if self.hwnd.0 != std::ptr::null_mut() {
            unsafe {
                let show = cfg.enabled && !suppressed;
                let _ = ShowWindow(self.hwnd, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
        }
    }

    fn ensure_window(&mut self) {
        if self.hwnd.0 != std::ptr::null_mut() {
            return;
        }
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            if !self.class_registered {
                let wc = WNDCLASSW {
                    lpfnWndProc: Some(overlay_wnd_proc),
                    hInstance: hinst.into(),
                    lpszClassName: w!("SlabsCrosshairOverlay"),
                    ..Default::default()
                };
                RegisterClassW(&wc);
                self.class_registered = true;
            }
            let ex = WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE
                | WS_EX_LAYERED
                | WS_EX_TRANSPARENT;
            self.hwnd = CreateWindowExW(
                ex,
                w!("SlabsCrosshairOverlay"),
                w!(""),
                WS_POPUP,
                0,
                0,
                CANVAS_SIZE,
                CANVAS_SIZE,
                None,
                None,
                hinst,
                None,
            )
            .unwrap_or_default();
        }
    }

    pub fn invalidate_custom_cache(&mut self) {
        self.cached_custom = None;
        self.cached_resized = None;
    }

    pub fn move_position(&self, cfg: &AppConfig, monitors: &[MonitorInfo]) {
        if !cfg.enabled || self.hwnd.0 == std::ptr::null_mut() {
            return;
        }
        let mon = monitors
            .get(cfg.monitor_index)
            .or_else(|| monitors.first())
            .cloned()
            .unwrap_or(MonitorInfo {
                index: 0,
                name: "Monitor 1".into(),
                left: 0,
                top: 0,
                width: 1920,
                height: 1080,
                center_x: 960,
                center_y: 540,
                is_primary: true,
            });
        let target_x = mon.center_x + cfg.offset_x - CANVAS_SIZE / 2;
        let target_y = mon.center_y + cfg.offset_y - CANVAS_SIZE / 2;
        unsafe {
            let z_hwnd = if cfg.z_topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
            let _ = SetWindowPos(
                self.hwnd,
                z_hwnd,
                target_x,
                target_y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }

    pub fn update(&mut self, cfg: &AppConfig, monitors: &[MonitorInfo]) {
        if !cfg.enabled || self.suppressed {
            if self.hwnd.0 != std::ptr::null_mut() {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                }
            }
            if !cfg.enabled {
                return;
            }
        }

        self.ensure_window();
        if self.hwnd.0 == std::ptr::null_mut() {
            return;
        }

        let mon = monitors
            .get(cfg.monitor_index)
            .or_else(|| monitors.first())
            .cloned()
            .unwrap_or(MonitorInfo {
                index: 0,
                name: "Monitor 1".into(),
                left: 0,
                top: 0,
                width: 1920,
                height: 1080,
                center_x: 960,
                center_y: 540,
                is_primary: true,
            });

        let target_x = mon.center_x + cfg.offset_x - CANVAS_SIZE / 2;
        let target_y = mon.center_y + cfg.offset_y - CANVAS_SIZE / 2;

        if cfg.style == "custom" && !cfg.custom_image_path.is_empty() {
            let need_reload = match &self.cached_custom {
                Some((p, _)) => p != &cfg.custom_image_path,
                None => true,
            };
            if need_reload {
                let max_dim = (CANVAS_SIZE - 8) as u32;
                self.cached_custom = image::open(&cfg.custom_image_path).ok().map(|img| {
                    let shrunk = if img.width() > max_dim || img.height() > max_dim {
                        img.resize(max_dim, max_dim, FilterType::Triangle)
                    } else {
                        img
                    };
                    (cfg.custom_image_path.clone(), shrunk.to_rgba8())
                });
                self.cached_resized = None;
            }
            if let Some((_, ref base_img)) = self.cached_custom {
                let target = (cfg.size.clamp(4, 42) * 5).min((CANVAS_SIZE - 8) as u32);
                let need_resize = match &self.cached_resized {
                    Some((p, sz, _)) => p != &cfg.custom_image_path || *sz != target,
                    None => true,
                };
                if need_resize {
                    let r = image::imageops::resize(base_img, target, target, FilterType::Triangle);
                    self.cached_resized = Some((cfg.custom_image_path.clone(), target, r));
                }
            }
        }
        let custom_ref = self.cached_resized.as_ref().map(|(_, _, im)| im);
        let pixels = render_crosshair_bgra(cfg, custom_ref);
        unsafe {
            let z_hwnd = if cfg.z_topmost {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            };
            let _ = SetWindowPos(
                self.hwnd,
                z_hwnd,
                target_x,
                target_y,
                CANVAS_SIZE,
                CANVAS_SIZE,
                SWP_NOACTIVATE,
            );
            apply_layered_bgra(self.hwnd, &pixels, CANVAS_SIZE, CANVAS_SIZE);
            let affinity = if cfg.show_in_capture {
                WDA_NONE
            } else {
                WDA_EXCLUDEFROMCAPTURE
            };
            let _ = SetWindowDisplayAffinity(self.hwnd, affinity);
            if !self.suppressed {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    self.hwnd,
                    z_hwnd,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    pub fn destroy(&mut self) {
        if self.hwnd.0 != std::ptr::null_mut() {
            unsafe {
                let _ = DestroyWindow(self.hwnd);
            }
            self.hwnd = HWND::default();
        }
    }
}

impl Drop for CrosshairOverlay {
    fn drop(&mut self) {
        self.destroy();
    }
}

unsafe extern "system" fn overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_NCHITTEST {
        return LRESULT(HTTRANSPARENT as isize);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn apply_layered_bgra(hwnd: HWND, bgra: &[u8], w: i32, h: i32) {
    let hdc_screen = windows::Win32::Graphics::Gdi::GetDC(None);
    let hdc_mem = CreateCompatibleDC(hdc_screen);
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h, // top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    if let Ok(hbmp) = CreateDIBSection(hdc_screen, &bmi, DIB_RGB_COLORS, &mut bits, None, 0) {
        if !bits.is_null() {
            std::ptr::copy_nonoverlapping(bgra.as_ptr(), bits as *mut u8, (w * h * 4) as usize);
            let old = SelectObject(hdc_mem, hbmp);
            let pt_src = POINT { x: 0, y: 0 };
            let sz = SIZE { cx: w, cy: h };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                hdc_screen,
                None,
                Some(&sz),
                hdc_mem,
                Some(&pt_src),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            SelectObject(hdc_mem, old);
        }
        let _ = DeleteObject(hbmp);
    }
    let _ = DeleteDC(hdc_mem);
    windows::Win32::Graphics::Gdi::ReleaseDC(None, hdc_screen);
}

fn parse_hex_color(hex: &str) -> (u8, u8, u8) {
    let clean = hex.trim().trim_start_matches('#');
    if clean.len() == 6 {
        let r = u8::from_str_radix(&clean[0..2], 16).unwrap_or(0);
        let g = u8::from_str_radix(&clean[2..4], 16).unwrap_or(255);
        let b = u8::from_str_radix(&clean[4..6], 16).unwrap_or(136);
        return (r, g, b);
    }
    (0, 255, 136)
}

fn render_crosshair_bgra(cfg: &AppConfig, custom_img: Option<&RgbaImage>) -> Vec<u8> {
    let w = CANVAS_SIZE;
    let h = CANVAS_SIZE;
    let mut buf = vec![0u8; (w * h * 4) as usize];
    let alpha_scale = (cfg.opacity.clamp(5, 100) as f32) / 100.0;
    let (cr, cg, cb) = parse_hex_color(&cfg.color);

    if cfg.style == "custom" {
        if let Some(resized) = custom_img {
            let rw = resized.width() as i32;
            let rh = resized.height() as i32;
            let ox = (w - rw) / 2;
            let oy = (h - rh) / 2;
            for py in 0..rh {
                for px in 0..rw {
                    let p = resized.get_pixel(px as u32, py as u32);
                    let a = ((p[3] as f32) * alpha_scale) as u8;
                    if a == 0 {
                        continue;
                    }
                    let (r, g, b) = if cfg.custom_tint {
                        // Preserve dark outlines while tinting bright pixels with chosen color
                        let lum = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) / 255.0;
                        ((cr as f32 * lum) as u8, (cg as f32 * lum) as u8, (cb as f32 * lum) as u8)
                    } else {
                        (p[0], p[1], p[2])
                    };
                    let idx = (((oy + py) * w + (ox + px)) * 4) as usize;
                    let af = a as f32 / 255.0;
                    buf[idx] = (b as f32 * af) as u8;
                    buf[idx + 1] = (g as f32 * af) as u8;
                    buf[idx + 2] = (r as f32 * af) as u8;
                    buf[idx + 3] = a;
                }
            }
            return buf;
        }
    }

    let main_a = (255.0 * alpha_scale) as u8;
    let out_a = (235.0 * alpha_scale) as u8;

    let mut mask = vec![0u8; (w * h) as usize]; // 0 = empty, 1 = fill

    let set_mask = |m: &mut [u8], x: i32, y: i32| {
        if x >= 1 && x < w - 1 && y >= 1 && y < h - 1 {
            m[(y * w + x) as usize] = 1;
        }
    };

    let fill_rect = |m: &mut [u8], x0: i32, y0: i32, x1: i32, y1: i32| {
        for y in y0..y1 {
            for x in x0..x1 {
                set_mask(m, x, y);
            }
        }
    };

    let cx = w / 2;
    let cy = h / 2;
    let len = cfg.size.clamp(1, 90) as i32;
    let thick = cfg.thickness.clamp(1, 20) as i32;
    let gap = cfg.gap.clamp(0, 60) as i32;
    let t_half = thick / 2;
    let t_rem = thick - t_half;

    match cfg.style.as_str() {
        "dot" => {
            let r = cfg.dot_size.max(cfg.size / 2).clamp(1, 30) as f32;
            for y in (cy - 40)..=(cy + 40) {
                for x in (cx - 40)..=(cx + 40) {
                    let dx = (x - cx) as f32;
                    let dy = (y - cy) as f32;
                    if (dx * dx + dy * dy).sqrt() <= r {
                        set_mask(&mut mask, x, y);
                    }
                }
            }
        }
        "circle" | "circle_cross" => {
            let r = (len + gap).clamp(4, 100) as f32;
            let half_t = (thick as f32) * 0.5;
            let ri = (r + 4.0) as i32;
            for y in (cy - ri)..=(cy + ri) {
                for x in (cx - ri)..=(cx + ri) {
                    let dx = (x - cx) as f32;
                    let dy = (y - cy) as f32;
                    let dist = (dx * dx + dy * dy).sqrt();
                    if (dist - r).abs() <= half_t {
                        set_mask(&mut mask, x, y);
                    }
                }
            }
            if cfg.style == "circle_cross" {
                let tick = (len / 2).max(3);
                fill_rect(&mut mask, cx - t_half, cy - gap - tick, cx + t_rem, cy - gap);
                fill_rect(&mut mask, cx - t_half, cy + gap, cx + t_rem, cy + gap + tick);
                fill_rect(&mut mask, cx - gap - tick, cy - t_half, cx - gap, cy + t_rem);
                fill_rect(&mut mask, cx + gap, cy - t_half, cx + gap + tick, cy + t_rem);
            }
        }
        "t_shape" => {
            fill_rect(&mut mask, cx - t_half, cy + gap, cx + t_rem, cy + gap + len);
            fill_rect(&mut mask, cx - gap - len, cy - t_half, cx - gap, cy + t_rem);
            fill_rect(&mut mask, cx + gap, cy - t_half, cx + gap + len, cy + t_rem);
        }
        "x_mark" => {
            let ht = (thick as f32) * 0.55;
            let reach = gap + len;
            for dy in -reach..=reach {
                for dx in -reach..=reach {
                    let dist = ((dx * dx + dy * dy) as f32).sqrt();
                    if dist >= gap as f32 && dist <= reach as f32 {
                        let d1 = ((dx - dy).abs() as f32) / std::f32::consts::SQRT_2;
                        let d2 = ((dx + dy).abs() as f32) / std::f32::consts::SQRT_2;
                        if d1 <= ht || d2 <= ht {
                            set_mask(&mut mask, cx + dx, cy + dy);
                        }
                    }
                }
            }
        }
        "bracket" => {
            let r = (gap + len).clamp(6, 90);
            let arm = (len / 2 + 3).max(4);
            // Top-left, top-right, bottom-left, bottom-right brackets
            fill_rect(&mut mask, cx - r, cy - r, cx - r + arm, cy - r + thick);
            fill_rect(&mut mask, cx - r, cy - r, cx - r + thick, cy - r + arm);
            fill_rect(&mut mask, cx + r - arm, cy - r, cx + r, cy - r + thick);
            fill_rect(&mut mask, cx + r - thick, cy - r, cx + r, cy - r + arm);
            fill_rect(&mut mask, cx - r, cy + r - thick, cx - r + arm, cy + r);
            fill_rect(&mut mask, cx - r, cy + r - arm, cx - r + thick, cy + r);
            fill_rect(&mut mask, cx + r - arm, cy + r - thick, cx + r, cy + r);
            fill_rect(&mut mask, cx + r - thick, cy + r - arm, cx + r, cy + r);
        }
        _ => {
            // Classic Plus Crosshair
            fill_rect(&mut mask, cx - t_half, cy - gap - len, cx + t_rem, cy - gap);
            fill_rect(&mut mask, cx - t_half, cy + gap, cx + t_rem, cy + gap + len);
            fill_rect(&mut mask, cx - gap - len, cy - t_half, cx - gap, cy + t_rem);
            fill_rect(&mut mask, cx + gap, cy - t_half, cx + gap + len, cy + t_rem);
        }
    }

    if cfg.center_dot && cfg.style != "dot" {
        let ds = cfg.dot_size.clamp(1, 16) as i32;
        let d_half = ds / 2;
        let d_rem = ds - d_half;
        fill_rect(&mut mask, cx - d_half, cy - d_half, cx + d_rem, cy + d_rem);
    }

    let out_r = if cfg.outline {
        cfg.outline_thickness.clamp(1, 3) as i32
    } else {
        0
    };

    for y in 0..h {
        for x in 0..w {
            let idx = (y * w + x) as usize;
            let p_idx = idx * 4;
            if mask[idx] == 1 {
                let af = main_a as f32 / 255.0;
                buf[p_idx] = (cb as f32 * af) as u8;
                buf[p_idx + 1] = (cg as f32 * af) as u8;
                buf[p_idx + 2] = (cr as f32 * af) as u8;
                buf[p_idx + 3] = main_a;
            } else if out_r > 0 {
                let mut has_neighbor = false;
                'nb: for oy in -out_r..=out_r {
                    for ox in -out_r..=out_r {
                        let nx = x + ox;
                        let ny = y + oy;
                        if nx >= 0 && nx < w && ny >= 0 && ny < h {
                            if mask[(ny * w + nx) as usize] == 1 {
                                has_neighbor = true;
                                break 'nb;
                            }
                        }
                    }
                }
                if has_neighbor {
                    // Black outline (0, 0, 0, out_a) premultiplied = (0, 0, 0, out_a)
                    buf[p_idx] = 0;
                    buf[p_idx + 1] = 0;
                    buf[p_idx + 2] = 0;
                    buf[p_idx + 3] = out_a;
                }
            }
        }
    }

    buf
}
