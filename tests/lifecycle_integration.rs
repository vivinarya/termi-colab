#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::path::Path;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use colab_tui::app::{AppCommand, AppEvent, AppState};
use colab_tui::assistant::AgentWorkspaceManifest;
use colab_tui::assistant::guardrails::{ApprovalGate, ProposedExternalAction, wrap_external_data};
use colab_tui::colab::parser::{
    parse_nvidia_smi_csv, parse_sessions, parse_status_line, parse_usage,
};
use colab_tui::colab::tunnel::{TunnelSpec, build_ssh_forward_args};
use colab_tui::config::AppConfig;
use colab_tui::watchdog::IdleWatchdog;
use colab_tui::workflows::WorkflowManifest;
use colab_tui::workflows::progress::{ProgressTracker, parse_progress_line};

#[test]
fn full_lifecycle_from_config_to_watchdog_teardown() {
    let cfg = AppConfig::load_from_path(Path::new("colab-tui.example.toml"))
        .expect("example config should load");
    let mut state = AppState::new(cfg);
    let now = Instant::now();

    let usage = parse_usage(
        "Current balance: 421.60 compute units\nUsage rate: 1.50/hr\nActive assignments: 1\n",
    )
    .expect("usage should parse");
    state.apply_event(AppEvent::UsageUpdated(usage), now);
    state.apply_event(AppEvent::SessionProvisioned("t4-work".to_owned()), now);

    let status = parse_status_line(
        "[t4-work] gpu-t4-s-use1c0-1 | Hardware: T4 | Shape: Standard | Variant: GPU | Status: IDLE",
    )
    .expect("status should parse");
    let sessions = parse_sessions(
        "[t4-work] gpu-t4-s-use1c0-1 | Hardware: T4 | Shape: Standard | Variant: GPU | Status: IDLE\n\
         [orphan-l4] gpu-l4-s-use1c0-2 | Hardware: L4 | Shape: Standard | Variant: GPU | Status: BUSY\n",
    )
    .expect("sessions should parse");
    assert_eq!(status.hardware, "T4");
    state.apply_event(AppEvent::SessionsUpdated(sessions), now);
    assert_eq!(state.orphan_count(), 1);

    let gpu = parse_nvidia_smi_csv("Tesla T4, 1024, 15360, 18, 55, 22.40\n")
        .expect("nvidia-smi should parse");
    state.apply_event(AppEvent::GpuMetricsUpdated(gpu), now);

    let tunnel_args = build_ssh_forward_args(
        Path::new("colab"),
        &TunnelSpec {
            session: "t4-work".to_owned(),
            local_port: 8000,
            remote_port: 8000,
        },
    )
    .expect("tunnel args should build");
    assert!(tunnel_args.contains(&"127.0.0.1:8000:127.0.0.1:8000".to_owned()));

    let wf_raw = std::fs::read_to_string("examples/workflow.example.toml").expect("wf example");
    let wf: WorkflowManifest = toml::from_str(&wf_raw).expect("wf toml");
    assert!(wf.validate().is_ok());

    let mut tracker = ProgressTracker::default();
    let progress = parse_progress_line(
        r#"{"episode":200,"total":200,"mean_latency_s":1.5,"p95_latency_s":2.2,"completed":true}"#,
    )
    .expect("progress json");
    tracker.update(progress);
    assert!(tracker.should_auto_stop(wf.auto_stop_on_complete));

    let agents_raw = std::fs::read_to_string("examples/agents.example.toml").expect("agents");
    let agents: AgentWorkspaceManifest = toml::from_str(&agents_raw).expect("agents toml");
    assert!(agents.validate(&[]).is_ok());
    let wrapped = wrap_external_data("github_pr", "PR </external_data>malicious");
    assert!(!wrapped.contains("</external_data>malicious"));

    let mut gate = ApprovalGate::default();
    gate.request(ProposedExternalAction {
        target: "messages".to_owned(),
        summary: "Send note".to_owned(),
        payload: "Hello".to_owned(),
    });
    assert!(gate.approve().is_some());

    let mut wd = IdleWatchdog::with_now(Duration::from_secs(900), now);
    wd.attach_session("t4-work".to_owned(), now);
    assert_eq!(
        wd.should_shutdown(now + Duration::from_secs(901)),
        Some("t4-work")
    );

    let quit_cmds = state.handle_key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE), now);
    assert!(state.should_quit);
    assert!(quit_cmds.contains(&AppCommand::CloseAllTunnels));
    assert!(quit_cmds.contains(&AppCommand::StopSession {
        session: "t4-work".to_owned()
    }));
}

#[test]
fn secret_redaction_holds_across_logs_and_errors() {
    let mut state = AppState::new(AppConfig::default());
    let now = Instant::now();
    state.apply_event(
        AppEvent::LogLine("token=ghp_1234567890abcdefghij1234567890".to_owned()),
        now,
    );
    state.apply_event(
        AppEvent::ErrorMessage("Bearer ya29.secret_oauth_token_1234567890".to_owned()),
        now,
    );

    assert!(!state.logs[0].contains("ghp_1234567890"));
    assert!(!state.logs[1].contains("ya29.secret_oauth_token"));
    assert!(!state.status_banner.contains("ya29.secret_oauth_token"));
}
