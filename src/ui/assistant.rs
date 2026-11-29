#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, List, ListItem, Paragraph, Wrap};

use crate::app::AppState;
use crate::assistant::guardrails::ApprovalGate;
use crate::ui::Theme;

pub fn render(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(40), Constraint::Min(40)])
        .split(area);

    render_agent_sidebar(frame, cols[0], state, theme);
    render_transcript(frame, cols[1], state, theme);

    if let ApprovalGate::Pending(action) = &state.approval_gate {
        render_approval_modal(frame, area, action, theme);
    }
}

fn render_agent_sidebar(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let Some(ws) = state.agent_workspaces.first() else {
        let block = Block::default()
            .title(Line::styled(
                " [F3] Agents ([a] Add from Doc) ",
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            ))
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(theme.accent));
        frame.render_widget(
            Paragraph::new(
                " No agents loaded yet.\n\n 1. Press [a] to add from .md/.txt or prompt:\n    id|doc_path_or_prompt|approval(y/n)\n 2. Press [b] to burst GPU & forward :8000.\n 3. Press [i] to chat over SSE ([?] Guide).",
            )
            .style(Style::default().fg(theme.text))
            .block(block),
            area,
        );
        return;
    };

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(8), Constraint::Length(7)])
        .split(area);

    let items: Vec<ListItem> = ws
        .agents
        .iter()
        .enumerate()
        .map(|(i, agent)| {
            let selected = i == state.selected_agent_idx;
            let marker = if selected { "▸" } else { " " };
            let name_style = if selected {
                Style::default()
                    .bg(theme.surface)
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme.text)
            };
            let mut spans = vec![Span::styled(
                format!(" {marker} {}", agent.name),
                name_style,
            )];
            if agent.requires_manual_approval {
                spans.push(Span::styled(
                    " [GUARDED]",
                    if selected {
                        Style::default().bg(theme.surface).fg(theme.warn)
                    } else {
                        Style::default().fg(theme.warn)
                    },
                ));
            }
            ListItem::new(Line::from(spans))
        })
        .collect();

    let list_block = Block::default()
        .title(Line::styled(
            format!(" [F3] {} ({:?}) ", ws.name, ws.gpu),
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.accent));
    frame.render_widget(List::new(items).block(list_block), rows[0]);

    let info = vec![
        Line::from(vec![
            Span::styled(" Model: ", Style::default().fg(theme.muted)),
            Span::styled(ws.model.as_str(), Style::default().fg(theme.text)),
        ]),
        Line::from(vec![
            Span::styled(" Turns: ", Style::default().fg(theme.muted)),
            Span::styled(
                format!(
                    "{}/{}",
                    state.agent_turn_budget.used_turns, state.agent_turn_budget.max_turns
                ),
                Style::default().fg(theme.text),
            ),
        ]),
        Line::from(vec![
            Span::styled(" [a]", Style::default().fg(theme.accent)),
            Span::styled(" Add Agent  ", Style::default().fg(theme.text)),
            Span::styled("[D]", Style::default().fg(theme.danger)),
            Span::styled(" Delete", Style::default().fg(theme.text)),
        ]),
        Line::from(vec![
            Span::styled(" [i]", Style::default().fg(theme.accent)),
            Span::styled(" Prompt     ", Style::default().fg(theme.text)),
            Span::styled("[b]", Style::default().fg(theme.accent)),
            Span::styled(" Burst GPU", Style::default().fg(theme.text)),
        ]),
        Line::from(vec![
            Span::styled(" [y/n]", Style::default().fg(theme.accent)),
            Span::styled(" Approval ", Style::default().fg(theme.text)),
            Span::styled("[j/k]", Style::default().fg(theme.accent)),
            Span::styled(" Select", Style::default().fg(theme.text)),
        ]),
    ];
    let info_block = Block::default()
        .title(Line::styled(
            " Endpoint & Guardrails ",
            Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.border));
    frame.render_widget(Paragraph::new(info).block(info_block), rows[1]);
}

fn render_transcript(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let lines: Vec<Line> = if state.agent_transcript.is_empty() {
        vec![Line::styled(
            " Press [i] to send a prompt over SSE...",
            Style::default().fg(theme.muted),
        )]
    } else {
        state
            .agent_transcript
            .iter()
            .map(|l| {
                let color = if l.starts_with("> ") {
                    theme.accent_soft
                } else if l.starts_with('[') && l.contains("notice") {
                    theme.warn
                } else {
                    theme.text
                };
                Line::styled(l.as_str(), Style::default().fg(color))
            })
            .collect()
    };

    let block = Block::default()
        .title(Line::styled(
            " Live SSE Stream ",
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

fn render_approval_modal(
    frame: &mut Frame,
    area: Rect,
    action: &crate::assistant::guardrails::ProposedExternalAction,
    theme: &Theme,
) {
    let popup = Rect {
        x: area.x + area.width / 6,
        y: area.y + area.height / 4,
        width: (area.width * 2) / 3,
        height: (area.height / 2).max(8),
    };
    frame.render_widget(Clear, popup);
    let lines = vec![
        Line::styled(
            format!(" Target: {}", action.target),
            Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
        ),
        Line::styled(
            format!(" Summary: {}", action.summary),
            Style::default().fg(theme.text),
        ),
        Line::styled(
            format!(" Payload: {}", action.payload),
            Style::default().fg(theme.muted),
        ),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                " [y] Approve outgoing action   ",
                Style::default().fg(theme.ok).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                "[n] Reject",
                Style::default()
                    .fg(theme.danger)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
    ];
    let block = Block::default()
        .title(Line::styled(
            " Manual Approval Required ",
            Style::default().fg(theme.warn).add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.warn))
        .style(Style::default().bg(theme.surface));
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(block),
        popup,
    );
}
