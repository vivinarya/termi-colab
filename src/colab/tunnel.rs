#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::collections::HashMap;
use std::path::Path;
use std::process::Stdio;

use tokio::process::{Child, Command};

use crate::colab::ColabError;
use crate::security::{
    SecurityError, validate_local_bind_port, validate_remote_port, validate_session_name,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TunnelSpec {
    pub session: String,
    pub local_port: u16,
    pub remote_port: u16,
}

#[derive(Debug)]
pub struct ActiveTunnel {
    pub spec: TunnelSpec,
    pub child: Child,
}

#[derive(Debug, Default)]
pub struct TunnelManager {
    active: HashMap<u16, ActiveTunnel>,
}

impl TunnelManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn active_ports(&self) -> Vec<u16> {
        let mut ports: Vec<u16> = self.active.keys().copied().collect();
        ports.sort_unstable();
        ports
    }

    pub fn is_open(&self, local_port: u16) -> bool {
        self.active.contains_key(&local_port)
    }

    pub async fn open(&mut self, colab_bin: &Path, spec: TunnelSpec) -> Result<(), ColabError> {
        if self.active.contains_key(&spec.local_port) {
            return Ok(());
        }
        let args = build_ssh_forward_args(colab_bin, &spec)?;
        let child = Command::new("ssh")
            .args(&args)
            .kill_on_drop(true)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()?;

        self.active
            .insert(spec.local_port, ActiveTunnel { spec, child });
        Ok(())
    }

    pub async fn close(&mut self, local_port: u16) -> Result<(), ColabError> {
        if let Some(mut tunnel) = self.active.remove(&local_port) {
            let _ = tunnel.child.kill().await;
            let _ = tunnel.child.wait().await;
        }
        Ok(())
    }

    pub async fn close_all(&mut self) {
        let ports: Vec<u16> = self.active.keys().copied().collect();
        for port in ports {
            let _ = self.close(port).await;
        }
    }
}

fn validate_bin_for_proxy_command(colab_bin: &Path) -> Result<String, SecurityError> {
    let raw = colab_bin.to_string_lossy();
    if raw.is_empty()
        || raw
            .chars()
            .any(|c| matches!(c, ';' | '&' | '|' | '$' | '`' | '"' | '\'' | '\n' | '\r'))
    {
        return Err(SecurityError::UnsafeLocalPath {
            path: raw.into_owned(),
            reason: "colab binary path contains forbidden characters".to_owned(),
        });
    }
    Ok(raw.into_owned())
}

/// Builds OpenSSH arguments for local-only (`127.0.0.1`) port forwarding over `colab ssh --proxy-mode`.
pub fn build_ssh_forward_args(
    colab_bin: &Path,
    spec: &TunnelSpec,
) -> Result<Vec<String>, SecurityError> {
    let session = validate_session_name(&spec.session)?;
    let local_port = validate_local_bind_port(spec.local_port)?;
    let remote_port = validate_remote_port(spec.remote_port)?;
    let bin = validate_bin_for_proxy_command(colab_bin)?;

    let known_hosts = if cfg!(windows) {
        "UserKnownHostsFile=NUL"
    } else {
        "UserKnownHostsFile=/dev/null"
    };
    let proxy_cmd = format!("ProxyCommand={bin} ssh --proxy-mode -s {session}");
    let forward = format!("127.0.0.1:{local_port}:127.0.0.1:{remote_port}");

    Ok(vec![
        "-N".to_owned(),
        "-T".to_owned(),
        "-o".to_owned(),
        "ExitOnForwardFailure=yes".to_owned(),
        "-o".to_owned(),
        "StrictHostKeyChecking=no".to_owned(),
        "-o".to_owned(),
        known_hosts.to_owned(),
        "-o".to_owned(),
        proxy_cmd,
        "-L".to_owned(),
        forward,
        "root@colab".to_owned(),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssh_forward_args_bind_loopback_only_and_use_proxy_mode() {
        let spec = TunnelSpec {
            session: "smoke-test".to_owned(),
            local_port: 8000,
            remote_port: 8000,
        };
        let args = build_ssh_forward_args(Path::new("colab"), &spec).expect("valid tunnel args");
        assert!(args.contains(&"-N".to_owned()));
        assert!(args.contains(&"-T".to_owned()));
        assert!(args.contains(&"ExitOnForwardFailure=yes".to_owned()));
        assert!(args.contains(&"StrictHostKeyChecking=no".to_owned()));
        let expected_kh = if cfg!(windows) {
            "UserKnownHostsFile=NUL"
        } else {
            "UserKnownHostsFile=/dev/null"
        };
        assert!(args.contains(&expected_kh.to_owned()));
        assert!(
            args.iter().any(
                |a| a.contains("ProxyCommand=") && a.contains("ssh --proxy-mode -s smoke-test")
            )
        );
        assert!(args.contains(&"127.0.0.1:8000:127.0.0.1:8000".to_owned()));
        assert_eq!(args.last().map(String::as_str), Some("root@colab"));
    }

    #[test]
    fn ssh_forward_args_reject_invalid_session_port_or_shell_chars_in_bin() {
        let bad_session = TunnelSpec {
            session: "-bad".to_owned(),
            local_port: 8000,
            remote_port: 8000,
        };
        assert!(build_ssh_forward_args(Path::new("colab"), &bad_session).is_err());

        let bad_port = TunnelSpec {
            session: "ok-1".to_owned(),
            local_port: 80,
            remote_port: 8000,
        };
        assert!(build_ssh_forward_args(Path::new("colab"), &bad_port).is_err());

        let ok_spec = TunnelSpec {
            session: "ok-1".to_owned(),
            local_port: 8000,
            remote_port: 8000,
        };
        assert!(build_ssh_forward_args(Path::new("colab;rm"), &ok_spec).is_err());
        assert!(build_ssh_forward_args(Path::new(r#"colab"bad"#), &ok_spec).is_err());
    }
}
