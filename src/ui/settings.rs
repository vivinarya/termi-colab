#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};

use crate::app::AppState;
use crate::ui::BORDER_MUTED;

pub fn render(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(8), Constraint::Min(10)])
        .split(area);

    render_auth_panel(frame, rows[0], state, accent);
    render_preferences_panel(frame, rows[1], state, accent);
}

fn render_auth_panel(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
    let gh_status = if std::env::var_os("GITHUB_TOKEN").is_some() {
        "Set (env)"
    } else {
        "Not set (optional)"
    };
    let cu_status = match &state.usage {
        Some(u) => format!("Authenticated ({:.2} CU)", u.balance_cu),
        None => "Not verified yet (press [l] to sign in or [r] to refresh)".to_owned(),
    };

    let lines = vec![
        Line::from(format!(" Colab CLI Binary:  {}", state.colab_cli_display)),
        Line::from(format!(" Google Colab Auth: {cu_status}")),
        Line::from(format!(" GITHUB_TOKEN Env:  {gh_status}")),
        Line::from(""),
        Line::styled(
            " [l] Google OAuth Login (interactive)   [I] Install google-colab-cli via uv",
            Style::default().fg(accent).add_modifier(Modifier::BOLD),
        ),
    ];

    let block = Block::default()
        .title(" [F5] Google Colab Auth & Environment ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(accent));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_preferences_panel(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
    let items = [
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
            format!("{} min", state.config.idle_timeout_mins),
        ),
    ];

    let mut lines = vec![
        Line::from(format!(
            " Config File:   {}",
            crate::config::AppConfig::user_config_path().display()
        )),
        Line::from(format!(
            " Workspace Dir: {}",
            state.config.primary_workspace_dir().display()
        )),
        Line::from(" [j/k] Select   [Left/Right/Space] Change Value   [w] Save Config"),
        Line::from(""),
    ];

    for (idx, (label, val)) in items.iter().enumerate() {
        let marker = if idx == state.selected_setting_idx {
            ">"
        } else {
            " "
        };
        let style = if idx == state.selected_setting_idx {
            Style::default().fg(accent).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::White)
        };
        lines.push(Line::styled(
            format!("{marker} {label:<18} < {val} >"),
            style,
        ));
    }

    let block = Block::default()
        .title(" Customizable Preferences ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_MUTED));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}
