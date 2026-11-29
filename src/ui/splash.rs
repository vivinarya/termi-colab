#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};

use crate::app::AppState;
use crate::ui::{
    APRICOT_MID, BORDER_MUTED, GOLD_LOW, MINT_OK, PEACH_TOP, ROSE_ACCENT, SHADOW_SLATE, TEXT_MUTED,
    TEXT_PRIMARY,
};

const BANNER_LINES: [&str; 6] = [
    "████████╗███████╗██████╗ ███╗   ███╗██╗      ██████╗ ██████╗ ██╗      █████╗ ██████╗ ",
    "╚══██╔══╝██╔════╝██╔══██╗████╗ ████║██║     ██╔════╝██╔═══██╗██║     ██╔══██╗██╔══██╗",
    "   ██║   █████╗  ██████╔╝██╔████╔██║██║█████╗██║     ██║   ██║██║     ███████║██████╔╝",
    "   ██║   ██╔══╝  ██╔══██╗██║╚██╔╝██║██║╚════╝██║     ██║   ██║██║     ██╔══██║██╔══██╗",
    "   ██║   ███████╗██║  ██║██║ ╚═╝ ██║██║     ╚██████╗╚██████╔╝███████╗██║  ██║██████╔╝",
    "   ╚═╝   ╚══════╝╚═╝  ╚═╝╚═╝     ╚═╝╚═╝      ╚═════╝ ╚═════╝ ╚══════╝╚═╝  ╚═╝╚═════╝ ",
];

pub fn render(frame: &mut Frame, area: Rect, state: &AppState, accent: Color) {
    let outer = Block::default()
        .title(" termi-colab ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(BORDER_MUTED));
    let inner = outer.inner(area);
    frame.render_widget(outer, area);

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(2),
            Constraint::Length(7),
            Constraint::Length(8),
            Constraint::Length(3),
            Constraint::Min(1),
        ])
        .split(inner);

    let gradient = [
        PEACH_TOP,
        PEACH_TOP,
        APRICOT_MID,
        GOLD_LOW,
        SHADOW_SLATE,
        SHADOW_SLATE,
    ];
    let banner: Vec<Line> = BANNER_LINES
        .iter()
        .enumerate()
        .map(|(i, row)| {
            Line::styled(
                *row,
                Style::default()
                    .fg(gradient[i])
                    .add_modifier(Modifier::BOLD),
            )
        })
        .collect();
    frame.render_widget(Paragraph::new(banner).alignment(Alignment::Center), rows[1]);

    let boot_lines = vec![
        Line::from(""),
        Line::from(vec![
            Span::styled("$ ", Style::default().fg(accent)),
            Span::styled(
                "launch termi-colab --arch-sleek",
                Style::default().fg(TEXT_PRIMARY),
            ),
        ]),
        Line::from(vec![
            Span::styled("✓ ", Style::default().fg(MINT_OK)),
            Span::styled(
                format!(
                    "Config loaded (theme: {}, GPU: {:?})",
                    state.config.theme_accent, state.config.default_gpu
                ),
                Style::default().fg(TEXT_MUTED),
            ),
        ]),
        Line::from(vec![
            Span::styled("✓ ", Style::default().fg(MINT_OK)),
            Span::styled(
                format!("Colab CLI: {}", state.colab_cli_display),
                Style::default().fg(TEXT_MUTED),
            ),
        ]),
        Line::from(vec![
            Span::styled("✓ ", Style::default().fg(MINT_OK)),
            Span::styled(
                format!(
                    "Idle watchdog armed ({} min)",
                    state.config.idle_timeout_mins
                ),
                Style::default().fg(TEXT_MUTED),
            ),
        ]),
        Line::from(vec![
            Span::styled("→ ", Style::default().fg(ROSE_ACCENT)),
            Span::styled(
                "Press any key to continue (or F1–F5 to jump directly)",
                Style::default()
                    .fg(TEXT_PRIMARY)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
    ];
    frame.render_widget(
        Paragraph::new(boot_lines).alignment(Alignment::Center),
        rows[2],
    );

    let pills = Line::from(vec![
        pill(" F1 Workstation ", accent),
        Span::raw("  "),
        pill(" F2 Workflows ", PEACH_TOP),
        Span::raw("  "),
        pill(" F3 Agents ", MINT_OK),
        Span::raw("  "),
        pill(" F4 Metrics ", GOLD_LOW),
        Span::raw("  "),
        pill(" F5 Settings ", ROSE_ACCENT),
    ]);
    frame.render_widget(Paragraph::new(pills).alignment(Alignment::Center), rows[3]);
}

fn pill(label: &'static str, color: Color) -> Span<'static> {
    Span::styled(
        label,
        Style::default().fg(color).add_modifier(Modifier::BOLD),
    )
}
