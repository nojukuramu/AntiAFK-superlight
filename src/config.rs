use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use directories::ProjectDirs;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct Config {
    pub movement_interval_secs: u64, // Used as the idle threshold now
    pub movement_range: i32,
    pub auto_run: bool,
    #[serde(default = "default_idle_threshold")]
    pub idle_threshold_secs: u64,
}

fn default_idle_threshold() -> u64 {
    30
}

impl Default for Config {
    fn default() -> Self {
        Self {
            movement_interval_secs: 30, // Deprecated conceptually, but kept for compatibility or repurposed
            movement_range: 5,
            auto_run: false,
            idle_threshold_secs: 30,
        }
    }
}

pub fn get_config_path() -> PathBuf {
    if let Some(proj_dirs) = ProjectDirs::from("com", "nojukuramu", "antiafk") {
        let config_dir = proj_dirs.config_dir();
        if !config_dir.exists() {
            fs::create_dir_all(config_dir).ok();
        }
        return config_dir.join("config.toml");
    }
    PathBuf::from("config.toml")
}

pub fn load_config() -> Config {
    let path = get_config_path();
    if path.exists() {
        let content = fs::read_to_string(path).unwrap_or_default();
        toml::from_str(&content).unwrap_or_default()
    } else {
        let config = Config::default();
        save_config(&config);
        config
    }
}

pub fn save_config(config: &Config) {
    let path = get_config_path();
    let content = toml::to_string_pretty(config).unwrap_or_default();
    fs::write(path, content).ok();
}
