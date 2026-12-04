use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub const APP_NAME: &str = "RE_Rev2_Eye_Wallpaper";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default)]
    pub audio_enabled: bool,
    #[serde(default = "default_volume")]
    pub volume: u8,
    #[serde(default = "default_audio_source")]
    pub audio_source: String, // "mp3" or "synth"
    #[serde(default = "default_fps")]
    pub fps: u32, // 30, 45, or 60
    #[serde(default = "default_true")]
    pub pause_on_game: bool,
    #[serde(default = "default_display_mode")]
    pub display_mode: String, // "all" or "single"
    #[serde(default)]
    pub monitor_index: usize,
}

fn default_volume() -> u8 {
    50
}
fn default_audio_source() -> String {
    "mp3".to_string()
}
fn default_fps() -> u32 {
    60
}
fn default_true() -> bool {
    true
}
fn default_display_mode() -> String {
    "all".to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            audio_enabled: false,
            volume: 50,
            audio_source: "mp3".to_string(),
            fps: 60,
            pause_on_game: true,
            display_mode: "all".to_string(),
            monitor_index: 0,
        }
    }
}

pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join(APP_NAME);
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

pub fn load_settings() -> Settings {
    let path = settings_path();
    let mut s = fs::read_to_string(&path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Settings>(&raw).ok())
        .unwrap_or_default();

    s.volume = s.volume.min(100);
    if s.audio_source != "mp3" && s.audio_source != "synth" {
        s.audio_source = "mp3".to_string();
    }
    if s.fps != 30 && s.fps != 45 && s.fps != 60 {
        s.fps = 60;
    }
    if s.display_mode != "all" && s.display_mode != "single" {
        s.display_mode = "all".to_string();
    }
    s
}

pub fn save_settings(s: &Settings) {
    let path = settings_path();
    if let Ok(json) = serde_json::to_string_pretty(s) {
        let _ = fs::write(path, json);
    }
}
