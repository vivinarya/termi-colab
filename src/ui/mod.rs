#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod assistant;
pub mod metrics;
pub mod settings;
pub mod splash;
pub mod topbar;
pub mod workflows;
pub mod workstation;

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::app::{ActiveView, AppState, InputMode};

pub const ARCH_CYAN: Color = Color::Rgb(0x17, 0x93, 0xD1);
pub const PEACH_TOP: Color = Color::Rgb(0xF4, 0x97, 0x8E);
pub const APRICOT_MID: Color = Color::Rgb(0xF8, 0xAD, 0x9D);
pub const GOLD_LOW: Color = Color::Rgb(0xF2, 0xC5, 0x7C);
pub const SHADOW_SLATE: Color = Color::Rgb(0x4A, 0x58, 0x70);
pub const BORDER_MUTED: Color = Color::Rgb(0x41, 0x48, 0x68);
pub const MINT_OK: Color = Color::Rgb(0x73, 0xDA, 0xCA);
pub const ROSE_ACCENT: Color = Color::Rgb(0xF7, 0x76, 0x8E);
pub const CYAN_ACCENT: Color = Color::Rgb(0x7D, 0xCF, 0xFF);
pub const TEXT_PRIMARY: Color = Color::Rgb(0xC0, 0xCA, 0xF5);
pub const TEXT_MUTED: Color = Color::Rgb(0x78, 0x7C, 0x99);

/// Parses `#RRGGBB` hex color strings, falling back to Arch Linux cyan (`#1793D1`).
pub fn parse_hex_color(hex: &str) -> Color {
    let trimmed = hex.trim();
    if trimmed.len() == 7
        && trimmed.starts_with('#')
        && let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&trimmed[1..3], 16),
            u8::from_str_radix(&trimmed[3..5], 16),
            u8::from_str_radix(&trimmed[5..7], 16),
        )
    {
        return Color::Rgb(r, g, b);
    }
    ARCH_CYAN
}

pub fn render(frame: &mut Frame, state: &AppState) {
    let accent = parse_hex_color(&state.config.theme_accent);
    let area = frame.area();

    if state.show_splash {
        splash::render(frame, area, state, accent);
        return;
    }

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(4),
            Constraint::Min(10),
            Constraint::Length(1),
        ])
        .split(area);

    topbar::render(frame, chunks[0], state, accent);

    match state.active_view {
        ActiveView::Workstation => workstation::render(frame, chunks[1], state, accent),
        ActiveView::Workflows => workflows::render(frame, chunks[1], state, accent),
        ActiveView::Assistant => assistant::render(frame, chunks[1], state, accent),
        ActiveView::Metrics => metrics::render(frame, chunks[1], state, accent),
        ActiveView::Settings => settings::render(frame, chunks[1], state, accent),
    }

    render_footer(frame, chunks[2], state, accent);
}

fn render_footer(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
    let line = match &state.input_mode {
        InputMode::Normal => {
            let sess = state.active_session_name().unwrap_or("offline");
            Line::from(vec![
                Span::styled(
                    " NORMAL ",
                    Style::default()
                        .bg(accent)
                        .fg(Color::Black)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(" {sess} "),
                    Style::default().fg(MINT_OK).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    " [F1-F5] Views  [j/k] Nav  [/] Filter  [r] Refresh  [q] Stop+Quit  ",
                    Style::default().fg(TEXT_MUTED),
                ),
                Span::styled(
                    format!(" {} ", state.status_banner),
                    Style::default().fg(TEXT_PRIMARY),
                ),
            ])
        }
        mode => {
            let label = match mode {
                InputMode::Normal => "",
                InputMode::FilterLogs => "Filter (/):",
                InputMode::RunScriptPath => "Run .py/.sh:",
                InputMode::UploadLocalPath => "Upload local -> /content/:",
                InputMode::DownloadRemotePath => "Download /content/...:",
                InputMode::CustomTunnelPort => "Forward 127.0.0.1:<port>:",
                InputMode::AgentPrompt => "Agent prompt:",
                InputMode::CreateWorkflow => "New workflow (id|gpu|script|auto_stop y/n):",
                InputMode::CreateAgent => "New agent (id|doc_or_prompt|approval y/n):",
            };
            Line::from(vec![
                Span::styled(
                    " INPUT ",
                    Style::default()
                        .bg(ROSE_ACCENT)
                        .fg(Color::Black)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(" {label} {}_ ", state.input_buffer),
                    Style::default()
                        .fg(TEXT_PRIMARY)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    " [Enter] Confirm  [Esc] Cancel",
                    Style::default().fg(TEXT_MUTED),
                ),
            ])
        }
    };

    frame.render_widget(Paragraph::new(line), area);
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use crate::colab::parser::{GpuMetrics, KernelState, SessionInfo, UsageTelemetry};
    use crate::config::AppConfig;

    fn buffer_text(terminal: &Terminal<TestBackend>) -> String {
        let buf = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..buf.area.height {
            for x in 0..buf.area.width {
                out.push_str(buf[(x, y)].symbol());
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn parse_hex_color_falls_back_to_arch_cyan() {
        assert_eq!(parse_hex_color("#1793D1"), Color::Rgb(0x17, 0x93, 0xD1));
        assert_eq!(parse_hex_color("invalid"), Color::Rgb(0x17, 0x93, 0xD1));
    }

    #[test]
    fn splash_screen_renders_termi_colab_banner() {
        let state = AppState::with_splash(AppConfig::default());
        let backend = TestBackend::new(120, 35);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        terminal.draw(|f| render(f, &state)).expect("draw");
        let text = buffer_text(&terminal);
        assert!(text.contains("termi-colab"));
        assert!(text.contains("launch termi-colab"));
        assert!(text.contains("F1 Workstation"));
    }

    #[test]
    fn topbar_renders_cu_balance_gpu_and_watchdog() {
        let mut state = AppState::new(AppConfig::default());
        state.usage = Some(UsageTelemetry {
            balance_cu: 421.60,
            usage_rate_per_hr: 1.50,
            active_assignments: 1,
        });
        state.active_session = Some("t4-work".to_owned());
        let backend = TestBackend::new(120, 30);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        terminal.draw(|f| render(f, &state)).expect("draw");
        let text = buffer_text(&terminal);
        assert!(text.contains("421.60"));
        assert!(text.contains("t4-work"));
    }

    #[test]
    fn workstation_view_renders_gpu_tiers_and_port_forwards() {
        let mut state = AppState::new(AppConfig::default());
        state.active_tunnel_ports = vec![8000];
        let backend = TestBackend::new(120, 35);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        terminal.draw(|f| render(f, &state)).expect("draw");
        let text = buffer_text(&terminal);
        assert!(text.contains("Workstation"));
        assert!(text.contains("8000"));
        assert!(text.contains("G4"));
    }

    #[test]
    fn metrics_view_renders_billing_gauges_and_orphan_sessions() {
        let mut state = AppState::new(AppConfig::default());
        state.active_view = crate::app::ActiveView::Metrics;
        state.gpu_metrics = Some(GpuMetrics {
            name: "Tesla T4".to_owned(),
            vram_used_mib: 4096,
            vram_total_mib: 15360,
            utilization_pct: 42,
            temperature_c: 55,
            power_draw_w: Some(32.5),
        });
        state.sessions = vec![SessionInfo {
            name: "orphan-l4".to_owned(),
            runtime_id: "gpu-l4-123".to_owned(),
            hardware: "L4".to_owned(),
            shape: "Standard".to_owned(),
            variant: "GPU".to_owned(),
            status: KernelState::Idle,
        }];
        let backend = TestBackend::new(120, 35);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        terminal.draw(|f| render(f, &state)).expect("draw");
        let text = buffer_text(&terminal);
        assert!(text.contains("Tesla T4"));
        assert!(text.contains("orphan-l4"));
    }

    #[test]
    fn workflows_view_renders_options_and_live_progress() {
        let mut state = AppState::new(AppConfig::default());
        state.active_view = ActiveView::Workflows;
        let raw = std::fs::read_to_string("examples/workflow.example.toml").expect("example");
        let wf: crate::workflows::WorkflowManifest = toml::from_str(&raw).expect("toml");
        state.workflow_option_indices = wf.default_selected_options();
        state.workflows = vec![wf];
        state
            .workflow_progress
            .update(crate::workflows::progress::WorkflowProgressEvent {
                episode: 50,
                total: 200,
                p95_latency_s: Some(2.45),
                em: Some(0.62),
                ..Default::default()
            });
        let backend = TestBackend::new(120, 35);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        terminal.draw(|f| render(f, &state)).expect("draw");
        let text = buffer_text(&terminal);
        assert!(text.contains("Generic GPU Benchmark"));
        assert!(text.contains("50 / 200"));
        assert!(text.contains("2.45"));
    }

    #[test]
    fn assistant_view_renders_agents_transcript_and_approval_modal() {
        let mut state = AppState::new(AppConfig::default());
        state.active_view = ActiveView::Assistant;
        let raw = std::fs::read_to_string("examples/agents.example.toml").expect("example");
        let ws: crate::assistant::AgentWorkspaceManifest = toml::from_str(&raw).expect("toml");
        state.agent_workspaces = vec![ws];
        state.agent_transcript = vec!["[planner]: Ready.".to_owned()];
        state
            .approval_gate
            .request(crate::assistant::guardrails::ProposedExternalAction {
                target: "messages".to_owned(),
                summary: "Send draft".to_owned(),
                payload: "Hi".to_owned(),
            });
        let backend = TestBackend::new(120, 35);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        terminal.draw(|f| render(f, &state)).expect("draw");
        let text = buffer_text(&terminal);
        assert!(text.contains("Task Planner"));
        assert!(text.contains("Manual Approval Required"));
        assert!(text.contains("Send draft"));
    }

    #[test]
    fn settings_view_renders_google_auth_and_preferences() {
        let mut state = AppState::new(AppConfig::default());
        state.active_view = ActiveView::Settings;
        let backend = TestBackend::new(120, 35);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        terminal.draw(|f| render(f, &state)).expect("draw");
        let text = buffer_text(&terminal);
        assert!(text.contains("Google Colab Auth"));
        assert!(text.contains("Google OAuth Login"));
        assert!(text.contains("Theme Accent"));
        assert!(text.contains("#1793D1"));
    }
}
