#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph};

use crate::app::AppState;
use crate::config::GpuTier;

fn gpu_label(tier: GpuTier) -> &'static str {
    match tier {
        GpuTier::Cpu => "CPU (Standard)",
        GpuTier::T4 => "T4 (16 GB)",
        GpuTier::L4 => "L4 (24 GB)",
        GpuTier::A100 => "A100 (80 GB)",
        GpuTier::G4 => "G4 Blackwell (96 GB)",
    }
}

pub fn render(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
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

    render_gpu_picker(frame, left[0], state, accent);
    render_port_forwards(frame, left[1], state, accent);
    render_actions(frame, left[2], accent);
    render_logs(frame, cols[1], state, accent);
}

fn render_gpu_picker(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
    let items: Vec<ListItem> = state
        .gpu_options
        .iter()
        .enumerate()
        .map(|(i, tier)| {
            let marker = if i == state.selected_gpu_idx {
                ">"
            } else {
                " "
            };
            let style = if i == state.selected_gpu_idx {
                Style::default().fg(accent).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::White)
            };
            ListItem::new(format!("{marker} {}", gpu_label(*tier))).style(style)
        })
        .collect();

    let title = if state.high_mem {
        "[F1] Workstation GPU [high-mem: ON]"
    } else {
        "[F1] Workstation GPU [high-mem: OFF]"
    };
    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(accent));
    frame.render_widget(List::new(items).block(block), area);
}

fn render_port_forwards(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
    let mut lines: Vec<Line> = state
        .config
        .default_port_forwards
        .iter()
        .map(|port| {
            let open = state.active_tunnel_ports.contains(port);
            let badge = if open { "[OPEN]" } else { "[closed]" };
            let color = if open { Color::Green } else { Color::DarkGray };
            Line::styled(
                format!(" 127.0.0.1:{port} -> VM:{port} {badge}"),
                Style::default().fg(color),
            )
        })
        .collect();

    for port in &state.active_tunnel_ports {
        if !state.config.default_port_forwards.contains(port) {
            lines.push(Line::styled(
                format!(" 127.0.0.1:{port} -> VM:{port} [OPEN]"),
                Style::default().fg(Color::Green),
            ));
        }
    }

    let block = Block::default()
        .title("SSH Port Forwards (127.0.0.1)")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(accent));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_actions(frame: &mut Frame, area: Rect, accent: Color) {
    let lines = vec![
        Line::from(" [p] Provision VM   [x] Stop VM"),
        Line::from(" [h] Toggle HighMem [s] Colab SSH"),
        Line::from(" [e] Run .py/.sh    [m] Mount Drive"),
        Line::from(" [u] Upload File    [d] Download"),
        Line::from(" [f] Toggle Port    [t] Custom Port"),
    ];
    let block = Block::default()
        .title("Controls")
        .borders(Borders::ALL)
        .border_style(Style::default().fg(accent));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_logs(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
    let filtered = state.filtered_logs();
    let start = state.log_scroll.min(filtered.len());
    let lines: Vec<Line> = filtered[start..]
        .iter()
        .map(|line| Line::raw(*line))
        .collect();

    let title = if state.log_filter.is_empty() {
        format!("Live Output ({} lines)", filtered.len())
    } else {
        format!(
            "Live Output (filter: '{}', {} lines)",
            state.log_filter,
            filtered.len()
        )
    };
    let block = Block::default()
        .title(title)
        .borders(Borders::ALL)
        .border_style(Style::default().fg(accent));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}
