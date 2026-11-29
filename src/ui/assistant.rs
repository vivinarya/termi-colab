#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::Line;
use ratatui::widgets::{Block, BorderType, Borders, Clear, List, ListItem, Paragraph, Wrap};

use crate::app::AppState;
use crate::assistant::guardrails::ApprovalGate;
use crate::ui::{BORDER_MUTED, GOLD_LOW};

pub fn render(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(40), Constraint::Min(40)])
        .split(area);

    render_agent_sidebar(frame, cols[0], state, accent);
    render_transcript(frame, cols[1], state, accent);

    if let ApprovalGate::Pending(action) = &state.approval_gate {
        render_approval_modal(frame, area, action, accent);
    }
}

fn render_agent_sidebar(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
    let Some(ws) = state.agent_workspaces.first() else {
        let block = Block::default()
            .title(" [F3] Agents ([a] Add from Doc) ")
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(accent));
        frame.render_widget(
            Paragraph::new(
                " No agents loaded yet.\n\n Press [a] to create an agent from a .md/.txt\n document or inline prompt:\n   id|doc_path_or_prompt|approval(y/n)\n\n Or add TOMLs to ~/.config/colab-tui/workspaces/agents/",
            )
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
            let marker = if i == state.selected_agent_idx {
                ">"
            } else {
                " "
            };
            let lock = if agent.requires_manual_approval {
                " [GUARDED]"
            } else {
                ""
            };
            let style = if i == state.selected_agent_idx {
                Style::default().fg(accent).add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::White)
            };
            ListItem::new(format!("{marker} {}{lock}", agent.name)).style(style)
        })
        .collect();

    let list_block = Block::default()
        .title(format!(" [F3] {} ({:?}) ", ws.name, ws.gpu))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(accent));
    frame.render_widget(List::new(items).block(list_block), rows[0]);

    let info = vec![
        Line::from(format!(" Model: {}", ws.model)),
        Line::from(format!(
            " Turns: {}/{}",
            state.agent_turn_budget.used_turns, state.agent_turn_budget.max_turns
        )),
        Line::from(" [a] Add Agent  [D] Delete"),
        Line::from(" [i] Prompt     [b] Burst GPU"),
        Line::from(" [y/n] Approval [j/k] Select"),
    ];
    let info_block = Block::default()
        .title(" Endpoint & Guardrails ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_MUTED));
    frame.render_widget(Paragraph::new(info).block(info_block), rows[1]);
}

fn render_transcript(frame: &mut Frame, area: Rect, state: &AppState, _accent: Color) {
    let lines: Vec<Line> = if state.agent_transcript.is_empty() {
        vec![Line::from(" Press [i] to send a prompt over SSE...")]
    } else {
        state
            .agent_transcript
            .iter()
            .map(|l| Line::raw(l.as_str()))
            .collect()
    };

    let block = Block::default()
        .title(" Live SSE Stream ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_MUTED));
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
    accent: Color,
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
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ),
        Line::from(format!(" Summary: {}", action.summary)),
        Line::from(format!(" Payload: {}", action.payload)),
        Line::from(""),
        Line::styled(
            " [y] Approve outgoing action   [n] Reject",
            Style::default().fg(accent).add_modifier(Modifier::BOLD),
        ),
    ];
    let block = Block::default()
        .title(" Manual Approval Required ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(GOLD_LOW));
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(block),
        popup,
    );
}
