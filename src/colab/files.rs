#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::path::Path;
use std::process::Stdio;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use crate::colab::{ColabError, CommandOutput};
use crate::security::{
    SecurityError, redact_secrets, validate_local_path, validate_remote_path, validate_session_name,
};

pub fn build_drivemount_args(
    session: &str,
    mount_path: Option<&str>,
) -> Result<Vec<String>, SecurityError> {
    let session = validate_session_name(session)?;
    let target = validate_remote_path(mount_path.unwrap_or("/content/drive"))?;
    Ok(vec![
        "drivemount".to_owned(),
        "-s".to_owned(),
        session.to_owned(),
        target.to_owned(),
    ])
}

pub fn build_upload_args(
    session: &str,
    local_path: &Path,
    remote_path: &str,
) -> Result<Vec<String>, SecurityError> {
    let session = validate_session_name(session)?;
    let local = validate_local_path(local_path)?;
    let remote = validate_remote_path(remote_path)?;
    Ok(vec![
        "upload".to_owned(),
        "-s".to_owned(),
        session.to_owned(),
        local.to_string_lossy().into_owned(),
        remote.to_owned(),
    ])
}

pub fn build_download_args(
    session: &str,
    remote_path: &str,
    local_path: &Path,
) -> Result<Vec<String>, SecurityError> {
    let session = validate_session_name(session)?;
    let remote = validate_remote_path(remote_path)?;
    let local = validate_local_path(local_path)?;
    Ok(vec![
        "download".to_owned(),
        "-s".to_owned(),
        session.to_owned(),
        remote.to_owned(),
        local.to_string_lossy().into_owned(),
    ])
}

pub fn build_interactive_ssh_args(session: &str) -> Result<Vec<String>, SecurityError> {
    let session = validate_session_name(session)?;
    Ok(vec!["ssh".to_owned(), "-s".to_owned(), session.to_owned()])
}

pub fn build_remote_bash_args(
    session: &str,
    remote_script: &str,
) -> Result<Vec<String>, SecurityError> {
    let session = validate_session_name(session)?;
    let remote = validate_remote_path(remote_script)?;
    Ok(vec![
        "ssh".to_owned(),
        "-s".to_owned(),
        session.to_owned(),
        "--".to_owned(),
        "bash".to_owned(),
        remote.to_owned(),
    ])
}

pub async fn run_colab_command(
    colab_bin: &Path,
    args: Vec<String>,
) -> Result<CommandOutput, ColabError> {
    let output = Command::new(colab_bin)
        .args(&args)
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .await?;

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

pub async fn run_colab_command_streaming<F>(
    colab_bin: &Path,
    args: Vec<String>,
    on_line: F,
) -> Result<(), ColabError>
where
    F: FnMut(String),
{
    run_colab_command_streaming_with_env(colab_bin, args, &[], on_line).await
}

pub async fn run_colab_command_streaming_with_env<F>(
    colab_bin: &Path,
    args: Vec<String>,
    extra_env: &[(&str, &str)],
    mut on_line: F,
) -> Result<(), ColabError>
where
    F: FnMut(String),
{
    run_colab_command_streaming_cr(colab_bin, args, extra_env, move |line, _is_cr| {
        on_line(line);
    })
    .await
}

async fn stream_reader_lines_and_cr<R: AsyncRead + Unpin>(
    mut reader: R,
    tx: tokio::sync::mpsc::UnboundedSender<(String, bool)>,
    redact: bool,
    capture: bool,
) -> String {
    let mut chunk = [0u8; 4096];
    let mut pending: Vec<u8> = Vec::new();
    let mut captured = String::new();
    let mut prev_was_cr = false;

    loop {
        let Ok(n) = reader.read(&mut chunk).await else {
            break;
        };
        if n == 0 {
            break;
        }
        for &b in &chunk[..n] {
            if b == b'\n' {
                if prev_was_cr && pending.is_empty() {
                    prev_was_cr = false;
                    continue;
                }
                prev_was_cr = false;
                let text = String::from_utf8_lossy(&pending).into_owned();
                pending.clear();
                let out = if redact { redact_secrets(&text) } else { text };
                if capture && !out.is_empty() {
                    if !captured.is_empty() {
                        captured.push('\n');
                    }
                    captured.push_str(&out);
                }
                if !out.trim().is_empty() {
                    let _ = tx.send((out, false));
                }
            } else if b == b'\r' {
                prev_was_cr = true;
                let text = String::from_utf8_lossy(&pending).into_owned();
                pending.clear();
                let out = if redact { redact_secrets(&text) } else { text };
                if !out.trim().is_empty() {
                    let _ = tx.send((out, true));
                }
            } else {
                prev_was_cr = false;
                pending.push(b);
            }
        }
    }

    if !pending.is_empty() {
        let text = String::from_utf8_lossy(&pending).into_owned();
        let out = if redact { redact_secrets(&text) } else { text };
        if capture && !out.is_empty() {
            if !captured.is_empty() {
                captured.push('\n');
            }
            captured.push_str(&out);
        }
        if !out.trim().is_empty() {
            let _ = tx.send((out, false));
        }
    }

    captured
}

pub async fn run_colab_command_streaming_cr<F>(
    colab_bin: &Path,
    args: Vec<String>,
    extra_env: &[(&str, &str)],
    mut on_line: F,
) -> Result<(), ColabError>
where
    F: FnMut(String, bool),
{
    let mut cmd = Command::new(colab_bin);
    cmd.args(&args)
        .env("PYTHONUNBUFFERED", "1")
        .kill_on_drop(true)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for &(k, v) in extra_env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn()?;

    let (line_tx, mut line_rx) = tokio::sync::mpsc::unbounded_channel::<(String, bool)>();

    let stdout_handle = child.stdout.take().map(|stdout| {
        let tx = line_tx.clone();
        tokio::spawn(stream_reader_lines_and_cr(stdout, tx, true, false))
    });

    let stderr_handle = child.stderr.take().map(|stderr| {
        let tx = line_tx.clone();
        tokio::spawn(stream_reader_lines_and_cr(stderr, tx, true, true))
    });
    drop(line_tx);

    while let Some((line, is_cr)) = line_rx.recv().await {
        on_line(line, is_cr);
    }

    if let Some(handle) = stdout_handle {
        let _ = handle.await;
    }
    let status = child.wait().await?;
    let stderr_raw = match stderr_handle {
        Some(handle) => handle.await.unwrap_or_default(),
        None => String::new(),
    };
    if !status.success() {
        return Err(ColabError::CommandFailed {
            code: status.code(),
            stderr: redact_secrets(&stderr_raw),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_sync_builders_construct_exact_colab_args() {
        assert_eq!(
            build_drivemount_args("s1", None).expect("ok"),
            vec!["drivemount", "-s", "s1", "/content/drive"]
        );
        assert_eq!(
            build_upload_args("s1", Path::new("data/in.csv"), "/content/in.csv").expect("ok"),
            vec!["upload", "-s", "s1", "data/in.csv", "/content/in.csv"]
        );
        assert_eq!(
            build_download_args("s1", "/content/drive/out.jsonl", Path::new("out.jsonl"))
                .expect("ok"),
            vec![
                "download",
                "-s",
                "s1",
                "/content/drive/out.jsonl",
                "out.jsonl"
            ]
        );
        assert_eq!(
            build_interactive_ssh_args("s1").expect("ok"),
            vec!["ssh", "-s", "s1"]
        );
        assert_eq!(
            build_remote_bash_args("s1", "/content/run.sh").expect("ok"),
            vec!["ssh", "-s", "s1", "--", "bash", "/content/run.sh"]
        );
    }

    #[test]
    fn file_sync_builders_reject_traversal_and_sensitive_paths() {
        assert!(build_drivemount_args("s1", Some("/etc/drive")).is_err());
        assert!(build_upload_args("s1", Path::new("../secret.txt"), "/content/a").is_err());
        assert!(build_download_args("s1", "/etc/passwd", Path::new("out.txt")).is_err());
        assert!(build_remote_bash_args("s1", "/etc/profile").is_err());
    }
}
