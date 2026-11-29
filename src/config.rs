#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::security::{SecurityError, validate_local_bind_port};

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read config file '{path}': {source}")]
    ReadFailed {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to parse TOML config '{path}': {source}")]
    ParseFailed {
        path: String,
        #[source]
        source: toml::de::Error,
    },

    #[error("failed to serialize TOML config: {0}")]
    SerializeFailed(#[from] toml::ser::Error),

    #[error("failed to write config file '{path}': {source}")]
    WriteFailed {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("invalid theme_accent '{0}': expected #RRGGBB hex color")]
    InvalidThemeAccent(String),

    #[error("invalid idle_timeout_mins {0}: must be in 1..=120")]
    InvalidIdleTimeout(u64),

    #[error(transparent)]
    Security(#[from] SecurityError),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum GpuTier {
    Cpu,
    #[default]
    T4,
    L4,
    A100,
    G4,
}

impl GpuTier {
    pub const fn as_colab_flag(self) -> Option<&'static str> {
        match self {
            Self::Cpu => None,
            Self::T4 => Some("T4"),
            Self::L4 => Some("L4"),
            Self::A100 => Some("A100"),
            Self::G4 => Some("G4"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub theme_accent: String,
    pub default_gpu: GpuTier,
    pub high_mem: bool,
    pub idle_timeout_mins: u64,
    pub default_port_forwards: Vec<u16>,
    pub workspace_dirs: Vec<PathBuf>,
    pub allowed_https_hosts: Vec<String>,
    pub colab_bin: Option<PathBuf>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            theme_accent: "#1793D1".to_owned(),
            default_gpu: GpuTier::T4,
            high_mem: false,
            idle_timeout_mins: 15,
            default_port_forwards: vec![8000, 11434, 8888, 6006],
            workspace_dirs: vec![
                PathBuf::from("./workspaces"),
                PathBuf::from("~/.config/colab-tui/workspaces"),
            ],
            allowed_https_hosts: vec!["api.github.com".to_owned()],
            colab_bin: None,
        }
    }
}

impl AppConfig {
    pub fn validate(&self) -> Result<(), ConfigError> {
        if !is_valid_hex_color(&self.theme_accent) {
            return Err(ConfigError::InvalidThemeAccent(self.theme_accent.clone()));
        }
        if !(1..=120).contains(&self.idle_timeout_mins) {
            return Err(ConfigError::InvalidIdleTimeout(self.idle_timeout_mins));
        }
        for &port in &self.default_port_forwards {
            validate_local_bind_port(port)?;
        }
        Ok(())
    }

    pub fn load_from_path(path: &Path) -> Result<Self, ConfigError> {
        let raw = fs::read_to_string(path).map_err(|source| ConfigError::ReadFailed {
            path: path.display().to_string(),
            source,
        })?;
        let cfg: Self = toml::from_str(&raw).map_err(|source| ConfigError::ParseFailed {
            path: path.display().to_string(),
            source,
        })?;
        cfg.validate()?;
        Ok(cfg)
    }

    /// Returns ordered candidate paths searched by `load_default()`.
    pub fn default_search_paths() -> Vec<PathBuf> {
        let mut paths = vec![PathBuf::from("colab-tui.toml")];
        if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
            paths.push(
                PathBuf::from(home)
                    .join(".config")
                    .join("colab-tui")
                    .join("config.toml"),
            );
        }
        if cfg!(windows)
            && let Some(appdata) = std::env::var_os("APPDATA")
        {
            paths.push(PathBuf::from(appdata).join("colab-tui").join("config.toml"));
        }
        paths
    }

    /// Returns the primary user config file path (`~/.config/colab-tui/config.toml`).
    pub fn user_config_path() -> PathBuf {
        if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
            return PathBuf::from(home)
                .join(".config")
                .join("colab-tui")
                .join("config.toml");
        }
        PathBuf::from("colab-tui.toml")
    }

    /// Returns the expanded primary workspace directory for saving custom workflows and agents.
    pub fn primary_workspace_dir(&self) -> PathBuf {
        let raw = self
            .workspace_dirs
            .first()
            .cloned()
            .unwrap_or_else(|| PathBuf::from("./workspaces"));
        let s = raw.to_string_lossy();
        if let Some(rest) = s.strip_prefix("~/").or_else(|| s.strip_prefix("~\\"))
            && let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))
        {
            return PathBuf::from(home).join(rest);
        }
        raw
    }

    /// Validates and writes this configuration as pretty TOML to `path`.
    pub fn save_to_path(&self, path: &Path) -> Result<(), ConfigError> {
        self.validate()?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|source| ConfigError::WriteFailed {
                path: path.display().to_string(),
                source,
            })?;
        }
        let body = toml::to_string_pretty(self)?;
        fs::write(path, body).map_err(|source| ConfigError::WriteFailed {
            path: path.display().to_string(),
            source,
        })
    }

    /// Loads `./colab-tui.toml` or user config if present, otherwise returns validated defaults.
    pub fn load_default() -> Result<Self, ConfigError> {
        for candidate in Self::default_search_paths() {
            if candidate.is_file() {
                return Self::load_from_path(&candidate);
            }
        }
        let cfg = Self::default();
        cfg.validate()?;
        Ok(cfg)
    }
}

fn is_valid_hex_color(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 7 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit)
}

/// Resolves the `colab` executable path:
/// 1. Explicit `configured` path if provided
/// 2. `colab` / `colab.exe` on `PATH`
/// 3. `%USERPROFILE%\.local\bin\colab.exe` (Windows) or `$HOME/.local/bin/colab` (Unix)
/// 4. Fallback `"colab"`
pub fn resolve_colab_binary(configured: Option<&Path>) -> PathBuf {
    if let Some(path) = configured
        && path.is_file()
    {
        return path.to_path_buf();
    }

    let bin_name = if cfg!(windows) { "colab.exe" } else { "colab" };
    if let Some(path_var) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(bin_name);
            if candidate.is_file() {
                return candidate;
            }
        }
    }

    if cfg!(windows)
        && let Some(profile) = std::env::var_os("USERPROFILE")
    {
        let candidate = PathBuf::from(profile)
            .join(".local")
            .join("bin")
            .join("colab.exe");
        if candidate.is_file() {
            return candidate;
        }
    } else if let Some(home) = std::env::var_os("HOME") {
        let candidate = PathBuf::from(home).join(".local").join("bin").join("colab");
        if candidate.is_file() {
            return candidate;
        }
    }

    PathBuf::from(bin_name)
}

/// Runtime secrets loaded exclusively from environment variables.
/// Never printed in logs or debug output.
#[derive(Clone, Default)]
pub struct RuntimeSecrets {
    github_token: Option<String>,
}

impl RuntimeSecrets {
    pub fn from_env() -> Self {
        let github_token = std::env::var("GITHUB_TOKEN")
            .ok()
            .filter(|v| !v.trim().is_empty());
        Self { github_token }
    }

    pub fn github_token(&self) -> Option<&str> {
        self.github_token.as_deref()
    }
}

impl fmt::Debug for RuntimeSecrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuntimeSecrets")
            .field(
                "github_token",
                &self.github_token.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_toml_parses_and_validates_cleanly() {
        let cfg = AppConfig::load_from_path(Path::new("colab-tui.example.toml"))
            .expect("colab-tui.example.toml should parse");
        assert_eq!(cfg.theme_accent, "#1793D1");
        assert_eq!(cfg.default_gpu, GpuTier::T4);
        assert_eq!(cfg.idle_timeout_mins, 15);
        assert_eq!(cfg.default_port_forwards, vec![8000, 11434, 8888, 6006]);
    }

    #[test]
    fn invalid_theme_and_timeout_are_rejected() {
        let mut cfg = AppConfig {
            theme_accent: "cyan".to_owned(),
            ..AppConfig::default()
        };
        assert!(matches!(
            cfg.validate(),
            Err(ConfigError::InvalidThemeAccent(_))
        ));

        cfg.theme_accent = "#1793D1".to_owned();
        cfg.idle_timeout_mins = 0;
        assert!(matches!(
            cfg.validate(),
            Err(ConfigError::InvalidIdleTimeout(0))
        ));
    }

    #[test]
    fn runtime_secrets_masks_debug_output() {
        let secrets = RuntimeSecrets {
            github_token: Some("ghp_super_secret_token_1234567890".to_owned()),
        };
        let rendered = format!("{secrets:?}");
        assert!(!rendered.contains("ghp_super_secret_token"));
        assert!(rendered.contains("[REDACTED]"));
    }

    #[test]
    fn resolve_colab_binary_returns_existing_or_default_name() {
        let resolved = resolve_colab_binary(None);
        assert!(!resolved.as_os_str().is_empty());
    }

    #[test]
    fn default_config_search_paths_include_local_and_user_config() {
        let paths = AppConfig::default_search_paths();
        assert_eq!(paths.first(), Some(&PathBuf::from("colab-tui.toml")));
        assert!(paths.iter().any(|p| p.ends_with("config.toml")));
    }

    #[test]
    fn config_save_and_reload_round_trip() {
        let dir = std::env::temp_dir().join("colab_tui_cfg_test");
        let path = dir.join("config.toml");
        let cfg = AppConfig {
            theme_accent: "#3FB950".to_owned(),
            idle_timeout_mins: 30,
            ..AppConfig::default()
        };
        cfg.save_to_path(&path).expect("save should succeed");

        let reloaded = AppConfig::load_from_path(&path).expect("reload should succeed");
        assert_eq!(reloaded.theme_accent, "#3FB950");
        assert_eq!(reloaded.idle_timeout_mins, 30);
        let _ = std::fs::remove_dir_all(dir);
    }
}
