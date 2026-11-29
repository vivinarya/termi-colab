#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::time::Instant;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph};

use crate::app::{ActiveView, AppState};
use crate::watchdog::WatchdogStatus;

pub fn render(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
    let cu_text = match &state.usage {
        Some(u) => format!("CU: {:.2} ({:.2}/hr)", u.balance_cu, u.usage_rate_per_hr),
        None => "CU: --".to_owned(),
    };

    let sess_text = state
        .active_session_name()
        .map(|s| format!("Session: {s}"))
        .unwrap_or_else(|| "Session: none".to_owned());

    let gpu_text = match &state.gpu_metrics {
        Some(g) => format!(
            "{} | {}% | {}/{} MiB",
            g.name, g.utilization_pct, g.vram_used_mib, g.vram_total_mib
        ),
        None => "GPU: idle".to_owned(),
    };

    let (wd_text, wd_color) = match state.watchdog.evaluate(Instant::now()) {
        WatchdogStatus::NoSession => ("Idle: --".to_owned(), Color::DarkGray),
        WatchdogStatus::Active { remaining_secs } => (
            format!(
                "Idle: {:02}:{:02}",
                remaining_secs / 60,
                remaining_secs % 60
            ),
            Color::Green,
        ),
        WatchdogStatus::Warning { remaining_secs } => (
            format!(
                "WARN: {:02}:{:02}",
                remaining_secs / 60,
                remaining_secs % 60
            ),
            Color::Yellow,
        ),
        WatchdogStatus::Expired { .. } => ("EXPIRED".to_owned(), Color::Red),
    };

    let tab = |view: ActiveView, label: &'static str| {
        if state.active_view == view {
            Span::styled(
                format!(" {label} "),
                Style::default()
                    .bg(accent)
                    .fg(Color::Black)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(format!(" {label} "), Style::default().fg(Color::Gray))
        }
    };

    let nav_line = Line::from(vec![
        Span::styled(
            " colab-tui ",
            Style::default().fg(accent).add_modifier(Modifier::BOLD),
        ),
        tab(ActiveView::Workstation, "[F1] Workstation"),
        tab(ActiveView::Workflows, "[F2] Workflows"),
        tab(ActiveView::Assistant, "[F3] Agents"),
        tab(ActiveView::Metrics, "[F4] Metrics"),
        tab(ActiveView::Settings, "[F5] Settings"),
    ]);

    let telemetry_line = Line::from(vec![
        Span::raw(" "),
        Span::styled(cu_text, Style::default().fg(Color::White)),
        Span::raw(" | "),
        Span::styled(sess_text, Style::default().fg(accent)),
        Span::raw(" | "),
        Span::styled(gpu_text, Style::default().fg(Color::White)),
        Span::raw(" | "),
        Span::styled(wd_text, Style::default().fg(wd_color)),
    ]);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(accent));
    frame.render_widget(
        Paragraph::new(vec![nav_line, telemetry_line]).block(block),
        area,
    );
}
