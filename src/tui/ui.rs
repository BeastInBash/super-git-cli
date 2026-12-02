//! Rendering. Reads [`App`] and draws it; never changes anything except the
//! tables' scroll offsets.

use ratatui::Frame;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Cell, Clear, Paragraph, Row, Table, Wrap};

use super::app::{App, JobsView, Overlay, ReleaseDetailsView, Section, StatusKind};
use super::browser::Browser;
use crate::gh::contents::EntryKind;
use crate::gh::issue::{Issue, IssueFilter};
use crate::gh::pr::{PrFilter, PullRequest};
use crate::gh::release::{Release, ReleaseKind, human_size};
use crate::gh::repo::{RepoFilter, Repository};
use crate::gh::run::{Job, RunFilter, RunState, WorkflowRun};
use crate::time;

const ACCENT: Color = Color::Cyan;

/// Keys that work everywhere, as `(key, description)`.
const COMMON_KEYS: &[(&str, &str)] = &[
    ("h / l", "Previous / next section"),
    ("j / k", "Move down / up"),
    ("gg / G", "First / last"),
    ("Ctrl-d / Ctrl-u", "Half a page down / up"),
    ("Enter", "Toggle details"),
    ("Tab, 1-4", "Switch list"),
    ("r", "Refresh"),
    ("/", "Search GitHub: repos, issues, PRs, code"),
    ("s", "Sync: commit, pull and push this folder"),
    ("a", "Switch GitHub account"),
    ("?", "Help"),
    ("q / Esc", "Quit"),
];

const PR_KEYS: &[(&str, &str)] = &[
    ("c", "Check out branch"),
    ("v", "View in terminal"),
    ("o", "Open in browser"),
    ("d", "Diff (changed lines)"),
    ("R", "Review: approve / request changes / comment"),
    ("C", "Comment"),
    ("w", "Watch checks until they finish"),
    ("m", "Merge…"),
];

const ISSUE_KEYS: &[(&str, &str)] = &[
    ("v", "View with comments"),
    ("c", "Comment (e opens your editor)"),
    ("x", "Close, or reopen if closed"),
    ("n", "New issue"),
    ("o", "Open in browser"),
];

const RELEASE_KEYS: &[(&str, &str)] = &[
    ("v", "View notes and files"),
    ("d", "Download files or source code"),
    ("n", "New release (suggests the next version)"),
    ("x", "Delete (asks first)"),
    ("o", "Open in browser"),
];

const BROWSER_KEYS: &[(&str, &str)] = &[
    ("j / k", "Move down / up"),
    ("gg / G", "First / last"),
    ("Ctrl-d / Ctrl-u", "Half a page down / up"),
    ("l / Enter", "Open folder, or view file (bat or less)"),
    ("h / Backspace", "Up one folder"),
    ("d", "Download file into the current folder"),
    ("o", "Open on GitHub"),
    ("b", "Switch branch"),
    ("r", "Reload"),
    ("q / Esc", "Close the browser"),
];

const REPO_KEYS: &[(&str, &str)] = &[
    ("f", "Browse files and folders"),
    ("c", "Clone into the current folder"),
    ("v", "View README in terminal"),
    ("o", "Open in browser"),
];

const RUN_KEYS: &[(&str, &str)] = &[
    ("v", "View jobs and steps"),
    ("L", "Logs (failed steps only, if it failed)"),
    ("w", "Watch live"),
    ("e", "Rerun…"),
    ("x", "Cancel (while running)"),
    ("o", "Open in browser"),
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

    if let Some(browser) = app.browser.as_mut() {
        draw_browser_header(frame, header, browser);
        draw_browser(frame, body, browser);
        draw_status(frame, status, app);
        let hint = " j/k move · l open · h up · d download · o GitHub · b branch · r reload · ? help · q close";
        frame.render_widget(Line::from(hint).dark_gray(), hints);
        if app.overlay == Overlay::Help {
            draw_key_help(frame, " File browser keys ", BROWSER_KEYS, &[]);
        }
        return;
    }
    draw_header(frame, header, app);
    let (list, detail) = if app.show_detail {
        let [list, detail] =
            Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)])
                .areas(body);
        (list, Some(detail))
    } else {
        (body, None)
    };
    match app.section {
        Section::PullRequests => {
            draw_pr_list(frame, list, app);
            if let Some(area) = detail {
                draw_pr_detail(frame, area, app.selected_pr());
            }
        }
        Section::Issues => {
            draw_issue_list(frame, list, app);
            if let Some(area) = detail {
                draw_issue_detail(frame, area, app.selected_issue());
            }
        }
        Section::Actions => {
            draw_run_list(frame, list, app);
            if let Some(area) = detail {
                draw_run_detail(frame, area, app.selected_run(), app.jobs.as_ref());
            }
        }
        Section::Releases => {
            draw_release_list(frame, list, app);
            if let Some(area) = detail {
                draw_release_detail(
                    frame,
                    area,
                    app.selected_release(),
                    app.release_details.as_ref(),
                );
            }
        }
        Section::Repos => {
            draw_repo_list(frame, list, app);
            if let Some(area) = detail {
                draw_repo_detail(frame, area, app.selected_repo());
            }
        }
    }
    draw_status(frame, status, app);
    let hint = match app.section {
        Section::PullRequests => {
            " h/l section · j/k move · Enter details · c checkout · d diff · R review · C comment · w checks · m merge · / search · s sync · ? help"
        }
        Section::Issues => {
            " h/l section · j/k move · Enter details · v view · c comment · x close · n new · o browser · Tab list · / search · s sync · ? help"
        }
        Section::Actions => {
            " h/l section · j/k move · Enter jobs · L logs · w watch · e rerun · x cancel · o browser · Tab list · / search · s sync · ? help"
        }
        Section::Releases => {
            " h/l section · j/k move · Enter notes & files · v view · d download · n new · x delete · o browser · / search · s sync · ? help"
        }
        Section::Repos => {
            " h/l section · j/k move · Enter details · f files · c clone · v readme · o browser · Tab list · / search · s sync · ? help"
        }
    };
    frame.render_widget(Line::from(hint).dark_gray(), hints);
    if app.overlay == Overlay::Help {
        draw_help(frame, app.section);
    }
}

fn draw_header(frame: &mut Frame, area: Rect, app: &App) {
    let mut spans = vec![
        " super-git ".bold().fg(Color::Black).bg(ACCENT),
        Span::raw(" "),
        Span::raw(app.repo.as_deref().unwrap_or("…")).bold(),
        Span::raw(" as ").dark_gray(),
        Span::raw(app.account.as_deref().unwrap_or("…")).fg(ACCENT),
        Span::raw("  "),
    ];
    for section in Section::ALL {
        let label = format!(" {} ", section.label());
        spans.push(if section == app.section {
            label.bold().fg(Color::Black).bg(ACCENT)
        } else {
            label.fg(ACCENT)
        });
    }
    spans.push(Span::raw("  "));
    let filters: Vec<(&str, bool)> = match app.section {
        Section::PullRequests => PrFilter::ALL
            .iter()
            .map(|f| (f.label(), *f == app.pr_filter))
            .collect(),
        Section::Issues => IssueFilter::ALL
            .iter()
            .map(|f| (f.label(), *f == app.issue_filter))
            .collect(),
        Section::Actions => RunFilter::ALL
            .iter()
            .map(|f| (f.label(), *f == app.run_filter))
            .collect(),
        Section::Releases => Vec::new(),
        Section::Repos => RepoFilter::ALL
            .iter()
            .map(|f| (f.label(), *f == app.repo_filter))
            .collect(),
    };
    for (i, (label, active)) in filters.into_iter().enumerate() {
        let label = format!(" {} {label} ", i + 1);
        spans.push(if active {
            label.fg(Color::Black).bg(Color::White)
        } else {
            label.dark_gray()
        });
    }
    frame.render_widget(Line::from(spans), area);
}

fn list_block(title: String) -> Block<'static> {
    Block::bordered()
        .title(title)
        .border_style(Style::new().fg(ACCENT))
}

fn styled_table<'a>(table: Table<'a>, block: Block<'a>) -> Table<'a> {
    table
        .block(block)
        .row_highlight_style(
            Style::new()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("▶ ")
}

fn draw_empty(frame: &mut Frame, area: Rect, block: Block<'_>, loading: bool, empty: &str) {
    let text = if loading { "Loading…" } else { empty };
    frame.render_widget(Paragraph::new(text).dark_gray().block(block), area);
}

fn draw_pr_list(frame: &mut Frame, area: Rect, app: &mut App) {
    let block = list_block(format!(" Pull requests ({}) ", app.prs.items.len()));
    if app.prs.items.is_empty() {
        draw_empty(
            frame,
            area,
            block,
            app.prs.loading,
            "No pull requests here.",
        );
        return;
    }
    let rows = app.prs.items.iter().map(|pr| {
        Row::new([
            Cell::from(format!("#{}", pr.number)).fg(ACCENT),
            Cell::from(pr.title.as_str()),
            Cell::from(pr.author.login.as_str()).dark_gray(),
            Cell::from(pr.head_ref_name.as_str()).magenta(),
            checks_cell(pr),
            pr_status_cell(pr),
        ])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Length(6),
            Constraint::Fill(3),
            Constraint::Length(16),
            Constraint::Fill(1),
            Constraint::Length(7),
            Constraint::Length(18),
        ],
    )
    .header(
        Row::new(["#", "Title", "Author", "Branch", "Checks", "Review"])
            .bold()
            .underlined(),
    );
    frame.render_stateful_widget(styled_table(table, block), area, &mut app.prs.table);
}

fn checks_cell(pr: &PullRequest) -> Cell<'static> {
    let summary = pr.check_summary();
    let cell = Cell::from(summary.to_string());
    match summary.state() {
        Some(state) => cell.fg(state_color(state)),
        None => cell,
    }
}

/// The most checks listed one by one in the details pane.
const MAX_LISTED_CHECKS: usize = 8;

/// A summary line plus every check that needs attention (failed or still running).
fn check_lines(pr: &PullRequest) -> Vec<Line<'static>> {
    let summary = pr.check_summary();
    let Some(state) = summary.state() else {
        return vec![Line::from("Checks: none").dark_gray()];
    };
    let mut counts = vec![format!("{} passed", summary.passed)];
    if summary.failed > 0 {
        counts.push(format!("{} failed", summary.failed));
    }
    if summary.pending > 0 {
        counts.push(format!("{} running", summary.pending));
    }
    if summary.skipped > 0 {
        counts.push(format!("{} skipped", summary.skipped));
    }
    let mut lines = vec![Line::from(vec![
        Span::raw("Checks: "),
        Span::raw(format!("{} {}", state.symbol(), counts.join(", "))).fg(state_color(state)),
    ])];
    let attention: Vec<_> = pr
        .checks()
        .into_iter()
        .filter(|c| {
            !matches!(
                c.state,
                RunState::Success | RunState::Skipped | RunState::Cancelled
            )
        })
        .collect();
    for check in attention.iter().take(MAX_LISTED_CHECKS) {
        lines.push(Line::from(vec![
            Span::raw("  "),
            state_span(check.state),
            Span::raw(format!("  {}", check.name)),
        ]));
    }
    if attention.len() > MAX_LISTED_CHECKS {
        lines.push(
            Line::from(format!(
                "  …and {} more",
                attention.len() - MAX_LISTED_CHECKS
            ))
            .dark_gray(),
        );
    }
    lines
}

fn pr_status_cell(pr: &PullRequest) -> Cell<'static> {
    if pr.is_draft {
        return Cell::from("draft").dark_gray();
    }
    let color = match pr.review_decision.as_str() {
        "APPROVED" => Color::Green,
        "CHANGES_REQUESTED" => Color::Red,
        _ => Color::Yellow,
    };
    Cell::from(pr.review_status()).fg(color)
}

fn draw_pr_detail(frame: &mut Frame, area: Rect, pr: Option<&PullRequest>) {
    let block = list_block(" Details ".to_owned());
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
    lines.extend(check_lines(pr));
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

fn state_color(state: RunState) -> Color {
    match state {
        RunState::Success => Color::Green,
        RunState::Failure => Color::Red,
        RunState::InProgress | RunState::Queued | RunState::ActionRequired => Color::Yellow,
        RunState::Cancelled | RunState::Skipped => Color::DarkGray,
    }
}

fn state_span(state: RunState) -> Span<'static> {
    Span::raw(format!("{} {}", state.symbol(), state.label())).fg(state_color(state))
}

fn draw_run_list(frame: &mut Frame, area: Rect, app: &mut App) {
    let live = if app.has_active_runs() {
        " · live"
    } else {
        ""
    };
    let block = list_block(format!(" Workflow runs ({}){live} ", app.runs.items.len()));
    if app.runs.items.is_empty() {
        draw_empty(
            frame,
            area,
            block,
            app.runs.loading,
            "No workflow runs here.",
        );
        return;
    }
    let now = time::now();
    let rows = app.runs.items.iter().map(|run| {
        Row::new([
            Cell::from(state_span(run.state())),
            Cell::from(run.workflow_name.as_str()).fg(ACCENT),
            Cell::from(run.display_title.as_str()),
            Cell::from(run.head_branch.as_str()).magenta(),
            Cell::from(run.event.as_str()).dark_gray(),
            Cell::from(time::ago(&run.created_at, now)).dark_gray(),
        ])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Length(11),
            Constraint::Fill(1),
            Constraint::Fill(3),
            Constraint::Fill(1),
            Constraint::Length(12),
            Constraint::Length(9),
        ],
    )
    .header(
        Row::new(["Status", "Workflow", "Title", "Branch", "Event", "Started"])
            .bold()
            .underlined(),
    );
    frame.render_stateful_widget(styled_table(table, block), area, &mut app.runs.table);
}

fn draw_run_detail(
    frame: &mut Frame,
    area: Rect,
    run: Option<&WorkflowRun>,
    jobs: Option<&JobsView>,
) {
    let block = list_block(" Jobs ".to_owned());
    let Some(run) = run else {
        frame.render_widget(block, area);
        return;
    };

    let mut lines = vec![
        Line::from(format!("{} #{}", run.workflow_name, run.number)).bold(),
        Line::from(run.display_title.as_str()),
        Line::from(vec![
            state_span(run.state()),
            Span::raw(format!("  on {} · {}", run.head_branch, run.event)).dark_gray(),
        ]),
    ];
    if run.attempt > 1 {
        lines.push(Line::from(format!("Attempt {}", run.attempt)).dark_gray());
    }
    lines.push(Line::from(run.url.as_str()).dark_gray().underlined());
    lines.push(Line::default());

    match jobs
        .filter(|v| v.run_id == run.database_id)
        .and_then(|v| v.jobs.as_ref())
    {
        None => lines.push(Line::from("Loading jobs…").dark_gray()),
        Some(Err(err)) => lines.push(Line::from(err.as_str()).red()),
        Some(Ok(jobs)) if jobs.is_empty() => lines.push(Line::from("No jobs.").dark_gray()),
        Some(Ok(jobs)) => {
            for job in jobs {
                lines.extend(job_lines(job));
            }
        }
    }
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(block),
        area,
    );
}

/// A job line, followed by its failed or running steps.
fn job_lines(job: &Job) -> Vec<Line<'_>> {
    let state = job.state();
    let elapsed = match (
        time::parse_utc(&job.started_at),
        time::parse_utc(&job.completed_at),
    ) {
        (Some(start), Some(end)) => time::duration(end - start),
        (Some(start), None) => time::duration(time::now() - start),
        _ => String::new(),
    };
    let mut lines = vec![Line::from(vec![
        Span::raw(format!("{} ", state.symbol())).fg(state_color(state)),
        Span::raw(job.name.as_str()),
        Span::raw(format!("  {elapsed}")).dark_gray(),
    ])];
    for step in &job.steps {
        let step_state = step.state();
        if matches!(step_state, RunState::Failure | RunState::InProgress) {
            lines.push(Line::from(vec![
                Span::raw(format!("    {} ", step_state.symbol())).fg(state_color(step_state)),
                Span::raw(step.name.as_str()),
            ]));
        }
    }
    lines
}

fn draw_issue_list(frame: &mut Frame, area: Rect, app: &mut App) {
    let block = list_block(format!(" Issues ({}) ", app.issues.items.len()));
    if app.issues.items.is_empty() {
        draw_empty(frame, area, block, app.issues.loading, "No issues here.");
        return;
    }
    let now = time::now();
    let rows = app.issues.items.iter().map(|issue| {
        let number = Cell::from(format!("#{}", issue.number));
        let number = if issue.is_closed() {
            number.dark_gray()
        } else {
            number.fg(Color::Green)
        };
        Row::new([
            number,
            Cell::from(issue.title.as_str()),
            Cell::from(issue.label_names()).yellow(),
            Cell::from(issue.author.login.as_str()).dark_gray(),
            Cell::from(time::ago(&issue.updated_at, now)).dark_gray(),
        ])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Length(7),
            Constraint::Fill(3),
            Constraint::Fill(1),
            Constraint::Length(16),
            Constraint::Length(9),
        ],
    )
    .header(
        Row::new(["#", "Title", "Labels", "Author", "Updated"])
            .bold()
            .underlined(),
    );
    frame.render_stateful_widget(styled_table(table, block), area, &mut app.issues.table);
}

fn draw_issue_detail(frame: &mut Frame, area: Rect, issue: Option<&Issue>) {
    let block = list_block(" Details ".to_owned());
    let Some(issue) = issue else {
        frame.render_widget(block, area);
        return;
    };
    let state = if issue.is_closed() {
        "closed".dark_gray()
    } else {
        "open".green()
    };
    let mut lines = vec![
        Line::from(format!("#{} {}", issue.number, issue.title)).bold(),
        Line::default(),
        Line::from(vec![
            state,
            Span::raw(" · opened by "),
            Span::raw(issue.author.login.as_str()).bold(),
        ]),
    ];
    if !issue.labels.is_empty() {
        lines.push(Line::from(format!("Labels: {}", issue.label_names())).yellow());
    }
    if !issue.assignees.is_empty() {
        lines.push(Line::from(format!("Assigned: {}", issue.assignee_names())));
    }
    lines.push(Line::from(format!("Updated: {}", issue.updated_at)).dark_gray());
    lines.push(Line::from(issue.url.as_str()).dark_gray().underlined());
    lines.push(Line::default());
    if issue.body.trim().is_empty() {
        lines.push(Line::from("No description.").dark_gray().italic());
    } else {
        lines.extend(Text::raw(issue.body.as_str()).lines);
    }
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(block),
        area,
    );
}

fn kind_span(kind: ReleaseKind) -> Span<'static> {
    let span = Span::raw(kind.label());
    match kind {
        ReleaseKind::Latest => span.green(),
        ReleaseKind::Prerelease => span.yellow(),
        ReleaseKind::Draft | ReleaseKind::Release => span.dark_gray(),
    }
}

fn draw_release_list(frame: &mut Frame, area: Rect, app: &mut App) {
    let block = list_block(format!(" Releases ({}) ", app.releases.items.len()));
    if app.releases.items.is_empty() {
        let empty = "No releases yet. Press n to create one.";
        draw_empty(frame, area, block, app.releases.loading, empty);
        return;
    }
    let now = time::now();
    let rows = app.releases.items.iter().map(|release| {
        Row::new([
            Cell::from(release.tag_name.as_str()).fg(ACCENT),
            Cell::from(release.title()),
            Cell::from(kind_span(release.kind())),
            Cell::from(time::ago(release.date(), now)).dark_gray(),
        ])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Fill(1),
            Constraint::Fill(2),
            Constraint::Length(12),
            Constraint::Length(9),
        ],
    )
    .header(
        Row::new(["Tag", "Title", "", "Published"])
            .bold()
            .underlined(),
    );
    frame.render_stateful_widget(styled_table(table, block), area, &mut app.releases.table);
}

fn draw_release_detail(
    frame: &mut Frame,
    area: Rect,
    release: Option<&Release>,
    details: Option<&ReleaseDetailsView>,
) {
    let block = list_block(" Notes & files ".to_owned());
    let Some(release) = release else {
        frame.render_widget(block, area);
        return;
    };
    let mut lines = vec![
        Line::from(format!("{}  {}", release.tag_name, release.title())).bold(),
        Line::from(kind_span(release.kind())),
        Line::default(),
    ];
    match details
        .filter(|v| v.tag == release.tag_name)
        .and_then(|v| v.details.as_ref())
    {
        None => lines.push(Line::from("Loading…").dark_gray()),
        Some(Err(err)) => lines.push(Line::from(err.as_str()).red()),
        Some(Ok(details)) => {
            let by = if details.target_commitish.is_empty() {
                format!("by {}", details.author.login)
            } else {
                format!(
                    "by {} · from {}",
                    details.author.login,
                    short_ref(&details.target_commitish)
                )
            };
            lines.push(Line::from(by).dark_gray());
            lines.push(Line::from(details.url.clone()).dark_gray().underlined());
            lines.push(Line::default());
            if details.assets.is_empty() {
                lines.push(Line::from("No files attached.").dark_gray());
            } else {
                lines.push(Line::from(format!("Files ({})", details.assets.len())).bold());
                for asset in &details.assets {
                    lines.push(Line::from(vec![
                        Span::raw(format!("  {}  ", asset.name)),
                        Span::raw(format!(
                            "{} · {} downloads",
                            human_size(asset.size),
                            asset.download_count
                        ))
                        .dark_gray(),
                    ]));
                }
            }
            lines.push(Line::default());
            if details.body.trim().is_empty() {
                lines.push(Line::from("No release notes.").dark_gray().italic());
            } else {
                lines.extend(Text::raw(details.body.clone()).lines);
            }
        }
    }
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(block),
        area,
    );
}

/// A branch name as is, or a full commit SHA shortened to 7 characters.
fn short_ref(target: &str) -> &str {
    let is_sha = target.len() == 40 && target.chars().all(|c| c.is_ascii_hexdigit());
    if is_sha { &target[..7] } else { target }
}

fn draw_browser_header(frame: &mut Frame, area: Rect, browser: &Browser) {
    let branch = browser.branch.as_deref().unwrap_or("…");
    let line = Line::from(vec![
        " super-git ".bold().fg(Color::Black).bg(ACCENT),
        Span::raw(" "),
        Span::raw(browser.location()).bold(),
        Span::raw("  on ").dark_gray(),
        Span::raw(branch.to_owned()).magenta(),
    ]);
    frame.render_widget(line, area);
}

fn draw_browser(frame: &mut Frame, area: Rect, browser: &mut Browser) {
    let block = list_block(format!(" Files ({}) ", browser.entries.items.len()));
    if browser.entries.items.is_empty() {
        draw_empty(
            frame,
            area,
            block,
            browser.entries.loading,
            "This folder is empty.",
        );
        return;
    }
    let rows = browser.entries.items.iter().map(|entry| {
        let (name, size) = match entry.kind {
            EntryKind::Dir => (
                Span::raw(format!("▸ {}/", entry.name)).fg(ACCENT).bold(),
                String::new(),
            ),
            EntryKind::Submodule => (
                Span::raw(format!("◆ {}", entry.name)).magenta(),
                "submodule".to_owned(),
            ),
            EntryKind::Symlink => (
                Span::raw(format!("↪ {}", entry.name)).cyan(),
                "link".to_owned(),
            ),
            EntryKind::File => (
                Span::raw(format!("  {}", entry.name)),
                human_size(entry.size),
            ),
        };
        Row::new([Cell::from(name), Cell::from(size).dark_gray()])
    });
    let table = Table::new(rows, [Constraint::Fill(1), Constraint::Length(10)]);
    frame.render_stateful_widget(styled_table(table, block), area, &mut browser.entries.table);
}

fn draw_repo_list(frame: &mut Frame, area: Rect, app: &mut App) {
    let block = list_block(format!(" Repositories ({}) ", app.repos.items.len()));
    if app.repos.items.is_empty() {
        draw_empty(
            frame,
            area,
            block,
            app.repos.loading,
            "No repositories here.",
        );
        return;
    }
    let now = time::now();
    let rows = app.repos.items.iter().map(|repo| {
        let visibility = repo.visibility.to_lowercase();
        let visibility = if repo.is_fork {
            format!("{visibility} fork")
        } else {
            visibility
        };
        Row::new([
            Cell::from(repo.name()).fg(ACCENT),
            Cell::from(visibility).dark_gray(),
            Cell::from(repo.language()).magenta(),
            Cell::from(format!("★ {}", repo.stargazer_count)).yellow(),
            Cell::from(time::ago(&repo.updated_at, now)).dark_gray(),
            Cell::from(repo.description.as_str()),
        ])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Fill(2),
            Constraint::Length(13),
            Constraint::Length(12),
            Constraint::Length(7),
            Constraint::Length(9),
            Constraint::Fill(3),
        ],
    )
    .header(
        Row::new([
            "Name",
            "Visibility",
            "Language",
            "Stars",
            "Updated",
            "Description",
        ])
        .bold()
        .underlined(),
    );
    frame.render_stateful_widget(styled_table(table, block), area, &mut app.repos.table);
}

fn draw_repo_detail(frame: &mut Frame, area: Rect, repo: Option<&Repository>) {
    let block = list_block(" Details ".to_owned());
    let Some(repo) = repo else {
        frame.render_widget(block, area);
        return;
    };
    let mut lines = vec![
        Line::from(repo.name_with_owner.as_str()).bold(),
        Line::default(),
    ];
    if repo.description.is_empty() {
        lines.push(Line::from("No description.").dark_gray().italic());
    } else {
        lines.push(Line::from(repo.description.as_str()));
    }
    lines.push(Line::default());
    let mut facts = vec![repo.visibility.to_lowercase()];
    if repo.is_fork {
        facts.push("fork".to_owned());
    }
    if !repo.language().is_empty() {
        facts.push(repo.language().to_owned());
    }
    facts.push(format!("★ {}", repo.stargazer_count));
    lines.push(Line::from(facts.join(" · ")).dark_gray());
    lines.push(Line::from(format!("Updated: {}", repo.updated_at)).dark_gray());
    lines.push(Line::from(repo.url.as_str()).dark_gray().underlined());
    lines.push(Line::default());
    lines.push(
        Line::from(format!(
            "Clone with c, or: gh repo clone {}",
            repo.name_with_owner
        ))
        .dark_gray(),
    );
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
        None if app.loading() => Line::from(" Loading…").dark_gray(),
        None => Line::default(),
    };
    frame.render_widget(line, area);
}

fn draw_help(frame: &mut Frame, section: Section) {
    let (title, section_keys) = match section {
        Section::PullRequests => (" Pull request keys ", PR_KEYS),
        Section::Issues => (" Issue keys ", ISSUE_KEYS),
        Section::Actions => (" Actions keys ", RUN_KEYS),
        Section::Releases => (" Release keys ", RELEASE_KEYS),
        Section::Repos => (" Repository keys ", REPO_KEYS),
    };
    draw_key_help(frame, title, section_keys, COMMON_KEYS);
}

fn draw_key_help(
    frame: &mut Frame,
    title: &str,
    keys: &[(&str, &'static str)],
    common: &[(&str, &'static str)],
) {
    let mut lines: Vec<Line> = keys.iter().map(key_line).collect();
    if !common.is_empty() {
        lines.push(Line::default());
        lines.extend(common.iter().map(key_line));
    }
    lines.push(Line::default());
    lines.push(Line::from(" Press any key to close").dark_gray());

    let width = 62;
    let height = u16::try_from(lines.len())
        .unwrap_or(u16::MAX)
        .saturating_add(2);
    let [area] = Layout::horizontal([Constraint::Length(width)])
        .flex(Flex::Center)
        .areas(frame.area());
    let [area] = Layout::vertical([Constraint::Length(height)])
        .flex(Flex::Center)
        .areas(area);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines).block(list_block(title.to_owned())),
        area,
    );
}

fn key_line(&(key, description): &(&str, &'static str)) -> Line<'static> {
    Line::from(vec![
        format!(" {key:<16}").fg(ACCENT).bold(),
        Span::raw(description),
    ])
}
