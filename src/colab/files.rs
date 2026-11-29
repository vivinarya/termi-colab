#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::path::Path;
use std::process::Stdio;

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
        return Err(ColabError::CommandFailed {
            code: output.status.code(),
            stderr,
        });
    }
    Ok(CommandOutput { stdout, stderr })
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
