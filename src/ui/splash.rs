#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};

use crate::app::AppState;
use crate::ui::{APRICOT_MID, GOLD_LOW, PEACH_TOP, SHADOW_SLATE, Theme};

const BANNER_LINES: [&str; 6] = [
    "████████╗███████╗██████╗ ███╗   ███╗██╗      ██████╗ ██████╗ ██╗      █████╗ ██████╗ ",
    "╚══██╔══╝██╔════╝██╔══██╗████╗ ████║██║     ██╔════╝██╔═══██╗██║     ██╔══██╗██╔══██╗",
    "   ██║   █████╗  ██████╔╝██╔████╔██║██║█████╗██║     ██║   ██║██║     ███████║██████╔╝",
    "   ██║   ██╔══╝  ██╔══██╗██║╚██╔╝██║██║╚════╝██║     ██║   ██║██║     ██╔══██║██╔══██╗",
    "   ██║   ███████╗██║  ██║██║ ╚═╝ ██║██║     ╚██████╗╚██████╔╝███████╗██║  ██║██████╔╝",
    "   ╚═╝   ╚══════╝╚═╝  ╚═╝╚═╝     ╚═╝╚═╝      ╚═════╝ ╚═════╝ ╚══════╝╚═╝  ╚═╝╚═════╝ ",
];

pub fn render(frame: &mut Frame, area: Rect, state: &AppState, theme: &Theme) {
    let outer = Block::default()
        .title(Line::styled(
            " termi-colab ",
            Style::default()
                .fg(theme.accent_soft)
                .add_modifier(Modifier::BOLD),
        ))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.border));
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
            Span::styled("✓ ", Style::default().fg(theme.ok)),
            Span::styled(
                format!(
                    "Profile '{}' loaded (theme: {}, GPU: {:?})",
                    state.config.profile_name, state.config.theme_accent, state.config.default_gpu
                ),
                Style::default().fg(theme.muted),
            ),
        ]),
        Line::from(vec![
            Span::styled("✓ ", Style::default().fg(theme.ok)),
            Span::styled(
                format!("Colab CLI: {}", state.colab_cli_display),
                Style::default().fg(theme.muted),
            ),
        ]),
        Line::from(vec![
            Span::styled("✓ ", Style::default().fg(theme.ok)),
            Span::styled(
                format!(
                    "Idle watchdog armed ({} min)",
                    state.config.idle_timeout_mins
                ),
                Style::default().fg(theme.muted),
            ),
        ]),
        Line::from(vec![
            Span::styled("→ ", Style::default().fg(theme.accent)),
            Span::styled(
                "Press any key to continue (or F1–F5 to jump directly)",
                Style::default().fg(theme.text).add_modifier(Modifier::BOLD),
            ),
        ]),
    ];
    frame.render_widget(
        Paragraph::new(boot_lines).alignment(Alignment::Center),
        rows[2],
    );

    let pills = Line::from(vec![
        pill(" F1 ", "Workstation ", theme),
        Span::raw("  "),
        pill(" F2 ", "Workflows ", theme),
        Span::raw("  "),
        pill(" F3 ", "Agents ", theme),
        Span::raw("  "),
        pill(" F4 ", "Metrics ", theme),
        Span::raw("  "),
        pill(" F5 ", "Settings ", theme),
    ]);
    frame.render_widget(Paragraph::new(pills).alignment(Alignment::Center), rows[3]);
}

fn pill<'a>(key: &'static str, label: &'static str, theme: &Theme) -> Span<'a> {
    Span::styled(
        format!("{key}{label}"),
        Style::default()
            .bg(theme.surface)
            .fg(theme.text)
            .add_modifier(Modifier::BOLD),
    )
}
