//! Turns the emulator's cells into the rectangles and text runs that get painted.

use std::ops::Range;

use alacritty_terminal::{
    Term,
    event::EventListener,
    grid::Dimensions,
    index::{Column, Line, Point},
    term::{
        cell::{Cell, Flags},
        point_to_viewport,
        search::Match,
    },
    vte::ansi::CursorShape,
};
use regex::Regex;
use std::sync::LazyLock;

use crate::{
    images::Part,
    theme::{Theme, mix},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Style {
    pub color: u32,
    pub bold: bool,
    pub italic: bool,
    pub underline: Option<Underline>,
    pub strikeout: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Underline {
    pub color: u32,
    pub wavy: bool,
}

/// Text that is shaped and painted together, starting at a grid cell.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub line: usize,
    pub column: usize,
    pub text: String,
    pub style: Style,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    pub line: usize,
    pub columns: Range<usize>,
    pub color: u32,
}

/// A block element such as `█` or `▄`, painted as a rectangle so that neighbors join.
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub line: usize,
    pub column: usize,
    /// Left, top, right, bottom as fractions of the cell.
    pub area: [f32; 4],
    pub color: u32,
    pub alpha: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cursor {
    pub line: usize,
    pub column: usize,
    pub width: usize,
    pub shape: CursorShape,
    pub color: u32,
    /// The character under the cursor, repainted on top of a block cursor.
    pub text: Option<Run>,
}

/// A rectangle of cells that shows a part of a picture.
#[derive(Clone, Debug, PartialEq)]
pub struct PicturePart {
    /// The first cell on the screen, and what it shows.
    pub line: usize,
    pub column: usize,
    pub part: Part,
    pub columns: usize,
    pub lines: usize,
}

#[derive(Debug, Default)]
pub struct Frame {
    pub pictures: Vec<PicturePart>,
    pub fills: Vec<Fill>,
    pub blocks: Vec<Block>,
    pub runs: Vec<Run>,
    pub cursor: Option<Cursor>,
}

/// `matches` are the search results on the screen, from top to bottom. While there are
/// any, the selection is the current one.
pub fn snapshot<T: EventListener>(term: &Term<T>, theme: &Theme, matches: &[Match]) -> Frame {
    let content = term.renderable_content();
    let offset = content.display_offset;
    let selection = content.selection;
    let mut frame = Frame::default();
    let mut open_run: Option<Run> = None;
    let mut next_column = 0;
    let empty = Cell::default();
    let mut matches = matches.iter().peekable();
    let searching = matches.peek().is_some();

    let cursor_point = point_to_viewport(offset, content.cursor.point)
        .filter(|point| point.line < term.screen_lines());

    for indexed in content.display_iter {
        let Some(point) = point_to_viewport(offset, indexed.point) else {
            continue;
        };
        let (line, column) = (point.line, point.column.0);
        let cell = match Part::of(indexed.cell) {
            Some(part) => {
                add_picture(&mut frame.pictures, line, column, part);
                &empty
            }
            None => indexed.cell,
        };

        let (mut color, mut background) =
            theme.cell_colors(cell.fg, cell.bg, cell.flags, content.colors);
        while matches.next_if(|it| *it.end() < indexed.point).is_some() {}
        if selection.is_some_and(|selection| selection.contains(indexed.point)) {
            if searching {
                color = theme.background;
                background = Some(theme.accent);
            } else {
                background = Some(theme.selection);
            }
        } else if matches.peek().is_some_and(|it| it.contains(&indexed.point)) {
            background = Some(mix(theme.background, theme.accent, 0.35));
        }
        if let Some(color) = background {
            match frame.fills.last_mut() {
                Some(fill)
                    if fill.line == line && fill.color == color && fill.columns.end == column =>
                {
                    fill.columns.end += 1;
                }
                _ => frame.fills.push(Fill {
                    line,
                    columns: column..column + 1,
                    color,
                }),
            }
        }

        if cell
            .flags
            .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
        {
            continue;
        }

        let underline = cell
            .flags
            .intersects(Flags::ALL_UNDERLINES)
            .then(|| Underline {
                color: cell
                    .underline_color()
                    .map_or(color, |color| theme.resolve(color, content.colors)),
                wavy: cell.flags.contains(Flags::UNDERCURL),
            });
        let style = Style {
            color,
            bold: cell.flags.contains(Flags::BOLD),
            italic: cell.flags.contains(Flags::ITALIC),
            underline,
            strikeout: cell.flags.contains(Flags::STRIKEOUT),
        };
        let hidden = cell.flags.contains(Flags::HIDDEN);
        let character = if hidden || cell.c == '\t' {
            ' '
        } else {
            cell.c
        };

        if cursor_point == Some(point) && content.cursor.shape != CursorShape::Hidden {
            let text = (character != ' ').then(|| Run {
                line,
                column,
                text: cell_text(character, cell.zerowidth()),
                style: Style {
                    color: theme.background,
                    underline: None,
                    ..style
                },
            });
            frame.cursor = Some(Cursor {
                line,
                column,
                width: if cell.flags.contains(Flags::WIDE_CHAR) {
                    2
                } else {
                    1
                },
                shape: content.cursor.shape,
                color: theme.index(
                    alacritty_terminal::vte::ansi::NamedColor::Cursor as usize,
                    content.colors,
                ),
                text,
            });
        }

        let invisible = character == ' ' && underline.is_none() && !style.strikeout;
        if invisible {
            // Spaces inside a run are kept, so words of one color stay together.
            if let Some(run) = &mut open_run
                && run.line == line
                && next_column == column
                && run.style.underline.is_none()
                && !run.style.strikeout
            {
                run.text.push(' ');
                next_column += 1;
            }
            continue;
        }

        if let Some((area, alpha)) = block_element(character) {
            frame.blocks.extend(area.iter().map(|area| Block {
                line,
                column,
                area: *area,
                color,
                alpha,
            }));
            continue;
        }

        let zerowidth = cell.zerowidth().filter(|characters| !characters.is_empty());
        if zerowidth.is_none() && is_regular(character) {
            if let Some(run) = &mut open_run
                && run.line == line
                && next_column == column
                && run.style == style
            {
                run.text.push(character);
                next_column += 1;
                continue;
            }
            let run = Run {
                line,
                column,
                text: character.into(),
                style,
            };
            frame.runs.extend(open_run.replace(run));
            next_column = column + 1;
        } else {
            // Emoji, CJK and symbols may come from a font with other widths. Alone in
            // their run they cannot push the rest of the line around.
            let text = cell_text(character, zerowidth);
            frame.runs.push(Run {
                line,
                column,
                text,
                style,
            });
        }
    }
    join_lines(&mut frame.pictures);
    frame.runs.extend(open_run);
    for run in &mut frame.runs {
        if run.style.underline.is_none() && !run.style.strikeout {
            run.text.truncate(run.text.trim_end().len());
        }
    }
    frame
}

/// Adds a cell to the strip on its left, or starts a new one.
fn add_picture(strips: &mut Vec<PicturePart>, line: usize, column: usize, part: Part) {
    if let Some(strip) = strips.last_mut()
        && strip.line == line
        && strip.column + strip.columns == column
        && strip.part.picture == part.picture
        && strip.part.row == part.row
        && strip.part.column + strip.columns == part.column
    {
        strip.columns += 1;
        return;
    }
    strips.push(PicturePart {
        line,
        column,
        part,
        columns: 1,
        lines: 1,
    });
}

/// Joins strips that continue each other on the next line.
fn join_lines(strips: &mut Vec<PicturePart>) {
    let mut joined: Vec<PicturePart> = Vec::new();
    for strip in strips.drain(..) {
        let above = joined.iter_mut().rev().find(|above| {
            above.line + above.lines == strip.line
                && (above.column, above.columns) == (strip.column, strip.columns)
                && above.part.picture == strip.part.picture
                && above.part.column == strip.part.column
                && above.part.row + above.lines == strip.part.row
        });
        match above {
            Some(above) => above.lines += 1,
            None => joined.push(strip),
        }
    }
    *strips = joined;
}

fn cell_text(character: char, zerowidth: Option<&[char]>) -> String {
    let mut text = String::from(character);
    text.extend(zerowidth.unwrap_or_default());
    text
}

/// Latin, Greek, Cyrillic, punctuation, arrows and box drawing exist in monospace fonts
/// with the regular width.
fn is_regular(character: char) -> bool {
    matches!(character, ' '..='~' | '\u{a1}'..='\u{52f}' | '\u{2010}'..='\u{2027}' | '\u{2500}'..='\u{257f}')
}

/// The rectangles of a block element (U+2580 to U+259F) and their opacity.
fn block_element(character: char) -> Option<(Vec<[f32; 4]>, f32)> {
    let code = u32::from(character);
    let eighth = |count: u32| count as f32 / 8.0;
    let area = match code {
        0x2580 => [0.0, 0.0, 1.0, 0.5],
        0x2581..=0x2588 => [0.0, 1.0 - eighth(code - 0x2580), 1.0, 1.0],
        0x2589..=0x258f => [0.0, 0.0, eighth(0x2590 - code), 1.0],
        0x2590 => [0.5, 0.0, 1.0, 1.0],
        0x2591..=0x2593 => {
            return Some((vec![[0.0, 0.0, 1.0, 1.0]], 0.25 * (code - 0x2590) as f32));
        }
        0x2594 => [0.0, 0.0, 1.0, eighth(1)],
        0x2595 => [eighth(7), 0.0, 1.0, 1.0],
        0x2596..=0x259f => {
            // Bits: upper left, upper right, lower left, lower right.
            const QUADRANTS: [u8; 10] = [
                0b0010, 0b0001, 0b1000, 0b1011, 0b1001, 0b1110, 0b1101, 0b0100, 0b0110, 0b0111,
            ];
            let quadrants = QUADRANTS[(code - 0x2596) as usize];
            let areas = [
                (0b1000, [0.0, 0.0, 0.5, 0.5]),
                (0b0100, [0.5, 0.0, 1.0, 0.5]),
                (0b0010, [0.0, 0.5, 0.5, 1.0]),
                (0b0001, [0.5, 0.5, 1.0, 1.0]),
            ];
            let areas = areas.into_iter().filter(|(bit, _)| quadrants & bit != 0);
            return Some((areas.map(|(_, area)| area).collect(), 1.0));
        }
        _ => return None,
    };
    Some((vec![area], 1.0))
}

static URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?:https?://|mailto:)[^\s<>"'`{}|\\^\u{2500}-\u{257f}]+"#).expect("valid pattern")
});

/// The link at a cell: one the program declared, or an address in the text.
pub fn link_at<T: EventListener>(term: &Term<T>, point: Point) -> Option<String> {
    let grid = term.grid();
    if let Some(link) = grid[point].hyperlink() {
        return is_safe_link(link.uri()).then(|| link.uri().to_string());
    }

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

/// Programs can put any address in a link, so only open the harmless kinds.
fn is_safe_link(uri: &str) -> bool {
    ["http://", "https://", "mailto:"].iter().any(|scheme| {
        uri.get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    })
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::{
        event::VoidListener,
        grid::Scroll,
        index::Side,
        selection::{Selection, SelectionType},
        term::{Config, test::TermSize},
        vte::ansi::Processor,
    };

    use super::*;
    use crate::config::ColorConfig;

    fn term(columns: usize, text: &str) -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &TermSize::new(columns, 4), VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, text.as_bytes());
        term
    }

    fn frame(text: &str) -> Frame {
        snapshot(&term(20, text), &Theme::new(&ColorConfig::default()), &[])
    }

    fn texts(frame: &Frame) -> Vec<(usize, usize, &str)> {
        let mut runs: Vec<_> = frame
            .runs
            .iter()
            .map(|run| (run.line, run.column, run.text.as_str()))
            .collect();
        runs.sort();
        runs
    }

    #[test]
    fn words_of_one_style_are_one_run() {
        assert_eq!(
            texts(&frame("ls -la ğüşı\r\nok")),
            [(0, 0, "ls -la ğüşı"), (1, 0, "ok")]
        );
    }

    #[test]
    fn color_changes_start_a_new_run() {
        let frame = frame("a \x1b[31mred\x1b[0m b");
        assert_eq!(texts(&frame), [(0, 0, "a"), (0, 2, "red"), (0, 6, "b")]);
        assert_eq!(frame.runs[1].style.color, 0xe06c75);
    }

    #[test]
    fn wide_characters_stand_alone_at_their_column() {
        assert_eq!(
            texts(&frame("a😀b漢c")),
            [
                (0, 0, "a"),
                (0, 1, "😀"),
                (0, 3, "b"),
                (0, 4, "漢"),
                (0, 6, "c"),
            ]
        );
    }

    #[test]
    fn symbols_do_not_shift_the_text_after_them() {
        assert_eq!(
            texts(&frame("a⏺b")),
            [(0, 0, "a"), (0, 1, "⏺"), (0, 2, "b")]
        );
    }

    #[test]
    fn backgrounds_merge() {
        let frame = frame("\x1b[41mab\x1b[42mc");
        assert_eq!(frame.fills.len(), 2);
        assert_eq!(frame.fills[0].columns, 0..2);
        assert_eq!(frame.fills[1].columns, 2..3);
    }

    #[test]
    fn selection_is_filled() {
        let mut term = term(20, "hello");
        let mut selection = Selection::new(
            SelectionType::Simple,
            Point::new(Line(0), Column(1)),
            Side::Left,
        );
        selection.update(Point::new(Line(0), Column(3)), Side::Right);
        term.selection = Some(selection);
        let frame = snapshot(&term, &Theme::new(&ColorConfig::default()), &[]);
        assert_eq!(
            frame.fills,
            [Fill {
                line: 0,
                columns: 1..4,
                color: 0x3a4256
            }]
        );
    }

    #[test]
    fn cursor() {
        let cursor = frame("ab").cursor.unwrap();
        assert_eq!((cursor.line, cursor.column, cursor.width), (0, 2, 1));
        assert!(frame("ab\x1b[?25l").cursor.is_none());
        let on_text = frame("ab\x1b[D").cursor.unwrap();
        assert_eq!(on_text.text.unwrap().text, "b");
    }

    #[test]
    fn a_scroll_region_does_not_move_the_view_past_the_history() {
        let mut term = term(20, "1\r\n2\r\n3\r\n4\r\n5\r\n6");
        term.scroll_display(Scroll::Top);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, b"\x1b[2;4r\x1b[4;1H\n\n\n\n\n\n");
        assert_eq!(term.grid().history_size(), 2);
        let frame = snapshot(&term, &Theme::new(&ColorConfig::default()), &[]);
        assert_eq!(texts(&frame)[..2], [(0, 0, "1"), (1, 0, "2")]);
    }

    #[test]
    fn block_elements_are_rectangles() {
        let frame = frame("█▄▛");
        assert!(frame.runs.is_empty());
        assert_eq!(frame.blocks.len(), 5);
        assert_eq!(frame.blocks[0].area, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(frame.blocks[1].area, [0.0, 0.5, 1.0, 1.0]);
        assert_eq!(block_element('▏').unwrap().0, [[0.0, 0.0, 0.125, 1.0]]);
        assert_eq!(block_element('▘').unwrap().0, [[0.0, 0.0, 0.5, 0.5]]);
        assert_eq!(block_element('─'), None);
    }

    #[test]
    fn finds_links() {
        let at = |term: &Term<VoidListener>, line, column| {
            link_at(term, Point::new(Line(line), Column(column)))
        };
        let plain = term(40, "see (https://example.com/a_(b)). ok");
        assert_eq!(at(&plain, 0, 10).unwrap(), "https://example.com/a_(b)");
        assert_eq!(at(&plain, 0, 1), None);
        assert_eq!(at(&plain, 0, 33), None);

        let wrapped = term(12, "https://example.com/path");
        assert_eq!(at(&wrapped, 1, 3).unwrap(), "https://example.com/path");

        let declared = term(40, "\x1b]8;;https://example.com\x1b\\here\x1b]8;;\x1b\\");
        assert_eq!(at(&declared, 0, 1).unwrap(), "https://example.com");
        let unsafe_link = term(40, "\x1b]8;;file:///bin/ls\x1b\\here\x1b]8;;\x1b\\");
        assert_eq!(at(&unsafe_link, 0, 1), None);
    }

    #[test]
    fn neighboring_cells_of_a_picture_are_painted_together() {
        let mut strips = Vec::new();
        for (line, columns) in [(0, 2..5), (1, 2..5), (2, 2..4)] {
            for column in columns {
                let part = Part {
                    picture: 1,
                    column: column - 2,
                    row: line,
                };
                add_picture(&mut strips, line, column, part);
            }
        }
        join_lines(&mut strips);
        let sizes: Vec<_> = strips
            .iter()
            .map(|it| (it.line, it.column, it.columns, it.lines))
            .collect();
        assert_eq!(sizes, [(0, 2, 3, 2), (2, 2, 2, 1)]);
    }
}
