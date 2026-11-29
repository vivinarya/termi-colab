#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Borders, Gauge, List, ListItem, Paragraph};

use crate::app::AppState;
use crate::ui::{BORDER_MUTED, GOLD_LOW, MINT_OK, TEXT_PRIMARY};

pub fn render(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(7),
            Constraint::Length(9),
            Constraint::Min(6),
        ])
        .split(area);

    render_billing_card(frame, rows[0], state, accent);
    render_hardware_gauges(frame, rows[1], state, accent);
    render_sessions_table(frame, rows[2], state, accent);
}

fn render_billing_card(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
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
            vec![
                Line::from(format!(
                    " Balance: {:.2} CU  |  Burn Rate: {:.2} CU/hr  |  Est. Remaining: {rem}",
                    u.balance_cu, u.usage_rate_per_hr
                )),
                Line::from(format!(
                    " Active Assignments: {}  |  Session Spend: {spent}  |  Orphans: {}",
                    u.active_assignments,
                    state.orphan_count()
                )),
            ]
        }
        None => vec![Line::from(
            " Billing telemetry loading (press [r] to refresh)...",
        )],
    };

    let block = Block::default()
        .title(" [F4] Account & Compute Unit Billing ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(accent));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_hardware_gauges(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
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
                .title(gpu_title)
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(BORDER_MUTED)),
        )
        .gauge_style(Style::default().fg(accent))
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
                .title(" VM System RAM & CPU Load ")
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(BORDER_MUTED)),
        )
        .gauge_style(Style::default().fg(MINT_OK))
        .use_unicode(true)
        .ratio(ram_ratio)
        .label(vm_label);
    frame.render_widget(vm_gauge, cols[1]);
}

fn render_sessions_table(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
    let items: Vec<ListItem> = if state.sessions.is_empty() {
        vec![ListItem::new(" No active sessions on account.")]
    } else {
        state
            .sessions
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let is_orphan = state.active_session_name() != Some(s.name.as_str());
                let tag = if is_orphan { "[ORPHAN]" } else { "[TRACKED]" };
                let style = if i == state.selected_session_idx {
                    Style::default().fg(accent).add_modifier(Modifier::BOLD)
                } else if is_orphan {
                    Style::default().fg(GOLD_LOW)
                } else {
                    Style::default().fg(TEXT_PRIMARY)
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
        .title(" Active & Orphan Sessions ([K] Kill Selected) ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_MUTED));
    frame.render_widget(List::new(items).block(block), area);
}
