use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Clear, Padding, Paragraph, Wrap},
};

use super::Theme;

pub fn render(frame: &mut Frame, area: Rect, theme: &Theme) {
    let width = area.width.saturating_sub(8).clamp(56, 94);
    let height = area.height.saturating_sub(4).clamp(18, 27);
    let x = area.x + (area.width.saturating_sub(width)) / 2;
    let y = area.y + (area.height.saturating_sub(height)) / 2;
    let modal = Rect::new(x, y, width, height);

    frame.render_widget(Clear, modal);

    let key = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD);
    let hdr = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD);
    let txt = Style::default().fg(theme.text);
    let muted = Style::default().fg(theme.muted);

    let lines = vec![
        Line::styled("1. Run Code & Train ML Models  ([F1] Workstation)", hdr),
        Line::from(vec![
            Span::styled("  [j/k] [p]   ", key),
            Span::styled(
                "Pick GPU tier & provision VM (fast 60s timeout if sold out)",
                txt,
            ),
        ]),
        Line::from(vec![
            Span::styled("  [e] [s]     ", key),
            Span::styled(
                "Run local .py/.sh scripts remotely or open interactive Colab SSH",
                txt,
            ),
        ]),
        Line::from(vec![
            Span::styled("  [u] [d] [m] ", key),
            Span::styled(
                "Upload/download files or mount Google Drive (/content/drive)",
                txt,
            ),
        ]),
        Line::from(vec![
            Span::styled("  [<-/->] [f] ", key),
            Span::styled(
                "Focus SSH Ports & tunnel :8000 / :8888 / :6006 to localhost",
                txt,
            ),
        ]),
        Line::from(""),
        Line::styled(
            "2. Reusable Workflows & Training Sweeps  ([F2] Workflows)",
            hdr,
        ),
        Line::from(vec![
            Span::styled("  [j/k]       ", key),
            Span::styled(
                "Select a TOML preset (PyTorch training, vLLM serve, Braess)",
                txt,
            ),
        ]),
        Line::from(vec![
            Span::styled("  [n/N] [h/l] ", key),
            Span::styled(
                "Pick parameter group & cycle preset options before launch",
                txt,
            ),
        ]),
        Line::from(vec![
            Span::styled("  [Enter]     ", key),
            Span::styled(
                "Run remotely with live ETA progress bar & parsed metrics",
                txt,
            ),
        ]),
        Line::from(""),
        Line::styled("3. Custom LLM Agents  ([F3] Agents)", hdr),
        Line::from(vec![
            Span::styled("  [j/k] [a]   ", key),
            Span::styled(
                "Select agent workspace & type task prompt for live streaming",
                txt,
            ),
        ]),
        Line::from(vec![
            Span::styled("  [y] / [n]   ", key),
            Span::styled(
                "Approve or reject proposed shell/SSH actions (human-in-the-loop)",
                txt,
            ),
        ]),
        Line::from(""),
        Line::styled(
            "4. Telemetry, Auth & Safety  ([F4] Metrics & [F5] Settings)",
            hdr,
        ),
        Line::from(vec![
            Span::styled("  [F4] [K]    ", key),
            Span::styled(
                "Watch live CU balance, GPU VRAM/temp & kill orphan VMs",
                txt,
            ),
        ]),
        Line::from(vec![
            Span::styled("  [F5]        ", key),
            Span::styled(
                "OAuth login [l], update CLI [i], theme accent & idle auto-stop",
                txt,
            ),
        ]),
        Line::from(""),
        Line::styled("  Press [?], [Esc], or [Enter] to close this guide", muted),
    ];

    let block = Block::default()
        .title(Line::styled(" TERMI-COLAB — Quick-Start Guide ", hdr))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(theme.accent))
        .padding(Padding::new(2, 2, 1, 1));

    frame.render_widget(
        Paragraph::new(lines)
            .block(block)
            .wrap(Wrap { trim: false }),
        modal,
    );
}
