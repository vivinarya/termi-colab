#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};

use crate::app::AppState;
use crate::ui::Theme;

pub fn render(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let top_h = if area.height < 24 { 10 } else { 11 };
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(top_h), Constraint::Min(10)])
        .split(area);

    render_auth_panel(frame, rows[0], state, theme);
    render_preferences_panel(frame, rows[1], state, theme);
}

fn render_auth_panel(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let (gh_status, gh_color) = if std::env::var_os("GITHUB_TOKEN").is_some() {
        ("Set (env)", theme.ok)
    } else {
        ("Not set (optional)", theme.muted)
    };
    let (cu_status, cu_color) = match &state.usage {
        Some(u) => (format!("Authenticated ({:.2} CU)", u.balance_cu), theme.ok),
        None => (
            "Not verified yet (press [l] to sign in or [r] to refresh)".to_owned(),
            theme.warn,
        ),
    };
    let openai_key_color = if state.openai_key_display.starts_with("Set") {
        theme.ok
    } else {
        theme.muted
    };
    let hf_color = if state.hf_token_display.starts_with("Set") {
        theme.ok
    } else {
        theme.muted
    };
    let endpoint_display = state
        .config
        .openai_base_url
        .as_deref()
        .unwrap_or("Default (from agent workspace.toml)");

    let lines = vec![
        Line::from(vec![
            Span::styled(" Colab CLI Binary:  ", Style::default().fg(theme.muted)),
            Span::styled(
                state.colab_cli_display.as_str(),
                Style::default().fg(theme.text),
            ),
        ]),
        Line::from(vec![
            Span::styled(" Google Colab Auth: ", Style::default().fg(theme.muted)),
            Span::styled(
                cu_status,
                Style::default().fg(cu_color).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled(" OpenAI API Key:    ", Style::default().fg(theme.muted)),
            Span::styled(
                state.openai_key_display.as_str(),
                Style::default().fg(openai_key_color),
            ),
        ]),
        Line::from(vec![
            Span::styled(" OpenAI Endpoint:   ", Style::default().fg(theme.muted)),
            Span::styled(endpoint_display, Style::default().fg(theme.text)),
        ]),
        Line::from(vec![
            Span::styled(" HuggingFace Token: ", Style::default().fg(theme.muted)),
            Span::styled(
                state.hf_token_display.as_str(),
                Style::default().fg(hf_color),
            ),
        ]),
        Line::from(vec![
            Span::styled(" GITHUB_TOKEN Env:  ", Style::default().fg(theme.muted)),
            Span::styled(gh_status, Style::default().fg(gh_color)),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                " [l] OAuth  ",
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "[i] CLI  ",
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "[a] OpenAI Key  ",
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "[u] Endpoint  ",
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "[t] HF Token",
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
    ];

    let block = Block::default()
        .title(Line::styled(
            " [F5] Google Colab Auth & API Keys ",
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.accent));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_preferences_panel(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let items = [
        ("User Profile", state.config.profile_name.clone()),
        ("Theme Accent", state.config.theme_accent.clone()),
        (
            "Default GPU",
            state
                .config
                .default_gpu
                .as_colab_flag()
                .unwrap_or("CPU")
                .to_owned(),
        ),
        (
            "Default High-Mem",
            if state.config.high_mem { "ON" } else { "OFF" }.to_owned(),
        ),
        (
            "Idle Auto-Stop",
            if state.config.idle_timeout_mins == 0 {
                "OFF (disabled)".to_owned()
            } else {
                format!("{} min", state.config.idle_timeout_mins)
            },
        ),
        (
            "Splash on Launch",
            if state.config.show_splash_on_start {
                "ON"
            } else {
                "OFF"
            }
            .to_owned(),
        ),
    ];

    let mut lines = vec![
        Line::from(vec![
            Span::styled(" Config File:   ", Style::default().fg(theme.muted)),
            Span::styled(
                crate::config::AppConfig::user_config_path()
                    .display()
                    .to_string(),
                Style::default().fg(theme.text),
            ),
        ]),
        Line::from(vec![
            Span::styled(" Workspace Dir: ", Style::default().fg(theme.muted)),
            Span::styled(
                state.config.primary_workspace_dir().display().to_string(),
                Style::default().fg(theme.text),
            ),
        ]),
        Line::from(vec![
            Span::styled(
                " [n]",
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" Edit Profile Name   ", Style::default().fg(theme.muted)),
            Span::styled(
                "[w]/[s]",
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" Save User Profile   ", Style::default().fg(theme.muted)),
            Span::styled(
                "[Left/Right/Space]",
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" Change", Style::default().fg(theme.muted)),
        ]),
        Line::from(""),
    ];

    for (idx, (label, val)) in items.iter().enumerate() {
        let selected = idx == state.selected_setting_idx;
        let marker = if selected { "▸" } else { " " };
        let style = if selected {
            Style::default()
                .bg(theme.surface)
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.text)
        };
        let val_style = if selected {
            Style::default()
                .bg(theme.surface)
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.accent_soft)
        };
        let mut spans = vec![
            Span::styled(format!(" {marker} {label:<18} "), style),
            Span::styled(format!("< {val} >"), val_style),
        ];
        if idx == 1 {
            spans.push(Span::raw("  "));
            spans.push(Span::styled("██", Style::default().fg(theme.accent)));
        }
        lines.push(Line::from(spans));
    }

    let block = Block::default()
        .title(Line::styled(
            " User Profile & Preferences ",
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.border));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}
