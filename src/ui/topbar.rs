#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::time::Instant;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};

use crate::app::{ActiveView, AppState};
use crate::ui::Theme;
use crate::watchdog::WatchdogStatus;

pub fn render(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let cu_text = match &state.usage {
        Some(u) => format!("{:.2} ({:.2}/hr)", u.balance_cu, u.usage_rate_per_hr),
        None => "--".to_owned(),
    };

    let (sess_text, sess_color) = match state.active_session_name() {
        Some(s) => (s.to_owned(), theme.ok),
        None => ("none".to_owned(), theme.muted),
    };

    let (gpu_text, gpu_color) = match &state.gpu_metrics {
        Some(g) => (
            format!(
                "{} | {}% | {}/{} MiB",
                g.name, g.utilization_pct, g.vram_used_mib, g.vram_total_mib
            ),
            theme.text,
        ),
        None => ("idle".to_owned(), theme.muted),
    };

    let (wd_text, wd_color) = match state.watchdog.evaluate(Instant::now()) {
        WatchdogStatus::Disabled => ("OFF".to_owned(), theme.warn),
        WatchdogStatus::NoSession => ("--".to_owned(), theme.muted),
        WatchdogStatus::Active { remaining_secs } => (
            format!("{:02}:{:02}", remaining_secs / 60, remaining_secs % 60),
            theme.ok,
        ),
        WatchdogStatus::Warning { remaining_secs } => (
            format!("WARN {:02}:{:02}", remaining_secs / 60, remaining_secs % 60),
            theme.warn,
        ),
        WatchdogStatus::Expired { .. } => ("EXPIRED".to_owned(), theme.danger),
    };

    let tab = |view: ActiveView, label: &'static str| {
        if state.active_view == view {
            Span::styled(
                format!(" {label} "),
                Style::default()
                    .bg(theme.accent)
                    .fg(theme.ink)
                    .add_modifier(Modifier::BOLD),
            )
        } else {
            Span::styled(format!(" {label} "), Style::default().fg(theme.muted))
        }
    };

    let nav_line = Line::from(vec![
        Span::styled(
            " TERMI-COLAB ",
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ),
        tab(ActiveView::Workstation, "[F1] Workstation"),
        tab(ActiveView::Workflows, "[F2] Workflows"),
        tab(ActiveView::Assistant, "[F3] Agents"),
        tab(ActiveView::Metrics, "[F4] Metrics"),
        tab(ActiveView::Settings, "[F5] Settings"),
    ]);

    let sep = Span::styled("  │  ", Style::default().fg(theme.border));
    let telemetry_line = Line::from(vec![
        Span::styled(" CU: ", Style::default().fg(theme.muted)),
        Span::styled(cu_text, Style::default().fg(theme.text)),
        sep.clone(),
        Span::styled("Session: ", Style::default().fg(theme.muted)),
        Span::styled(sess_text, Style::default().fg(sess_color)),
        sep.clone(),
        Span::styled("GPU: ", Style::default().fg(theme.muted)),
        Span::styled(gpu_text, Style::default().fg(gpu_color)),
        sep,
        Span::styled("Idle: ", Style::default().fg(theme.muted)),
        Span::styled(wd_text, Style::default().fg(wd_color)),
    ]);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.border));
    frame.render_widget(
        Paragraph::new(vec![nav_line, telemetry_line]).block(block),
        area,
    );
}
