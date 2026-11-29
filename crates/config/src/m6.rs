//! `[plot]` and `[export]` sections of `config.toml`.

use serde::Deserialize;

/// How plot scripts are run (`[plot]`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PlotConfig {
    /// Python interpreter (a path or a name on `PATH`). Default: `python3`.
    pub python: Option<String>,
    /// A virtual environment folder; `<venv>/bin/python` is used. `python` wins.
    pub venv: Option<String>,
    /// Seconds before a plot script is killed.
    pub timeout_s: u64,
}

impl Default for PlotConfig {
    fn default() -> Self {
        Self {
            python: None,
            venv: None,
            timeout_s: 60,
        }
    }
}

impl PlotConfig {
    /// The interpreter to run: `python`, else `<venv>/bin/python`, else `python3`.
    #[must_use]
    pub fn interpreter(&self) -> String {
        if let Some(p) = self.python.as_deref().filter(|p| !p.trim().is_empty()) {
            return p.to_owned();
        }
        if let Some(v) = self.venv.as_deref().filter(|v| !v.trim().is_empty()) {
            return format!("{}/bin/python", v.trim_end_matches('/'));
        }
        "python3".to_owned()
    }
}

/// Exports (`[export]`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct ExportConfig {
    /// Folder inside an Overleaf repository that exports go to.
    pub subfolder: String,
    /// The `pandoc` program.
    pub pandoc: String,
    /// Lua filters passed as `-L` (only what you list here is ever passed).
    pub lua_filters: Vec<String>,
    /// A pandoc defaults file passed as `-d` (only if you set it).
    pub defaults: Option<String>,
}

impl Default for ExportConfig {
    fn default() -> Self {
        Self {
            subfolder: "yantt-export".to_owned(),
            pandoc: "pandoc".to_owned(),
            lua_filters: Vec::new(),
            defaults: None,
        }
    }
}

/// Keys allowed in `[plot]`.
pub const PLOT_KEYS: &[&str] = &["python", "venv", "timeout_s"];
/// Keys allowed in `[export]`.
pub const EXPORT_KEYS: &[&str] = &["subfolder", "pandoc", "lua_filters", "defaults"];
