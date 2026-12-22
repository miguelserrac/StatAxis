//! Preferences stored in the configuration folder of the user.

use stataxis_core::{t, tf};
use serde::{Deserialize, Serialize};
use stataxis_core::{Lang, Result, StatError};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: String,
    pub lang: Lang,
    pub threads: usize,
    pub memory_mb: usize,
    pub mcp_enabled: bool,
    pub mcp_port: u16,
    /// Empty when no token is required.
    pub mcp_token: String,
    pub mcp_folders: Vec<PathBuf>,
    pub auto_focus: bool,
    pub recent: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "light".into(),
            lang: Lang::Es,
            threads: stataxis_core::compute::default_threads(),
            memory_mb: stataxis_core::memory::DEFAULT_BUDGET_BYTES >> 20,
            mcp_enabled: true,
            mcp_port: stataxis_mcp::DEFAULT_PORT,
            mcp_token: String::new(),
            mcp_folders: vec![],
            auto_focus: true,
            recent: vec![],
        }
    }
}

impl Settings {
    /// Unreadable preferences are replaced by the defaults.
    pub fn load(path: &Path) -> Self {
        let loaded = std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str::<Self>(&t).ok());
        let s = loaded.unwrap_or_default();
        if s.validate().is_ok() { s } else { Self::default() }
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let fail = |e: std::io::Error| StatError::io(path.display().to_string(), e);
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(fail)?;
        }
        std::fs::write(path, serde_json::to_vec_pretty(self)?).map_err(fail)
    }

    pub fn validate(&self) -> Result<()> {
        if !(1..=64).contains(&self.threads) {
            return Err(StatError::invalid(t!("Los hilos de cálculo deben estar entre 1 y 64.")));
        }
        if !(64..=65_536).contains(&self.memory_mb) {
            return Err(StatError::invalid(t!("La memoria para datos debe estar entre 64 y 65.536 MB.")));
        }
        if self.mcp_port < 1024 {
            return Err(StatError::invalid(t!("El puerto debe estar entre 1024 y 65535.")));
        }
        if !self.mcp_token.chars().all(|c| c.is_ascii_graphic()) {
            return Err(StatError::invalid(t!("El token solo admite letras, números y signos, sin espacios ni acentos.")));
        }
        if let Some(f) = self.mcp_folders.iter().find(|f| !f.is_absolute()) {
            return Err(StatError::invalid(tf!("«{}» no es una ruta completa.", f.display())));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_recovery() {
        let folder = std::env::temp_dir().join(format!("stataxis-settings-{}", std::process::id()));
        let path = folder.join("settings.json");
        assert_eq!(Settings::load(&path), Settings::default());
        let s = Settings { mcp_token: "abc".into(), threads: 2, ..Default::default() };
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path), s);
        std::fs::write(&path, r#"{"mcp_port": 80}"#).unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
        std::fs::remove_dir_all(folder).unwrap();
        assert!(Settings { mcp_token: "con espacio".into(), ..Default::default() }.validate().is_err());
    }
}
