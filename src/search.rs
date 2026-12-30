//! Finds text on the screen and in the scrollback.
//!
//! The current match is the emulator's selection. That way it moves along when new output
//! scrolls the screen, and copying it needs nothing extra.

use alacritty_terminal::{
    Term,
    event::EventListener,
    grid::Dimensions,
    index::{Column, Direction, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::search::{Match, RegexIter, RegexSearch},
};

/// Older lines are left out, so that a huge scrollback cannot freeze the window.
const MAX_LINES: i32 = 100_000;
/// Lines that stay visible above a match, so the search bar does not cover it.
const CONTEXT: i32 = 3;

#[derive(Default)]
pub struct Search {
    pattern: Option<RegexSearch>,
    /// Position of the current match, counted from the top, and how many there are.
    found: Option<(usize, usize)>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Go {
    /// The match at the current one, or the next one above it.
    Nearest,
    Above,
    Below,
}

impl Search {
    /// Capital letters in the text make the search case-sensitive.
    pub fn set_text(&mut self, text: &str) {
        self.found = None;
        self.pattern = (!text.is_empty())
            .then(|| RegexSearch::new(&regex::escape(text)).ok())
            .flatten();
    }

    pub fn status(&self) -> String {
        match (&self.pattern, self.found) {
            (None, _) => String::new(),
            (Some(_), None) => "Not found".into(),
            (Some(_), Some((position, total))) => format!("{position} of {total}"),
        }
    }

    /// Selects a match and scrolls to it. Goes on at the other end after the last one.
    pub fn go<T: EventListener>(&mut self, term: &mut Term<T>, to: Go) {
        self.found = None;
        let Some(pattern) = &mut self.pattern else {
            return;
        };
        let first = Point::new(term.topmost_line().max(Line(-MAX_LINES)), Column(0));
        let last = Point::new(term.bottommost_line(), term.last_column());
        let matches: Vec<Match> =
            RegexIter::new(first, last, Direction::Right, term, pattern).collect();

        let offset = term.grid().display_offset() as i32;
        let current = term
            .selection
            .as_ref()
            .and_then(|selection| selection.to_range(term))
            .map(|range| range.start);
        let above = |limit: Point| matches.iter().rposition(|it| *it.start() < limit);
        let index = match to {
            Go::Nearest => {
                let limit = current.unwrap_or(Point::new(last.line - offset, last.column));
                let exact = matches.iter().rposition(|it| *it.start() <= limit);
                exact.or(matches.len().checked_sub(1))
            }
            Go::Above => above(current.unwrap_or(Point::new(last.line - offset, last.column)))
                .or(matches.len().checked_sub(1)),
            Go::Below => {
                let limit = current.unwrap_or(Point::new(Line(-offset), Column(0)));
                let below = matches.iter().position(|it| *it.start() > limit);
                below.or((!matches.is_empty()).then_some(0))
            }
        };
        let Some(index) = index else {
            term.selection = None;
            return;
        };

        self.found = Some((index + 1, matches.len()));
        let (start, end) = (*matches[index].start(), *matches[index].end());
        let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
        selection.update(end, Side::Right);
        term.selection = Some(selection);
        let context = Point::new(
            (start.line - CONTEXT).max(term.topmost_line()),
            start.column,
        );
        term.scroll_to_point(context);
        term.scroll_to_point(end);
    }

    /// The matches on the screen, from top to bottom.
    pub fn visible<T: EventListener>(&mut self, term: &Term<T>) -> Vec<Match> {
        let Some(pattern) = &mut self.pattern else {
            return Vec::new();
        };
        let top = Line(-(term.grid().display_offset() as i32));
        let start = term.line_search_left(Point::new(top, Column(0)));
        let bottom = Point::new(top + term.screen_lines() - 1, term.last_column());
        let end = term.line_search_right(bottom);
        RegexIter::new(start, end, Direction::Right, term, pattern).collect()
    }
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::{
        event::VoidListener,
        term::{Config, test::TermSize},
        vte::ansi::Processor,
    };

    use super::*;

    fn term(text: &str) -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &TermSize::new(10, 4), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, text.as_bytes());
        term
    }

    fn search(text: &str) -> Search {
        let mut search = Search::default();
        search.set_text(text);
        search
    }

    #[test]
    fn walks_through_the_scrollback_and_wraps_around() {
        let mut term = term("one a\r\n2\r\n3\r\none b\r\n5\r\n6\r\n7\r\none c\r\n9");
        let mut search = search("one");
        search.go(&mut term, Go::Nearest);
        assert_eq!(search.status(), "3 of 3");
        assert_eq!(term.selection_to_string().unwrap(), "one");
        search.go(&mut term, Go::Above);
        search.go(&mut term, Go::Above);
        assert_eq!(search.status(), "1 of 3");
        assert_eq!(term.grid().display_offset(), 5);
        search.go(&mut term, Go::Above);
        assert_eq!(search.status(), "3 of 3");
        search.go(&mut term, Go::Below);
        assert_eq!(search.status(), "1 of 3");
    }

    #[test]
    fn typing_more_stays_at_the_same_match() {
        let mut term = term("abc\r\nabd\r\nabc");
        let mut search = search("ab");
        search.go(&mut term, Go::Nearest);
        search.go(&mut term, Go::Above);
        assert_eq!(search.status(), "2 of 3");
        search.set_text("abd");
        search.go(&mut term, Go::Nearest);
        assert_eq!(search.status(), "1 of 1");
    }

    #[test]
    fn special_characters_are_plain_text_and_capitals_count() {
        let mut term = term("a.b axb\r\nFoo foo");
        let count = |text: &str, term: &mut Term<VoidListener>| {
            let mut search = search(text);
            search.go(term, Go::Nearest);
            search.found.map_or(0, |(_, total)| total)
        };
        assert_eq!(count("a.b", &mut term), 1);
        assert_eq!(count("foo", &mut term), 2);
        assert_eq!(count("Foo", &mut term), 1);
        assert_eq!(count("(", &mut term), 0);
        assert!(term.selection.is_none());
    }

    #[test]
    fn finds_text_across_a_wrapped_line() {
        let mut term = term("0123456789abc");
        let mut search = search("89ab");
        search.go(&mut term, Go::Nearest);
        assert_eq!(term.selection_to_string().unwrap(), "89ab");
        assert_eq!(search.visible(&term).len(), 1);
    }
}
