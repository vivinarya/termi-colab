#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Gauge, List, ListItem, Paragraph, Wrap};

use crate::app::AppState;
use crate::ui::Theme;

pub fn render(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let left_w = 44.min(area.width.saturating_mul(45) / 100).max(28);
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(left_w), Constraint::Min(28)])
        .split(area);

    let left = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(9), Constraint::Min(8)])
        .split(cols[0]);

    render_workflow_list(frame, left[0], state, theme);
    render_option_groups(frame, left[1], state, theme);
    render_progress_panel(frame, cols[1], state, theme);
}

fn render_workflow_list(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let items: Vec<ListItem> = if state.workflows.is_empty() {
        vec![
            ListItem::new(" No custom workflows yet.").style(Style::default().fg(theme.text)),
            ListItem::new(" 1. Press [a] to add: id|gpu|script|y")
                .style(Style::default().fg(theme.accent)),
            ListItem::new(" 2. Press [Enter] to run & auto-stop.")
                .style(Style::default().fg(theme.muted)),
            ListItem::new("    (Press [?] for the Quick-Start Guide)")
                .style(Style::default().fg(theme.muted)),
        ]
    } else {
        state
            .workflows
            .iter()
            .enumerate()
            .map(|(i, wf)| {
                let selected = i == state.selected_workflow_idx;
                let marker = if selected { "▸" } else { " " };
                let style = if selected {
                    Style::default()
                        .bg(theme.surface)
                        .fg(theme.accent)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme.text)
                };
                ListItem::new(format!(" {marker} {} ({:?})", wf.name, wf.gpu)).style(style)
            })
            .collect()
    };

    let block = Block::default()
        .title(Line::styled(
            " [F2] Workflows ([a] Add, [Enter] Launch) ",
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.accent));
    frame.render_widget(List::new(items).block(block), area);
}

fn render_option_groups(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let Some(wf) = state.selected_workflow() else {
        let block = Block::default()
            .title(Line::styled(
                " Parameters ",
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
            ))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme.border));
        frame.render_widget(
            Paragraph::new(" Copy examples/workflow.example.toml into ./workspaces/")
                .style(Style::default().fg(theme.muted))
                .block(block),
            area,
        );
        return;
    };

    let mut lines = vec![
        Line::from(vec![
            Span::styled(" Auto-Stop: ", Style::default().fg(theme.muted)),
            Span::styled(
                wf.auto_stop_on_complete.to_string(),
                Style::default().fg(theme.text),
            ),
            Span::styled(" | Drive: ", Style::default().fg(theme.muted)),
            Span::styled(wf.mount_drive.to_string(), Style::default().fg(theme.text)),
            Span::styled(" | Servers: ", Style::default().fg(theme.muted)),
            Span::styled(
                wf.servers.len().to_string(),
                Style::default().fg(theme.text),
            ),
        ]),
        Line::from(vec![
            Span::styled(" [n/N]", Style::default().fg(theme.accent_soft)),
            Span::styled(" Group  ", Style::default().fg(theme.muted)),
            Span::styled("[h/l]", Style::default().fg(theme.accent_soft)),
            Span::styled(" Cycle Value", Style::default().fg(theme.muted)),
        ]),
    ];

    for (idx, group) in wf.options.iter().enumerate() {
        let sel = state
            .workflow_option_indices
            .get(idx)
            .copied()
            .unwrap_or(group.default_index);
        let val = group.values.get(sel).map(String::as_str).unwrap_or("--");
        let selected = idx == state.selected_option_group_idx;
        let marker = if selected { "▸" } else { " " };
        let label_style = if selected {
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
        lines.push(Line::from(vec![
            Span::styled(format!(" {marker} {}: ", group.label), label_style),
            Span::styled(format!("< {val} >"), val_style),
        ]));
    }

    let block = Block::default()
        .title(Line::styled(
            " Workflow Parameters ",
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.border));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_progress_panel(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(4), Constraint::Min(8)])
        .split(area);

    let ratio = state.workflow_progress.completion_ratio();
    let label = match &state.workflow_progress.latest {
        Some(ev) => format!(
            "Episode {} / {} ({:.1}%)",
            ev.episode,
            ev.total,
            ratio * 100.0
        ),
        None => {
            if let Some(sess) = &state.active_session {
                format!("Running on {sess} — watching live output...")
            } else if state.status_banner.starts_with("Launching ")
                || state.status_banner.starts_with("Provisioning ")
            {
                state.status_banner.clone()
            } else {
                "Idle — press [Enter] to launch selected workflow".to_owned()
            }
        }
    };
    let gauge = Gauge::default()
        .block(
            Block::default()
                .title(Line::styled(
                    " Live Workflow Progress ",
                    Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
                ))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(theme.border)),
        )
        .gauge_style(Style::default().fg(theme.accent).bg(theme.surface))
        .use_unicode(true)
        .ratio(ratio)
        .label(label);
    frame.render_widget(gauge, rows[0]);

    let mut metric_lines = match &state.workflow_progress.latest {
        Some(ev) => vec![
            Line::from(vec![
                Span::styled(" Latency (s): ", Style::default().fg(theme.muted)),
                Span::styled(
                    format!(
                        "Mean {} | P95 {} | CVaR-95 {}",
                        fmt_opt(ev.mean_latency_s, 2),
                        fmt_opt(ev.p95_latency_s, 2),
                        fmt_opt(ev.cvar95_latency_s, 2)
                    ),
                    Style::default().fg(theme.text),
                ),
            ]),
            Line::from(vec![
                Span::styled(" Accuracy:    ", Style::default().fg(theme.muted)),
                Span::styled(
                    format!(
                        "EM {} | F1 {} | Gold {} | Verbose {}%",
                        fmt_opt(ev.em, 3),
                        fmt_opt(ev.f1, 3),
                        fmt_opt(ev.gold_contained, 3),
                        fmt_opt(ev.verbose_pct, 1)
                    ),
                    Style::default().fg(theme.text),
                ),
            ]),
            Line::from(vec![
                Span::styled(" Paired CRN:  ", Style::default().fg(theme.muted)),
                Span::styled(
                    format!(
                        "Delta {}s ± {}s (95% CI)",
                        fmt_opt(ev.paired_delta_s, 3),
                        fmt_opt(ev.paired_ci95_s, 3)
                    ),
                    Style::default().fg(theme.text),
                ),
            ]),
            Line::from(vec![
                Span::styled(" Serving:     ", Style::default().fg(theme.muted)),
                Span::styled(
                    format!(
                        "Crowding k={} | KV-Cache {}%",
                        ev.crowding_k
                            .map(|k| k.to_string())
                            .unwrap_or_else(|| "--".to_owned()),
                        fmt_opt(ev.kv_cache_pct, 1)
                    ),
                    Style::default().fg(theme.text),
                ),
            ]),
            Line::from(vec![
                Span::styled(" Checkpoint:  ", Style::default().fg(theme.muted)),
                Span::styled(
                    ev.checkpoint.as_deref().unwrap_or("--"),
                    Style::default().fg(theme.text),
                ),
            ]),
        ],
        None => vec![Line::styled(
            " Waiting for live JSONL telemetry stream...",
            Style::default().fg(theme.muted),
        )],
    };

    if !state.logs.is_empty() {
        metric_lines.push(Line::from(""));
        metric_lines.push(Line::styled(
            " Recent Live Output:",
            Style::default()
                .fg(theme.accent_soft)
                .add_modifier(Modifier::BOLD),
        ));
        let max_lines = (rows[1].height.saturating_sub(5) as usize).max(4);
        let start = state.logs.len().saturating_sub(max_lines);
        for line in &state.logs[start..] {
            metric_lines.push(Line::styled(
                format!(" {line}"),
                Style::default().fg(theme.text),
            ));
        }
    }

    let details_block = Block::default()
        .title(Line::styled(
            " Telemetry & Checkpoints ",
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.border));
    frame.render_widget(
        Paragraph::new(metric_lines)
            .block(details_block)
            .wrap(Wrap { trim: false }),
        rows[1],
    );
}

fn fmt_opt(val: Option<f64>, decimals: usize) -> String {
    match val {
        Some(v) => format!("{v:.decimals$}"),
        None => "--".to_owned(),
    }
}
