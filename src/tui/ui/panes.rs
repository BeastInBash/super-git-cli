//! Drawing for the Local section, dialogs and the checks pane.

use ratatui::Frame;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Cell, Clear, Paragraph, Row, Table, Wrap};

use super::{
    ACCENT, DELETED, MODIFIED, SUCCESS, app_badge, draw_input, list_block, state_span, styled_table,
};
use crate::local::{FileStatus, age};
use crate::time;
use crate::tui::app::App;
use crate::tui::checks_pane::ChecksPane;
use crate::tui::dialog::{Dialog, Kind, TextArea};
use crate::tui::local_view::{LocalView, Panel};
use crate::tui::pr_form::{Field, PrForm};

/// Draws the Local section into `area`.
pub(super) fn draw_local(frame: &mut Frame, area: Rect, app: &mut App) {
    let local = &mut app.local;
    if local.git.is_none() {
        let lines = vec![
            Line::default(),
            Line::from("  This folder isn't a git repository.").bold(),
            Line::default(),
            Line::from(vec![
                Span::raw("  Press "),
                Span::raw("I").fg(ACCENT).bold(),
                Span::raw(" to create one here (git init), or "),
                Span::raw("l").fg(ACCENT).bold(),
                Span::raw(" to go to your pull requests, issues, Actions and repositories."),
            ]),
            Line::from(vec![
                Span::raw("  "),
                Span::raw(":").fg(ACCENT).bold(),
                Span::raw(" runs any gh command; "),
                Span::raw("/").fg(ACCENT).bold(),
                Span::raw(" searches GitHub."),
            ]),
        ];
        frame.render_widget(
            Paragraph::new(lines).block(list_block(" Local ".to_owned())),
            area,
        );
        return;
    }
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(42), Constraint::Percentage(58)]).areas(area);
    let stash_height = if local.stash_list().is_empty() { 3 } else { 6 };
    let [status, files, branches, commits, stash] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Fill(3),
        Constraint::Fill(2),
        Constraint::Fill(3),
        Constraint::Length(stash_height),
    ])
    .areas(left);
    draw_status_panel(frame, status, local);
    draw_files(frame, files, local);
    draw_branches(frame, branches, local);
    draw_commits(frame, commits, local);
    draw_stashes(frame, stash, local);
    draw_preview(frame, right, local);
}

fn panel_block(local: &LocalView, panel: Panel, extra: &str) -> Block<'static> {
    let number = Panel::ALL.iter().position(|&p| p == panel).unwrap_or(0) + 1;
    let focused = local.panel == panel;
    let title = format!(" [{number}] {}{extra} ", panel.label());
    let block = Block::bordered().border_type(BorderType::Rounded);
    if focused {
        block
            .title(Line::from(title).bold().fg(ACCENT))
            .border_style(Style::new().fg(ACCENT))
    } else {
        block.title(title).border_style(Style::new().dark_gray())
    }
}

fn draw_status_panel(frame: &mut Frame, area: Rect, local: &LocalView) {
    let block = panel_block(local, Panel::Status, "");
    let Some(snapshot) = &local.snapshot else {
        let text = local.error.as_deref().map_or_else(
            || Line::from("Reading the repository…").dark_gray(),
            |err| Line::from(err.to_owned()).red(),
        );
        frame.render_widget(Paragraph::new(text).block(block), area);
        return;
    };
    let status = &snapshot.status;
    let name = local
        .git
        .as_ref()
        .map(crate::local::Git::name)
        .unwrap_or_default();
    let mut spans = vec![
        Span::raw(name).bold(),
        Span::raw(" → "),
        Span::raw(
            status
                .branch
                .clone()
                .unwrap_or_else(|| "(detached HEAD)".to_owned()),
        )
        .fg(Color::Green)
        .bold(),
    ];
    match &status.upstream {
        _ if status.gone => spans.push(Span::raw("  upstream gone").red()),
        None if snapshot.remotes.is_empty() => {
            spans.push(Span::raw("  not on GitHub yet · P publish").yellow());
        }
        None => spans.push(Span::raw("  not pushed yet").yellow()),
        Some(_) if status.ahead == 0 && status.behind == 0 => {
            spans.push(Span::raw("  ✓ in sync").dark_gray());
        }
        Some(_) => {
            if status.ahead > 0 {
                spans.push(Span::raw(format!("  ↑{}", status.ahead)).fg(Color::Yellow));
            }
            if status.behind > 0 {
                spans.push(Span::raw(format!("  ↓{}", status.behind)).fg(Color::Magenta));
            }
        }
    }
    if let Some(op) = status.operation {
        spans.push(
            Span::raw(format!("  {} in progress (O)", op.command()))
                .fg(Color::Black)
                .bg(Color::Yellow),
        );
    }
    if let Some(err) = &local.error {
        spans.push(Span::raw(format!("  {err}")).red());
    }
    frame.render_widget(Paragraph::new(Line::from(spans)).block(block), area);
}

/// The color for a change code: added green, modified blue, deleted red.
fn change_color(code: char) -> Color {
    match code {
        'A' | '?' => SUCCESS,
        'D' => DELETED,
        _ => MODIFIED,
    }
}

/// One column of a file's status code; staged changes are bold.
fn code_span(code: char, staged: bool) -> Span<'static> {
    let span = Span::raw(code.to_string()).fg(change_color(code));
    if staged { span.bold() } else { span }
}

fn file_row(file: &FileStatus) -> Row<'static> {
    let code = if file.is_conflict() {
        Line::from(format!("{}{}", file.staged, file.unstaged))
            .fg(DELETED)
            .bold()
    } else if file.is_untracked() {
        Line::from("??").fg(SUCCESS)
    } else {
        Line::from(vec![
            code_span(file.staged, true),
            code_span(file.unstaged, false),
        ])
    };
    let path = match &file.from {
        Some(from) => format!("{from} → {}", file.path),
        None => file.path.clone(),
    };
    // The path takes the color of its main change: the unstaged one if
    // any, otherwise the staged one.
    let color = if file.is_conflict() {
        DELETED
    } else if file.unstaged == ' ' {
        change_color(file.staged)
    } else {
        change_color(file.unstaged)
    };
    let path = Line::from(path).fg(color);
    Row::new([Cell::from(code), Cell::from(path)])
}

fn draw_files(frame: &mut Frame, area: Rect, local: &mut LocalView) {
    let files = local.files_list();
    let staged = files.iter().filter(|f| f.has_staged()).count();
    let extra = if files.is_empty() {
        String::new()
    } else {
        format!(" ({}, {staged} staged)", files.len())
    };
    let block = panel_block(local, Panel::Files, &extra);
    if files.is_empty() {
        let text = if local.snapshot.is_some() {
            "Nothing changed. Working tree clean."
        } else {
            ""
        };
        frame.render_widget(Paragraph::new(text.dark_gray()).block(block), area);
        return;
    }
    let rows: Vec<Row> = files.iter().map(file_row).collect();
    let table = Table::new(rows, [Constraint::Length(3), Constraint::Fill(1)]);
    let table = panel_table(table, block, local.panel == Panel::Files);
    frame.render_stateful_widget(table, area, &mut local.files);
}

fn panel_table<'a>(table: Table<'a>, block: Block<'a>, focused: bool) -> Table<'a> {
    let table = styled_table(table, block);
    if focused {
        table
    } else {
        table
            .row_highlight_style(Style::new().bold())
            .highlight_symbol("  ")
    }
}

fn draw_branches(frame: &mut Frame, area: Rect, local: &mut LocalView) {
    let now = time::now();
    let branches = local.branch_list();
    let block = panel_block(local, Panel::Branches, &format!(" ({})", branches.len()));
    let rows: Vec<Row> = branches
        .iter()
        .map(|b| {
            let name = if b.current {
                Line::from(format!("* {}", b.name)).fg(Color::Green).bold()
            } else {
                Line::from(format!("  {}", b.name))
            };
            let track = if b.upstream.is_empty() {
                Span::raw("local").dark_gray()
            } else if b.track.is_empty() {
                Span::raw("✓").dark_gray()
            } else {
                Span::raw(b.track.clone()).fg(Color::Yellow)
            };
            Row::new([
                Cell::from(name),
                Cell::from(Line::from(track)),
                Cell::from(age(b.date, now)).dark_gray(),
            ])
        })
        .collect();
    let table = Table::new(
        rows,
        [
            Constraint::Fill(1),
            Constraint::Length(14),
            Constraint::Length(4),
        ],
    );
    let table = panel_table(table, block, local.panel == Panel::Branches);
    frame.render_stateful_widget(table, area, &mut local.branches);
}

fn draw_commits(frame: &mut Frame, area: Rect, local: &mut LocalView) {
    let now = time::now();
    let commits = local.commit_list();
    let block = panel_block(local, Panel::Commits, &format!(" ({})", commits.len()));
    let rows: Vec<Row> = commits
        .iter()
        .map(|c| {
            let hash = if c.pushed {
                Span::raw(c.short.clone()).fg(Color::Yellow)
            } else {
                Span::raw(c.short.clone()).fg(Color::Red)
            };
            let mut subject = Vec::new();
            if !c.refs.is_empty() {
                subject.push(Span::raw(format!("({}) ", c.refs)).fg(Color::Cyan));
            }
            subject.push(Span::raw(c.subject.clone()));
            Row::new([
                Cell::from(Line::from(hash)),
                Cell::from(Line::from(subject)),
                Cell::from(age(c.date, now)).dark_gray(),
            ])
        })
        .collect();
    let table = Table::new(
        rows,
        [
            Constraint::Length(8),
            Constraint::Fill(1),
            Constraint::Length(4),
        ],
    );
    let table = panel_table(table, block, local.panel == Panel::Commits);
    frame.render_stateful_widget(table, area, &mut local.commits);
}

fn draw_stashes(frame: &mut Frame, area: Rect, local: &mut LocalView) {
    let now = time::now();
    let stashes = local.stash_list();
    let block = panel_block(local, Panel::Stash, &format!(" ({})", stashes.len()));
    if stashes.is_empty() {
        frame.render_widget(Paragraph::new("No stashes".dark_gray()).block(block), area);
        return;
    }
    let rows: Vec<Row> = stashes
        .iter()
        .map(|s| {
            Row::new([
                Cell::from(s.name.clone()).dark_gray(),
                Cell::from(s.message.clone()),
                Cell::from(age(s.date, now)).dark_gray(),
            ])
        })
        .collect();
    let table = Table::new(
        rows,
        [
            Constraint::Length(10),
            Constraint::Fill(1),
            Constraint::Length(4),
        ],
    );
    let table = panel_table(table, block, local.panel == Panel::Stash);
    frame.render_stateful_widget(table, area, &mut local.stashes);
}

fn draw_preview(frame: &mut Frame, area: Rect, local: &mut LocalView) {
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().dark_gray())
        .title(format!(" {} ", local.preview_title()))
        .title_bottom(
            Line::from(" Enter full screen · J/K scroll ")
                .dark_gray()
                .right_aligned(),
        );
    let lines = match &local.preview.lines {
        None => vec![Line::from("Loading…").dark_gray()],
        Some(Err(err)) => vec![Line::from(err.clone()).red()],
        Some(Ok(lines)) => lines.clone(),
    };
    let visible = usize::from(area.height.saturating_sub(2));
    let max = lines.len().saturating_sub(visible);
    local.preview.scroll = local.preview.scroll.min(max);
    let scroll = u16::try_from(local.preview.scroll).unwrap_or(u16::MAX);
    frame.render_widget(Paragraph::new(lines).block(block).scroll((scroll, 0)), area);
}

/// The Local section's one-line key hint.
pub(super) fn local_hint(local: &LocalView) -> &'static str {
    if local.git.is_none() {
        return " I git init · l next section · : gh command · / search · ? help · q quit";
    }
    match local.panel {
        Panel::Status => {
            " 1-5/Tab panel · e edit remote · f fetch · p pull · P push · s sync · O merge/rebase menu · : gh · ! git · ? help"
        }
        Panel::Files => {
            " Space stage · a all · c commit · A amend · d discard · S stash · i ignore · Enter diff · p/P pull/push · : gh · ! git · ? help"
        }
        Panel::Branches => {
            " Space checkout · n new · d delete · R rename · m merge · b rebase · u push upstream · f fetch · p/P · ? help"
        }
        Panel::Commits => {
            " Enter view · Space checkout · n branch · t revert · X reset · T tag · y copy hash · p/P pull/push · ? help"
        }
        Panel::Stash => " Space apply · o pop · d drop · n new stash · Enter view · ? help",
    }
}

/// The height of a dialog's body, and its key hint.
fn dialog_size(dialog: &Dialog) -> (u16, &'static str) {
    match &dialog.kind {
        Kind::Confirm { message, danger } => (
            u16::try_from(message.lines().count()).unwrap_or(1),
            if *danger {
                " y yes · n / Enter / Esc no "
            } else {
                " Enter / y yes · n / Esc no "
            },
        ),
        Kind::Input { .. } => (3, " Enter OK · Esc cancel "),
        Kind::Text { .. } => (10, " Ctrl-s / Alt-Enter OK · Esc cancel "),
        Kind::Pick { shown, .. } => {
            let rows = u16::try_from(shown.len()).unwrap_or(u16::MAX).clamp(1, 12);
            if dialog.filterable() {
                (
                    rows + 2,
                    " type to filter · ↑/↓ move · Enter pick · Esc cancel ",
                )
            } else {
                (rows, " j/k move · Enter pick · Esc cancel ")
            }
        }
        Kind::Commit { .. } => (
            10,
            " Enter commit · Tab description · Ctrl-s commit · Esc cancel ",
        ),
    }
}

/// Draws `dialog` centered over everything.
pub(super) fn draw_dialog(frame: &mut Frame, dialog: &Dialog) {
    let screen = frame.area();
    let width = screen.width.saturating_sub(4).clamp(20, 76);
    let (body_height, hint) = dialog_size(dialog);
    let error_height = u16::from(dialog.error.is_some());
    let height = (body_height + error_height + 2).min(screen.height);
    let [area] = Layout::horizontal([Constraint::Length(width)])
        .flex(Flex::Center)
        .areas(screen);
    let [area] = Layout::vertical([Constraint::Length(height)])
        .flex(Flex::Center)
        .areas(area);
    let danger = matches!(dialog.kind, Kind::Confirm { danger: true, .. });
    let color = if danger { Color::Red } else { ACCENT };
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(color))
        .title(Line::from(format!(" {} ", dialog.title)).bold().fg(color))
        .title_bottom(Line::from(hint).dark_gray().right_aligned());
    frame.render_widget(Clear, area);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [body, error] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(error_height)]).areas(inner);
    if let Some(err) = &dialog.error {
        frame.render_widget(Line::from(format!(" {err}")).red(), error);
    }
    match &dialog.kind {
        Kind::Confirm { message, .. } => {
            let lines: Vec<Line> = message
                .lines()
                .map(|l| Line::from(format!(" {l}")))
                .collect();
            frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), body);
        }
        Kind::Input { input, hint, .. } => {
            let [field, _, note] = Layout::vertical([Constraint::Length(1); 3]).areas(body);
            draw_input(frame, field, " › ", input, "", true);
            frame.render_widget(Line::from(format!(" {hint}")).dark_gray(), note);
        }
        Kind::Text { area: text, .. } => draw_text_area(frame, body, text, true),
        Kind::Pick { .. } => draw_choices(frame, body, dialog),
        Kind::Commit {
            summary,
            body: description,
            in_body,
        } => {
            let [label, field, _, label2, text] = Layout::vertical([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Fill(1),
            ])
            .areas(body);
            let style = |focused: bool| {
                if focused {
                    Style::new().fg(ACCENT).bold()
                } else {
                    Style::new().dark_gray()
                }
            };
            frame.render_widget(Line::from(" Summary").style(style(!in_body)), label);
            draw_input(
                frame,
                field,
                " › ",
                summary,
                "What changed, in a few words",
                !in_body,
            );
            frame.render_widget(
                Line::from(" Description (optional)").style(style(*in_body)),
                label2,
            );
            draw_text_area(frame, text, description, *in_body);
        }
    }
}

/// Draws a picker's choices (and its filter, if it has one).
fn draw_choices(frame: &mut Frame, body: Rect, dialog: &Dialog) {
    let Kind::Pick {
        choices,
        shown,
        selected,
        filter,
    } = &dialog.kind
    else {
        return;
    };
    let list = if dialog.filterable() {
        let [field, _, list] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Fill(1),
        ])
        .areas(body);
        draw_input(frame, field, " filter › ", filter, "", true);
        list
    } else {
        body
    };
    let visible = usize::from(list.height.max(1));
    let first = selected.saturating_sub(visible - 1);
    let lines: Vec<Line> = shown
        .iter()
        .enumerate()
        .skip(first)
        .take(visible)
        .map(|(row, &i)| {
            let choice = &choices[i];
            let mut spans = vec![Span::raw(format!(
                " {} ",
                if row == *selected { "▶" } else { " " }
            ))];
            let label = Span::raw(choice.label.clone());
            spans.push(if row == *selected {
                label.bold().fg(ACCENT)
            } else {
                label
            });
            if !choice.detail.is_empty() {
                spans.push(Span::raw(format!("  {}", choice.detail)).dark_gray());
            }
            Line::from(spans)
        })
        .collect();
    if lines.is_empty() {
        frame.render_widget(Line::from(" Nothing matches").dark_gray(), list);
    } else {
        frame.render_widget(Paragraph::new(lines), list);
    }
}

fn draw_text_area(frame: &mut Frame, area: Rect, text: &TextArea, focused: bool) {
    let (row, col) = text.cursor();
    let visible = usize::from(area.height.max(1));
    let first = row.saturating_sub(visible - 1);
    let lines: Vec<Line> = text
        .lines()
        .iter()
        .skip(first)
        .take(visible)
        .map(|l| Line::from(format!(" {l}")))
        .collect();
    frame.render_widget(Paragraph::new(lines), area);
    if focused {
        let line = &text.lines()[row];
        let before: String = line.chars().take(col).collect();
        let x = 1 + Span::raw(before).width();
        let x = area
            .x
            .saturating_add(u16::try_from(x).unwrap_or(u16::MAX))
            .min(area.right().saturating_sub(1));
        let y = area.y + u16::try_from(row - first).unwrap_or(0);
        frame.set_cursor_position((x, y));
    }
}

/// Draws the checks pane.
pub(super) fn draw_checks(frame: &mut Frame, header: Rect, body: Rect, pane: &mut ChecksPane) {
    let mut title = vec![app_badge(), Span::raw(" ")];
    let name = pane.pr.as_ref().map_or_else(
        || format!("Checks on #{}", pane.number),
        |pr| format!("Checks on #{} {}", pr.number, pr.title),
    );
    title.push(Span::raw(name).bold());
    if pane.is_live() {
        title.push(Span::raw("  · live").fg(Color::Yellow));
    }
    frame.render_widget(Line::from(title), header);
    let checks = pane.checks();
    let block = list_block(format!(" Checks ({}) ", checks.len()));
    let block = match &pane.error {
        Some(err) => block.title_bottom(Line::from(format!(" Refresh failed: {err} ")).red()),
        None => block,
    };
    if checks.is_empty() {
        let text = if pane.pr.is_none() {
            "Loading checks…"
        } else {
            "This pull request has no checks."
        };
        frame.render_widget(Paragraph::new(text.dark_gray()).block(block), body);
        return;
    }
    let rows: Vec<Row> = checks
        .iter()
        .map(|c| {
            Row::new([
                Cell::from(state_span(c.state)),
                Cell::from(c.name.clone()),
                Cell::from(c.workflow.clone()).dark_gray(),
            ])
        })
        .collect();
    let table = Table::new(
        rows,
        [
            Constraint::Length(11),
            Constraint::Fill(2),
            Constraint::Fill(1),
        ],
    );
    frame.render_stateful_widget(styled_table(table, block), body, &mut pane.table);
}

/// Draws the new pull request form: the fields on the left, the commits
/// and files it will contain on the right.
pub(super) fn draw_pr_form(frame: &mut Frame, header: Rect, body: Rect, form: &PrForm) {
    let title = vec![
        app_badge(),
        Span::raw(" New pull request  ").bold(),
        Span::raw(form.head.clone()).fg(MODIFIED).bold(),
        Span::raw(" → ").dark_gray(),
        Span::raw(form.base.clone()).fg(SUCCESS).bold(),
    ];
    frame.render_widget(Line::from(title), header);
    let [left, right] =
        Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)]).areas(body);
    let [base, title_area, body_area, reviewers, draft, note] = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(3),
        Constraint::Fill(1),
        Constraint::Length(3),
        Constraint::Length(3),
        Constraint::Length(2),
    ])
    .areas(left);

    let field = |label: &str, which: Field| {
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .title(format!(" {label} "));
        if form.focus == which {
            block
                .border_style(Style::new().fg(ACCENT))
                .title_style(Style::new().fg(ACCENT).bold())
        } else {
            block.border_style(Style::new().dark_gray())
        }
    };

    let block = field("Merge into", Field::Base);
    let line = Line::from(vec![
        Span::raw(form.base.clone()).bold(),
        Span::raw("  Enter to change").dark_gray(),
    ]);
    frame.render_widget(Paragraph::new(line).block(block), base);

    let block = field("Title", Field::Title);
    let inner = block.inner(title_area);
    frame.render_widget(block, title_area);
    draw_input(
        frame,
        inner,
        " ",
        &form.title,
        "What does it do?",
        form.focus == Field::Title,
    );

    let block = field("Description", Field::Body);
    let inner = block.inner(body_area);
    frame.render_widget(block, body_area);
    draw_text_area(frame, inner, &form.body, form.focus == Field::Body);

    let block = field("Reviewers", Field::Reviewers);
    let inner = block.inner(reviewers);
    frame.render_widget(block, reviewers);
    draw_input(
        frame,
        inner,
        " ",
        &form.reviewers,
        "Optional: logins or org/team, comma-separated",
        form.focus == Field::Reviewers,
    );

    let block = field("Draft", Field::Draft);
    let line = if form.draft {
        Line::from(vec![
            Span::raw("[x] ").fg(ACCENT).bold(),
            Span::raw("Draft: not ready for review yet"),
        ])
    } else {
        Line::from(vec![
            Span::raw("[ ] ").dark_gray(),
            Span::raw("Ready for review"),
            Span::raw("  Space for draft").dark_gray(),
        ])
    };
    frame.render_widget(Paragraph::new(line).block(block), draft);

    let note_line = pr_form_note(form);
    frame.render_widget(Paragraph::new(note_line).wrap(Wrap { trim: true }), note);

    draw_pr_preview(frame, right, form);
}

/// The line under the form: progress, the error, or a note about pushing.
fn pr_form_note(form: &PrForm) -> Line<'static> {
    if form.creating {
        let text = if form.needs_push {
            format!(" Pushing {} and opening the pull request…", form.head)
        } else {
            " Opening the pull request…".to_owned()
        };
        Line::from(text).fg(ACCENT)
    } else if let Some(err) = &form.error {
        Line::from(format!(" {err}")).fg(DELETED)
    } else if form.needs_push {
        Line::from(format!(" {} will be pushed to GitHub first.", form.head)).dark_gray()
    } else {
        Line::default()
    }
}

/// What the pull request will contain: its commits and changed files.
fn draw_pr_preview(frame: &mut Frame, area: Rect, form: &PrForm) {
    let (count, lines) = match &form.comparison {
        None => (String::new(), vec![Line::from("Comparing…").dark_gray()]),
        Some(Err(err)) => (String::new(), vec![Line::from(err.clone()).fg(DELETED)]),
        Some(Ok(c)) if c.commits.is_empty() => (
            " (0)".to_owned(),
            vec![
                Line::from(format!(
                    "{} has no commits that {} lacks.",
                    form.head, form.base
                ))
                .fg(DELETED),
            ],
        ),
        Some(Ok(c)) => (format!(" ({})", c.commits.len()), c.preview.clone()),
    };
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().dark_gray())
        .title(format!(" Commits{count} and files "));
    frame.render_widget(Paragraph::new(lines).block(block), area);
}
