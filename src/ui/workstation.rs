#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, List, ListItem, Paragraph, Wrap};

use crate::app::{AppState, WorkstationFocus};
use crate::config::GpuTier;
use crate::ui::Theme;

fn gpu_label(tier: GpuTier, high_mem: bool) -> &'static str {
    match tier {
        GpuTier::Cpu if high_mem => "CPU (High-RAM)",
        GpuTier::Cpu => "CPU (12.7 GB RAM)",
        GpuTier::T4 => "T4 (15 GB)",
        GpuTier::L4 => "L4 (22.5 GB)",
        GpuTier::A100 if high_mem => "A100 (80 GB)",
        GpuTier::A100 => "A100 (40 GB)",
        GpuTier::G4 => "G4 Blackwell (96 GB)",
    }
}

pub fn render(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(38), Constraint::Min(40)])
        .split(area);

    let left = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(9),
            Constraint::Length(9),
            Constraint::Min(6),
        ])
        .split(cols[0]);

    render_gpu_picker(frame, left[0], state, theme);
    render_port_forwards(frame, left[1], state, theme);
    render_actions(frame, left[2], theme);
    render_logs(frame, cols[1], state, theme);
}

fn render_gpu_picker(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let focused = state.workstation_focus == WorkstationFocus::Gpu;
    let items: Vec<ListItem> = state
        .gpu_options
        .iter()
        .enumerate()
        .map(|(i, tier)| {
            let selected = i == state.selected_gpu_idx;
            let marker = if selected { "▸" } else { " " };
            let style = if selected {
                Style::default()
                    .bg(theme.surface)
                    .fg(if focused { theme.accent } else { theme.text })
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.text)
            };
            ListItem::new(format!(" {marker} {}", gpu_label(*tier, state.high_mem))).style(style)
        })
        .collect();

    let hm_span = if state.high_mem {
        Span::styled(
            "[high-mem: ON] ",
            Style::default().fg(theme.ok).add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled("[high-mem: OFF] ", Style::default().fg(theme.muted))
    };
    let title = Line::from(vec![
        Span::styled(
            " [F1] GPU ",
            Style::default()
                .fg(if focused { theme.accent } else { theme.text })
                .add_modifier(Modifier::BOLD),
        ),
        hm_span,
    ]);
    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(if focused { theme.accent } else { theme.border }));
    frame.render_widget(List::new(items).block(block), area);
}

fn render_port_forwards(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let focused = state.workstation_focus == WorkstationFocus::Ports;
    let ports = state.all_ports();
    let lines: Vec<Line> = ports
        .iter()
        .enumerate()
        .map(|(i, port)| {
            port_line(
                *port,
                state.active_tunnel_ports.contains(port),
                i == state.selected_port_idx,
                focused,
                theme,
            )
        })
        .collect();

    let block = Block::default()
        .title(Line::styled(
            " SSH Ports (127.0.0.1) [←/→] ",
            Style::default()
                .fg(if focused { theme.accent } else { theme.text })
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(if focused { theme.accent } else { theme.border }));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn port_line(port: u16, open: bool, selected: bool, focused: bool, theme: &Theme) -> Line<'static> {
    let marker = if selected { "▸" } else { " " };
    let row_bg = if selected {
        Style::default().bg(theme.surface)
    } else {
        Style::default()
    };
    let fg_main = if selected && focused {
        theme.accent
    } else if open {
        theme.text
    } else {
        theme.muted
    };
    if open {
        Line::from(vec![
            Span::styled(
                format!("{marker}● "),
                row_bg.fg(theme.ok).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!(":{port:<5}"),
                row_bg.fg(theme.accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!(" → VM:{port:<5} "), row_bg.fg(fg_main)),
            Span::styled("OPEN", row_bg.fg(theme.ok).add_modifier(Modifier::BOLD)),
        ])
    } else {
        Line::from(vec![
            Span::styled(format!("{marker}○ "), row_bg.fg(fg_main)),
            Span::styled(
                format!(":{port:<5} → VM:{port:<5} closed"),
                row_bg.fg(fg_main),
            ),
        ])
    }
}

fn render_actions(frame: &mut Frame, area: Rect, theme: &Theme) {
    let pair = |k1: &'static str,
                l1: &'static str,
                k2: &'static str,
                c2: ratatui::style::Color,
                l2: &'static str| {
        Line::from(vec![
            Span::raw(" "),
            Span::styled(
                k1,
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(l1, Style::default().fg(theme.text)),
            Span::styled(k2, Style::default().fg(c2).add_modifier(Modifier::BOLD)),
            Span::styled(l2, Style::default().fg(theme.text)),
        ])
    };
    let lines = vec![
        pair("[p]", " Provision VM   ", "[x]", theme.danger, " Stop VM"),
        pair("[h]", " Toggle HighMem ", "[s]", theme.accent, " Colab SSH"),
        pair(
            "[e]",
            " Run .py/.sh    ",
            "[m]",
            theme.accent,
            " Mount Drive",
        ),
        pair("[u]", " Upload File    ", "[d]", theme.accent, " Download"),
        pair(
            "[f]",
            " Toggle Port    ",
            "[t]",
            theme.accent,
            " Custom Port",
        ),
        pair("[←/→]", " Focus GPU/Ports", "", theme.accent, ""),
    ];
    let block = Block::default()
        .title(Line::styled(
            " Controls ",
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.border));
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(block),
        area,
    );
}

fn render_logs(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let filtered = state.filtered_logs();
    let start = state.log_scroll.min(filtered.len());
    let lines: Vec<Line> = if filtered.is_empty() {
        vec![
            Line::from(""),
            Line::from(vec![
                Span::styled("  • ", Style::default().fg(theme.accent)),
                Span::styled(
                    "Workstation ready — zero Compute Units burning.",
                    Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
                ),
            ]),
            Line::from(vec![
                Span::styled("    Press ", Style::default().fg(theme.muted)),
                Span::styled(
                    "[p]",
                    Style::default()
                        .fg(theme.accent)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    " to provision the selected GPU tier, or ",
                    Style::default().fg(theme.muted),
                ),
                Span::styled(
                    "[r]",
                    Style::default()
                        .fg(theme.accent)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" to refresh telemetry.", Style::default().fg(theme.muted)),
            ]),
            Line::from(vec![
                Span::styled("    Press ", Style::default().fg(theme.muted)),
                Span::styled(
                    "[0]",
                    Style::default()
                        .fg(theme.accent)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(" for Splash, or ", Style::default().fg(theme.muted)),
                Span::styled(
                    "[?]",
                    Style::default()
                        .fg(theme.accent)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    " for the Quick-Start Guide (ML, Workflows, Agents).",
                    Style::default().fg(theme.muted),
                ),
            ]),
        ]
    } else {
        filtered[start..]
            .iter()
            .map(|line| {
                let lower = line.to_ascii_lowercase();
                let color = if lower.contains("error")
                    || lower.contains("fail")
                    || lower.contains("expired")
                {
                    theme.danger
                } else if lower.contains("connected")
                    || lower.contains("saved")
                    || lower.contains("ready")
                    || lower.contains("complete")
                {
                    theme.ok
                } else if lower.contains("warn") || lower.contains("provision") {
                    theme.warn
                } else {
                    theme.text
                };
                Line::styled(*line, Style::default().fg(color))
            })
            .collect()
    };

    let title = if state.log_filter.is_empty() {
        format!(" Live Output ({} lines) ", filtered.len())
    } else {
        format!(
            " Live Output (filter: '{}', {} lines) ",
            state.log_filter,
            filtered.len()
        )
    };
    let block = Block::default()
        .title(Line::styled(
            title,
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.border));
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(block),
        area,
    );
}
