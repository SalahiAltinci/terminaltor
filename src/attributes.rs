//! Answers a program that asks which text attributes are set (DECRQSS for SGR). Neovim
//! finds out this way whether it can draw wavy underlines and all colors.

use std::fmt::Write;

use alacritty_terminal::{
    term::cell::{Cell, Flags},
    vte::ansi::Color,
};

const FLAGS: [(Flags, &str); 11] = [
    (Flags::BOLD, "1"),
    (Flags::DIM, "2"),
    (Flags::ITALIC, "3"),
    (Flags::UNDERLINE, "4"),
    (Flags::DOUBLE_UNDERLINE, "4:2"),
    (Flags::UNDERCURL, "4:3"),
    (Flags::DOTTED_UNDERLINE, "4:4"),
    (Flags::DASHED_UNDERLINE, "4:5"),
    (Flags::INVERSE, "7"),
    (Flags::HIDDEN, "8"),
    (Flags::STRIKEOUT, "9"),
];

/// The answer for text that looks like `cell`. It names only what is not the default.
pub fn report(cell: &Cell) -> String {
    let mut report = String::from("\x1bP1$r0");
    for (flag, code) in FLAGS {
        if cell.flags.contains(flag) {
            report.push(';');
            report.push_str(code);
        }
    }
    add_color(&mut report, 30, cell.fg);
    add_color(&mut report, 40, cell.bg);
    if let Some(color) = cell.underline_color() {
        add_color(&mut report, 50, color);
    }
    report.push_str("m\x1b\\");
    report
}

/// `base` is 30 for the text, 40 for the background and 50 for the underline.
fn add_color(report: &mut String, base: usize, color: Color) {
    let extended = base + 8;
    // Writing to a string cannot fail.
    let _ = match color {
        Color::Spec(rgb) => write!(report, ";{extended}:2::{}:{}:{}", rgb.r, rgb.g, rgb.b),
        Color::Indexed(index) => write!(report, ";{extended}:5:{index}"),
        Color::Named(name) => match name as usize {
            index @ 0..8 => write!(report, ";{}", base + index),
            index @ 8..16 => write!(report, ";{}", base + 60 + index - 8),
            _ => Ok(()),
        },
    };
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::{
        Term,
        event::VoidListener,
        term::{Config, test::TermSize},
        vte::ansi::Processor,
    };

    use super::*;

    fn cell_after(output: &str) -> Cell {
        let mut term = Term::new(Config::default(), &TermSize::new(20, 4), VoidListener);
        Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new()
            .advance(&mut term, output.as_bytes());
        term.grid().cursor.template.clone()
    }

    #[test]
    fn reports_what_is_not_the_default() {
        for (set, reported) in [
            ("", "0"),
            // What Neovim sends, and the answers it understands.
            ("\x1b[1;31m\x1b[0m\x1b[4:3m", "0;4:3"),
            ("\x1b[0m\x1b[48;2;1;2;3m", "0;48:2::1:2:3"),
            ("\x1b[4m\x1b[4:3m\x1b[24m", "0"),
            ("\x1b[1;2;3;4;7;8;9m", "0;1;2;3;4;7;8;9"),
            ("\x1b[4:2m", "0;4:2"),
            ("\x1b[4:4m", "0;4:4"),
            ("\x1b[4:5m", "0;4:5"),
            ("\x1b[31;42m", "0;31;42"),
            ("\x1b[97;100m", "0;97;100"),
            ("\x1b[38;5;200;48;5;7m", "0;38:5:200;48:5:7"),
            ("\x1b[4:3;58:2::255:0:9m", "0;4:3;58:2::255:0:9"),
            ("\x1b[58:5:3m", "0;58:5:3"),
        ] {
            let cell = cell_after(set);
            assert_eq!(report(&cell), format!("\x1bP1$r{reported}m\x1b\\"));
            // The answer is also the way to get the same attributes again.
            assert_eq!(cell_after(&format!("\x1b[{reported}m")), cell);
        }
    }
}
