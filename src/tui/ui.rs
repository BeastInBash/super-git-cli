//! Rendering. Reads [`App`] and draws it; never changes anything except the
//! table's scroll offset.

use ratatui::Frame;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Cell, Clear, Paragraph, Row, Table, Wrap};

use super::app::{App, Overlay, StatusKind};
use crate::gh::pr::{PrFilter, PullRequest};

const ACCENT: Color = Color::Cyan;

/// Keys shown in the help overlay, as `(key, description)`.
const KEYS: &[(&str, &str)] = &[
    ("j / ↓", "Next pull request"),
    ("k / ↑", "Previous pull request"),
    ("g / G", "First / last"),
    ("Enter", "Toggle details"),
    ("Tab, 1-3", "Switch list: open / mine / needs my review"),
    ("c", "Check out branch"),
    ("v", "View in terminal"),
    ("o", "Open in browser"),
    ("m", "Merge…"),
    ("a", "Switch GitHub account"),
    ("r", "Refresh"),
    ("?", "Help"),
    ("q / Esc", "Quit"),
];

/// Draws the whole dashboard.
pub fn draw(frame: &mut Frame, app: &mut App) {
    let [header, body, status, hints] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    draw_header(frame, header, app);
    if app.show_detail {
        let [list, detail] =
            Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)])
                .areas(body);
        draw_list(frame, list, app);
        draw_detail(frame, detail, app.selected());
    } else {
        draw_list(frame, body, app);
    }
    draw_status(frame, status, app);
    frame.render_widget(
        Line::from(" ↑↓ move · Enter details · c checkout · o browser · m merge · a account · Tab list · ? help · q quit")
            .dark_gray(),
        hints,
    );
    if app.overlay == Overlay::Help {
        draw_help(frame);
    }
}

fn draw_header(frame: &mut Frame, area: Rect, app: &App) {
    let mut spans = vec![
        " super-git ".bold().fg(Color::Black).bg(ACCENT),
        Span::raw(" "),
        Span::raw(app.repo.as_deref().unwrap_or("…")).bold(),
        Span::raw("  as ").dark_gray(),
        Span::raw(app.account.as_deref().unwrap_or("…")).fg(ACCENT),
        Span::raw("   "),
    ];
    for (i, filter) in PrFilter::ALL.iter().enumerate() {
        let label = format!(" {} {} ", i + 1, filter.label());
        spans.push(if *filter == app.filter {
            label.fg(Color::Black).bg(Color::White)
        } else {
            label.dark_gray()
        });
    }
    frame.render_widget(Line::from(spans), area);
}

fn draw_list(frame: &mut Frame, area: Rect, app: &mut App) {
    let title = format!(" Pull requests ({}) ", app.prs.len());
    let block = Block::bordered()
        .title(title)
        .border_style(Style::new().fg(ACCENT));

    if app.prs.is_empty() {
        let text = if app.loading {
            "Loading…"
        } else {
            "No pull requests here."
        };
        frame.render_widget(Paragraph::new(text).dark_gray().block(block), area);
        return;
    }

    let rows = app.prs.iter().map(|pr| {
        Row::new([
            Cell::from(format!("#{}", pr.number)).fg(ACCENT),
            Cell::from(pr.title.as_str()),
            Cell::from(pr.author.login.as_str()).dark_gray(),
            Cell::from(pr.head_ref_name.as_str()).magenta(),
            status_cell(pr),
        ])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Length(6),
            Constraint::Fill(3),
            Constraint::Length(16),
            Constraint::Fill(1),
            Constraint::Length(18),
        ],
    )
    .header(
        Row::new(["#", "Title", "Author", "Branch", "Status"])
            .bold()
            .underlined(),
    )
    .block(block)
    .row_highlight_style(
        Style::new()
            .bg(Color::DarkGray)
            .add_modifier(Modifier::BOLD),
    )
    .highlight_symbol("▶ ");
    frame.render_stateful_widget(table, area, &mut app.table);
}

fn status_cell(pr: &PullRequest) -> Cell<'static> {
    if pr.is_draft {
        return Cell::from("draft").dark_gray();
    }
    let status = pr.review_status();
    let color = match pr.review_decision.as_str() {
        "APPROVED" => Color::Green,
        "CHANGES_REQUESTED" => Color::Red,
        _ => Color::Yellow,
    };
    Cell::from(status).fg(color)
}

fn draw_detail(frame: &mut Frame, area: Rect, pr: Option<&PullRequest>) {
    let block = Block::bordered()
        .title(" Details ")
        .border_style(Style::new().fg(ACCENT));
    let Some(pr) = pr else {
        frame.render_widget(block, area);
        return;
    };

    let mut lines = vec![
        Line::from(format!("#{} {}", pr.number, pr.title)).bold(),
        Line::default(),
        Line::from(vec![
            Span::raw(pr.author.login.as_str()).bold(),
            Span::raw(" wants to merge "),
            Span::raw(pr.head_ref_name.as_str()).magenta(),
            Span::raw(" into "),
            Span::raw(pr.base_ref_name.as_str()).magenta(),
        ]),
    ];
    if !pr.labels.is_empty() {
        let labels: Vec<&str> = pr.labels.iter().map(|l| l.name.as_str()).collect();
        lines.push(Line::from(format!("Labels: {}", labels.join(", "))).yellow());
    }
    lines.push(Line::from(format!("Updated: {}", pr.updated_at)).dark_gray());
    lines.push(Line::from(pr.url.as_str()).dark_gray().underlined());
    lines.push(Line::default());
    if pr.body.trim().is_empty() {
        lines.push(Line::from("No description.").dark_gray().italic());
    } else {
        lines.extend(Text::raw(pr.body.as_str()).lines);
    }

    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(block),
        area,
    );
}

fn draw_status(frame: &mut Frame, area: Rect, app: &App) {
    let line = match &app.status {
        Some(status) => {
            let color = match status.kind {
                StatusKind::Info => Color::Gray,
                StatusKind::Success => Color::Green,
                StatusKind::Error => Color::Red,
            };
            Line::from(format!(" {}", status.text)).fg(color)
        }
        None if app.loading => Line::from(" Loading…").dark_gray(),
        None => Line::default(),
    };
    frame.render_widget(line, area);
}

fn draw_help(frame: &mut Frame) {
    let width = 56;
    let height = u16::try_from(KEYS.len())
        .unwrap_or(u16::MAX)
        .saturating_add(4);
    let [area] = Layout::horizontal([Constraint::Length(width)])
        .flex(Flex::Center)
        .areas(frame.area());
    let [area] = Layout::vertical([Constraint::Length(height)])
        .flex(Flex::Center)
        .areas(area);

    let mut lines: Vec<Line> = KEYS
        .iter()
        .map(|(key, description)| {
            Line::from(vec![
                format!(" {key:<10}").fg(ACCENT).bold(),
                Span::raw(*description),
            ])
        })
        .collect();
    lines.push(Line::default());
    lines.push(Line::from(" Press any key to close").dark_gray());

    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .title(" Keys ")
                .border_style(Style::new().fg(ACCENT)),
        ),
        area,
    );
}
