//! Turns text with ANSI color codes (from `gh`, `bat` or a CI log) into
//! styled ratatui lines, so it can be shown inside the dashboard.

use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};

/// How many columns a tab advances to (the next multiple of this).
const TAB_WIDTH: usize = 4;

/// Parses `text` into lines, keeping SGR styling (colors, bold, …) and
/// dropping every other escape sequence (cursor moves, hyperlinks, …).
/// Trailing whitespace on each line is removed.
pub fn to_lines(text: &str) -> Vec<Line<'static>> {
    let mut parser = Parser::default();
    let mut lines: Vec<Line<'static>> = text.split('\n').map(|l| parser.line(l)).collect();
    // A final newline doesn't start another line.
    if text.ends_with('\n') {
        lines.pop();
    }
    lines
}

/// Parses a single line; styling starts from the default.
pub fn to_line(text: &str) -> Line<'static> {
    Parser::default().line(text)
}

/// The text of a line without its styling.
pub fn plain(line: &Line<'_>) -> String {
    line.spans.iter().map(|s| s.content.as_ref()).collect()
}

/// Styling state carried from one line to the next, as a terminal would.
#[derive(Debug, Default)]
struct Parser {
    style: Style,
}

impl Parser {
    fn line(&mut self, text: &str) -> Line<'static> {
        let mut spans: Vec<Span<'static>> = Vec::new();
        let mut current = String::new();
        let mut column = 0;
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\x1b' => {
                    let style = match chars.next() {
                        Some('[') => {
                            let mut params = String::new();
                            let mut last = None;
                            for c in chars.by_ref() {
                                if ('\x40'..='\x7e').contains(&c) {
                                    last = Some(c);
                                    break;
                                }
                                params.push(c);
                            }
                            (last == Some('m')).then(|| apply_sgr(self.style, &params))
                        }
                        Some(']') => {
                            // OSC (e.g. hyperlinks): ends with BEL or ESC \.
                            while let Some(c) = chars.next() {
                                if c == '\x07' {
                                    break;
                                }
                                if c == '\x1b' {
                                    chars.next();
                                    break;
                                }
                            }
                            None
                        }
                        _ => None,
                    };
                    if let Some(style) = style
                        && style != self.style
                    {
                        push(&mut spans, &mut current, self.style);
                        self.style = style;
                    }
                }
                '\t' => {
                    let spaces = TAB_WIDTH - column % TAB_WIDTH;
                    current.extend(std::iter::repeat_n(' ', spaces));
                    column += spaces;
                }
                '\r' => {}
                c if c.is_control() => {}
                c => {
                    current.push(c);
                    column += 1;
                }
            }
        }
        push(&mut spans, &mut current, self.style);
        trim_end(&mut spans);
        Line::from(spans)
    }
}

fn push(spans: &mut Vec<Span<'static>>, text: &mut String, style: Style) {
    if text.is_empty() {
        return;
    }
    let text = std::mem::take(text);
    match spans.last_mut() {
        Some(last) if last.style == style => last.content.to_mut().push_str(&text),
        _ => spans.push(Span::styled(text, style)),
    }
}

fn trim_end(spans: &mut Vec<Span<'static>>) {
    while let Some(last) = spans.last_mut() {
        let trimmed = last.content.trim_end();
        if trimmed.is_empty() {
            spans.pop();
        } else {
            let len = trimmed.len();
            last.content.to_mut().truncate(len);
            break;
        }
    }
}

/// Applies an SGR parameter list (`1;38;5;203`) to `style`.
fn apply_sgr(style: Style, params: &str) -> Style {
    let mut style = style;
    let codes: Vec<u16> = params
        .split([';', ':'])
        .map(|p| p.parse().unwrap_or(0))
        .collect();
    let mut i = 0;
    while i < codes.len() {
        let code = codes[i];
        match code {
            0 => style = Style::default(),
            1 => style = style.add_modifier(Modifier::BOLD),
            2 => style = style.add_modifier(Modifier::DIM),
            3 => style = style.add_modifier(Modifier::ITALIC),
            4 => style = style.add_modifier(Modifier::UNDERLINED),
            7 => style = style.add_modifier(Modifier::REVERSED),
            9 => style = style.add_modifier(Modifier::CROSSED_OUT),
            22 => style = style.remove_modifier(Modifier::BOLD | Modifier::DIM),
            23 => style = style.remove_modifier(Modifier::ITALIC),
            24 => style = style.remove_modifier(Modifier::UNDERLINED),
            27 => style = style.remove_modifier(Modifier::REVERSED),
            29 => style = style.remove_modifier(Modifier::CROSSED_OUT),
            30..=37 => style.fg = Some(basic(code - 30)),
            90..=97 => style.fg = Some(bright(code - 90)),
            39 => style.fg = None,
            40..=47 => style.bg = Some(basic(code - 40)),
            100..=107 => style.bg = Some(bright(code - 100)),
            49 => style.bg = None,
            38 | 48 => {
                let (color, used) = extended(&codes[i + 1..]);
                if let Some(color) = color {
                    if code == 38 {
                        style.fg = Some(color);
                    } else {
                        style.bg = Some(color);
                    }
                }
                i += used;
            }
            _ => {}
        }
        i += 1;
    }
    style
}

/// `5;n` (256 colors) or `2;r;g;b` (true color); returns the color and how
/// many parameters it used.
fn extended(rest: &[u16]) -> (Option<Color>, usize) {
    let byte = |i: usize| rest.get(i).and_then(|&v| u8::try_from(v).ok());
    match rest.first() {
        Some(5) => (byte(1).map(Color::Indexed), 2),
        Some(2) => match (byte(1), byte(2), byte(3)) {
            (Some(r), Some(g), Some(b)) => (Some(Color::Rgb(r, g, b)), 4),
            _ => (None, rest.len()),
        },
        _ => (None, 0),
    }
}

fn basic(n: u16) -> Color {
    match n {
        0 => Color::Black,
        1 => Color::Red,
        2 => Color::Green,
        3 => Color::Yellow,
        4 => Color::Blue,
        5 => Color::Magenta,
        6 => Color::Cyan,
        _ => Color::Gray,
    }
}

fn bright(n: u16) -> Color {
    match n {
        0 => Color::DarkGray,
        1 => Color::LightRed,
        2 => Color::LightGreen,
        3 => Color::LightYellow,
        4 => Color::LightBlue,
        5 => Color::LightMagenta,
        6 => Color::LightCyan,
        _ => Color::White,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn plain_text_should_pass_through() {
        assert_eq!(plain(&to_line("hello")), "hello");
    }

    #[test]
    fn color_codes_should_become_styles() {
        let line = to_line("a\x1b[31mred\x1b[0m b");
        assert_eq!(line.spans[1].content, "red");
        assert_eq!(line.spans[1].style.fg, Some(Color::Red));
        assert_eq!(line.spans[2].style, Style::default());
    }

    #[test]
    fn indexed_and_rgb_colors_should_parse() {
        let line = to_line("\x1b[38;5;203;48;2;1;2;3mx");
        assert_eq!(line.spans[0].style.fg, Some(Color::Indexed(203)));
        assert_eq!(line.spans[0].style.bg, Some(Color::Rgb(1, 2, 3)));
    }

    #[test]
    fn style_should_carry_to_the_next_line() {
        let lines = to_lines("\x1b[1mone\ntwo\x1b[0m\n");
        assert_eq!(lines.len(), 2);
        assert!(
            lines[1].spans[0]
                .style
                .add_modifier
                .contains(Modifier::BOLD)
        );
    }

    #[test]
    fn hyperlinks_and_trailing_spaces_should_be_dropped() {
        let text = "\x1b]8;;https://x.y\x1b\\link\x1b]8;;\x1b\\   \x1b[0m  ";
        assert_eq!(plain(&to_line(text)), "link");
    }

    #[test]
    fn tabs_should_expand_to_the_next_stop() {
        assert_eq!(plain(&to_line("ab\tc")), "ab  c");
    }
}
