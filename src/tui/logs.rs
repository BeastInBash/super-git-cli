//! Makes GitHub Actions logs readable: drops timestamps, turns workflow
//! commands (`##[group]`, `##[error]`, …) into styling, and puts a heading
//! above each job and step of a whole-run log.

use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};

use super::ansi;

/// Formats a log from `gh run view --log` (`job<TAB>step<TAB>time text`)
/// or from the jobs API (`time text`).
pub fn format(raw: &str) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    let mut section: Option<(String, String)> = None;
    for raw_line in raw.lines() {
        let raw_line = raw_line.trim_start_matches('\u{feff}');
        let mut fields = raw_line.splitn(3, '\t');
        let text = match (fields.next(), fields.next(), fields.next()) {
            (Some(job), Some(step), Some(rest)) if strip_time(rest).is_some() => {
                let here = (job.to_owned(), step.to_owned());
                if section.as_ref() != Some(&here) {
                    if !lines.is_empty() {
                        lines.push(Line::default());
                    }
                    lines.push(Line::from(vec![
                        Span::raw("━━ ").fg(Color::Cyan),
                        Span::raw(here.0.clone()).fg(Color::Cyan).bold(),
                        Span::raw("  ›  ").dark_gray(),
                        Span::raw(here.1.clone()).bold(),
                    ]));
                    section = Some(here);
                }
                strip_time(rest).unwrap_or(rest)
            }
            _ => strip_time(raw_line).unwrap_or(raw_line),
        };
        if text.starts_with("##[endgroup]") {
            continue;
        }
        lines.push(command_line(text).unwrap_or_else(|| ansi::to_line(text)));
    }
    lines
}

/// Removes a leading `2026-12-02T09:00:05.1234567Z ` timestamp.
fn strip_time(text: &str) -> Option<&str> {
    let (time, rest) = text.split_once(' ').unwrap_or((text, ""));
    let bytes = time.as_bytes();
    let is_time = bytes.len() >= 20 && bytes[4] == b'-' && bytes[10] == b'T' && time.ends_with('Z');
    is_time.then_some(rest)
}

/// Styles a workflow-command line (`##[error]…`); `None` for other lines.
fn command_line(text: &str) -> Option<Line<'static>> {
    let styled = |prefix: &str, body: &str, style: Style| {
        let mut line = ansi::to_line(body);
        for span in &mut line.spans {
            span.style = style.patch(span.style);
        }
        line.spans.insert(0, Span::styled(prefix.to_owned(), style));
        Some(line)
    };
    if let Some(body) = text.strip_prefix("##[group]") {
        return styled("▾ ", body, Style::new().add_modifier(Modifier::BOLD));
    }
    if let Some(body) = text.strip_prefix("##[error]") {
        return styled("✗ ", body, Style::new().fg(Color::Red).bold());
    }
    if let Some(body) = text.strip_prefix("##[warning]") {
        return styled("! ", body, Style::new().fg(Color::Yellow));
    }
    if let Some(body) = text.strip_prefix("##[notice]") {
        return styled("i ", body, Style::new().fg(Color::Cyan));
    }
    if let Some(body) = text.strip_prefix("##[debug]") {
        return styled("", body, Style::new().fg(Color::DarkGray));
    }
    if let Some(body) = text.strip_prefix("[command]") {
        return styled("$ ", body, Style::new().fg(Color::DarkGray));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn plain(lines: &[Line<'_>]) -> Vec<String> {
        lines.iter().map(ansi::plain).collect()
    }

    #[test]
    fn job_logs_should_lose_their_timestamps() {
        let raw = "\u{feff}2026-12-02T09:00:05.1234567Z ##[group]Run cargo test\n\
                   2026-12-02T09:00:06.0000000Z running 3 tests\n\
                   2026-12-02T09:00:07.0000000Z ##[endgroup]\n\
                   2026-12-02T09:00:08.0000000Z ##[error]Process completed with exit code 101.\n";
        assert_eq!(
            plain(&format(raw)),
            [
                "▾ Run cargo test",
                "running 3 tests",
                "✗ Process completed with exit code 101."
            ]
        );
    }

    #[test]
    fn run_logs_should_get_a_heading_per_step() {
        let raw = "test\tSet up job\t2026-12-02T09:00:05.1Z one\n\
                   test\tSet up job\t2026-12-02T09:00:05.2Z two\n\
                   test\tcargo test\t2026-12-02T09:00:06.1Z three\n";
        assert_eq!(
            plain(&format(raw)),
            [
                "━━ test  ›  Set up job",
                "one",
                "two",
                "",
                "━━ test  ›  cargo test",
                "three"
            ]
        );
    }

    #[test]
    fn lines_without_a_timestamp_should_stay() {
        assert_eq!(plain(&format("plain text\n")), ["plain text"]);
    }
}
