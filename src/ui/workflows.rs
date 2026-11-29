#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Borders, Gauge, List, ListItem, Paragraph};

use crate::app::AppState;
use crate::ui::BORDER_MUTED;

pub fn render(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(44), Constraint::Min(40)])
        .split(area);

    let left = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(9), Constraint::Min(8)])
        .split(cols[0]);

    render_workflow_list(frame, left[0], state, accent);
    render_option_groups(frame, left[1], state, accent);
    render_progress_panel(frame, cols[1], state, accent);
}

fn render_workflow_list(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
    let items: Vec<ListItem> = if state.workflows.is_empty() {
        vec![
            ListItem::new(" No custom workflows yet."),
            ListItem::new(" Press [a] to create one in-TUI,"),
            ListItem::new(" or copy examples/workflow.example.toml."),
        ]
    } else {
        state
            .workflows
            .iter()
            .enumerate()
            .map(|(i, wf)| {
                let marker = if i == state.selected_workflow_idx {
                    ">"
                } else {
                    " "
                };
                let style = if i == state.selected_workflow_idx {
                    Style::default().fg(accent).add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::White)
                };
                ListItem::new(format!("{marker} {} ({:?})", wf.name, wf.gpu)).style(style)
            })
            .collect()
    };

    let block = Block::default()
        .title(" [F2] Workflows ([a] Add, [Enter] Launch) ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(accent));
    frame.render_widget(List::new(items).block(block), area);
}

fn render_option_groups(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
    let Some(wf) = state.selected_workflow() else {
        let block = Block::default()
            .title("Parameters")
            .borders(Borders::ALL)
            .border_style(Style::default().fg(accent));
        frame.render_widget(
            Paragraph::new(" Copy examples/workflow.example.toml into ./workspaces/").block(block),
            area,
        );
        return;
    };

    let mut lines = vec![
        Line::from(format!(
            " Auto-Stop: {} | Drive: {} | Servers: {}",
            wf.auto_stop_on_complete,
            wf.mount_drive,
            wf.servers.len()
        )),
        Line::from(" [n/N] Group  [h/l] Cycle Value"),
    ];

    for (idx, group) in wf.options.iter().enumerate() {
        let sel = state
            .workflow_option_indices
            .get(idx)
            .copied()
            .unwrap_or(group.default_index);
        let val = group.values.get(sel).map(String::as_str).unwrap_or("--");
        let marker = if idx == state.selected_option_group_idx {
            ">"
        } else {
            " "
        };
        let style = if idx == state.selected_option_group_idx {
            Style::default().fg(accent).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::White)
        };
        lines.push(Line::styled(
            format!("{marker} {}: < {val} >", group.label),
            style,
        ));
    }

    let block = Block::default()
        .title(" Workflow Parameters ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_MUTED));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn render_progress_panel(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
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
        None => "Idle — press [Enter] to launch selected workflow".to_owned(),
    };
    let gauge = Gauge::default()
        .block(
            Block::default()
                .title(" Live Workflow Progress ")
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(BORDER_MUTED)),
        )
        .gauge_style(Style::default().fg(accent))
        .use_unicode(true)
        .ratio(ratio)
        .label(label);
    frame.render_widget(gauge, rows[0]);

    let metric_lines = match &state.workflow_progress.latest {
        Some(ev) => vec![
            Line::from(format!(
                " Latency (s): Mean {} | P95 {} | CVaR-95 {}",
                fmt_opt(ev.mean_latency_s, 2),
                fmt_opt(ev.p95_latency_s, 2),
                fmt_opt(ev.cvar95_latency_s, 2)
            )),
            Line::from(format!(
                " Accuracy:    EM {} | F1 {} | Gold {} | Verbose {}%",
                fmt_opt(ev.em, 3),
                fmt_opt(ev.f1, 3),
                fmt_opt(ev.gold_contained, 3),
                fmt_opt(ev.verbose_pct, 1)
            )),
            Line::from(format!(
                " Paired CRN:  Delta {}s ± {}s (95% CI)",
                fmt_opt(ev.paired_delta_s, 3),
                fmt_opt(ev.paired_ci95_s, 3)
            )),
            Line::from(format!(
                " Serving:     Crowding k={} | KV-Cache {}%",
                ev.crowding_k
                    .map(|k| k.to_string())
                    .unwrap_or_else(|| "--".to_owned()),
                fmt_opt(ev.kv_cache_pct, 1)
            )),
            Line::from(format!(
                " Checkpoint:  {}",
                ev.checkpoint.as_deref().unwrap_or("--")
            )),
        ],
        None => vec![Line::from(" Waiting for live JSONL telemetry stream...")],
    };

    let details_block = Block::default()
        .title(" Telemetry & Checkpoints ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_MUTED));
    frame.render_widget(Paragraph::new(metric_lines).block(details_block), rows[1]);
}

fn fmt_opt(val: Option<f64>, decimals: usize) -> String {
    match val {
        Some(v) => format!("{v:.decimals$}"),
        None => "--".to_owned(),
    }
}
