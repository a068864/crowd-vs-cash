use std::ffi::OsStr;
use std::io::IsTerminal;

use anstyle::{AnsiColor, Color, Effects, Style};
use unicode_width::UnicodeWidthChar;

pub const DEFAULT_MAX_WIDTH: usize = 116;

/// Lower layout bound for narrow terminals: KV/wrapped output honors it, while
/// fixed-width tables may still exceed it (they keep their column geometry).
pub const MIN_WIDTH: usize = 40;

fn detect_max_width() -> usize {
    terminal_size::terminal_size().map_or(DEFAULT_MAX_WIDTH, |(cols, _)| {
        (cols.0 as usize).clamp(MIN_WIDTH, DEFAULT_MAX_WIDTH)
    })
}

/// Shared terminal styling and ANSI-safe layout configuration.
///
/// Strictly constrained to standard 16-color ANSI SGR codes (`anstyle::AnsiColor`,
/// codes 30–37 / 90–97 plus bold/reset) so output adapts cleanly to user themes
/// without 256-color (`38;5;`) or 24-bit RGB (`38;2;`) escapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    color: bool,
    max_width: usize,
    tty: bool,
}

impl Theme {
    /// Detect terminal color support and width from stdout TTY status, `NO_COLOR`, and terminal size.
    #[must_use]
    pub fn detect() -> Self {
        let is_tty = std::io::stdout().is_terminal();
        let no_color = std::env::var_os("NO_COLOR");
        Self {
            color: should_enable_color(is_tty, no_color.as_deref()),
            max_width: detect_max_width(),
            tty: is_tty,
        }
    }

    /// Plain unstyled theme for tests, pipes, and `NO_COLOR`.
    #[must_use]
    pub const fn plain() -> Self {
        Self {
            color: false,
            max_width: DEFAULT_MAX_WIDTH,
            tty: false,
        }
    }

    /// Force ANSI color output (primarily for unit tests).
    #[must_use]
    pub const fn colored() -> Self {
        Self {
            color: true,
            max_width: DEFAULT_MAX_WIDTH,
            tty: false,
        }
    }

    #[must_use]
    pub const fn is_colored(&self) -> bool {
        self.color
    }

    #[must_use]
    pub const fn max_width(&self) -> usize {
        self.max_width
    }

    /// True when stdout is an interactive terminal; decorative spacing
    /// (e.g. the macro dashboard's leading blank line) is TTY-only.
    #[must_use]
    pub const fn is_tty(&self) -> bool {
        self.tty
    }

    #[must_use]
    pub fn with_max_width(self, width: usize) -> Self {
        Self {
            max_width: width.clamp(MIN_WIDTH, DEFAULT_MAX_WIDTH),
            ..self
        }
    }

    fn apply(&self, fg: Option<AnsiColor>, effects: Effects, text: &str) -> String {
        if !self.color || text.is_empty() {
            return text.to_string();
        }
        // Type-enforced 16-color ANSI constraint: only `AnsiColor` (never 256-color or RGB).
        let style = Style::new().fg_color(fg.map(Color::Ansi)).effects(effects);
        format!("{style}{text}{style:#}")
    }

    /// Bold cyan for section titles and command banners.
    #[must_use]
    pub fn header(&self, text: &str) -> String {
        self.apply(Some(AnsiColor::Cyan), Effects::BOLD, text)
    }

    /// Bold default foreground for ticker symbols, market titles, and primary identifiers.
    #[must_use]
    pub fn symbol(&self, text: &str) -> String {
        self.apply(None, Effects::BOLD, text)
    }

    /// Dim gray for `$0`, `Not reported`, `—`, dividers, timestamps/metadata, and neutral percentiles.
    #[must_use]
    pub fn muted(&self, text: &str) -> String {
        self.apply(Some(AnsiColor::BrightBlack), Effects::new(), text)
    }

    /// Green for bullish/contrarian signals, bottom-20% valuation multiples, and success states.
    #[must_use]
    pub fn positive(&self, text: &str) -> String {
        self.apply(Some(AnsiColor::Green), Effects::new(), text)
    }

    /// Yellow for crowding, caution, or `CHECK SOURCE` states.
    #[must_use]
    pub fn warning(&self, text: &str) -> String {
        self.apply(Some(AnsiColor::Yellow), Effects::new(), text)
    }

    /// Red for heavy insider selling, top-10% short volume, top-20% expensive multiples, or errors.
    #[must_use]
    pub fn danger(&self, text: &str) -> String {
        self.apply(Some(AnsiColor::Red), Effects::new(), text)
    }

    /// Identity styling helper (for unstyled values passed into `pad_left`/`pad_right`).
    #[must_use]
    pub fn plain_text(&self, text: &str) -> String {
        text.to_string()
    }

    /// Indented second-line detail row: `{indent}└─ {text}`.
    #[must_use]
    pub fn detail_line(&self, indent: usize, text: &str) -> String {
        let pad = " ".repeat(indent);
        let branch = self.muted("└─ ");
        format!("{pad}{branch}{text}")
    }

    /// Muted horizontal rule of `width` box-drawing characters (`─`), clamped
    /// to the theme width so narrow terminals never get overflowing rules.
    #[must_use]
    pub fn divider(&self, width: usize) -> String {
        self.muted(&"─".repeat(width.min(self.max_width)))
    }
}

/// Evaluate whether color should be enabled given TTY status and `NO_COLOR`.
/// `CLICOLOR_FORCE=1` or `FORCE_COLOR` forces color even for redirected output.
#[must_use]
pub fn should_enable_color(is_tty: bool, no_color: Option<&OsStr>) -> bool {
    color_decision(
        is_tty,
        no_color,
        std::env::var_os("CLICOLOR_FORCE").as_deref(),
        std::env::var_os("FORCE_COLOR").as_deref(),
        std::env::var_os("CLICOLOR").as_deref(),
        std::env::var_os("TERM").as_deref(),
    )
}

fn color_decision(
    is_tty: bool,
    no_color: Option<&OsStr>,
    clicolor_force: Option<&OsStr>,
    force_color: Option<&OsStr>,
    clicolor: Option<&OsStr>,
    term: Option<&OsStr>,
) -> bool {
    let forced = [clicolor_force, force_color]
        .into_iter()
        .flatten()
        .any(|v| !v.is_empty() && v != "0");
    let no_color_wins = no_color.is_some_and(|v| !v.is_empty());
    // CLICOLOR=1 never forces color on a piped stream: piped output must stay parseable (MCP JSON).
    let clicolor_off = clicolor.is_some_and(|v| v == "0");
    let dumb_term = term.is_some_and(|v| v.eq_ignore_ascii_case("dumb"));
    !no_color_wins && ((is_tty && !clicolor_off && !dumb_term) || forced)
}

/// Compute visible display width (in terminal display columns), ignoring ANSI CSI escape sequences.
#[must_use]
pub fn visible_width(s: &str) -> usize {
    let mut width = 0usize;
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
            continue;
        }
        width += ch.width().unwrap_or(0);
    }
    width
}

/// Right-align `raw` within `width` visible columns by padding spaces on the left,
/// computing padding from the plain display width before applying `style_fn`.
pub fn pad_left<F>(raw: &str, width: usize, style_fn: F) -> String
where
    F: FnOnce(&str) -> String,
{
    let vis = visible_width(raw);
    let pad = " ".repeat(width.saturating_sub(vis));
    let styled = style_fn(raw);
    format!("{pad}{styled}")
}

/// Left-align `raw` within `width` visible columns by padding spaces on the right,
/// computing padding from the plain display width before applying `style_fn`.
pub fn pad_right<F>(raw: &str, width: usize, style_fn: F) -> String
where
    F: FnOnce(&str) -> String,
{
    let vis = visible_width(raw);
    let pad = " ".repeat(width.saturating_sub(vis));
    let styled = style_fn(raw);
    format!("{styled}{pad}")
}

/// Wrap plain text at whitespace boundaries into lines fitting within `first_width` (line 0)
/// and `cont_width` (subsequent lines), preserving full text without truncation.
/// ANSI escape sequences are invisible, so they add nothing to the measured width.
#[must_use]
pub fn wrap_plain_text(text: &str, first_width: usize, cont_width: usize) -> Vec<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return vec![String::new()];
    }
    let first_max = first_width.max(1);
    let cont_max = cont_width.max(1);

    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut current_len = 0usize;

    for word in trimmed.split_whitespace() {
        let word_len = visible_width(word);
        let max_w = if lines.is_empty() {
            first_max
        } else {
            cont_max
        };
        if current.is_empty() {
            current.push_str(word);
            current_len = word_len;
        } else if current_len + 1 + word_len <= max_w {
            current.push(' ');
            current.push_str(word);
            current_len += 1 + word_len;
        } else {
            lines.push(current);
            current = word.to_string();
            current_len = word_len;
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }
    lines
}

/// Wrap pre-styled items joined by `sep` (e.g., `"; "` or `", "`) without breaking inside any item.
#[must_use]
pub fn wrap_styled_items(
    items: &[String],
    sep: &str,
    first_prefix: &str,
    cont_prefix: &str,
    max_width: usize,
) -> Vec<String> {
    if items.is_empty() {
        return Vec::new();
    }
    let sep_w = visible_width(sep);
    let trailing_sep = match sep.trim() {
        ";" | "," => sep.trim_end(),
        _ => "",
    };
    let trailing_w = visible_width(trailing_sep);
    let first_pw = visible_width(first_prefix);
    let cont_pw = visible_width(cont_prefix);

    let mut lines = Vec::new();
    let mut current = String::from(first_prefix);
    let mut current_w = first_pw;
    let mut on_line_count = 0usize;

    for (idx, item) in items.iter().enumerate() {
        let item_w = visible_width(item);
        let needed = if on_line_count == 0 {
            item_w
        } else {
            sep_w + item_w
        };
        let reserve = if idx + 1 < items.len() { trailing_w } else { 0 };
        if on_line_count > 0 && current_w + needed + reserve > max_width {
            if !trailing_sep.is_empty() {
                current.push_str(trailing_sep);
            }
            lines.push(current);
            current = String::from(cont_prefix);
            current.push_str(item);
            current_w = cont_pw + item_w;
            on_line_count = 1;
        } else {
            if on_line_count > 0 {
                current.push_str(sep);
                current_w += sep_w;
            }
            current.push_str(item);
            current_w += item_w;
            on_line_count += 1;
        }
    }
    if on_line_count > 0 {
        lines.push(current);
    }
    lines
}

/// Format an indented wrapped detail block starting with `{indent}└─ ` and continuing at `indent + 3`.
#[must_use]
pub fn format_wrapped_detail(theme: &Theme, indent: usize, text: &str, max_width: usize) -> String {
    let content_width = max_width.saturating_sub(indent + 3).max(20);
    let wrapped = wrap_plain_text(text, content_width, content_width);
    let cont_pad = " ".repeat(indent + 3);
    let mut out = String::new();
    for (idx, line) in wrapped.iter().enumerate() {
        if idx == 0 {
            out.push_str(&theme.detail_line(indent, line));
        } else {
            out.push('\n');
            out.push_str(&cont_pad);
            out.push_str(line);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_detection_respects_tty_and_no_color() {
        assert!(!color_decision(false, None, None, None, None, None));
        assert!(color_decision(true, None, None, None, None, None));
        assert!(color_decision(
            true,
            Some(OsStr::new("")),
            None,
            None,
            None,
            None
        ));
        assert!(!color_decision(
            true,
            Some(OsStr::new("1")),
            None,
            None,
            None,
            None
        ));
        assert!(!color_decision(
            true,
            Some(OsStr::new("true")),
            None,
            None,
            None,
            None
        ));
    }

    #[test]
    fn forced_color_is_explicit_and_no_color_still_wins() {
        assert!(color_decision(
            false,
            None,
            Some(OsStr::new("1")),
            None,
            None,
            None
        ));
        assert!(color_decision(
            false,
            None,
            None,
            Some(OsStr::new("1")),
            None,
            None
        ));
        assert!(color_decision(
            false,
            None,
            None,
            Some(OsStr::new("true")),
            None,
            None
        ));
        assert!(!color_decision(
            false,
            None,
            Some(OsStr::new("0")),
            None,
            None,
            None
        ));
        assert!(!color_decision(
            false,
            None,
            None,
            Some(OsStr::new("")),
            None,
            None
        ));
        assert!(!color_decision(
            false,
            Some(OsStr::new("1")),
            Some(OsStr::new("1")),
            Some(OsStr::new("1")),
            None,
            None,
        ));
    }

    #[test]
    fn color_detection_respects_clicolor_zero_and_dumb_term() {
        assert!(!color_decision(
            true,
            None,
            None,
            None,
            Some(OsStr::new("0")),
            None,
        ));
        assert!(!color_decision(
            true,
            None,
            None,
            None,
            None,
            Some(OsStr::new("dumb")),
        ));
        assert!(!color_decision(
            true,
            None,
            None,
            None,
            None,
            Some(OsStr::new("DUMB")),
        ));
        assert!(color_decision(
            true,
            None,
            None,
            None,
            Some(OsStr::new("1")),
            Some(OsStr::new("xterm-256color")),
        ));
        // CLICOLOR_FORCE overrides CLICOLOR=0 and TERM=dumb, but NO_COLOR still wins.
        assert!(color_decision(
            true,
            None,
            Some(OsStr::new("1")),
            None,
            Some(OsStr::new("0")),
            Some(OsStr::new("dumb")),
        ));
        assert!(!color_decision(
            true,
            Some(OsStr::new("1")),
            Some(OsStr::new("1")),
            None,
            Some(OsStr::new("0")),
            None,
        ));
    }

    #[test]
    fn max_width_accepts_narrow_terminals_and_divider_clamps() {
        assert_eq!(Theme::plain().with_max_width(40).max_width(), MIN_WIDTH);
        assert_eq!(Theme::plain().with_max_width(30).max_width(), MIN_WIDTH);
        assert_eq!(
            Theme::plain().with_max_width(400).max_width(),
            DEFAULT_MAX_WIDTH
        );
        assert_eq!(Theme::plain().divider(113).chars().count(), 113);
        assert_eq!(
            Theme::plain()
                .with_max_width(40)
                .divider(113)
                .chars()
                .count(),
            MIN_WIDTH
        );
    }

    #[test]
    fn plain_theme_emits_zero_ansi_escapes() {
        let t = Theme::plain();
        assert!(!t.is_colored());
        assert_eq!(t.header("HEADER"), "HEADER");
        assert_eq!(t.symbol("ORCL"), "ORCL");
        assert_eq!(t.muted("$0"), "$0");
        assert_eq!(t.positive("+5.0%"), "+5.0%");
        assert_eq!(t.warning("Check source"), "Check source");
        assert_eq!(t.danger("99th percentile"), "99th percentile");
        assert_eq!(t.detail_line(2, "detail"), "  └─ detail");
        assert_eq!(t.divider(5), "─────");
    }

    #[test]
    fn colored_theme_emits_ansi_and_resets() {
        let t = Theme::colored();
        assert!(t.is_colored());
        for s in [
            t.header("HEADER"),
            t.symbol("ORCL"),
            t.muted("$0"),
            t.positive("+5.0%"),
            t.warning("Warn"),
            t.danger("Danger"),
        ] {
            assert!(s.contains("\x1b["), "expected ANSI start in {s:?}");
            assert!(s.ends_with("\x1b[0m"), "expected ANSI reset in {s:?}");
        }
        assert_eq!(visible_width(&t.positive("$3.48M")), 6);
        assert_eq!(visible_width(&t.danger("94th percentile")), 15);
    }

    #[test]
    fn visible_width_counts_display_columns_not_scalars() {
        // CJK chars are double-width, zero-width joiners/variation selectors take no column,
        // and an ANSI-wrapped CJK string must measure the same as its plain text.
        assert_eq!(visible_width("中国"), 4);
        assert_eq!(visible_width("日本株"), 6);
        assert_eq!(visible_width("🚀"), 2);
        // shortcut: ZWJ / modifier emoji sequences still count per scalar (2 each); terminal
        // rendering of those varies anyway — upgrade only if real tables misalign on them.
        let t = Theme::colored();
        assert_eq!(visible_width(&t.symbol("中国")), 4);
        // Padding must align CJK cells with ASCII cells in the same column width.
        assert_eq!(visible_width(&pad_right("中国", 8, |s| t.symbol(s))), 8);
        assert_eq!(visible_width(&pad_right("ORCL", 8, |s| t.symbol(s))), 8);
        // Words wrap by display width: a 6-column CJK word cannot share a 4-column line.
        assert_eq!(wrap_plain_text("中国 日本", 4, 4).len(), 2);
    }

    #[test]
    fn ansi_safe_padding_aligns_styled_and_plain_identically() {
        let plain = Theme::plain();
        let color = Theme::colored();

        let p_left = pad_left("$3.48M", 13, |s| plain.positive(s));
        let c_left = pad_left("$3.48M", 13, |s| color.positive(s));
        assert_eq!(p_left, "       $3.48M");
        assert_eq!(visible_width(&p_left), 13);
        assert_eq!(visible_width(&c_left), 13);
        assert!(c_left.starts_with("       \x1b["));

        let p_right = pad_right("ORCL", 8, |s| plain.symbol(s));
        let c_right = pad_right("ORCL", 8, |s| color.symbol(s));
        assert_eq!(p_right, "ORCL    ");
        assert_eq!(visible_width(&p_right), 8);
        assert_eq!(visible_width(&c_right), 8);
        assert!(c_right.ends_with("    "));
    }

    #[test]
    fn wrap_plain_text_preserves_words_and_width() {
        let text = "Short-volume share in top 10% of 90-day history; Crowded analyst buy consensus; P/E in bottom 20% of 5-year history";
        let lines = wrap_plain_text(text, 60, 60);
        assert!(lines.len() >= 2);
        for line in &lines {
            assert!(line.chars().count() <= 60, "line too long: {line}");
        }
        assert_eq!(lines.join(" "), text);
    }

    #[test]
    fn enforces_16_color_ansi_constraint() {
        let t = Theme::colored();
        let samples = [
            t.header("HEADER"),
            t.symbol("ORCL"),
            t.muted("muted"),
            t.positive("+5.0%"),
            t.warning("Warn"),
            t.danger("Danger"),
            t.detail_line(2, "detail"),
            t.divider(10),
        ];

        for sample in &samples {
            assert!(
                !sample.contains("38;5;") && !sample.contains("48;5;"),
                "unexpected 256-color in {sample:?}"
            );
            assert!(
                !sample.contains("38;2;") && !sample.contains("48;2;"),
                "unexpected truecolor in {sample:?}"
            );

            let mut rest = sample.as_str();
            while let Some(idx) = rest.find("\x1b[") {
                let after = &rest[idx + 2..];
                let end = after.find('m').expect("expected SGR 'm' terminator");
                let params = &after[..end];
                for code_str in params.split(';').filter(|p| !p.is_empty()) {
                    let code: u16 = code_str.parse().expect("numeric SGR code");
                    let allowed =
                        matches!(code, 0 | 1 | 2 | 30..=37 | 40..=47 | 90..=97 | 100..=107);
                    assert!(allowed, "non-16-color SGR code {code} in {sample:?}");
                }
                rest = &after[end + 1..];
            }
        }
    }

    #[test]
    fn wrap_styled_items_never_splits_ansi_spans() {
        let t = Theme::colored();
        let items = vec![
            t.danger("Short-volume share in top 10% of 90-day history"),
            t.warning("Crowded analyst buy consensus"),
            t.positive("P/E in bottom 20% of 5-year history"),
            t.positive("Price/book in bottom 20% of 5-year history"),
        ];
        let lines = wrap_styled_items(&items, "; ", "  └─ ", "     ", 100);
        assert!(lines.len() >= 2);
        for line in &lines {
            assert!(
                visible_width(line) <= 100,
                "visible width exceeded: {}",
                visible_width(line)
            );
            assert_eq!(
                line.matches("\x1b[0m").count(),
                line.matches("\x1b[").count() / 2,
                "unbalanced ANSI reset in line: {line:?}"
            );
        }

        let pipe_items = vec![
            t.warning("FOMC 2026-12-09 (2d)"),
            t.warning("CPI 2026-12-10 (3d)"),
            "PCE 2026-12-23 (16d)".to_string(),
        ];
        let pipe_lines = wrap_styled_items(&pipe_items, "  |  ", "  ", "  ", 48);
        assert_eq!(pipe_lines.len(), 2);
        assert!(
            !pipe_lines[0].ends_with('|'),
            "dangling pipe: {:?}",
            pipe_lines[0]
        );
        for line in &pipe_lines {
            assert!(
                visible_width(line) <= 48,
                "pipe line overflow: {}",
                visible_width(line)
            );
        }
    }
}
