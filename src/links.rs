//! Links in the output: addresses in the text, and those that programs give a text.

use std::sync::LazyLock;

use alacritty_terminal::{
    event::EventListener,
    grid::Dimensions,
    index::{Column, Line, Point},
    term::{Term, cell::Flags},
};
use regex::Regex;
use url::{Position, Url};

static URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:https?://|mailto:)[^\s<>"'`{}|\\^\u{2500}-\u{257f}]+"#).expect("valid pattern")
});

/// The address that a program gave the text at a cell. The text can say something else.
///
/// It is written in the one way that all browsers agree on, and only has ASCII letters.
/// Letters of other alphabets in the name of a site turn into `xn--`.
pub fn declared<T: EventListener>(term: &Term<T>, point: Point) -> Option<String> {
    let link = term.grid()[point].hyperlink()?;
    let url = Url::parse(link.uri()).ok()?;
    // Only the harmless kinds, because programs can put any address in a link.
    matches!(url.scheme(), "http" | "https" | "mailto").then(|| url.into())
}

/// The address in the text at a cell.
pub fn in_text<T: EventListener>(term: &Term<T>, point: Point) -> Option<String> {
    let grid = term.grid();

    // Follow long addresses across wrapped lines.
    let wraps = |line: Line| {
        grid[line][term.last_column()]
            .flags
            .contains(Flags::WRAPLINE)
    };
    let mut first = point.line;
    while first > term.topmost_line() && wraps(first - 1) {
        first -= 1;
    }
    let mut last = point.line;
    while last < term.bottommost_line() && wraps(last) {
        last += 1;
    }

    let mut text = String::new();
    let mut clicked = 0;
    let mut line = first;
    while line <= last {
        for column in 0..term.columns() {
            if line == point.line && column == point.column.0 {
                clicked = text.len();
            }
            text.push(grid[line][Column(column)].c);
        }
        line += 1;
    }
    URL.find_iter(&text).find_map(|found| {
        let url = trim_url(found.as_str());
        (found.start()..found.start() + url.len())
            .contains(&clicked)
            .then(|| url.to_string())
    })
}

/// Drops punctuation that belongs to the sentence around an address.
fn trim_url(mut url: &str) -> &str {
    loop {
        let unbalanced = |open: char, close: char| {
            url.ends_with(close) && url.matches(close).count() > url.matches(open).count()
        };
        if url.ends_with(['.', ',', ';', ':', '!', '?', '*', '_'])
            || unbalanced('(', ')')
            || unbalanced('[', ']')
        {
            url = &url[..url.len() - 1];
        } else {
            return url;
        }
    }
}

/// An address in at most `room` letters: what comes before the name of the site, the name,
/// and the rest. The end of the name is always there, because it tells whose site it is.
pub fn shorten(address: &str, room: usize) -> [String; 3] {
    let Ok(url) = Url::parse(address) else {
        return Default::default();
    };
    let site = &url[Position::BeforeHost..Position::AfterHost];
    let rest = &url[Position::AfterHost..];
    let mut before = url[..Position::BeforeUsername].to_string();
    if url[Position::BeforeUsername..Position::BeforeHost].contains('@') {
        // A name for signing in can look like a site, as in `https://bank.com@example.com`.
        before += "…@";
    }

    let mut room = room;
    let mut take = |text: &str, from_end: bool| {
        let count = text.chars().count();
        let shown = if count <= room {
            text.to_string()
        } else if room == 0 {
            String::new()
        } else if from_end {
            let end: String = text.chars().skip(count - (room - 1)).collect();
            format!("…{end}")
        } else {
            let start: String = text.chars().take(room - 1).collect();
            format!("{start}…")
        };
        room -= shown.chars().count();
        shown
    };
    let site = take(site, true);
    let before = take(&before, false);
    [before, site, take(rest, false)]
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::{
        event::VoidListener,
        term::{Config, test::TermSize},
        vte::ansi::Processor,
    };

    use super::*;

    fn term(columns: usize, output: &str) -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &TermSize::new(columns, 4), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, output.as_bytes());
        term
    }

    fn at(line: i32, column: usize) -> Point {
        Point::new(Line(line), Column(column))
    }

    #[test]
    fn finds_addresses_in_the_text() {
        let plain = term(40, "see (https://example.com/a_(b)). ok");
        assert_eq!(
            in_text(&plain, at(0, 10)).unwrap(),
            "https://example.com/a_(b)"
        );
        assert_eq!(in_text(&plain, at(0, 1)), None);
        assert_eq!(in_text(&plain, at(0, 33)), None);

        let wrapped = term(12, "https://example.com/path");
        assert_eq!(
            in_text(&wrapped, at(1, 3)).unwrap(),
            "https://example.com/path"
        );
    }

    #[test]
    fn finds_addresses_that_programs_declare() {
        let address = |address: &str| {
            let term = term(40, &format!("\x1b]8;;{address}\x1b\\here\x1b]8;;\x1b\\ x"));
            assert_eq!(declared(&term, at(0, 5)), None);
            declared(&term, at(0, 1))
        };
        assert_eq!(
            address("HTTPS://Example.com/a?b=c").unwrap(),
            "https://example.com/a?b=c"
        );
        assert_eq!(
            address("mailto:a@example.com").unwrap(),
            "mailto:a@example.com"
        );
        assert_eq!(address("file:///bin/ls"), None);
        assert_eq!(address("javascript:alert(1)"), None);
        assert_eq!(address("https://"), None);
        // The first letter is Cyrillic, and the second address has text from right to left.
        assert_eq!(
            address("https://аpple.com").unwrap(),
            "https://xn--pple-43d.com/"
        );
        assert!(
            address("https://example.com/\u{202e}moc")
                .unwrap()
                .is_ascii()
        );
        // Not everybody agrees where the site is here, so it is written in one way.
        assert_eq!(
            address("https://example.com\\@example.org").unwrap(),
            "https://example.com/@example.org"
        );
    }

    #[test]
    fn short_addresses_still_show_the_site() {
        let shown = |address, room| shorten(address, room).join("|");
        let address = "https://example.com:8080/a/long/path?with=more";
        assert_eq!(
            shown(address, 80),
            "https://|example.com|:8080/a/long/path?with=more"
        );
        assert_eq!(shown(address, 30), "https://|example.com|:8080/a/lo…");
        assert_eq!(shown(address, 15), "htt…|example.com|");
        assert_eq!(shown(address, 5), "|….com|");
        assert_eq!(shown(address, 0), "||");
        assert_eq!(
            shown("https://bank.com:login@example.com/", 80),
            "https://…@|example.com|/"
        );
        let long = format!("https://bank.com.{}example.com/", "a.".repeat(50));
        assert_eq!(shown(&long, 20), "|…a.a.a.a.example.com|");
        assert_eq!(shown("mailto:a@example.com", 80), "mailto:||a@example.com");
    }
}
