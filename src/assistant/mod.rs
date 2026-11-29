#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod guardrails;
pub mod sse;

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::config::GpuTier;
use crate::security::{
    SecurityError, validate_endpoint_url, validate_local_path, validate_remote_path,
    validate_session_name,
};

#[derive(Debug, Error)]
pub enum AssistantError {
    #[error("invalid agent manifest: {0}")]
    InvalidManifest(String),

    #[error("failed to write agent manifest '{path}': {source}")]
    WriteFailed {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to serialize agent manifest: {0}")]
    SerializeFailed(#[from] toml::ser::Error),

    #[error(transparent)]
    Security(#[from] SecurityError),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentProfile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub system_prompt: String,
    #[serde(default)]
    pub prompt_doc: Option<PathBuf>,
    #[serde(default)]
    pub requires_manual_approval: bool,
}

impl AgentProfile {
    /// Resolves the agent's instructions from `prompt_doc` (if valid & readable),
    /// falling back to the inline `system_prompt`.
    pub fn resolve_system_prompt(&self) -> String {
        if let Some(doc_path) = &self.prompt_doc
            && let Ok(validated) = validate_local_path(doc_path)
            && let Ok(contents) = fs::read_to_string(validated)
        {
            let trimmed = contents.trim();
            if !trimmed.is_empty() {
                return trimmed.to_owned();
            }
        }
        self.system_prompt.clone()
    }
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
            if let Some(doc) = &agent.prompt_doc {
                validate_local_path(doc)?;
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

/// Discovers valid `agents*.toml` or `custom_agents.toml` manifests under `<workspace_dir>/*/`.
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
                        && (name.starts_with("agents") || name == "custom_agents.toml")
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

/// Saves or updates a user-created agent inside `<workspace_root>/agents/custom_agents.toml`.
pub fn save_custom_agent(
    workspace_root: &Path,
    profile: AgentProfile,
    model: &str,
    endpoint_url: &str,
    allowed_https_hosts: &[String],
) -> Result<PathBuf, AssistantError> {
    let agents_dir = workspace_root.join("agents");
    fs::create_dir_all(&agents_dir).map_err(|source| AssistantError::WriteFailed {
        path: agents_dir.display().to_string(),
        source,
    })?;
    let target = agents_dir.join("custom_agents.toml");

    let mut manifest = load_agent_manifest(&target, allowed_https_hosts).unwrap_or_else(|| {
        AgentWorkspaceManifest {
            id: "custom-agents".to_owned(),
            name: "Custom Agents".to_owned(),
            gpu: GpuTier::L4,
            model: model.to_owned(),
            drive_model_cache: Some("/content/drive/MyDrive/models".to_owned()),
            endpoint_url: endpoint_url.to_owned(),
            max_turns: 6,
            agents: Vec::new(),
        }
    });

    if let Some(existing) = manifest.agents.iter_mut().find(|a| a.id == profile.id) {
        *existing = profile;
    } else {
        manifest.agents.push(profile);
    }
    manifest.validate(allowed_https_hosts)?;

    let body = toml::to_string_pretty(&manifest)?;
    fs::write(&target, body).map_err(|source| AssistantError::WriteFailed {
        path: target.display().to_string(),
        source,
    })?;
    Ok(target)
}

/// Deletes an agent by `agent_id` from `<workspace_root>/agents/custom_agents.toml`.
pub fn delete_custom_agent(workspace_root: &Path, agent_id: &str) -> Result<bool, AssistantError> {
    let target = workspace_root.join("agents").join("custom_agents.toml");
    let Ok(raw) = fs::read_to_string(&target) else {
        return Ok(false);
    };
    let Ok(mut manifest) = toml::from_str::<AgentWorkspaceManifest>(&raw) else {
        return Ok(false);
    };
    let before = manifest.agents.len();
    manifest.agents.retain(|a| a.id != agent_id);
    if manifest.agents.len() == before {
        return Ok(false);
    }
    if manifest.agents.is_empty() {
        let _ = fs::remove_file(&target);
    } else {
        let body = toml::to_string_pretty(&manifest)?;
        fs::write(&target, body).map_err(|source| AssistantError::WriteFailed {
            path: target.display().to_string(),
            source,
        })?;
    }
    Ok(true)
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
                prompt_doc: None,
                requires_manual_approval: false,
            }],
        };
        assert!(m.validate(&[]).is_err());

        m.endpoint_url = "http://127.0.0.1:8000/v1/chat/completions".to_owned();
        m.max_turns = 0;
        assert!(m.validate(&[]).is_err());
    }

    #[test]
    fn save_custom_agent_from_document_loads_prompt_and_deletes_cleanly() {
        let dir = std::env::temp_dir().join("colab_tui_agent_doc_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let doc = dir.join("code_reviewer.md");
        std::fs::write(&doc, "Review diffs for security bugs and edge cases.").expect("write doc");

        let profile = AgentProfile {
            id: "code-reviewer".to_owned(),
            name: "Code Reviewer".to_owned(),
            system_prompt: String::new(),
            prompt_doc: Some(doc.clone()),
            requires_manual_approval: true,
        };
        assert_eq!(
            profile.resolve_system_prompt(),
            "Review diffs for security bugs and edge cases."
        );

        let saved = save_custom_agent(
            &dir,
            profile,
            "Qwen/Qwen2.5-Coder-14B-Instruct-AWQ",
            "http://127.0.0.1:8000/v1/chat/completions",
            &[],
        )
        .expect("save agent");
        assert!(saved.is_file());

        let discovered = discover_agent_workspaces(std::slice::from_ref(&dir), &[]);
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].agents[0].id, "code-reviewer");

        assert!(delete_custom_agent(&dir, "code-reviewer").expect("delete"));
        assert!(discover_agent_workspaces(std::slice::from_ref(&dir), &[]).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
