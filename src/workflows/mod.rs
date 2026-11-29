#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod progress;

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::config::GpuTier;
use crate::security::{
    SecurityError, validate_local_path, validate_remote_path, validate_remote_port,
    validate_session_name,
};

#[derive(Debug, Error)]
pub enum WorkflowError {
    #[error("failed to read workflow manifest '{path}': {source}")]
    ReadFailed {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("failed to parse workflow manifest '{path}': {source}")]
    ParseFailed {
        path: String,
        #[source]
        source: toml::de::Error,
    },

    #[error("failed to serialize workflow manifest: {0}")]
    SerializeFailed(#[from] toml::ser::Error),

    #[error("failed to write workflow manifest '{path}': {source}")]
    WriteFailed {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("invalid workflow manifest: {0}")]
    InvalidManifest(String),

    #[error(transparent)]
    Security(#[from] SecurityError),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerLaunchSpec {
    pub name: String,
    pub port: u16,
    pub command: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowOptionGroup {
    pub key: String,
    pub label: String,
    pub values: Vec<String>,
    #[serde(default)]
    pub default_index: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowManifest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub gpu: GpuTier,
    #[serde(default)]
    pub high_mem: bool,
    #[serde(default)]
    pub mount_drive: bool,
    #[serde(default)]
    pub auto_stop_on_complete: bool,
    pub local_script: PathBuf,
    pub remote_script: String,
    #[serde(default)]
    pub runner_args_template: Vec<String>,
    #[serde(default)]
    pub servers: Vec<ServerLaunchSpec>,
    #[serde(default)]
    pub options: Vec<WorkflowOptionGroup>,
}

impl WorkflowManifest {
    pub fn validate(&self) -> Result<(), WorkflowError> {
        validate_session_name(&self.id)?;
        if self.name.trim().is_empty() {
            return Err(WorkflowError::InvalidManifest(
                "workflow name cannot be empty".to_owned(),
            ));
        }
        validate_local_path(&self.local_script)?;
        validate_remote_path(&self.remote_script)?;

        for srv in &self.servers {
            validate_remote_port(srv.port)?;
            if srv.command.is_empty() {
                return Err(WorkflowError::InvalidManifest(format!(
                    "server '{}' command cannot be empty",
                    srv.name
                )));
            }
        }

        for opt in &self.options {
            if opt.key.trim().is_empty() || opt.values.is_empty() {
                return Err(WorkflowError::InvalidManifest(format!(
                    "option group '{}' must have a key and at least one value",
                    opt.label
                )));
            }
        }
        Ok(())
    }

    pub fn default_selected_options(&self) -> Vec<usize> {
        self.options
            .iter()
            .map(|opt| {
                if opt.default_index < opt.values.len() {
                    opt.default_index
                } else {
                    0
                }
            })
            .collect()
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

fn load_manifest_file(path: &Path) -> Option<WorkflowManifest> {
    let raw = fs::read_to_string(path).ok()?;
    let mut manifest: WorkflowManifest = toml::from_str(&raw).ok()?;
    manifest.validate().ok()?;
    if manifest.local_script.is_relative() && !manifest.local_script.exists() {
        let mut cursor = path.parent();
        for _ in 0..3 {
            let Some(ancestor) = cursor else {
                break;
            };
            let candidate = ancestor.join(&manifest.local_script);
            if candidate.exists() {
                manifest.local_script = candidate;
                manifest.validate().ok()?;
                break;
            }
            cursor = ancestor.parent();
        }
    }
    Some(manifest)
}

/// Discovers valid `*.toml` or `<subdir>/workflow*.toml` workflow manifests under `dirs`.
pub fn discover_workflows(dirs: &[PathBuf]) -> Vec<WorkflowManifest> {
    let mut found = Vec::new();
    let mut seen_ids = std::collections::HashSet::new();
    for dir in dirs.iter().map(|d| expand_tilde(d)) {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && path.extension().and_then(|e| e.to_str()) == Some("toml") {
                if let Some(m) = load_manifest_file(&path)
                    && seen_ids.insert(m.id.clone())
                {
                    found.push(m);
                }
            } else if path.is_dir()
                && let Ok(sub_entries) = fs::read_dir(&path)
            {
                for sub in sub_entries.flatten() {
                    let sp = sub.path();
                    if sp.is_file()
                        && let Some(name) = sp.file_name().and_then(|n| n.to_str())
                        && name.starts_with("workflow")
                        && name.ends_with(".toml")
                        && let Some(m) = load_manifest_file(&sp)
                        && seen_ids.insert(m.id.clone())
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

/// Substitutes `{option_key}` placeholders in `runner_args_template` into strict array args.
pub fn build_runner_args(
    manifest: &WorkflowManifest,
    selected_indices: &[usize],
) -> Result<Vec<String>, WorkflowError> {
    manifest.validate()?;
    let mut out = Vec::with_capacity(manifest.runner_args_template.len());
    for token in &manifest.runner_args_template {
        let mut expanded = token.clone();
        for (idx, group) in manifest.options.iter().enumerate() {
            let val_idx = selected_indices
                .get(idx)
                .copied()
                .unwrap_or(group.default_index);
            let value = group
                .values
                .get(val_idx)
                .or_else(|| group.values.first())
                .ok_or_else(|| {
                    WorkflowError::InvalidManifest(format!("empty option group '{}'", group.key))
                })?;
            let placeholder = format!("{{{}}}", group.key);
            if expanded.contains(&placeholder) {
                expanded = expanded.replace(&placeholder, value);
            }
        }
        out.push(expanded);
    }
    Ok(out)
}

/// Validates and persists a custom workflow to `<workspace_root>/<id>/workflow.toml`.
pub fn save_custom_workflow(
    workspace_root: &Path,
    manifest: &WorkflowManifest,
) -> Result<PathBuf, WorkflowError> {
    manifest.validate()?;
    let target_dir = workspace_root.join(&manifest.id);
    fs::create_dir_all(&target_dir).map_err(|source| WorkflowError::WriteFailed {
        path: target_dir.display().to_string(),
        source,
    })?;
    let target_file = target_dir.join("workflow.toml");
    let body = toml::to_string_pretty(manifest)?;
    fs::write(&target_file, body).map_err(|source| WorkflowError::WriteFailed {
        path: target_file.display().to_string(),
        source,
    })?;
    Ok(target_file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn example_workflow_toml_parses_and_validates() {
        let raw = std::fs::read_to_string(Path::new("examples/workflow.example.toml"))
            .expect("example workflow should exist");
        let manifest: WorkflowManifest = toml::from_str(&raw).expect("valid toml");
        assert!(manifest.validate().is_ok());
        assert_eq!(manifest.id, "gpu-benchmark");
        assert_eq!(manifest.default_selected_options(), vec![0, 1]);
    }

    #[test]
    fn manifest_rejects_unsafe_script_or_port() {
        let mut m = WorkflowManifest {
            id: "-bad".to_owned(),
            name: "Bad".to_owned(),
            description: String::new(),
            gpu: GpuTier::T4,
            high_mem: false,
            mount_drive: false,
            auto_stop_on_complete: true,
            local_script: PathBuf::from("../evil.py"),
            remote_script: "/etc/bad.py".to_owned(),
            runner_args_template: Vec::new(),
            servers: vec![ServerLaunchSpec {
                name: "s".to_owned(),
                port: 0,
                command: vec!["python3".to_owned()],
            }],
            options: Vec::new(),
        };
        assert!(m.validate().is_err());

        m.id = "ok-1".to_owned();
        assert!(m.validate().is_err());
        m.local_script = PathBuf::from("scripts/ok.py");
        assert!(m.validate().is_err());
        m.remote_script = "/content/ok.py".to_owned();
        assert!(m.validate().is_err());
    }

    #[test]
    fn build_runner_args_substitutes_selected_options() {
        let raw = std::fs::read_to_string(Path::new("examples/workflow.example.toml"))
            .expect("example workflow should exist");
        let manifest: WorkflowManifest = toml::from_str(&raw).expect("valid toml");
        let args = build_runner_args(&manifest, &[1, 2]).expect("args");
        assert_eq!(args, vec!["--mode", "full", "--batch-size", "32"]);
    }

    #[test]
    fn save_custom_workflow_round_trips_through_discovery() {
        let dir = std::env::temp_dir().join("colab_tui_wf_save_test");
        let _ = std::fs::remove_dir_all(&dir);
        let manifest = WorkflowManifest {
            id: "my-custom-job".to_owned(),
            name: "My Custom Job".to_owned(),
            description: "User-defined job".to_owned(),
            gpu: GpuTier::T4,
            high_mem: false,
            mount_drive: false,
            auto_stop_on_complete: true,
            local_script: PathBuf::from("scripts/job.py"),
            remote_script: "/content/job.py".to_owned(),
            runner_args_template: Vec::new(),
            servers: Vec::new(),
            options: Vec::new(),
        };
        let saved = save_custom_workflow(&dir, &manifest).expect("save workflow");
        assert!(saved.is_file());

        let discovered = discover_workflows(std::slice::from_ref(&dir));
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].id, "my-custom-job");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn discover_workflows_deduplicates_and_resolves_relative_local_script() {
        let root = std::env::temp_dir().join("colab_tui_wf_rel_test");
        let _ = std::fs::remove_dir_all(&root);
        let ws_dir = root.join("workspaces");
        let sub_dir = ws_dir.join("task");
        let py_dir = root.join("python");
        std::fs::create_dir_all(&sub_dir).expect("create sub_dir");
        std::fs::create_dir_all(&py_dir).expect("create py_dir");
        std::fs::write(py_dir.join("run.py"), "print('ok')\n").expect("write run.py");

        let wf_toml = r#"
id = "rel-test-wf"
name = "Relative Script Test"
gpu = "cpu"
local_script = "python/run.py"
remote_script = "/content/run.py"
"#;
        std::fs::write(sub_dir.join("workflow.toml"), wf_toml).expect("write workflow.toml");

        let discovered = discover_workflows(&[ws_dir.clone(), ws_dir]);
        assert_eq!(discovered.len(), 1);
        assert_eq!(discovered[0].id, "rel-test-wf");
        assert!(
            discovered[0]
                .local_script
                .ends_with(Path::new("python").join("run.py"))
        );
        assert!(discovered[0].local_script.exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
