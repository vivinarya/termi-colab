#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod files;
pub mod parser;
pub mod tunnel;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;

use thiserror::Error;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::config::GpuTier;
use crate::security::{SecurityError, redact_secrets, validate_local_path, validate_session_name};

const GPU_METRICS_PROBE_PY: &str = r#"import subprocess
print(subprocess.check_output(["nvidia-smi", "--query-gpu=name,memory.used,memory.total,utilization.gpu,temperature.gpu,power.draw", "--format=csv,noheader,nounits"], text=True).strip())"#;

const VM_STATS_PROBE_PY: &str = r#"import json, os, shutil
ram_total = ram_avail = 0
with open("/proc/meminfo") as f:
    for line in f:
        if line.startswith("MemTotal:"):
            ram_total = int(line.split()[1]) * 1024
        elif line.startswith("MemAvailable:"):
            ram_avail = int(line.split()[1]) * 1024
load1, load5, load15 = os.getloadavg()
c = shutil.disk_usage("/content")
d = shutil.disk_usage("/content/drive") if os.path.ismount("/content/drive") else None
print(json.dumps({
    "ram_used_bytes": max(0, ram_total - ram_avail),
    "ram_total_bytes": ram_total,
    "cpu_load_1m": load1,
    "cpu_load_5m": load5,
    "cpu_load_15m": load15,
    "content_used_bytes": c.used,
    "content_total_bytes": c.total,
    "drive_used_bytes": d.used if d else None,
    "drive_total_bytes": d.total if d else None,
}))"#;

#[derive(Debug, Error)]
pub enum ColabError {
    #[error(transparent)]
    Security(#[from] SecurityError),

    #[error(transparent)]
    Parse(#[from] parser::ParseError),

    #[error("failed to spawn colab CLI: {0}")]
    SpawnFailed(#[from] std::io::Error),

    #[error("colab command failed (exit {code:?}): {stderr}")]
    CommandFailed { code: Option<i32>, stderr: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub stdout: String,
    pub stderr: String,
}

pub fn build_new_args(
    session: &str,
    gpu: GpuTier,
    high_mem: bool,
) -> Result<Vec<String>, SecurityError> {
    let session = validate_session_name(session)?;
    let mut args = vec!["new".to_owned(), "-s".to_owned(), session.to_owned()];
    if let Some(flag) = gpu.as_colab_flag() {
        args.push("--gpu".to_owned());
        args.push(flag.to_owned());
    }
    if high_mem && !matches!(gpu, GpuTier::L4 | GpuTier::G4) {
        args.push("--high-mem".to_owned());
    }
    Ok(args)
}

pub fn build_status_args(session: &str) -> Result<Vec<String>, SecurityError> {
    let session = validate_session_name(session)?;
    Ok(vec![
        "status".to_owned(),
        "-s".to_owned(),
        session.to_owned(),
    ])
}

pub fn build_stop_args(session: &str) -> Result<Vec<String>, SecurityError> {
    let session = validate_session_name(session)?;
    Ok(vec!["stop".to_owned(), "-s".to_owned(), session.to_owned()])
}

pub fn unique_session_name(base: &str) -> String {
    let suffix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() % 100_000)
        .unwrap_or(0);
    let clean: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(56)
        .collect();
    let trimmed = clean.trim_matches(|c| c == '-' || c == '_');
    let prefix = if trimmed.is_empty() { "colab" } else { trimmed };
    format!("{prefix}-{suffix:05}")
}

pub fn build_exec_file_args(session: &str, script: &Path) -> Result<Vec<String>, SecurityError> {
    let session = validate_session_name(session)?;
    let validated = validate_local_path(script)?;
    Ok(vec![
        "exec".to_owned(),
        "-s".to_owned(),
        session.to_owned(),
        "-f".to_owned(),
        validated.to_string_lossy().into_owned(),
    ])
}

pub fn build_run_script_args(
    session: Option<&str>,
    gpu: GpuTier,
    high_mem: bool,
    keep: bool,
    script: &Path,
) -> Result<Vec<String>, SecurityError> {
    let validated = validate_local_path(script)?;
    let mut args = vec!["run".to_owned()];
    if let Some(s) = session {
        let s = validate_session_name(s)?;
        args.push("-s".to_owned());
        args.push(s.to_owned());
    }
    if let Some(flag) = gpu.as_colab_flag() {
        args.push("--gpu".to_owned());
        args.push(flag.to_owned());
    }
    if high_mem && !matches!(gpu, GpuTier::L4 | GpuTier::G4) {
        args.push("--high-mem".to_owned());
    }
    if keep {
        args.push("--keep".to_owned());
    }
    args.push(validated.to_string_lossy().into_owned());
    Ok(args)
}

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait ColabRunner: Send + Sync {
    fn usage(&self) -> BoxFuture<'_, Result<parser::UsageTelemetry, ColabError>>;
    fn sessions(&self) -> BoxFuture<'_, Result<Vec<parser::SessionInfo>, ColabError>>;
    fn status<'a>(
        &'a self,
        session: &'a str,
    ) -> BoxFuture<'a, Result<parser::SessionInfo, ColabError>>;
    fn new_session<'a>(
        &'a self,
        session: &'a str,
        gpu: GpuTier,
        high_mem: bool,
    ) -> BoxFuture<'a, Result<CommandOutput, ColabError>>;
    fn stop_session<'a>(
        &'a self,
        session: &'a str,
    ) -> BoxFuture<'a, Result<CommandOutput, ColabError>>;
    fn exec_python_stdin<'a>(
        &'a self,
        session: &'a str,
        python_code: &'a str,
    ) -> BoxFuture<'a, Result<CommandOutput, ColabError>>;
    fn gpu_metrics<'a>(
        &'a self,
        session: &'a str,
    ) -> BoxFuture<'a, Result<parser::GpuMetrics, ColabError>>;
    fn vm_stats<'a>(
        &'a self,
        session: &'a str,
    ) -> BoxFuture<'a, Result<parser::VmStats, ColabError>>;
}

#[derive(Debug, Clone)]
pub struct RealColabRunner {
    pub colab_bin: PathBuf,
}

impl RealColabRunner {
    pub fn new(colab_bin: PathBuf) -> Self {
        Self { colab_bin }
    }

    async fn run_args(
        &self,
        args: Vec<String>,
        stdin_payload: Option<&str>,
    ) -> Result<CommandOutput, ColabError> {
        let mut cmd = Command::new(&self.colab_bin);
        cmd.args(&args)
            .kill_on_drop(true)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        if stdin_payload.is_some() {
            cmd.stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }

        let mut child = cmd.spawn()?;
        if let Some(payload) = stdin_payload
            && let Some(mut stdin) = child.stdin.take()
        {
            stdin.write_all(payload.as_bytes()).await?;
            stdin.shutdown().await?;
        }

        let output = child.wait_with_output().await?;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = redact_secrets(&String::from_utf8_lossy(&output.stderr));

        if !output.status.success() {
            let err_msg = if stderr.trim().is_empty() {
                redact_secrets(&stdout)
            } else {
                stderr
            };
            return Err(ColabError::CommandFailed {
                code: output.status.code(),
                stderr: err_msg,
            });
        }

        Ok(CommandOutput { stdout, stderr })
    }
}

impl ColabRunner for RealColabRunner {
    fn usage(&self) -> BoxFuture<'_, Result<parser::UsageTelemetry, ColabError>> {
        Box::pin(async move {
            let out = self.run_args(vec!["usage".to_owned()], None).await?;
            Ok(parser::parse_usage(&out.stdout)?)
        })
    }

    fn sessions(&self) -> BoxFuture<'_, Result<Vec<parser::SessionInfo>, ColabError>> {
        Box::pin(async move {
            let out = self.run_args(vec!["sessions".to_owned()], None).await?;
            Ok(parser::parse_sessions(&out.stdout)?)
        })
    }

    fn status<'a>(
        &'a self,
        session: &'a str,
    ) -> BoxFuture<'a, Result<parser::SessionInfo, ColabError>> {
        Box::pin(async move {
            let args = build_status_args(session)?;
            let out = self.run_args(args, None).await?;
            let line = out
                .stdout
                .lines()
                .find(|l| l.trim_start().starts_with('['))
                .unwrap_or(&out.stdout);
            Ok(parser::parse_status_line(line)?)
        })
    }

    fn new_session<'a>(
        &'a self,
        session: &'a str,
        gpu: GpuTier,
        high_mem: bool,
    ) -> BoxFuture<'a, Result<CommandOutput, ColabError>> {
        Box::pin(async move {
            let args = build_new_args(session, gpu, high_mem)?;
            self.run_args(args, None).await
        })
    }

    fn stop_session<'a>(
        &'a self,
        session: &'a str,
    ) -> BoxFuture<'a, Result<CommandOutput, ColabError>> {
        Box::pin(async move {
            let args = build_stop_args(session)?;
            self.run_args(args, None).await
        })
    }

    fn exec_python_stdin<'a>(
        &'a self,
        session: &'a str,
        python_code: &'a str,
    ) -> BoxFuture<'a, Result<CommandOutput, ColabError>> {
        Box::pin(async move {
            let session = validate_session_name(session)?;
            let args = vec!["exec".to_owned(), "-s".to_owned(), session.to_owned()];
            self.run_args(args, Some(python_code)).await
        })
    }

    fn gpu_metrics<'a>(
        &'a self,
        session: &'a str,
    ) -> BoxFuture<'a, Result<parser::GpuMetrics, ColabError>> {
        Box::pin(async move {
            let out = self
                .exec_python_stdin(session, GPU_METRICS_PROBE_PY)
                .await?;
            Ok(parser::parse_nvidia_smi_csv(&out.stdout)?)
        })
    }

    fn vm_stats<'a>(
        &'a self,
        session: &'a str,
    ) -> BoxFuture<'a, Result<parser::VmStats, ColabError>> {
        Box::pin(async move {
            let out = self.exec_python_stdin(session, VM_STATS_PROBE_PY).await?;
            Ok(parser::parse_vm_stats(&out.stdout)?)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_new_args_validates_session_and_includes_gpu_flags() {
        let args = build_new_args("work-1", GpuTier::A100, true).expect("valid args");
        assert_eq!(
            args,
            vec!["new", "-s", "work-1", "--gpu", "A100", "--high-mem"]
        );

        let g4_args = build_new_args("work-g4", GpuTier::G4, true).expect("valid g4 args");
        assert_eq!(g4_args, vec!["new", "-s", "work-g4", "--gpu", "G4"]);

        let cpu_args = build_new_args("cpu-1", GpuTier::Cpu, false).expect("valid cpu args");
        assert_eq!(cpu_args, vec!["new", "-s", "cpu-1"]);

        assert!(build_new_args("-bad", GpuTier::T4, false).is_err());
    }

    #[test]
    fn build_exec_and_run_args_reject_path_traversal() {
        assert!(build_exec_file_args("work-1", Path::new("../evil.py")).is_err());
        let args = build_exec_file_args("work-1", Path::new("scripts/probe.py")).expect("valid");
        assert_eq!(args, vec!["exec", "-s", "work-1", "-f", "scripts/probe.py"]);

        let run_args = build_run_script_args(
            Some("work-1"),
            GpuTier::L4,
            false,
            true,
            Path::new("scripts/probe.py"),
        )
        .expect("valid run");
        assert_eq!(
            run_args,
            vec![
                "run",
                "-s",
                "work-1",
                "--gpu",
                "L4",
                "--keep",
                "scripts/probe.py"
            ]
        );
    }

    #[test]
    fn build_status_and_stop_args_validate_session_name() {
        assert_eq!(
            build_status_args("smoke-test").expect("ok"),
            vec!["status", "-s", "smoke-test"]
        );
        assert_eq!(
            build_stop_args("smoke-test").expect("ok"),
            vec!["stop", "-s", "smoke-test"]
        );
        assert!(build_stop_args("bad;cmd").is_err());
    }

    #[test]
    fn unique_session_name_is_valid_and_bounded() {
        let name = unique_session_name(&"wf-very-long-workflow-identifier-".repeat(3));
        assert!(name.len() <= 64);
        assert!(validate_session_name(&name).is_ok());
    }
}
