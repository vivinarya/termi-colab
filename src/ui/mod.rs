#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub mod assistant;
pub mod help;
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

#[derive(Debug, Clone, Copy)]
pub struct Theme {
    pub accent: Color,
    pub accent_soft: Color,
    pub border: Color,
    pub surface: Color,
    pub ink: Color,
    pub text: Color,
    pub muted: Color,
    pub ok: Color,
    pub warn: Color,
    pub danger: Color,
}

impl Theme {
    pub fn from_hex(hex: &str) -> Self {
        let (r, g, b) = parse_rgb(hex).unwrap_or((0x17, 0x93, 0xD1));
        let blend = |c: u8, target: u8| -> u8 {
            ((u16::from(c) * 65 + u16::from(target) * 35) / 100) as u8
        };
        Self {
            accent: Color::Rgb(r, g, b),
            accent_soft: Color::Rgb(blend(r, 0x73), blend(g, 0x7B), blend(b, 0x96)),
            border: Color::Rgb(0x3B, 0x40, 0x58),
            surface: Color::Rgb(0x1B, 0x1F, 0x30),
            ink: Color::Rgb(0x0E, 0x10, 0x1A),
            text: Color::Rgb(0xCD, 0xD6, 0xF4),
            muted: Color::Rgb(0x73, 0x7B, 0x96),
            ok: Color::Rgb(0x73, 0xDA, 0xCA),
            warn: Color::Rgb(0xE5, 0xC0, 0x7B),
            danger: Color::Rgb(0xE0, 0x6C, 0x75),
        }
    }
}

fn parse_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let trimmed = hex.trim();
    if trimmed.len() == 7
        && trimmed.starts_with('#')
        && let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&trimmed[1..3], 16),
            u8::from_str_radix(&trimmed[3..5], 16),
            u8::from_str_radix(&trimmed[5..7], 16),
        )
    {
        return Some((r, g, b));
    }
    None
}

/// Parses `#RRGGBB` hex color strings, falling back to Arch Linux cyan (`#1793D1`).
pub fn parse_hex_color(hex: &str) -> Color {
    match parse_rgb(hex) {
        Some((r, g, b)) => Color::Rgb(r, g, b),
        None => ARCH_CYAN,
    }
}

pub fn render(frame: &mut Frame, state: &AppState) {
    let theme = Theme::from_hex(&state.config.theme_accent);
    let area = frame.area();

    if state.show_splash {
        splash::render(frame, area, state, &theme);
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

    topbar::render(frame, chunks[0], state, &theme);

    match state.active_view {
        ActiveView::Workstation => workstation::render(frame, chunks[1], state, &theme),
        ActiveView::Workflows => workflows::render(frame, chunks[1], state, &theme),
        ActiveView::Assistant => assistant::render(frame, chunks[1], state, &theme),
        ActiveView::Metrics => metrics::render(frame, chunks[1], state, &theme),
        ActiveView::Settings => settings::render(frame, chunks[1], state, &theme),
    }

    render_footer(frame, chunks[2], state, &theme);

    if state.show_help {
        help::render(frame, area, &theme);
    }
}

fn render_footer(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let line = match &state.input_mode {
        InputMode::Normal => {
            let session_span = match state.active_session_name() {
                Some(sess) => Span::styled(
                    format!(" ● {sess} "),
                    Style::default()
                        .bg(theme.surface)
                        .fg(theme.ok)
                        .add_modifier(Modifier::BOLD),
                ),
                None => Span::styled(
                    " ○ offline ",
                    Style::default().bg(theme.surface).fg(theme.muted),
                ),
            };
            Line::from(vec![
                Span::styled(
                    " NORMAL ",
                    Style::default()
                        .bg(theme.accent)
                        .fg(theme.ink)
                        .add_modifier(Modifier::BOLD),
                ),
                session_span,
                Span::styled(" [F1-F5]", Style::default().fg(theme.accent_soft)),
                Span::styled(" Views ", Style::default().fg(theme.muted)),
                Span::styled("[j/k]", Style::default().fg(theme.accent_soft)),
                Span::styled(" Nav ", Style::default().fg(theme.muted)),
                Span::styled("[/]", Style::default().fg(theme.accent_soft)),
                Span::styled(" Filter ", Style::default().fg(theme.muted)),
                Span::styled("[r]", Style::default().fg(theme.accent_soft)),
                Span::styled(" Refresh ", Style::default().fg(theme.muted)),
                Span::styled("[0]", Style::default().fg(theme.accent_soft)),
                Span::styled(" Splash ", Style::default().fg(theme.muted)),
                Span::styled("[?]", Style::default().fg(theme.accent_soft)),
                Span::styled(" Guide ", Style::default().fg(theme.muted)),
                Span::styled("[q]", Style::default().fg(theme.accent_soft)),
                Span::styled(" Quit ", Style::default().fg(theme.muted)),
                Span::styled(
                    format!(" {} ", state.status_banner),
                    Style::default().bg(theme.surface).fg(theme.text),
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
                InputMode::EditProfileName => "User profile name:",
                InputMode::EditOpenAiKey => "OpenAI API Key (empty to clear):",
                InputMode::EditOpenAiEndpoint => "OpenAI Endpoint URL (empty for default):",
                InputMode::EditHfToken => "HuggingFace Token (empty to clear):",
            };
            let is_secret = matches!(mode, InputMode::EditOpenAiKey | InputMode::EditHfToken);
            let display_buf = if is_secret {
                "•".repeat(state.input_buffer.chars().count())
            } else {
                state.input_buffer.clone()
            };
            let hint = if state.input_buffer.is_empty() {
                match mode {
                    InputMode::UploadLocalPath => " (paste local path & Enter)",
                    InputMode::DownloadRemotePath => " (e.g. out.csv or /content/out.csv)",
                    InputMode::RunScriptPath => " (local .py or /content/*.sh)",
                    InputMode::CustomTunnelPort => " (e.g. 8080)",
                    InputMode::EditOpenAiEndpoint => {
                        " (e.g. https://api.openai.com/v1/chat/completions)"
                    }
                    _ => "",
                }
            } else {
                ""
            };
            Line::from(vec![
                Span::styled(
                    " INPUT ",
                    Style::default()
                        .bg(theme.warn)
                        .fg(theme.ink)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!(" {label} {display_buf}_ "),
                    Style::default()
                        .bg(theme.surface)
                        .fg(theme.text)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(hint, Style::default().fg(theme.muted)),
                Span::styled(" [Enter]", Style::default().fg(theme.accent_soft)),
                Span::styled(" Confirm  ", Style::default().fg(theme.muted)),
                Span::styled("[Esc]", Style::default().fg(theme.accent_soft)),
                Span::styled(" Cancel", Style::default().fg(theme.muted)),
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
        assert!(text.contains("Profile"));
        assert!(text.contains("F1 Workstation"));
        assert!(!text.contains("--arch-sleek"));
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
        assert!(text.contains("[l] OAuth"));
        assert!(text.contains("OpenAI API Key"));
        assert!(text.contains("Theme Accent"));
        assert!(text.contains("#1793D1"));
    }

    #[test]
    fn help_modal_renders_quickstart_guide() {
        let mut state = AppState::new(AppConfig::default());
        state.show_help = true;
        let backend = TestBackend::new(120, 35);
        let mut terminal = Terminal::new(backend).expect("test terminal");
        terminal.draw(|f| render(f, &state)).expect("draw");
        let text = buffer_text(&terminal);
        assert!(text.contains("Quick-Start Guide"));
        assert!(text.contains("Train ML Models"));
        assert!(text.contains("LLM Agents"));
        assert!(!text.contains("typing lag"));
    }
}
