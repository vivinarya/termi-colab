#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod guardrails;
pub mod sse;

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::config::GpuTier;
use crate::security::{
    SecurityError, validate_endpoint_url, validate_remote_path, validate_session_name,
};

#[derive(Debug, Error)]
pub enum AssistantError {
    #[error("invalid agent manifest: {0}")]
    InvalidManifest(String),

    #[error(transparent)]
    Security(#[from] SecurityError),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentProfile {
    pub id: String,
    pub name: String,
    pub system_prompt: String,
    #[serde(default)]
    pub requires_manual_approval: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentWorkspaceManifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub gpu: GpuTier,
    pub model: String,
    #[serde(default)]
    pub drive_model_cache: Option<String>,
    pub endpoint_url: String,
    #[serde(default = "default_max_turns")]
    pub max_turns: u32,
    pub agents: Vec<AgentProfile>,
}

const fn default_max_turns() -> u32 {
    6
}

impl AgentWorkspaceManifest {
    pub fn validate(&self, allowed_https_hosts: &[String]) -> Result<(), AssistantError> {
        validate_session_name(&self.id)?;
        if self.name.trim().is_empty() || self.model.trim().is_empty() {
            return Err(AssistantError::InvalidManifest(
                "name and model cannot be empty".to_owned(),
            ));
        }
        if !(1..=20).contains(&self.max_turns) {
            return Err(AssistantError::InvalidManifest(
                "max_turns must be in 1..=20".to_owned(),
            ));
        }
        if let Some(cache) = &self.drive_model_cache {
            validate_remote_path(cache)?;
        }
        validate_endpoint_url(&self.endpoint_url, allowed_https_hosts)?;
        if self.agents.is_empty() {
            return Err(AssistantError::InvalidManifest(
                "agents list cannot be empty".to_owned(),
            ));
        }
        for agent in &self.agents {
            validate_session_name(&agent.id)?;
            if agent.name.trim().is_empty() {
                return Err(AssistantError::InvalidManifest(
                    "agent name cannot be empty".to_owned(),
                ));
            }
        }
        Ok(())
    }
}

fn expand_tilde(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw.strip_prefix("~/").or_else(|| raw.strip_prefix("~\\"))
        && let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))
    {
        return PathBuf::from(home).join(rest);
    }
    path.to_path_buf()
}

fn load_agent_manifest(
    path: &Path,
    allowed_https_hosts: &[String],
) -> Option<AgentWorkspaceManifest> {
    let raw = fs::read_to_string(path).ok()?;
    let manifest: AgentWorkspaceManifest = toml::from_str(&raw).ok()?;
    manifest
        .validate(allowed_https_hosts)
        .ok()
        .map(|()| manifest)
}

/// Discovers valid `agents*.toml` manifests under `<workspace_dir>/agents/` or `<workspace_dir>/*/agents*.toml`.
pub fn discover_agent_workspaces(
    dirs: &[PathBuf],
    allowed_https_hosts: &[String],
) -> Vec<AgentWorkspaceManifest> {
    let mut found = Vec::new();
    for dir in dirs.iter().map(|d| expand_tilde(d)) {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir()
                && let Ok(sub_entries) = fs::read_dir(&path)
            {
                for sub in sub_entries.flatten() {
                    let sp = sub.path();
                    if sp.is_file()
                        && let Some(name) = sp.file_name().and_then(|n| n.to_str())
                        && name.starts_with("agents")
                        && name.ends_with(".toml")
                        && let Some(m) = load_agent_manifest(&sp, allowed_https_hosts)
                    {
                        found.push(m);
                    }
                }
            }
        }
    }
    found.sort_by(|a, b| a.id.cmp(&b.id));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_agents_toml_parses_and_validates() {
        let raw = std::fs::read_to_string(Path::new("examples/agents.example.toml"))
            .expect("agents example should exist");
        let manifest: AgentWorkspaceManifest = toml::from_str(&raw).expect("valid toml");
        assert!(manifest.validate(&[]).is_ok());
        assert_eq!(manifest.agents.len(), 2);
        assert!(manifest.agents[1].requires_manual_approval);
    }

    #[test]
    fn agent_manifest_rejects_ssrf_endpoint_or_invalid_turn_cap() {
        let mut m = AgentWorkspaceManifest {
            id: "bad".to_owned(),
            name: "Bad".to_owned(),
            gpu: GpuTier::L4,
            model: "Qwen/Qwen2.5-Coder-14B-Instruct-AWQ".to_owned(),
            drive_model_cache: None,
            endpoint_url: "http://169.254.169.254/latest/meta-data".to_owned(),
            max_turns: 6,
            agents: vec![AgentProfile {
                id: "a1".to_owned(),
                name: "A1".to_owned(),
                system_prompt: "hi".to_owned(),
                requires_manual_approval: false,
            }],
        };
        assert!(m.validate(&[]).is_err());

        m.endpoint_url = "http://127.0.0.1:8000/v1/chat/completions".to_owned();
        m.max_turns = 0;
        assert!(m.validate(&[]).is_err());
    }
}
