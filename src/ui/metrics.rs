#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Gauge, List, ListItem, Paragraph};

use crate::app::AppState;
use crate::ui::Theme;

pub fn render(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(7),
            Constraint::Length(9),
            Constraint::Min(6),
        ])
        .split(area);

    render_billing_card(frame, rows[0], state, theme);
    render_hardware_gauges(frame, rows[1], state, theme);
    render_sessions_table(frame, rows[2], state, theme);
}

fn render_billing_card(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let lines = match &state.usage {
        Some(u) => {
            let rem = u
                .estimated_remaining_hours()
                .map(|h| format!("{h:.1} hrs"))
                .unwrap_or_else(|| "--".to_owned());
            let spent = state
                .baseline_cu
                .map(|b| format!("{:.2} CU", u.session_cu_spent(b)))
                .unwrap_or_else(|| "0.00 CU".to_owned());
            let orphans = state.orphan_count();
            let orphan_color = if orphans > 0 { theme.danger } else { theme.ok };
            vec![
                Line::from(vec![
                    Span::styled(" Balance: ", Style::default().fg(theme.muted)),
                    Span::styled(
                        format!("{:.2} CU", u.balance_cu),
                        Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("  │  Burn Rate: ", Style::default().fg(theme.muted)),
                    Span::styled(
                        format!("{:.2} CU/hr", u.usage_rate_per_hr),
                        Style::default().fg(theme.text),
                    ),
                    Span::styled("  │  Est. Remaining: ", Style::default().fg(theme.muted)),
                    Span::styled(rem, Style::default().fg(theme.ok)),
                ]),
                Line::from(vec![
                    Span::styled(" Active Assignments: ", Style::default().fg(theme.muted)),
                    Span::styled(
                        u.active_assignments.to_string(),
                        Style::default().fg(theme.text),
                    ),
                    Span::styled("  │  Session Spend: ", Style::default().fg(theme.muted)),
                    Span::styled(spent, Style::default().fg(theme.text)),
                    Span::styled("  │  Orphans: ", Style::default().fg(theme.muted)),
                    Span::styled(
                        orphans.to_string(),
                        Style::default()
                            .fg(orphan_color)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]),
            ]
        }
        None => vec![Line::styled(
            " Billing telemetry loading (press [r] to refresh)...",
            Style::default().fg(theme.muted),
        )],
    };

    let block = Block::default()
        .title(Line::styled(
            " [F4] Account & Compute Unit Billing ",
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.accent));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_hardware_gauges(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(area);

    let (vram_ratio, vram_label, gpu_title) = match &state.gpu_metrics {
        Some(g) => {
            let power = g
                .power_draw_w
                .map(|w| format!("{w:.1}W"))
                .unwrap_or_else(|| "N/A".to_owned());
            (
                g.vram_ratio().clamp(0.0, 1.0),
                format!(
                    "{}/{} MiB | {}% util | {}C | {power}",
                    g.vram_used_mib, g.vram_total_mib, g.utilization_pct, g.temperature_c
                ),
                format!(" GPU: {} ", g.name),
            )
        }
        None => (
            0.0,
            "No active GPU telemetry".to_owned(),
            " GPU: idle ".to_owned(),
        ),
    };

    let vram_gauge = Gauge::default()
        .block(
            Block::default()
                .title(Line::styled(
                    gpu_title,
                    Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(theme.border)),
        )
        .gauge_style(Style::default().fg(theme.accent).bg(theme.surface))
        .use_unicode(true)
        .ratio(vram_ratio)
        .label(vram_label);
    frame.render_widget(vram_gauge, cols[0]);

    let (ram_ratio, vm_label) = match &state.vm_stats {
        Some(vm) => {
            let ratio = if vm.ram_total_bytes == 0 {
                0.0
            } else {
                (vm.ram_used_bytes as f64 / vm.ram_total_bytes as f64).clamp(0.0, 1.0)
            };
            let used_gb = vm.ram_used_bytes as f64 / 1_073_741_824.0;
            let total_gb = vm.ram_total_bytes as f64 / 1_073_741_824.0;
            (
                ratio,
                format!(
                    "RAM {used_gb:.1}/{total_gb:.1} GiB | Load {:.2} {:.2}",
                    vm.cpu_load_1m, vm.cpu_load_5m
                ),
            )
        }
        None => (0.0, "No VM stats".to_owned()),
    };

    let vm_gauge = Gauge::default()
        .block(
            Block::default()
                .title(Line::styled(
                    " VM System RAM & CPU Load ",
                    Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(theme.border)),
        )
        .gauge_style(Style::default().fg(theme.accent_soft).bg(theme.surface))
        .use_unicode(true)
        .ratio(ram_ratio)
        .label(vm_label);
    frame.render_widget(vm_gauge, cols[1]);
}

fn render_sessions_table(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let items: Vec<ListItem> = if state.sessions.is_empty() {
        vec![
            ListItem::new(" No active sessions on account.")
                .style(Style::default().fg(theme.muted)),
        ]
    } else {
        state
            .sessions
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let is_orphan = state.active_session_name() != Some(s.name.as_str());
                let selected = i == state.selected_session_idx;
                let tag = if is_orphan { "[ORPHAN]" } else { "[TRACKED]" };
                let style = if selected {
                    Style::default()
                        .bg(theme.surface)
                        .fg(theme.accent)
                        .add_modifier(Modifier::BOLD)
                } else if is_orphan {
                    Style::default().fg(theme.danger)
                } else {
                    Style::default().fg(theme.ok)
                };
                ListItem::new(format!(
                    " {tag} {} | {} | {} | {:?}",
                    s.name, s.hardware, s.shape, s.status
                ))
                .style(style)
            })
            .collect()
    };

    let block = Block::default()
        .title(Line::styled(
            " Active & Orphan Sessions ([x] / [Shift+K] Stop Selected) ",
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.border));
    frame.render_widget(List::new(items).block(block), area);
}
