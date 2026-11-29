#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ParseError {
    #[error("command output was empty")]
    EmptyOutput,

    #[error("unexpected format in {context}: {line}")]
    UnexpectedFormat { context: &'static str, line: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageTelemetry {
    pub balance_cu: f64,
    pub usage_rate_per_hr: f64,
    pub active_assignments: u32,
}

impl UsageTelemetry {
    pub fn estimated_remaining_hours(&self) -> Option<f64> {
        if self.usage_rate_per_hr > 0.0 {
            Some(self.balance_cu / self.usage_rate_per_hr)
        } else {
            None
        }
    }

    pub fn session_cu_spent(&self, baseline_cu: f64) -> f64 {
        (baseline_cu - self.balance_cu).max(0.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KernelState {
    Idle,
    Busy,
    Unknown,
}

impl KernelState {
    fn from_str_token(raw: &str) -> Self {
        match raw.trim().to_ascii_uppercase().as_str() {
            "IDLE" => Self::Idle,
            "BUSY" => Self::Busy,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub name: String,
    pub runtime_id: String,
    pub hardware: String,
    pub shape: String,
    pub variant: String,
    pub status: KernelState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GpuMetrics {
    pub name: String,
    pub vram_used_mib: u64,
    pub vram_total_mib: u64,
    pub utilization_pct: u8,
    pub temperature_c: u32,
    pub power_draw_w: Option<f64>,
}

impl GpuMetrics {
    pub fn vram_ratio(&self) -> f64 {
        if self.vram_total_mib == 0 {
            0.0
        } else {
            self.vram_used_mib as f64 / self.vram_total_mib as f64
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VmStats {
    pub ram_used_bytes: u64,
    pub ram_total_bytes: u64,
    pub cpu_load_1m: f64,
    pub cpu_load_5m: f64,
    pub cpu_load_15m: f64,
    pub content_used_bytes: u64,
    pub content_total_bytes: u64,
    pub drive_used_bytes: Option<u64>,
    pub drive_total_bytes: Option<u64>,
}

fn parse_first_f64(raw: &str, context: &'static str) -> Result<f64, ParseError> {
    let token = raw
        .split(['/', ' '])
        .find(|part| !part.is_empty())
        .ok_or_else(|| ParseError::UnexpectedFormat {
            context,
            line: raw.to_owned(),
        })?;
    token
        .parse::<f64>()
        .map_err(|_| ParseError::UnexpectedFormat {
            context,
            line: raw.to_owned(),
        })
}

/// Parses `colab usage` output:
/// `Current balance: 421.60 compute units`
/// `Usage rate: 0.00/hr`
/// `Active assignments: 0`
pub fn parse_usage(output: &str) -> Result<UsageTelemetry, ParseError> {
    let trimmed = output.trim();
    if trimmed.is_empty() {
        return Err(ParseError::EmptyOutput);
    }

    let mut balance_cu: Option<f64> = None;
    let mut usage_rate_per_hr: Option<f64> = None;
    let mut active_assignments: Option<u32> = None;

    for line in trimmed.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("Current balance:") {
            balance_cu = Some(parse_first_f64(rest, "colab usage balance")?);
        } else if let Some(rest) = line.strip_prefix("Usage rate:") {
            usage_rate_per_hr = Some(parse_first_f64(rest, "colab usage rate")?);
        } else if let Some(rest) = line.strip_prefix("Active assignments:") {
            let parsed = rest
                .trim()
                .parse::<u32>()
                .map_err(|_| ParseError::UnexpectedFormat {
                    context: "colab usage assignments",
                    line: line.to_owned(),
                })?;
            active_assignments = Some(parsed);
        }
    }

    match (balance_cu, usage_rate_per_hr, active_assignments) {
        (Some(balance_cu), Some(usage_rate_per_hr), Some(active_assignments)) => {
            Ok(UsageTelemetry {
                balance_cu,
                usage_rate_per_hr,
                active_assignments,
            })
        }
        _ => Err(ParseError::UnexpectedFormat {
            context: "colab usage",
            line: trimmed.to_owned(),
        }),
    }
}

/// Parses a single `colab status` / `colab sessions` line:
/// `[smoke-test] gpu-t4-s-use1c0-1awhw53nf02l4 | Hardware: T4 | Shape: Standard | Variant: GPU | Status: IDLE`
pub fn parse_status_line(line: &str) -> Result<SessionInfo, ParseError> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return Err(ParseError::EmptyOutput);
    }

    let mut parts = trimmed.split('|').map(str::trim);
    let head = parts.next().ok_or_else(|| ParseError::UnexpectedFormat {
        context: "colab status",
        line: trimmed.to_owned(),
    })?;

    let close_bracket = head.find(']').ok_or_else(|| ParseError::UnexpectedFormat {
        context: "colab status head",
        line: head.to_owned(),
    })?;
    if !head.starts_with('[') {
        return Err(ParseError::UnexpectedFormat {
            context: "colab status head",
            line: head.to_owned(),
        });
    }

    let name = head[1..close_bracket].trim().to_owned();
    let runtime_id = head[close_bracket + 1..].trim().to_owned();
    if name.is_empty() || runtime_id.is_empty() {
        return Err(ParseError::UnexpectedFormat {
            context: "colab status id",
            line: head.to_owned(),
        });
    }

    let mut hardware = String::new();
    let mut shape = String::new();
    let mut variant = String::new();
    let mut status = KernelState::Unknown;

    for segment in parts {
        if let Some((key, val)) = segment.split_once(':') {
            let v = val.trim();
            match key.trim() {
                "Hardware" => hardware = v.to_owned(),
                "Shape" => shape = v.to_owned(),
                "Variant" => variant = v.to_owned(),
                "Status" => status = KernelState::from_str_token(v),
                _ => {}
            }
        }
    }

    if hardware.is_empty() {
        return Err(ParseError::UnexpectedFormat {
            context: "colab status hardware",
            line: trimmed.to_owned(),
        });
    }

    Ok(SessionInfo {
        name,
        runtime_id,
        hardware,
        shape,
        variant,
        status,
    })
}

/// Parses `colab sessions` output, returning an empty list when no sessions are active.
pub fn parse_sessions(output: &str) -> Result<Vec<SessionInfo>, ParseError> {
    let trimmed = output.trim();
    if trimmed.is_empty() || trimmed.contains("No active sessions found") {
        return Ok(Vec::new());
    }

    let mut sessions = Vec::new();
    for line in trimmed.lines().map(str::trim) {
        if line.is_empty() || line.starts_with("[colab]") {
            continue;
        }
        if line.starts_with('[') && line.contains('|') {
            sessions.push(parse_status_line(line)?);
        }
    }
    Ok(sessions)
}

/// Returns sessions active on the account that do not match the locally tracked session.
pub fn detect_orphan_sessions<'a>(
    sessions: &'a [SessionInfo],
    tracked_session: Option<&str>,
) -> Vec<&'a SessionInfo> {
    sessions
        .iter()
        .filter(|s| Some(s.name.as_str()) != tracked_session)
        .collect()
}

fn parse_u64_field(raw: &str, context: &'static str) -> Result<u64, ParseError> {
    raw.trim()
        .parse::<u64>()
        .map_err(|_| ParseError::UnexpectedFormat {
            context,
            line: raw.to_owned(),
        })
}

/// Parses `nvidia-smi --query-gpu=name,memory.used,memory.total,utilization.gpu,temperature.gpu,power.draw --format=csv,noheader,nounits`.
pub fn parse_nvidia_smi_csv(output: &str) -> Result<GpuMetrics, ParseError> {
    let line = output
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .ok_or(ParseError::EmptyOutput)?;

    let cols: Vec<&str> = line.split(',').map(str::trim).collect();
    if cols.len() < 6 {
        return Err(ParseError::UnexpectedFormat {
            context: "nvidia-smi csv",
            line: line.to_owned(),
        });
    }

    let name = cols[0].to_owned();
    let vram_used_mib = parse_u64_field(cols[1], "nvidia-smi vram_used")?;
    let vram_total_mib = parse_u64_field(cols[2], "nvidia-smi vram_total")?;
    let utilization_pct = cols[3]
        .parse::<u8>()
        .map_err(|_| ParseError::UnexpectedFormat {
            context: "nvidia-smi utilization",
            line: cols[3].to_owned(),
        })?;
    let temperature_c = cols[4]
        .parse::<u32>()
        .map_err(|_| ParseError::UnexpectedFormat {
            context: "nvidia-smi temperature",
            line: cols[4].to_owned(),
        })?;
    let power_draw_w =
        if cols[5].eq_ignore_ascii_case("[N/A]") || cols[5].eq_ignore_ascii_case("N/A") {
            None
        } else {
            Some(
                cols[5]
                    .parse::<f64>()
                    .map_err(|_| ParseError::UnexpectedFormat {
                        context: "nvidia-smi power_draw",
                        line: cols[5].to_owned(),
                    })?,
            )
        };

    Ok(GpuMetrics {
        name,
        vram_used_mib,
        vram_total_mib,
        utilization_pct,
        temperature_c,
        power_draw_w,
    })
}

/// Parses the JSON emitted by the remote VM stats Python probe.
pub fn parse_vm_stats(json_output: &str) -> Result<VmStats, ParseError> {
    let trimmed = json_output.trim();
    if trimmed.is_empty() {
        return Err(ParseError::EmptyOutput);
    }
    serde_json::from_str(trimmed).map_err(|_| ParseError::UnexpectedFormat {
        context: "vm stats json",
        line: trimmed.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_usage_reads_captured_colab_usage_output() {
        let raw =
            "Current balance: 421.60 compute units\nUsage rate: 0.00/hr\nActive assignments: 0\n";
        let usage = parse_usage(raw).expect("captured usage output should parse");
        assert!((usage.balance_cu - 421.60).abs() < 1e-6);
        assert!((usage.usage_rate_per_hr - 0.00).abs() < 1e-6);
        assert_eq!(usage.active_assignments, 0);
        assert_eq!(usage.estimated_remaining_hours(), None);
    }

    #[test]
    fn parse_usage_computes_remaining_hours_and_session_spend() {
        let raw =
            "Current balance: 421.60 compute units\nUsage rate: 2.00/hr\nActive assignments: 1\n";
        let usage = parse_usage(raw).expect("usage output should parse");
        assert!((usage.estimated_remaining_hours().expect("rate > 0") - 210.8).abs() < 1e-6);
        assert!((usage.session_cu_spent(425.0) - 3.4).abs() < 1e-6);
    }

    #[test]
    fn parse_status_reads_captured_colab_status_line() {
        let line = "[smoke-test] gpu-t4-s-use1c0-1awhw53nf02l4 | Hardware: T4 | Shape: Standard | Variant: GPU | Status: IDLE";
        let info = parse_status_line(line).expect("captured status line should parse");
        assert_eq!(info.name, "smoke-test");
        assert_eq!(info.runtime_id, "gpu-t4-s-use1c0-1awhw53nf02l4");
        assert_eq!(info.hardware, "T4");
        assert_eq!(info.shape, "Standard");
        assert_eq!(info.variant, "GPU");
        assert_eq!(info.status, KernelState::Idle);
    }

    #[test]
    fn parse_sessions_handles_empty_server_message() {
        let raw = "[colab] No active sessions found on server.\n";
        let sessions = parse_sessions(raw).expect("empty sessions output should parse");
        assert!(sessions.is_empty());
    }

    #[test]
    fn detect_orphan_sessions_flags_untracked_sessions() {
        let raw = concat!(
            "[smoke-test] gpu-t4-s-use1c0-1awhw53nf02l4 | Hardware: T4 | Shape: Standard | Variant: GPU | Status: IDLE\n",
            "[orphan-l4] gpu-l4-s-use1c0-999999999999 | Hardware: L4 | Shape: Standard | Variant: GPU | Status: BUSY\n"
        );
        let sessions = parse_sessions(raw).expect("multi-session output should parse");
        let orphans = detect_orphan_sessions(&sessions, Some("smoke-test"));
        assert_eq!(orphans.len(), 1);
        assert_eq!(orphans[0].name, "orphan-l4");
        assert_eq!(orphans[0].status, KernelState::Busy);
    }

    #[test]
    fn parse_nvidia_smi_reads_captured_t4_csv() {
        let raw = "Tesla T4, 0, 15360, 0, 52, 10.63\n";
        let gpu = parse_nvidia_smi_csv(raw).expect("captured nvidia-smi output should parse");
        assert_eq!(gpu.name, "Tesla T4");
        assert_eq!(gpu.vram_used_mib, 0);
        assert_eq!(gpu.vram_total_mib, 15360);
        assert_eq!(gpu.utilization_pct, 0);
        assert_eq!(gpu.temperature_c, 52);
        assert!((gpu.power_draw_w.expect("power draw") - 10.63).abs() < 1e-6);
        assert!((gpu.vram_ratio() - 0.0).abs() < 1e-6);
    }

    #[test]
    fn parse_nvidia_smi_handles_na_power_draw() {
        let raw = "NVIDIA RTX PRO 6000 Blackwell, 49152, 98304, 88, 64, [N/A]\n";
        let gpu = parse_nvidia_smi_csv(raw).expect("N/A power draw should parse");
        assert_eq!(gpu.power_draw_w, None);
        assert!((gpu.vram_ratio() - 0.5).abs() < 1e-6);
    }

    #[test]
    fn parse_vm_stats_reads_probe_json() {
        let raw = r#"{"ram_used_bytes":2147483648,"ram_total_bytes":13631488000,"cpu_load_1m":0.42,"cpu_load_5m":0.31,"cpu_load_15m":0.18,"content_used_bytes":1048576,"content_total_bytes":107374182400,"drive_used_bytes":null,"drive_total_bytes":null}"#;
        let vm = parse_vm_stats(raw).expect("vm stats json should parse");
        assert_eq!(vm.ram_used_bytes, 2_147_483_648);
        assert_eq!(vm.ram_total_bytes, 13_631_488_000);
        assert!((vm.cpu_load_1m - 0.42).abs() < 1e-6);
        assert_eq!(vm.drive_used_bytes, None);
    }
}
