use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io::IsTerminal;

use anstyle::{AnsiColor, Color, Effects, Style};
use unicode_width::UnicodeWidthChar;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Header,
    Symbol,
    Muted,
    Positive,
    Warning,
    Danger,
}

impl Tone {
    const fn style(self) -> Option<Style> {
        match self {
            Self::Plain => None,
            Self::Header => Some(
                Style::new()
                    .fg_color(Some(Color::Ansi(AnsiColor::Cyan)))
                    .effects(Effects::BOLD),
            ),
            Self::Symbol => Some(Style::new().effects(Effects::BOLD)),
            Self::Muted => Some(Style::new().fg_color(Some(Color::Ansi(AnsiColor::BrightBlack)))),
            Self::Positive => Some(Style::new().fg_color(Some(Color::Ansi(AnsiColor::Green)))),
            Self::Warning => Some(Style::new().fg_color(Some(Color::Ansi(AnsiColor::Yellow)))),
            Self::Danger => Some(Style::new().fg_color(Some(Color::Ansi(AnsiColor::Red)))),
        }
    }
}

pub const DEFAULT_MAX_WIDTH: usize = 116;

/// Lower layout bound for narrow terminals: KV/wrapped output honors it, while
/// fixed-width tables may still exceed it (they keep their column geometry).
pub const MIN_WIDTH: usize = 40;

fn detect_max_width() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .map_or(DEFAULT_MAX_WIDTH, |cols| {
            cols.clamp(MIN_WIDTH, DEFAULT_MAX_WIDTH)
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

    /// Paint `text` directly into `out` using zero intermediate allocations.
    pub fn write_painted(&self, out: &mut String, tone: Tone, text: &str) {
        if !self.color || text.is_empty() {
            out.push_str(text);
            return;
        }
        if let Some(style) = tone.style() {
            let _ = write!(out, "{style}{text}{style:#}");
        } else {
            out.push_str(text);
        }
    }

    #[must_use]
    pub fn paint(&self, tone: Tone, text: &str) -> String {
        if !self.color || text.is_empty() || matches!(tone, Tone::Plain) {
            return text.to_string();
        }
        let mut out = String::with_capacity(text.len() + 12);
        self.write_painted(&mut out, tone, text);
        out
    }

    /// Bold cyan for section titles and command banners.
    #[must_use]
    pub fn header(&self, text: &str) -> String {
        self.paint(Tone::Header, text)
    }

    /// Bold default foreground for ticker symbols, market titles, and primary identifiers.
    #[must_use]
    pub fn symbol(&self, text: &str) -> String {
        self.paint(Tone::Symbol, text)
    }

    /// Dim gray for `$0`, `Not reported`, `—`, dividers, timestamps/metadata, and neutral percentiles.
    #[must_use]
    pub fn muted(&self, text: &str) -> String {
        self.paint(Tone::Muted, text)
    }

    /// Green for bullish/contrarian signals, bottom-20% valuation multiples, and success states.
    #[must_use]
    pub fn positive(&self, text: &str) -> String {
        self.paint(Tone::Positive, text)
    }

    /// Yellow for crowding, caution, or `CHECK SOURCE` states.
    #[must_use]
    pub fn warning(&self, text: &str) -> String {
        self.paint(Tone::Warning, text)
    }

    /// Red for heavy insider selling, top-10% short volume, top-20% expensive multiples, or errors.
    #[must_use]
    pub fn danger(&self, text: &str) -> String {
        self.paint(Tone::Danger, text)
    }

    /// Indented second-line detail row: `{indent}└─ {text}`.
    #[must_use]
    pub fn detail_line(&self, indent: usize, text: &str) -> String {
        let mut out = String::with_capacity(indent + text.len() + 18);
        for _ in 0..indent {
            out.push(' ');
        }
        self.write_painted(&mut out, Tone::Muted, "└─ ");
        out.push_str(text);
        out
    }

    /// Muted horizontal rule of `width` box-drawing characters (`─`), clamped
    /// to the theme width so narrow terminals never get overflowing rules.
    #[must_use]
    pub fn divider(&self, width: usize) -> String {
        let count = width.min(self.max_width);
        let mut out = String::with_capacity(count * 3 + 12);
        let rule = "─".repeat(count);
        self.write_painted(&mut out, Tone::Muted, &rule);
        out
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

/// Decide whether ANSI styling should be enabled according to `no-color.org`
/// and `clicolors` precedence:
/// `NO_COLOR` (non-empty) > `CLICOLOR_FORCE` / `FORCE_COLOR` (non-empty and != `"0"`)
/// > interactive TTY & `!TERM=dumb` & `CLICOLOR != "0"`.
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

/// Appends `raw` padded to `width` visible display columns directly into `out`.
pub fn write_padded(
    out: &mut String,
    raw: &str,
    width: usize,
    right_align: bool,
    theme: &Theme,
    tone: Tone,
) {
    let pad = width.saturating_sub(visible_width(raw));
    if right_align {
        for _ in 0..pad {
            out.push(' ');
        }
        theme.write_painted(out, tone, raw);
    } else {
        theme.write_painted(out, tone, raw);
        for _ in 0..pad {
            out.push(' ');
        }
    }
}

/// Truncate `s` cleanly to at most `max_width` visible display columns, appending
/// `'…'` when shortened. Preserves full characters and ANSI CSI escape
/// sequences without splitting mid-scalar or mid-escape.
#[must_use]
pub fn truncate_display_width(s: &str, max_width: usize) -> String {
    if visible_width(s) <= max_width {
        return s.to_string();
    }
    if max_width == 0 {
        return String::new();
    }
    if max_width == 1 {
        return "…".to_string();
    }
    let budget = max_width - 1;
    let mut out = String::with_capacity(s.len().min(max_width * 4));
    let mut used = 0usize;
    let mut saw_ansi = false;
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' && chars.peek() == Some(&'[') {
            saw_ansi = true;
            out.push(ch);
            if let Some(bracket) = chars.next() {
                out.push(bracket);
            }
            for c in chars.by_ref() {
                out.push(c);
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
            continue;
        }
        let w = ch.width().unwrap_or(0);
        if used + w > budget {
            break;
        }
        out.push(ch);
        used += w;
    }
    out.push('…');
    if saw_ansi {
        out.push_str("\x1b[0m");
    }
    out
}

/// Split a single whitespace-free token that exceeds `first_max` / `cont_max`
/// into display-width-bounded pieces, preferring punctuation boundaries.
fn split_overlong_token(
    word: &str,
    first_max: usize,
    cont_max: usize,
    starts_first_line: bool,
) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    let mut chunk = String::new();
    let mut chunk_w = 0usize;
    let mut split_sep: Option<(usize, usize)> = None;
    let mut chars = word.chars().peekable();

    let current_limit = |out_len: usize| -> usize {
        if starts_first_line && out_len == 0 {
            first_max
        } else {
            cont_max
        }
    };

    while let Some(ch) = chars.next() {
        if ch == '\x1b' && chars.peek() == Some(&'[') {
            chunk.push(ch);
            if let Some(bracket) = chars.next() {
                chunk.push(bracket);
            }
            for c in chars.by_ref() {
                chunk.push(c);
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
            continue;
        }

        let w = ch.width().unwrap_or(0);
        let limit = current_limit(out.len());
        if chunk_w > 0 && chunk_w + w > limit {
            if let Some((byte_idx, sep_w)) = split_sep.filter(|(_, sw)| *sw * 2 >= limit) {
                let remainder = chunk.split_off(byte_idx);
                out.push((chunk, sep_w));
                chunk = remainder;
                chunk_w = visible_width(&chunk);
            } else {
                out.push((chunk, chunk_w));
                chunk = String::new();
                chunk_w = 0;
            }
            split_sep = None;
        }

        chunk.push(ch);
        chunk_w += w;
        if matches!(ch, ':' | '/' | '_' | '-' | ',' | '.') && chunk_w > 0 {
            split_sep = Some((chunk.len(), chunk_w));
        }
    }

    if !chunk.is_empty() {
        out.push((chunk, chunk_w));
    }
    out
}

/// Wrap plain text at whitespace boundaries into lines fitting within `first_width` (line 0)
/// and `cont_width` (subsequent lines), splitting overlong tokens cleanly so lines never
/// exceed the target width. ANSI escape sequences are invisible and kept intact.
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
        if !current.is_empty() && current_len + 1 + word_len <= max_w {
            current.push(' ');
            current.push_str(word);
            current_len += 1 + word_len;
        } else {
            if !current.is_empty() {
                lines.push(current);
                current = String::new();
                current_len = 0;
            }
            let active_max = if lines.is_empty() {
                first_max
            } else {
                cont_max
            };
            if word_len <= active_max {
                current = word.to_string();
                current_len = word_len;
            } else {
                let mut chunks = split_overlong_token(word, first_max, cont_max, lines.is_empty());
                if let Some((last, last_w)) = chunks.pop() {
                    for (piece, _) in chunks {
                        lines.push(piece);
                    }
                    current = last;
                    current_len = last_w;
                }
            }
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
        let mut cjk = String::new();
        write_padded(&mut cjk, "中国", 8, false, &t, Tone::Symbol);
        let mut ascii = String::new();
        write_padded(&mut ascii, "ORCL", 8, false, &t, Tone::Symbol);
        assert_eq!(visible_width(&cjk), 8);
        assert_eq!(visible_width(&ascii), 8);
        // Words wrap by display width: a 6-column CJK word cannot share a 4-column line.
        assert_eq!(wrap_plain_text("中国 日本", 4, 4).len(), 2);
    }

    #[test]
    fn ansi_safe_padding_aligns_styled_and_plain_identically() {
        let plain = Theme::plain();
        let color = Theme::colored();
        let pad_str = |raw, width, right, th: &Theme, tone| {
            let mut s = String::new();
            write_padded(&mut s, raw, width, right, th, tone);
            s
        };

        let p_left = pad_str("$3.48M", 13, true, &plain, Tone::Positive);
        let c_left = pad_str("$3.48M", 13, true, &color, Tone::Positive);
        assert_eq!(p_left, "       $3.48M");
        assert_eq!(visible_width(&p_left), 13);
        assert_eq!(visible_width(&c_left), 13);
        assert!(c_left.starts_with("       \x1b["));

        let p_right = pad_str("ORCL", 8, false, &plain, Tone::Symbol);
        let c_right = pad_str("ORCL", 8, false, &color, Tone::Symbol);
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

    #[test]
    fn truncate_and_overlong_token_wrap_respect_unicode_display_width() {
        assert_eq!(truncate_display_width("Apple Inc.", 20), "Apple Inc.");
        assert_eq!(truncate_display_width("Apple Inc.", 0), "");
        assert_eq!(truncate_display_width("Apple Inc.", 1), "…");
        assert_eq!(
            truncate_display_width("NVIDIA Corporation", 10),
            "NVIDIA Co…"
        );
        assert_eq!(truncate_display_width("日本株ETF信託", 7), "日本株…");
        assert_eq!(
            visible_width(&truncate_display_width("日本株ETF信託", 6)),
            5
        );

        let styled = Theme::colored().header("LONG_COMPANY_NAME_HEADER");
        let truncated_styled = truncate_display_width(&styled, 12);
        assert!(visible_width(&truncated_styled) <= 12);
        assert!(truncated_styled.ends_with("\x1b[0m"));

        let wrapped = wrap_plain_text(
            "prefix us-gaap:LongCommonStockSharesOutstandingIdentifier suffix",
            32,
            32,
        );
        assert!(wrapped.len() >= 3);
        for line in &wrapped {
            assert!(
                visible_width(line) <= 32,
                "overlong token leaked past 32 cols: {line:?}"
            );
        }
    }

    #[test]
    fn color_precedence_matrix_no_color_beats_force_beats_dumb_term() {
        let s = OsStr::new;
        let cases = [
            // (is_tty, no_color, clicolor_force, force_color, clicolor, term, expected)
            (
                false,
                None,
                None,
                None,
                None,
                Some(s("xterm-256color")),
                false,
            ),
            (
                true,
                None,
                None,
                None,
                None,
                Some(s("xterm-256color")),
                true,
            ),
            (true, None, None, None, None, Some(s("dumb")), false),
            (false, None, Some(s("1")), None, None, Some(s("dumb")), true),
            (
                true,
                None,
                Some(s("1")),
                None,
                Some(s("0")),
                Some(s("dumb")),
                true,
            ),
            (false, None, None, Some(s("1")), None, Some(s("dumb")), true),
            (true, None, Some(s("0")), None, None, Some(s("dumb")), false),
            (
                true,
                Some(s("1")),
                Some(s("1")),
                Some(s("1")),
                Some(s("1")),
                Some(s("xterm-256color")),
                false,
            ),
            (false, Some(s("0")), Some(s("1")), None, None, None, false),
        ];
        for (tty, no_c, force, force_c, cli_c, term, want) in cases {
            assert_eq!(
                color_decision(tty, no_c, force, force_c, cli_c, term),
                want,
                "tty={tty} no_color={no_c:?} force={force:?} force_color={force_c:?} clicolor={cli_c:?} term={term:?}"
            );
        }
    }
}
