//! Persistenza leggera in `%APPDATA%\StickCopy\store.json`: preset, ultima
//! selezione, nome sessione, preferenze.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Preset {
    pub name: String,
    pub items: Vec<PathBuf>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Store {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub presets: Vec<Preset>,
    #[serde(default)]
    pub last_items: Vec<PathBuf>,
    #[serde(default)]
    pub session_name: String,
    #[serde(default = "default_parallel")]
    pub max_parallel: usize,
    #[serde(default)]
    pub auto_mode: bool,
}

fn default_version() -> u32 {
    1
}
fn default_parallel() -> usize {
    7
}

impl Default for Store {
    fn default() -> Self {
        Self {
            version: 1,
            presets: Vec::new(),
            last_items: Vec::new(),
            session_name: String::new(),
            max_parallel: default_parallel(),
            auto_mode: false,
        }
    }
}

impl Store {
    pub fn path() -> PathBuf {
        let base = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        base.join("StickCopy").join("store.json")
    }

    pub fn load() -> Store {
        let p = Self::path();
        match std::fs::read_to_string(&p) {
            Ok(s) => serde_json::from_str(&s).unwrap_or_default(),
            Err(_) => Store::default(),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let p = Self::path();
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let s = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&p, s).map_err(|e| e.to_string())
    }
}
