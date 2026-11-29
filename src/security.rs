#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::io::{self, Write};
use std::net::IpAddr;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use regex::Regex;
use thiserror::Error;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::MakeWriter;
use url::{Host, Url};

#[derive(Debug, Error, PartialEq, Eq)]
pub enum SecurityError {
    #[error("invalid session name '{0}': must match ^[a-zA-Z0-9][a-zA-Z0-9_-]{{0,63}}$")]
    InvalidSessionName(String),

    #[error("invalid local bind port {0}: must be in 1024..=65535")]
    InvalidLocalBindPort(u16),

    #[error("invalid remote port {0}: must be in 1..=65535")]
    InvalidRemotePort(u16),

    #[error("unsafe local path '{path}': {reason}")]
    UnsafeLocalPath { path: String, reason: String },

    #[error("unsafe remote path '{path}': {reason}")]
    UnsafeRemotePath { path: String, reason: String },

    #[error("unsafe endpoint URL: {0}")]
    UnsafeEndpointUrl(String),
}

/// Validates a Colab session name: 1..=64 chars of ASCII alphanumeric, `-`, `_`,
/// and never starting with `-` so it can never be parsed as a CLI flag.
pub fn validate_session_name(name: &str) -> Result<&str, SecurityError> {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return Err(SecurityError::InvalidSessionName(name.to_owned()));
    }
    let first = bytes[0];
    if !first.is_ascii_alphanumeric() {
        return Err(SecurityError::InvalidSessionName(name.to_owned()));
    }
    if bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_')
    {
        Ok(name)
    } else {
        Err(SecurityError::InvalidSessionName(name.to_owned()))
    }
}

/// Validates a local port used for `127.0.0.1` SSH tunnel binding (unprivileged ports only).
pub fn validate_local_bind_port(port: u16) -> Result<u16, SecurityError> {
    if port < 1024 {
        return Err(SecurityError::InvalidLocalBindPort(port));
    }
    Ok(port)
}

/// Validates a remote target port on the Colab VM.
pub fn validate_remote_port(port: u16) -> Result<u16, SecurityError> {
    if port == 0 {
        return Err(SecurityError::InvalidRemotePort(port));
    }
    Ok(port)
}

const SENSITIVE_PATH_SEGMENTS: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    ".env",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    ".colab-cli-oauth-config.json",
    "windows",
    "system32",
];

/// Validates a local file path for upload/download/script execution.
/// Rejects empty paths, NUL bytes, `..` traversal components, and sensitive system/credential paths.
pub fn validate_local_path(path: &Path) -> Result<PathBuf, SecurityError> {
    let raw = path.to_string_lossy();
    if raw.is_empty() {
        return Err(SecurityError::UnsafeLocalPath {
            path: raw.into_owned(),
            reason: "path is empty".to_owned(),
        });
    }
    if raw.contains('\0') {
        return Err(SecurityError::UnsafeLocalPath {
            path: raw.into_owned(),
            reason: "path contains NUL byte".to_owned(),
        });
    }

    let mut normal_segments: Vec<String> = Vec::new();
    for seg in raw.split(['/', '\\']).filter(|s| !s.is_empty()) {
        if seg == ".." {
            return Err(SecurityError::UnsafeLocalPath {
                path: raw.into_owned(),
                reason: "parent directory traversal ('..') is forbidden".to_owned(),
            });
        }
        let lower = seg.to_ascii_lowercase();
        if SENSITIVE_PATH_SEGMENTS.iter().any(|bad| lower == *bad) || lower.starts_with(".env.") {
            return Err(SecurityError::UnsafeLocalPath {
                path: raw.into_owned(),
                reason: format!("sensitive path segment '{lower}' is forbidden"),
            });
        }
        let is_drive_prefix = lower.len() == 2 && lower.ends_with(':');
        if !is_drive_prefix && lower != "." {
            normal_segments.push(lower);
        }
    }

    for comp in path.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(SecurityError::UnsafeLocalPath {
                path: raw.into_owned(),
                reason: "parent directory traversal ('..') is forbidden".to_owned(),
            });
        }
    }

    if let Some(first) = normal_segments.first()
        && matches!(first.as_str(), "etc" | "root" | "proc" | "sys" | "dev")
    {
        return Err(SecurityError::UnsafeLocalPath {
            path: raw.into_owned(),
            reason: format!("system directory '/{first}' is forbidden"),
        });
    }

    Ok(path.to_path_buf())
}

/// Validates a remote Colab VM path (must reside under `/content` or `/tmp/colab-tui`).
pub fn validate_remote_path(path: &str) -> Result<&str, SecurityError> {
    if path.is_empty() {
        return Err(SecurityError::UnsafeRemotePath {
            path: path.to_owned(),
            reason: "path is empty".to_owned(),
        });
    }
    if path.contains('\0') || path.contains('\r') || path.contains('\n') {
        return Err(SecurityError::UnsafeRemotePath {
            path: path.to_owned(),
            reason: "path contains control characters".to_owned(),
        });
    }
    if path.split('/').any(|seg| seg == "..") {
        return Err(SecurityError::UnsafeRemotePath {
            path: path.to_owned(),
            reason: "parent directory traversal ('..') is forbidden".to_owned(),
        });
    }

    let allowed = path == "/content"
        || path.starts_with("/content/")
        || path == "/tmp/colab-tui"
        || path.starts_with("/tmp/colab-tui/");
    if !allowed {
        return Err(SecurityError::UnsafeRemotePath {
            path: path.to_owned(),
            reason: "remote path must be under /content or /tmp/colab-tui".to_owned(),
        });
    }

    Ok(path)
}

fn is_non_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_unspecified()
                || v4.is_multicast()
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 64)
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

/// Validates outbound HTTP/HTTPS endpoint URLs (SSRF defense).
/// - `http` is permitted ONLY for loopback (`127.0.0.1`, `localhost`, `[::1]`).
/// - `https` is permitted ONLY when host is in `allowed_https_hosts` and is not a private/link-local IP.
pub fn validate_endpoint_url(
    raw: &str,
    allowed_https_hosts: &[String],
) -> Result<Url, SecurityError> {
    let url = Url::parse(raw).map_err(|e| SecurityError::UnsafeEndpointUrl(e.to_string()))?;

    if !url.username().is_empty() || url.password().is_some() {
        return Err(SecurityError::UnsafeEndpointUrl(
            "embedded credentials in URL are forbidden".to_owned(),
        ));
    }

    let host = url
        .host()
        .ok_or_else(|| SecurityError::UnsafeEndpointUrl("missing URL host".to_owned()))?;

    match url.scheme() {
        "http" => {
            let is_loopback = match host {
                Host::Domain(d) => d.eq_ignore_ascii_case("localhost"),
                Host::Ipv4(ip) => ip.is_loopback(),
                Host::Ipv6(ip) => ip.is_loopback(),
            };
            if is_loopback {
                Ok(url)
            } else {
                Err(SecurityError::UnsafeEndpointUrl(
                    "plain http is allowed only for loopback hosts".to_owned(),
                ))
            }
        }
        "https" => {
            let host_str = match host {
                Host::Domain(d) => d.to_ascii_lowercase(),
                Host::Ipv4(ip) => {
                    if is_non_public_ip(IpAddr::V4(ip)) {
                        return Err(SecurityError::UnsafeEndpointUrl(
                            "private or link-local IPv4 host is forbidden".to_owned(),
                        ));
                    }
                    ip.to_string()
                }
                Host::Ipv6(ip) => {
                    if is_non_public_ip(IpAddr::V6(ip)) {
                        return Err(SecurityError::UnsafeEndpointUrl(
                            "private or link-local IPv6 host is forbidden".to_owned(),
                        ));
                    }
                    ip.to_string()
                }
            };

            let allowed = allowed_https_hosts
                .iter()
                .any(|entry| entry.eq_ignore_ascii_case(&host_str));
            if allowed {
                Ok(url)
            } else {
                Err(SecurityError::UnsafeEndpointUrl(format!(
                    "host '{host_str}' is not in allowed_https_hosts"
                )))
            }
        }
        other => Err(SecurityError::UnsafeEndpointUrl(format!(
            "unsupported URL scheme '{other}'"
        ))),
    }
}

struct RedactionRule {
    regex: Regex,
    replacement: &'static str,
}

fn redaction_rules() -> &'static [RedactionRule] {
    static RULES: OnceLock<Vec<RedactionRule>> = OnceLock::new();
    RULES.get_or_init(|| {
        let specs: &[(&str, &str)] = &[
            (r"(?i)\bBearer\s+[A-Za-z0-9\-._~+/]+=*", "Bearer [REDACTED]"),
            (r"\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{16,}\b", "[REDACTED_GH_TOKEN]"),
            (r"\bgithub_pat_[A-Za-z0-9_]{20,}\b", "[REDACTED_GH_PAT]"),
            (r"\bya29\.[A-Za-z0-9\-._]{20,}\b", "[REDACTED_OAUTH_TOKEN]"),
            (r"\bsk-[A-Za-z0-9\-_]{20,}\b", "[REDACTED_API_KEY]"),
            (r"\bhf_[A-Za-z0-9]{16,}\b", "[REDACTED_HF_TOKEN]"),
            (
                r#"(?i)("(?:access_token|refresh_token|client_secret|api_key|password|authorization|hf_token|openai_api_key)"\s*:\s*")[^"]*(")"#,
                "${1}[REDACTED]${2}",
            ),
            (
                r"(?i)\b(access_token|refresh_token|client_secret|api_key|password|hf_token|openai_api_key)=([^\s&]+)",
                "${1}=[REDACTED]",
            ),
        ];

        specs
            .iter()
            .filter_map(|(pattern, replacement)| {
                Regex::new(pattern)
                    .ok()
                    .map(|regex| RedactionRule { regex, replacement })
            })
            .collect()
    })
}

/// Redacts OAuth tokens, GitHub PATs, Bearer headers, and secret key-value fields from log text.
pub fn redact_secrets(input: &str) -> String {
    let mut out = input.to_owned();
    for rule in redaction_rules() {
        out = rule.regex.replace_all(&out, rule.replacement).into_owned();
    }
    out
}

/// `tracing_subscriber` writer that buffers each formatted log event and redacts secrets before writing to stderr.
pub struct RedactingWriter {
    buf: Vec<u8>,
}

impl Write for RedactingWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let text = String::from_utf8_lossy(&self.buf);
        let redacted = redact_secrets(&text);
        self.buf.clear();
        let mut stderr = io::stderr().lock();
        stderr.write_all(redacted.as_bytes())?;
        stderr.flush()
    }
}

impl Drop for RedactingWriter {
    fn drop(&mut self) {
        let _ = self.flush();
    }
}

#[derive(Clone, Copy, Default)]
pub struct RedactingMakeWriter;

impl<'a> MakeWriter<'a> for RedactingMakeWriter {
    type Writer = RedactingWriter;

    fn make_writer(&'a self) -> Self::Writer {
        RedactingWriter { buf: Vec::new() }
    }
}

/// Initializes `tracing` with secret-redacting stderr output. Safe to call multiple times.
pub fn init_redacting_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(RedactingMakeWriter)
        .with_ansi(false)
        .try_init();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_name_accepts_valid_identifiers() {
        assert_eq!(validate_session_name("smoke-test"), Ok("smoke-test"));
        assert_eq!(validate_session_name("g4_lab_01"), Ok("g4_lab_01"));
    }

    #[test]
    fn session_name_rejects_injection_and_flag_prefix() {
        assert!(validate_session_name("").is_err());
        assert!(validate_session_name("-s").is_err());
        assert!(validate_session_name("test;rm -rf").is_err());
        assert!(validate_session_name("test name").is_err());
        assert!(validate_session_name(&"a".repeat(65)).is_err());
    }

    #[test]
    fn port_validation_enforces_bounds() {
        assert_eq!(validate_local_bind_port(8000), Ok(8000));
        assert!(validate_local_bind_port(80).is_err());
        assert_eq!(validate_remote_port(80), Ok(80));
        assert!(validate_remote_port(0).is_err());
    }

    #[test]
    fn local_path_rejects_traversal_and_sensitive_locations() {
        assert!(validate_local_path(Path::new("./scripts/train.py")).is_ok());
        assert!(validate_local_path(Path::new("../secrets.txt")).is_err());
        assert!(validate_local_path(Path::new(r"..\secret.txt")).is_err());
        assert!(validate_local_path(Path::new(r"C:\Windows\System32\cmd.exe")).is_err());
        assert!(validate_local_path(Path::new("/home/user/.ssh/id_ed25519")).is_err());
        assert!(validate_local_path(Path::new("/etc/passwd")).is_err());
        assert!(validate_local_path(Path::new(".env.local")).is_err());
    }

    #[test]
    fn remote_path_restricts_to_content_and_tmp_namespace() {
        assert_eq!(
            validate_remote_path("/content/drive/MyDrive/out.jsonl"),
            Ok("/content/drive/MyDrive/out.jsonl")
        );
        assert!(validate_remote_path("/content/../etc/passwd").is_err());
        assert!(validate_remote_path("/etc/shadow").is_err());
        assert!(validate_remote_path("/content\nrm -rf").is_err());
    }

    #[test]
    fn endpoint_url_blocks_ssrf_and_allows_loopback_or_allowlisted_https() {
        let allow = vec!["api.github.com".to_owned()];
        assert!(validate_endpoint_url("http://127.0.0.1:8000/v1/chat/completions", &allow).is_ok());
        assert!(validate_endpoint_url("http://localhost:11434/api/tags", &allow).is_ok());
        assert!(validate_endpoint_url("https://api.github.com/user/repos", &allow).is_ok());

        assert!(validate_endpoint_url("http://169.254.169.254/latest/meta-data", &allow).is_err());
        assert!(validate_endpoint_url("https://evil.example.com/hook", &allow).is_err());
        assert!(validate_endpoint_url("file:///etc/passwd", &allow).is_err());
        assert!(validate_endpoint_url("https://user:pass@api.github.com/", &allow).is_err());
    }

    #[test]
    fn redact_secrets_masks_tokens_and_json_fields() {
        let raw = concat!(
            "Authorization: Bearer ya29.a0AfH6SMBx1234567890abcdef ",
            "ghp_1234567890abcdefghij1234567890 ",
            "github_pat_11ABCDEFG_0123456789abcdefghij ",
            "hf_AbCdEfGhIjKlMnOpQrStUvWxYz ",
            "HF_TOKEN=secret_hf_val ",
            r#"{"access_token":"secret_val","ok":"yes"}"#
        );
        let redacted = redact_secrets(raw);
        assert!(!redacted.contains("ya29.a0AfH6SMBx1234567890abcdef"));
        assert!(!redacted.contains("ghp_1234567890abcdefghij1234567890"));
        assert!(!redacted.contains("github_pat_11ABCDEFG_0123456789abcdefghij"));
        assert!(!redacted.contains("hf_AbCdEfGhIjKlMnOpQrStUvWxYz"));
        assert!(!redacted.contains("secret_hf_val"));
        assert!(!redacted.contains("secret_val"));
        assert!(redacted.contains(r#""ok":"yes""#));
    }
}
