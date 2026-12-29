use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CrosshairProfile {
    pub name: String,
    pub style: String,
    pub color: String,
    pub opacity: u8,
    pub size: u32,
    pub thickness: u32,
    pub gap: u32,
    pub center_dot: bool,
    pub dot_size: u32,
    pub outline: bool,
    pub outline_thickness: u32,
    pub custom_image_path: String,
    pub custom_tint: bool,
}

impl Default for CrosshairProfile {
    fn default() -> Self {
        Self {
            name: "Profil 1".to_string(),
            style: "cross".to_string(),
            color: "#00FF88".to_string(),
            opacity: 100,
            size: 8,
            thickness: 2,
            gap: 4,
            center_dot: true,
            dot_size: 2,
            outline: true,
            outline_thickness: 1,
            custom_image_path: String::new(),
            custom_tint: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub theme: String,             // "dark" | "light"
    pub lang: String,              // "id" | "en"
    pub enabled: bool,             // show/hide crosshair
    pub shortcuts_enabled: bool,   // master switch for all global shortcuts
    pub hotkey_vk: u32,            // default 0x76 (F7) - Toggle crosshair
    pub hotkey_label: String,      // "F7"
    pub hk_profile_vk: u32,        // 0 = none - Next profile
    pub hk_profile_label: String,  // ""
    pub hotkey_mods: u32,          // bitmask: 1=Ctrl, 2=Alt, 4=Shift
    pub hk_profile_mods: u32,
    pub hk_style_mods: u32,
    pub hk_color_mods: u32,
    pub hk_capture_mods: u32,
    pub hk_arrow_mods: u32,
    pub hk_size_up_mods: u32,
    pub hk_size_down_mods: u32,
    pub hk_style_vk: u32,          // 0 = none - Next shape
    pub hk_style_label: String,
    pub hk_color_vk: u32,          // 0 = none - Next color
    pub hk_color_label: String,
    pub hk_capture_vk: u32,        // 0 = none - Toggle capture visibility
    pub hk_capture_label: String,
    pub hk_arrow_vk: u32,          // 0 = none - Toggle arrow_nudge on/off
    pub hk_arrow_label: String,
    pub hk_size_up_vk: u32,        // 0 = none - Increase size
    pub hk_size_up_label: String,
    pub hk_size_down_vk: u32,      // 0 = none - Decrease size
    pub hk_size_down_label: String,
    pub autostart: bool,
    pub run_as_admin: bool,
    pub monitor_index: usize,
    pub offset_x: i32,
    pub offset_y: i32,
    pub z_topmost: bool,           // Z-order topmost
    pub arrow_nudge: bool,         // allow global arrow keys to move X/Y
    pub hide_on_rmb: bool,         // hide while holding right mouse button (ADS)
    pub show_in_capture: bool,     // visible in screenshots, screen recordings, & live streams
    pub target_exe: String,        // empty = Global, else e.g. "VALORANT-Win64-Shipping.exe"
    pub active_profile: usize,     // 0..=2
    pub profiles: Vec<CrosshairProfile>,
    pub style: String,
    pub color: String,
    pub opacity: u8,
    pub size: u32,
    pub thickness: u32,
    pub gap: u32,
    pub center_dot: bool,
    pub dot_size: u32,
    pub outline: bool,
    pub outline_thickness: u32,
    pub custom_image_path: String,
    pub custom_tint: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        let p1 = CrosshairProfile {
            name: "Profil 1".to_string(),
            ..Default::default()
        };
        let p2 = CrosshairProfile {
            name: "Profil 2".to_string(),
            style: "dot".to_string(),
            color: "#FFFFFF".to_string(),
            size: 4,
            dot_size: 3,
            ..Default::default()
        };
        let p3 = CrosshairProfile {
            name: "Profil 3".to_string(),
            style: "circle_cross".to_string(),
            color: "#00E5FF".to_string(),
            size: 7,
            gap: 3,
            ..Default::default()
        };
        Self {
            theme: "dark".to_string(),
            lang: "id".to_string(),
            enabled: true,
            shortcuts_enabled: true,
            hotkey_vk: 0x76,
            hotkey_label: "F7".to_string(),
            hk_profile_vk: 0,
            hk_profile_label: String::new(),
            hotkey_mods: 0,
            hk_profile_mods: 0,
            hk_style_mods: 0,
            hk_color_mods: 0,
            hk_capture_mods: 0,
            hk_arrow_mods: 0,
            hk_size_up_mods: 0,
            hk_size_down_mods: 0,
            hk_style_vk: 0,
            hk_style_label: String::new(),
            hk_color_vk: 0,
            hk_color_label: String::new(),
            hk_capture_vk: 0,
            hk_capture_label: String::new(),
            hk_arrow_vk: 0,
            hk_arrow_label: String::new(),
            hk_size_up_vk: 0,
            hk_size_up_label: String::new(),
            hk_size_down_vk: 0,
            hk_size_down_label: String::new(),
            autostart: false,
            run_as_admin: false,
            monitor_index: 0,
            offset_x: 0,
            offset_y: 0,
            z_topmost: true,
            arrow_nudge: false,
            hide_on_rmb: false,
            show_in_capture: true,
            target_exe: String::new(),
            active_profile: 0,
            profiles: vec![p1, p2, p3],
            style: "cross".to_string(),
            color: "#00FF88".to_string(),
            opacity: 100,
            size: 8,
            thickness: 2,
            gap: 4,
            center_dot: true,
            dot_size: 2,
            outline: true,
            outline_thickness: 1,
            custom_image_path: String::new(),
            custom_tint: false,
        }
    }
}

impl AppConfig {
    pub fn sync_active_to_profile(&mut self) {
        if self.profiles.len() < 3 {
            let def = AppConfig::default().profiles;
            while self.profiles.len() < 3 {
                self.profiles.push(def[self.profiles.len()].clone());
            }
        }
        let idx = self.active_profile.min(self.profiles.len() - 1);
        self.active_profile = idx;
        let p = &mut self.profiles[idx];
        p.style = self.style.clone();
        p.color = self.color.clone();
        p.opacity = self.opacity;
        p.size = self.size;
        p.thickness = self.thickness;
        p.gap = self.gap;
        p.center_dot = self.center_dot;
        p.dot_size = self.dot_size;
        p.outline = self.outline;
        p.outline_thickness = self.outline_thickness;
        p.custom_image_path = self.custom_image_path.clone();
        p.custom_tint = self.custom_tint;
    }

    pub fn load_profile(&mut self, idx: usize) {
        self.sync_active_to_profile();
        let target = idx.min(self.profiles.len().saturating_sub(1));
        self.active_profile = target;
        let p = self.profiles[target].clone();
        self.style = p.style;
        self.color = p.color;
        self.opacity = p.opacity;
        self.size = p.size;
        self.thickness = p.thickness;
        self.gap = p.gap;
        self.center_dot = p.center_dot;
        self.dot_size = p.dot_size;
        self.outline = p.outline;
        self.outline_thickness = p.outline_thickness;
        self.custom_image_path = p.custom_image_path;
        self.custom_tint = p.custom_tint;
    }
}

pub fn data_dir() -> PathBuf {
    let base = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("data")
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

pub fn load_config() -> AppConfig {
    let path = config_path();
    if let Ok(raw) = fs::read_to_string(&path) {
        if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&raw) {
            if cfg.profiles.is_empty() {
                cfg.profiles = AppConfig::default().profiles;
                cfg.sync_active_to_profile();
            }
            return cfg;
        }
    }
    let def = AppConfig::default();
    save_config(&def);
    def
}

pub fn save_config(cfg: &AppConfig) {
    let path = config_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let _ = fs::write(path, json);
    }
}
