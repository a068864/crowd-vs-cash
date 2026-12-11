//! `RobCo` / Pip-Boy style CRT terminal boot plate for root `cvc` and `cvc --help`.
//!
//! A static 68-column × 8-line phosphor-green hardware plate, shown ahead of the
//! clap help text. Styling reuses the shared [`Theme`] color decision (TTY
//! detection, `NO_COLOR`, `CLICOLOR_FORCE`) and the crate's strict 16-color ANSI
//! constraint; no new dependencies.

use std::ffi::OsStr;
use std::fmt::Write as _;
use std::io::IsTerminal as _;

use anstyle::{AnsiColor, Color, Effects, Style};

use crate::cli_style::{Theme, visible_width};

/// Visible display width of the plate, including both border columns.
pub const BANNER_WIDTH: usize = 68;

const CONTENT_WIDTH: usize = BANNER_WIDTH - 2;
const ART_WIDTH: usize = 26;
const TEXT_WIDTH: usize = CONTENT_WIDTH - ART_WIDTH - 3;

/// Block-letter "CVC" logo, at most [`ART_WIDTH`] display columns wide.
const ART_LINES: [&str; 6] = [
    "  ██████╗██╗   ██╗ ██████╗",
    " ██╔════╝██║   ██║██╔════╝",
    " ██║     ██║   ██║██║",
    " ██║     ╚██╗ ██╔╝██║",
    " ╚██████╗ ╚████╔╝ ╚██████╗",
    "  ╚═════╝  ╚═══╝   ╚═════╝",
];

/// Right-hand info column, padded into the [`TEXT_WIDTH`] display-column field.
/// The first row is stamped with the crate version at render time.
const TEXT_LINES: [&str; 6] = [
    concat!("CROWD VS. CASH // TERMLINK v", env!("CARGO_PKG_VERSION")),
    "ATTENTION vs. REAL-MONEY TERMINAL",
    "───────────────────────────────────",
    "FEEDS  SEC · FINRA · WIKI · MARKETS",
    "MODE   LOCAL SQLITE · CLI / MCP",
    "RULES  ZERO SCORES · FACTUAL ONLY",
];

/// Render the static boot plate: bold phosphor green on a color-enabled
/// terminal, plain text otherwise. Always 8 lines of [`BANNER_WIDTH`] visible
/// display columns each (assuming a version string that fits [`TEXT_WIDTH`]).
#[must_use]
pub fn render(theme: &Theme) -> String {
    let style = theme.is_colored().then(|| {
        Style::new()
            .fg_color(Some(Color::Ansi(AnsiColor::Green)))
            .effects(Effects::BOLD)
    });
    let mut out = String::with_capacity(BANNER_WIDTH * 10);
    let paint_border = |out: &mut String, open: char, fill: char, close: char| {
        if let Some(st) = style {
            let _ = write!(out, "{st}");
        }
        out.push(open);
        for _ in 0..CONTENT_WIDTH {
            out.push(fill);
        }
        out.push(close);
        if let Some(st) = style {
            let _ = write!(out, "{st:#}");
        }
    };

    paint_border(&mut out, '╔', '═', '╗');
    for (art, text) in ART_LINES.iter().zip(TEXT_LINES.iter()) {
        out.push('\n');
        if let Some(st) = style {
            let _ = write!(out, "{st}");
        }
        out.push('║');
        out.push_str(art);
        for _ in 0..ART_WIDTH.saturating_sub(visible_width(art)) + 3 {
            out.push(' ');
        }
        out.push_str(text);
        for _ in 0..TEXT_WIDTH.saturating_sub(visible_width(text)) {
            out.push(' ');
        }
        out.push('║');
        if let Some(st) = style {
            let _ = write!(out, "{st:#}");
        }
    }
    out.push('\n');
    paint_border(&mut out, '╚', '═', '╝');
    out
}

/// Decide whether the CRT boot plate should render for a terminal session.
///
/// Suppressed automatically when piped/redirected (`!is_tty`), when the
/// viewport is narrower than [`BANNER_WIDTH`], when `NO_COLOR` is set, when
/// `TERM=dumb`, or when `CVC_NO_BANNER` is non-empty and not `"0"`.
#[must_use]
pub fn should_render_banner(
    is_tty: bool,
    width: usize,
    no_color: Option<&OsStr>,
    term: Option<&OsStr>,
    no_banner: Option<&OsStr>,
) -> bool {
    let no_color_set = no_color.is_some_and(|v| !v.is_empty());
    let dumb_term = term.is_some_and(|v| v.eq_ignore_ascii_case("dumb"));
    let no_banner_set = no_banner.is_some_and(|v| !v.is_empty() && v != "0");
    is_tty && width >= BANNER_WIDTH && !no_color_set && !dumb_term && !no_banner_set
}

/// Render the CRT boot plate only when both stdout and stderr are interactive
/// terminals and neither accessibility nor width constraints suppress it.
#[must_use]
pub fn render_if_appropriate(theme: &Theme) -> Option<String> {
    let is_tty = theme.is_tty() && std::io::stderr().is_terminal();
    let no_color = std::env::var_os("NO_COLOR");
    let term = std::env::var_os("TERM");
    let no_banner = std::env::var_os("CVC_NO_BANNER");
    should_render_banner(
        is_tty,
        theme.max_width(),
        no_color.as_deref(),
        term.as_deref(),
        no_banner.as_deref(),
    )
    .then(|| render(theme))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_banner_is_exact_grid() {
        let banner = render(&Theme::plain());
        let lines: Vec<&str> = banner.split('\n').collect();
        assert_eq!(lines.len(), 8);
        for line in &lines {
            assert_eq!(visible_width(line), BANNER_WIDTH, "line: {line}");
        }
        assert_eq!(lines[0], format!("╔{}╗", "═".repeat(CONTENT_WIDTH)));
        assert!(banner.contains("CROWD VS. CASH // TERMLINK v0.1.0"));
        assert!(banner.contains("RULES  ZERO SCORES · FACTUAL ONLY"));
        assert!(!banner.contains('\x1b'));
    }

    #[test]
    fn colored_banner_wraps_each_line_in_bold_green() {
        let banner = render(&Theme::colored());
        for line in banner.split('\n') {
            assert!(line.starts_with("\x1b["), "unstyled line: {line}");
            assert_eq!(visible_width(line), BANNER_WIDTH, "line: {line}");
        }
        // Pin the plate's styling without depending on anstyle's SGR ordering.
        let plate_style = Style::new()
            .fg_color(Some(Color::Ansi(AnsiColor::Green)))
            .effects(Effects::BOLD);
        assert!(banner.contains(&format!("{plate_style}")));
    }

    #[test]
    fn banner_suppression_rules() {
        let s = OsStr::new;
        assert!(should_render_banner(
            true,
            68,
            None,
            Some(s("xterm-256color")),
            None
        ));
        assert!(should_render_banner(
            true,
            120,
            Some(s("")),
            None,
            Some(s("0"))
        ));
        assert!(!should_render_banner(false, 120, None, None, None));
        assert!(!should_render_banner(true, 67, None, None, None));
        assert!(!should_render_banner(true, 120, Some(s("1")), None, None));
        assert!(!should_render_banner(
            true,
            120,
            None,
            Some(s("dumb")),
            None
        ));
        assert!(!should_render_banner(
            true,
            120,
            None,
            Some(s("DUMB")),
            None
        ));
        assert!(!should_render_banner(true, 120, None, None, Some(s("1"))));
    }
}
