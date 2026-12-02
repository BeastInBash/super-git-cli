//! Rendering. Reads [`App`] and draws it; never changes anything except the
//! tables' scroll offsets.

use ratatui::Frame;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Cell, Clear, Paragraph, Row, Table, Wrap};

use super::app::{App, JobsView, Overlay, ReleaseDetailsView, Section, StatusKind};
use super::browser::Browser;
use super::input::TextInput;
use super::run_pane::RunPane;
use super::search::{Focus, Kind, Search};
use super::viewer::{Content, Viewer};
use crate::gh::contents::EntryKind;
use crate::gh::issue::{Issue, IssueFilter};
use crate::gh::pr::{PrFilter, PullRequest};
use crate::gh::release::{Release, ReleaseKind, human_size};
use crate::gh::repo::{RepoFilter, Repository};
use crate::gh::run::{Job, RunFilter, RunState, WorkflowRun};
use crate::time;

mod panes;

/// The main color: borders, badge, banner, highlights (fixed RGB so
/// terminal themes don't recolor it).
const ACCENT: Color = Color::Rgb(255, 158, 100);

/// The banner's shadow edges: a darker orange.
const ACCENT_DIM: Color = Color::Rgb(160, 82, 38);

/// Success, and added files.
const SUCCESS: Color = Color::Rgb(158, 206, 106);
/// Modified (and renamed) files.
const MODIFIED: Color = Color::Rgb(122, 162, 247);
/// Failures, and deleted files.
const DELETED: Color = Color::Rgb(247, 118, 142);

/// The selected tab's background.
const TAB_ACTIVE: Color = ACCENT;
/// Text on the selected tab.
const TAB_ACTIVE_TEXT: Color = Color::Rgb(26, 27, 38);
/// The other tabs.
const TAB_IDLE: Color = Color::Rgb(154, 165, 206);
/// The logged-in account.
const ACCOUNT: Color = Color::Rgb(224, 175, 104);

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
    (":", "Run any gh command (output opens in the viewer)"),
    ("!", "Run any git command"),
    ("s", "Sync: commit, pull and push this folder"),
    (
        "@ (a)",
        "Switch GitHub account (a stages all in Local › Files)",
    ),
    ("?", "Help"),
    ("q / Esc", "Quit"),
];

const LOCAL_KEYS: &[(&str, &str)] = &[
    ("1-5, Tab / [ ]", "Status, Files, Branches, Commits, Stash"),
    ("Enter / v", "Show the preview full-screen"),
    ("J / K", "Scroll the preview"),
    (
        "f / p / P",
        "Fetch / pull / push (offers force or rebase if needed)",
    ),
    ("O", "Continue, abort or skip a merge or rebase"),
    ("Status: e", "Change the remote's address (or add origin)"),
    (
        "Files: Space / a",
        "Stage or unstage (resolve conflicts) / all",
    ),
    ("Files: c / A", "Commit / amend the last commit"),
    ("Files: d / D", "Discard the file / everything"),
    ("Files: S / i", "Stash everything / add to .gitignore"),
    ("Branches: Space", "Check out"),
    ("Branches: n / R", "New / rename"),
    ("Branches: d / D", "Delete / force delete"),
    (
        "Branches: m / b",
        "Merge into current / rebase current onto it",
    ),
    ("Branches: u", "Push and set upstream"),
    ("Branches: o", "Open a pull request from the branch"),
    ("Commits: Space / n", "Check out / new branch here"),
    (
        "Commits: t / X",
        "Revert / reset to here (soft, mixed, hard)",
    ),
    ("Commits: T / y", "Tag / copy the hash"),
    ("Stash: Space / o / d", "Apply / pop / drop"),
    ("I", "git init (outside a repository)"),
];

const PR_FORM_KEYS: &[(&str, &str)] = &[
    ("Tab / Shift-Tab", "Next / previous field"),
    ("Enter", "Pick the base branch (on Merge into)"),
    ("Space", "Draft on or off (on Draft)"),
    (
        "Ctrl-s / Alt-Enter",
        "Push the branch if needed, then create",
    ),
    ("Esc", "Cancel"),
];

const CHECKS_KEYS: &[(&str, &str)] = &[
    ("j / k", "Select a check"),
    ("Enter / l", "Open the Actions run"),
    ("o", "Open in browser"),
    ("r", "Refresh now (it refreshes itself while running)"),
    ("q / Esc", "Back"),
];

const PR_KEYS: &[(&str, &str)] = &[
    ("c", "Check out branch"),
    ("v", "View with comments"),
    ("o", "Open in browser"),
    ("d", "Diff (changed lines)"),
    ("R", "Review: approve / request changes / comment"),
    ("C", "Comment"),
    ("w", "Watch checks until they finish"),
    ("m", "Merge…"),
    ("n", "New pull request from your branch"),
];

const ISSUE_KEYS: &[(&str, &str)] = &[
    ("v", "View with comments"),
    ("c", "Comment"),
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
    ("l / Enter", "Open folder, or view file"),
    ("h / Backspace", "Up one folder"),
    ("d", "Download file into the current folder"),
    ("o", "Open on GitHub"),
    ("b", "Switch branch"),
    ("r", "Reload"),
    ("q / Esc", "Close the browser"),
];

const REPO_KEYS: &[(&str, &str)] = &[
    ("n", "New repository (README, empty, clone, or this folder)"),
    ("f", "Browse files and folders"),
    ("c", "Clone into the current folder"),
    ("v", "View README"),
    ("o", "Open in browser"),
];

const RUN_KEYS: &[(&str, &str)] = &[
    ("v / w", "Open the run: jobs and steps, live while running"),
    ("L", "Log (failed steps only, if it failed)"),
    ("e", "Rerun…"),
    ("x", "Cancel (while running)"),
    ("o", "Open in browser"),
];

const VIEWER_KEYS: &[(&str, &str)] = &[
    ("j / k", "Scroll a line"),
    ("Space / b", "Page down / up"),
    ("Ctrl-d / Ctrl-u", "Half a page down / up"),
    ("gg / G", "Top / bottom"),
    ("/", "Find (Enter to search, Esc to cancel)"),
    ("n / N", "Next / previous match"),
    ("w", "Wrap long lines on or off"),
    ("h / l", "Scroll sideways (when not wrapping)"),
    ("q / Esc", "Back"),
];

const RUN_PANE_KEYS: &[(&str, &str)] = &[
    ("j / k", "Select a job"),
    ("Enter / l", "That job's log (once it has finished)"),
    ("L", "The whole log (failed steps only, if it failed)"),
    ("e", "Rerun…"),
    ("x", "Cancel (while running)"),
    ("o", "Open in browser"),
    ("r", "Refresh now (it refreshes itself while running)"),
    ("q / Esc", "Back"),
];

const SEARCH_KEYS: &[(&str, &str)] = &[
    ("typing", "Search; results update when you pause"),
    ("Enter / ↓", "Go to the results"),
    ("/ or Esc", "Back to the search bar"),
    ("Tab / Shift-Tab", "Repositories → Issues & PRs → Code"),
    ("Ctrl-t", "This repository only, or all of GitHub"),
    (
        "Enter / v",
        "View: README, issue with comments, file at the match",
    ),
    ("f", "Browse files (repositories and code)"),
    ("c", "Clone (repositories)"),
    ("s", "Star (repositories)"),
    ("o", "Open in browser"),
    ("q", "Close search (Esc in the search bar too)"),
];

/// Keys listed in a help overlay: a title, the screen's keys, and keys
/// that work everywhere.
type Help = (&'static str, KeyList, KeyList);

/// `(key, description)` pairs.
type KeyList = &'static [(&'static str, &'static str)];

/// Draws the whole dashboard: the topmost screen (viewer, run pane, file
/// browser, search, or the sections), the status bar, and any help.
pub fn draw(frame: &mut Frame, app: &mut App) {
    app.width = frame.area().width;
    let banner_height = if shows_sections(app) && banner_fits(frame.area()) {
        BANNER_HEIGHT
    } else {
        0
    };
    let [banner, header, body, status, hints] = Layout::vertical([
        Constraint::Length(banner_height),
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    if banner_height > 0 {
        draw_banner(frame, banner);
    }

    let (title, keys, common): Help = if let Some(form) = app.pr_form.as_ref() {
        panes::draw_pr_form(frame, header, body, form);
        let hint = " Tab next field · Enter (Merge into) pick branch · Space (Draft) toggle · Ctrl-s create · Esc cancel";
        frame.render_widget(Line::from(hint).dark_gray(), hints);
        (" New pull request keys ", PR_FORM_KEYS, &[])
    } else if let Some(viewer) = app.viewer.as_mut() {
        draw_viewer(frame, [header, body, hints], viewer);
        (" Viewer keys ", VIEWER_KEYS, &[])
    } else if let Some(pane) = app.run_pane.as_mut() {
        draw_run_pane(frame, header, body, pane);
        let hint = " j/k job · Enter job log · L whole log · e rerun · x cancel · o browser · r refresh · ? help · q back";
        frame.render_widget(Line::from(hint).dark_gray(), hints);
        (" Run keys ", RUN_PANE_KEYS, &[])
    } else if let Some(pane) = app.checks.as_mut() {
        panes::draw_checks(frame, header, body, pane);
        let hint = " j/k check · Enter open run · o browser · r refresh · ? help · q back";
        frame.render_widget(Line::from(hint).dark_gray(), hints);
        (" Checks keys ", CHECKS_KEYS, &[])
    } else if let Some(browser) = app.browser.as_mut() {
        draw_browser_header(frame, header, browser);
        draw_browser(frame, body, browser);
        let hint = " j/k move · l open · h up · d download · o GitHub · b branch · r reload · ? help · q close";
        frame.render_widget(Line::from(hint).dark_gray(), hints);
        (" File browser keys ", BROWSER_KEYS, &[])
    } else if app.search.open {
        draw_search(frame, header, body, &mut app.search);
        frame.render_widget(Line::from(search_hint(&app.search)).dark_gray(), hints);
        (" Search keys ", SEARCH_KEYS, &[])
    } else {
        draw_sections(frame, [header, body, hints], app);
        let (title, keys) = section_keys(app.section);
        (title, keys, COMMON_KEYS)
    };
    draw_status(frame, status, app);
    if let Some(dialog) = &app.dialog {
        panes::draw_dialog(frame, dialog);
    }
    if app.overlay == Overlay::Help {
        draw_key_help(frame, title, keys, common);
    }
}

fn draw_sections(frame: &mut Frame, [header, body, hints]: [Rect; 3], app: &mut App) {
    draw_header(frame, header, app);
    if app.section == Section::Local {
        panes::draw_local(frame, body, app);
        frame.render_widget(Line::from(panes::local_hint(&app.local)).dark_gray(), hints);
        return;
    }
    let (list, detail) = if app.show_detail {
        let [list, detail] =
            Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)])
                .areas(body);
        (list, Some(detail))
    } else {
        (body, None)
    };
    match app.section {
        Section::Local => {}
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
    let hint = match app.section {
        Section::Local => "",
        Section::PullRequests => {
            " h/l section · j/k move · Enter details · v view · d diff · c checkout · R review · C comment · w checks · m merge · / search · ? help"
        }
        Section::Issues => {
            " h/l section · j/k move · Enter details · v view · c comment · x close · n new · o browser · Tab list · / search · s sync · ? help"
        }
        Section::Actions => {
            " h/l section · j/k move · Enter jobs · v open run · L log · e rerun · x cancel · o browser · Tab list · / search · ? help"
        }
        Section::Releases => {
            " h/l section · j/k move · Enter notes & files · v view · d download · n new · x delete · o browser · / search · s sync · ? help"
        }
        Section::Repos => {
            " h/l section · j/k move · Enter details · n new repo · f files · c clone · v readme · o browser · Tab list · / search · ? help"
        }
    };
    frame.render_widget(Line::from(hint).dark_gray(), hints);
}

/// The `super-git` banner in block letters, drawn above the tabs.
const BANNER: [&str; 6] = [
    "███████╗██╗   ██╗██████╗ ███████╗██████╗        ██████╗ ██╗████████╗",
    "██╔════╝██║   ██║██╔══██╗██╔════╝██╔══██╗      ██╔════╝ ██║╚══██╔══╝",
    "███████╗██║   ██║██████╔╝█████╗  ██████╔╝█████╗██║  ███╗██║   ██║   ",
    "╚════██║██║   ██║██╔═══╝ ██╔══╝  ██╔══██╗╚════╝██║   ██║██║   ██║   ",
    "███████║╚██████╔╝██║     ███████╗██║  ██║      ╚██████╔╝██║   ██║   ",
    "╚══════╝ ╚═════╝ ╚═╝     ╚══════╝╚═╝  ╚═╝       ╚═════╝ ╚═╝   ╚═╝   ",
];

/// Rows the banner takes: its lines plus a blank line below.
const BANNER_HEIGHT: u16 = 7;

/// Whether the dashboard's sections (not an overlaying screen) are shown.
fn shows_sections(app: &App) -> bool {
    app.viewer.is_none()
        && app.pr_form.is_none()
        && app.run_pane.is_none()
        && app.checks.is_none()
        && app.browser.is_none()
        && !app.search.open
}

/// Whether the terminal has room for the banner and a useful list below it.
fn banner_fits(area: Rect) -> bool {
    let width = BANNER[0].chars().count();
    usize::from(area.width) >= width + 4 && area.height >= 30
}

/// Draws [`BANNER`] centered: the letters in the accent color, their
/// shadow (the box-drawing edges) dimmer.
fn draw_banner(frame: &mut Frame, area: Rect) {
    let lines: Vec<Line> = BANNER
        .iter()
        .map(|row| {
            let mut spans: Vec<Span> = Vec::new();
            let mut run = String::new();
            let mut solid = None;
            for c in row.chars() {
                let is_solid = c == '█';
                if solid.is_some_and(|s| s != is_solid) {
                    spans.push(banner_span(std::mem::take(&mut run), solid == Some(true)));
                }
                solid = Some(is_solid);
                run.push(c);
            }
            spans.push(banner_span(run, solid == Some(true)));
            Line::from(spans).centered()
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), area);
}

fn banner_span(text: String, solid: bool) -> Span<'static> {
    if solid {
        Span::raw(text).fg(ACCENT).bold()
    } else {
        Span::raw(text).fg(ACCENT_DIM)
    }
}

fn draw_header(frame: &mut Frame, area: Rect, app: &App) {
    let mut spans = if area.y == 0 {
        vec![
            " super-git ".bold().fg(TAB_ACTIVE_TEXT).bg(ACCENT),
            Span::raw(" "),
        ]
    } else {
        // The banner above already says it.
        vec![Span::raw(" ")]
    };
    spans.extend([
        Span::raw(app.repo.as_deref().unwrap_or("…")).bold(),
        Span::raw(" as ").dark_gray(),
        Span::raw(app.account.as_deref().unwrap_or("…"))
            .fg(ACCOUNT)
            .bold(),
        Span::raw("  "),
    ]);
    for section in Section::ALL {
        let label = format!(" {} ", section.label());
        spans.push(if section == app.section {
            label.bold().fg(TAB_ACTIVE_TEXT).bg(TAB_ACTIVE)
        } else {
            label.fg(TAB_IDLE)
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
        Section::Local | Section::Releases => Vec::new(),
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
        RunState::Success => SUCCESS,
        RunState::Failure => DELETED,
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

/// How long something took, or has been going: `1m 20s`.
fn elapsed(started: &str, completed: &str) -> String {
    match (time::parse_utc(started), time::parse_utc(completed)) {
        (Some(start), Some(end)) => time::duration(end - start),
        (Some(start), None) => time::duration(time::now() - start),
        _ => String::new(),
    }
}

/// A job line, followed by its failed or running steps.
fn job_lines(job: &Job) -> Vec<Line<'_>> {
    let state = job.state();
    let elapsed = elapsed(&job.started_at, &job.completed_at);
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
        app_badge(),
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

fn app_badge() -> Span<'static> {
    " super-git ".bold().fg(TAB_ACTIVE_TEXT).bg(ACCENT)
}

/// A one-line input with its cursor placed, or `placeholder` while empty.
fn draw_input(
    frame: &mut Frame,
    area: Rect,
    prefix: &str,
    input: &TextInput,
    placeholder: &str,
    focused: bool,
) {
    let prefix_width = Span::raw(prefix).width();
    let room = usize::from(area.width)
        .saturating_sub(prefix_width + 1)
        .max(1);
    // Scroll sideways so the cursor stays in view.
    let chars: Vec<char> = input.text().chars().collect();
    let cursor = input.cursor().min(chars.len());
    let mut start = 0;
    while Span::raw(chars[start..cursor].iter().collect::<String>()).width() > room {
        start += 1;
    }
    let visible: String = chars[start..].iter().collect();
    let line = if input.text().is_empty() {
        Line::from(vec![
            Span::raw(prefix.to_owned()).fg(ACCENT),
            Span::raw(placeholder.to_owned()).dark_gray(),
        ])
    } else {
        Line::from(vec![
            Span::raw(prefix.to_owned()).fg(ACCENT),
            Span::raw(visible),
        ])
    };
    frame.render_widget(line, area);
    if focused {
        let before: String = chars[start..cursor].iter().collect();
        let x = prefix_width + Span::raw(before).width();
        let x = area
            .x
            .saturating_add(u16::try_from(x).unwrap_or(u16::MAX))
            .min(area.right().saturating_sub(1));
        frame.set_cursor_position((x, area.y));
    }
}

fn draw_viewer(frame: &mut Frame, [header, body, hints]: [Rect; 3], viewer: &mut Viewer) {
    frame.render_widget(
        Line::from(vec![
            app_badge(),
            Span::raw(" "),
            Span::raw(viewer.title.clone()).bold(),
        ]),
        header,
    );
    let block = list_block(format!(" {} ", viewer.title));
    let inner = block.inner(body);
    viewer.page = usize::from(inner.height).max(1);
    viewer.width = usize::from(inner.width).max(1);
    viewer.top = viewer.top.min(viewer.max_top());
    let paragraph = match &viewer.content {
        Content::Loading => Paragraph::new("Loading…".dark_gray()),
        Content::Failed(err) => {
            Paragraph::new(Text::from(err.as_str()).red()).wrap(Wrap { trim: false })
        }
        Content::Ready(lines) => {
            let end = (viewer.top + viewer.page).min(lines.len());
            let shown: Vec<Line> = lines[viewer.top..end]
                .iter()
                .enumerate()
                .map(|(i, line)| {
                    if viewer.mark == Some(viewer.top + i) {
                        let mut line = line.clone();
                        for span in &mut line.spans {
                            span.style = span.style.bg(Color::Indexed(238));
                        }
                        line.spans.insert(0, Span::raw("").bg(Color::Indexed(238)));
                        line.style = line.style.bg(Color::Indexed(238));
                        line
                    } else {
                        line.clone()
                    }
                })
                .collect();
            let position = format!(" {}-{} of {} ", viewer.top + 1, end, lines.len());
            let paragraph = Paragraph::new(shown);
            let paragraph = if viewer.wrap {
                paragraph.wrap(Wrap { trim: false })
            } else {
                paragraph.scroll((0, u16::try_from(viewer.left).unwrap_or(u16::MAX)))
            };
            frame.render_widget(
                paragraph
                    .block(block.title_bottom(Line::from(position).right_aligned().dark_gray())),
                body,
            );
            draw_viewer_hints(frame, hints, viewer);
            return;
        }
    };
    frame.render_widget(paragraph.block(block), body);
    draw_viewer_hints(frame, hints, viewer);
}

fn draw_viewer_hints(frame: &mut Frame, area: Rect, viewer: &Viewer) {
    if let Some(find) = &viewer.find {
        draw_input(
            frame,
            area,
            " Find: ",
            find,
            "type, then Enter (Esc cancels)",
            true,
        );
        return;
    }
    let wrap = if viewer.wrap {
        "w no-wrap"
    } else {
        "w wrap · h/l sideways"
    };
    let hint = format!(
        " j/k scroll · Space/b page · gg/G top/bottom · / find · n/N next/prev · {wrap} · ? help · q back"
    );
    frame.render_widget(Line::from(hint).dark_gray(), area);
}

fn draw_run_pane(frame: &mut Frame, header: Rect, body: Rect, pane: &mut RunPane) {
    let mut title = vec![app_badge(), Span::raw(" ")];
    let Some(details) = pane.details.as_ref() else {
        title.push(Span::raw(format!("Run {}", pane.run_id)).bold());
        frame.render_widget(Line::from(title), header);
        let text = pane.error.as_deref().map_or_else(
            || Line::from("Loading run…").dark_gray(),
            |err| Line::from(err.to_owned()).red(),
        );
        frame.render_widget(
            Paragraph::new(text).block(list_block(" Run ".to_owned())),
            body,
        );
        return;
    };
    let run = &details.run;
    let state = run.state();
    title.push(Span::raw(format!("{} #{}", run.workflow_name, run.number)).bold());
    title.push(Span::raw("  "));
    title.push(state_span(state));
    if state.is_active() {
        title.push(Span::raw("  · live").fg(Color::Yellow));
    }
    frame.render_widget(Line::from(title), header);

    let [summary, panes] =
        Layout::vertical([Constraint::Length(4), Constraint::Fill(1)]).areas(body);
    let attempt = if run.attempt > 1 {
        format!(" · attempt {}", run.attempt)
    } else {
        String::new()
    };
    let facts = format!(
        "on {} · {} · started {}{attempt}",
        run.head_branch,
        run.event,
        time::ago(&run.created_at, time::now())
    );
    let mut lines = vec![
        Line::from(run.display_title.as_str()).bold(),
        Line::from(facts).dark_gray(),
    ];
    if let Some(err) = &pane.error {
        lines.push(Line::from(format!("Refresh failed: {err}")).red());
    } else {
        lines.push(Line::from(run.url.as_str()).dark_gray().underlined());
    }
    frame.render_widget(
        Paragraph::new(lines).block(Block::new().padding(ratatui::widgets::Padding::horizontal(1))),
        summary,
    );

    let [jobs_area, steps_area] =
        Layout::horizontal([Constraint::Percentage(45), Constraint::Percentage(55)]).areas(panes);
    let jobs = &details.jobs;
    let block = list_block(format!(" Jobs ({}) ", jobs.len()));
    if jobs.is_empty() {
        frame.render_widget(
            Paragraph::new("No jobs yet.".dark_gray()).block(block),
            jobs_area,
        );
    } else {
        let rows = jobs.iter().map(|job| {
            Row::new([
                Cell::from(state_span(job.state())),
                Cell::from(job.name.as_str()),
                Cell::from(elapsed(&job.started_at, &job.completed_at)).dark_gray(),
            ])
        });
        let table = Table::new(
            rows,
            [
                Constraint::Length(11),
                Constraint::Fill(1),
                Constraint::Length(8),
            ],
        );
        frame.render_stateful_widget(styled_table(table, block), jobs_area, &mut pane.jobs);
    }

    draw_steps(
        frame,
        steps_area,
        jobs.get(pane.jobs.selected().unwrap_or(0)),
    );
}

/// Every step of `job`, with its state and how long it took.
fn draw_steps(frame: &mut Frame, area: Rect, job: Option<&Job>) {
    let block = list_block(job.map_or_else(|| " Steps ".to_owned(), |j| format!(" {} ", j.name)));
    let lines: Vec<Line> = match job {
        None => Vec::new(),
        Some(job) if job.steps.is_empty() => vec![Line::from("No steps yet.").dark_gray()],
        Some(job) => job
            .steps
            .iter()
            .map(|step| {
                let state = step.state();
                let name = Span::raw(step.name.as_str());
                let name = if state == RunState::InProgress {
                    name.bold().fg(Color::Yellow)
                } else {
                    name
                };
                Line::from(vec![
                    Span::raw(format!("{} ", state.symbol())).fg(state_color(state)),
                    name,
                    Span::raw(format!(
                        "  {}",
                        elapsed(&step.started_at, &step.completed_at)
                    ))
                    .dark_gray(),
                ])
            })
            .collect(),
    };
    frame.render_widget(Paragraph::new(lines).block(block), area);
}

fn draw_search(frame: &mut Frame, header: Rect, body: Rect, search: &mut Search) {
    let mut spans = vec![
        app_badge(),
        Span::raw(" Search GitHub ").bold(),
        Span::raw(" "),
    ];
    for kind in Kind::ALL {
        let label = format!(" {} ", kind.label());
        spans.push(if kind == search.kind {
            label.bold().fg(Color::Black).bg(ACCENT)
        } else {
            label.fg(ACCENT)
        });
    }
    if search.kind != Kind::Repos {
        spans.push(Span::raw("   "));
        match (search.scope(), search.here.as_deref()) {
            (Some(repo), _) => {
                spans.push(Span::raw(format!("in {repo}")).magenta());
                spans.push(Span::raw("  (Ctrl-t: all of GitHub)").dark_gray());
            }
            (None, Some(_)) => {
                spans.push(Span::raw("in all of GitHub").magenta());
                spans.push(Span::raw("  (Ctrl-t: this repository)").dark_gray());
            }
            (None, None) => spans.push(Span::raw("in all of GitHub").magenta()),
        }
    }
    frame.render_widget(Line::from(spans), header);

    let [bar, results] = Layout::vertical([Constraint::Length(3), Constraint::Fill(1)]).areas(body);
    let focused = search.focus == Focus::Input;
    let border = if focused { ACCENT } else { Color::DarkGray };
    let block = Block::bordered()
        .title(" Search ")
        .border_style(Style::new().fg(border));
    let inner = block.inner(bar);
    frame.render_widget(block, bar);
    draw_input(
        frame,
        inner,
        "› ",
        &search.input,
        search.kind.placeholder(),
        focused,
    );

    let count = search.result_count();
    let block = list_block(format!(" {} ({count}) ", search.kind.label()));
    if count == 0 {
        let line = if let Some(err) = &search.error {
            Line::from(err.as_str()).red()
        } else if search.loading() {
            Line::from("Searching…").dark_gray()
        } else if search.input.text().trim().chars().count() < 2 {
            Line::from("Type to search; results appear when you pause.").dark_gray()
        } else {
            Line::from("No results.").dark_gray()
        };
        frame.render_widget(
            Paragraph::new(line).wrap(Wrap { trim: false }).block(block),
            results,
        );
        return;
    }
    let block = if search.loading() {
        block.title_bottom(Line::from(" searching… ").right_aligned().dark_gray())
    } else {
        block
    };
    draw_search_results(frame, results, block, search);
}

fn draw_search_results(frame: &mut Frame, results: Rect, block: Block<'_>, search: &mut Search) {
    let now = time::now();
    match search.kind {
        Kind::Repos => {
            let rows = search.repos.items.iter().map(|hit| {
                Row::new([
                    Cell::from(hit.full_name.as_str()).fg(ACCENT),
                    Cell::from(format!("★ {}", hit.stargazers_count)).yellow(),
                    Cell::from(hit.language.as_str()).magenta(),
                    Cell::from(hit.description.as_str()),
                ])
            });
            let table = Table::new(
                rows,
                [
                    Constraint::Fill(2),
                    Constraint::Length(9),
                    Constraint::Length(12),
                    Constraint::Fill(3),
                ],
            );
            frame.render_stateful_widget(
                styled_table(table, block),
                results,
                &mut search.repos.table,
            );
        }
        Kind::Issues => {
            let rows = search.issues.items.iter().map(|hit| {
                let number = Cell::from(format!("#{}", hit.number));
                let number = if hit.state == "open" {
                    number.fg(Color::Green)
                } else {
                    number.dark_gray()
                };
                let kind = if hit.is_pull_request {
                    Cell::from("PR").magenta()
                } else {
                    Cell::from("issue").dark_gray()
                };
                let comments = if hit.comments_count > 0 {
                    format!("💬 {}", hit.comments_count)
                } else {
                    String::new()
                };
                Row::new([
                    number,
                    kind,
                    Cell::from(hit.title.as_str()),
                    Cell::from(hit.repository.name_with_owner.as_str()).fg(ACCENT),
                    Cell::from(comments).dark_gray(),
                    Cell::from(time::ago(&hit.updated_at, now)).dark_gray(),
                ])
            });
            let table = Table::new(
                rows,
                [
                    Constraint::Length(7),
                    Constraint::Length(5),
                    Constraint::Fill(3),
                    Constraint::Fill(1),
                    Constraint::Length(6),
                    Constraint::Length(9),
                ],
            );
            frame.render_stateful_widget(
                styled_table(table, block),
                results,
                &mut search.issues.table,
            );
        }
        Kind::Code => {
            let rows = search.code.items.iter().map(|hit| {
                Row::new([
                    Cell::from(hit.repository.name_with_owner.as_str()).fg(ACCENT),
                    Cell::from(hit.path.as_str()),
                    Cell::from(hit.first_line().unwrap_or_default().to_owned()).dark_gray(),
                ])
            });
            let table = Table::new(
                rows,
                [
                    Constraint::Fill(1),
                    Constraint::Fill(2),
                    Constraint::Fill(2),
                ],
            );
            frame.render_stateful_widget(
                styled_table(table, block),
                results,
                &mut search.code.table,
            );
        }
    }
}

fn search_hint(search: &Search) -> &'static str {
    match (search.focus, search.kind) {
        (Focus::Input, _) => {
            " type to search · Enter/↓ results · Tab repos/issues/code · Ctrl-t this repo or all · Esc close"
        }
        (Focus::Results, Kind::Repos) => {
            " j/k move · Enter README · f files · c clone · s star · o browser · / edit search · Tab kind · ? help · q close"
        }
        (Focus::Results, Kind::Issues) => {
            " j/k move · Enter view · o browser · / edit search · Tab kind · Ctrl-t scope · ? help · q close"
        }
        (Focus::Results, Kind::Code) => {
            " j/k move · Enter view file · f folder · o GitHub · / edit search · Tab kind · Ctrl-t scope · ? help · q close"
        }
    }
}

fn draw_status(frame: &mut Frame, area: Rect, app: &App) {
    let line = match &app.status {
        Some(status) => {
            let color = match status.kind {
                StatusKind::Info => Color::Gray,
                StatusKind::Success => SUCCESS,
                StatusKind::Error => DELETED,
            };
            Line::from(format!(" {}", status.text)).fg(color)
        }
        None if app.loading() => Line::from(" Loading…").dark_gray(),
        None => Line::default(),
    };
    frame.render_widget(line, area);
}

fn section_keys(section: Section) -> (&'static str, KeyList) {
    match section {
        Section::Local => (" Local repository keys ", LOCAL_KEYS),
        Section::PullRequests => (" Pull request keys ", PR_KEYS),
        Section::Issues => (" Issue keys ", ISSUE_KEYS),
        Section::Actions => (" Actions keys ", RUN_KEYS),
        Section::Releases => (" Release keys ", RELEASE_KEYS),
        Section::Repos => (" Repository keys ", REPO_KEYS),
    }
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
