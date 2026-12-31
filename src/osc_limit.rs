//! Limits the length of OSC sequences: titles, links, copies to the clipboard and so on.
//!
//! The emulator keeps such a sequence until it ends, however long that takes. Without a
//! limit, output that starts one and never ends it would fill the memory.

/// For copies to the clipboard, in base64.
const MAX_COPY: usize = 8 << 20;
/// For everything else. The emulator can keep thousands of titles, so this is a lot less.
const MAX_OTHER: usize = 8 << 10;
/// How a copy to the clipboard starts.
const COPY: &[u8] = b"52;";

const BELL: u8 = 0x07;
const CANCEL: u8 = 0x18;
const SUBSTITUTE: u8 = 0x1a;
const ESCAPE: u8 = 0x1b;

#[derive(Debug, PartialEq)]
pub enum Piece<'a> {
    /// For the emulator.
    Output(&'a [u8]),
    /// The emulator has to forget the sequence that it is reading. The rest of it is left out.
    TooLong,
}

/// Follows what the parser of the emulator does, as far as it matters here.
#[derive(Debug, Default, PartialEq)]
enum State {
    #[default]
    Other,
    /// After an escape character.
    Escape,
    Osc {
        length: usize,
        copies: bool,
    },
    /// In the rest of a sequence that was too long.
    Skipping,
}

#[derive(Default)]
pub struct OscLimit(State);

fn ends_osc(byte: &u8) -> bool {
    matches!(*byte, BELL | CANCEL | SUBSTITUTE | ESCAPE)
}

impl OscLimit {
    /// Takes the next piece from the start of `output`. `None` when all of it is done.
    pub fn next<'a>(&mut self, output: &mut &'a [u8]) -> Option<Piece<'a>> {
        if self.0 == State::Skipping {
            let end = output.iter().position(ends_osc);
            *output = &output[end.unwrap_or(output.len())..];
            // An escape character can also start something new.
            if output.first().is_some_and(|&byte| byte != ESCAPE) {
                *output = &output[1..];
            }
            if end.is_some() {
                self.0 = State::Other;
            }
        }

        let all = *output;
        let mut at = 0;
        while at < all.len() {
            let rest = &all[at..];
            match self.0 {
                State::Other => match rest.iter().position(|&byte| byte == ESCAPE) {
                    Some(escape) => {
                        self.0 = State::Escape;
                        at += escape + 1;
                    }
                    None => at = all.len(),
                },
                State::Escape => {
                    self.0 = match rest[0] {
                        b']' => State::Osc {
                            length: 0,
                            copies: true,
                        },
                        b' '..=b'~' | CANCEL | SUBSTITUTE => State::Other,
                        // The parser goes on waiting after all others.
                        _ => State::Escape,
                    };
                    at += 1;
                }
                State::Osc { length, copies } => {
                    let end = rest.iter().position(ends_osc);
                    let more = &rest[..end.unwrap_or(rest.len())];
                    let start = &COPY[length.min(COPY.len())..];
                    let copies = copies && more.iter().zip(start).all(|(a, b)| a == b);
                    let length = length + more.len();
                    if length > if copies { MAX_COPY } else { MAX_OTHER } {
                        if at > 0 {
                            // First what comes before it.
                            break;
                        }
                        self.0 = State::Skipping;
                        *output = &rest[more.len()..];
                        return Some(Piece::TooLong);
                    }
                    at += more.len();
                    self.0 = match end {
                        Some(_) => State::Other,
                        None => State::Osc { length, copies },
                    };
                }
                State::Skipping => unreachable!("it ended above, or nothing is left"),
            }
        }
        let (piece, rest) = all.split_at(at);
        *output = rest;
        (!piece.is_empty()).then_some(Piece::Output(piece))
    }
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::vte::{Parser, Perform};

    use super::*;

    /// What the emulator gets from output that arrives in `chunks`. `!` is where it has to
    /// forget a sequence.
    fn limited(chunks: &[&[u8]]) -> Vec<u8> {
        let mut limit = OscLimit::default();
        let mut result = Vec::new();
        for chunk in chunks {
            let mut output = *chunk;
            while let Some(piece) = limit.next(&mut output) {
                match piece {
                    Piece::Output(bytes) => result.extend_from_slice(bytes),
                    Piece::TooLong => result.push(b'!'),
                }
            }
            assert!(output.is_empty());
        }
        result
    }

    #[test]
    fn usual_output_stays_as_it_is() {
        let copy = format!("\x1b]52;c;{}\x07", "QUJD".repeat(100_000));
        let long_text = "no sequence ".repeat(10_000);
        for output in [
            "a\x1b]0;title\x07b\x1b]8;;https://example.com\x1b\\c\x1b[1md",
            &copy,
            &long_text,
        ] {
            let output = output.as_bytes();
            assert!(limited(&[output]) == output);
            let (first, second) = output.split_at(output.len() / 2);
            assert!(limited(&[first, second]) == output);
        }
    }

    #[test]
    fn long_sequences_are_forgotten() {
        let long = "x".repeat(MAX_OTHER);
        for (end, left) in [("\x07", ""), ("\x18", ""), ("\x1b\\", "\x1b\\")] {
            let output = format!("a\x1b]0;{long}{end}b\x1b]0;c\x07");
            let expected = format!("a\x1b]!{left}b\x1b]0;c\x07");
            assert_eq!(limited(&[output.as_bytes()]), expected.as_bytes());
        }
        // One that never ends.
        let chunks = vec![long.as_bytes(); 100];
        let result = limited(&[&[b"\x1b]0;".as_slice()], chunks.as_slice()].concat());
        assert_eq!(result, b"\x1b]0;!");

        let long = "x".repeat(MAX_COPY);
        let result = limited(&[b"\x1b]5", b"2;c;", long.as_bytes(), b"\x07b"]);
        assert_eq!(result, b"\x1b]52;c;!b");
    }

    #[test]
    fn sees_sequences_where_the_parser_does() {
        /// Whether the last OSC sequence had an exclamation mark at its end.
        #[derive(Default)]
        struct Last(bool);
        impl Perform for Last {
            fn osc_dispatch(&mut self, params: &[&[u8]], _: bool) {
                self.0 = params.last().is_some_and(|last| last.ends_with(b"!"));
            }
        }

        let bytes = b"\x1b]a[P\\ ;\x00\x07\x18\x7f\xc3";
        let length = 5;
        for number in 0..bytes.len().pow(length) {
            let output: Vec<u8> = (0..length)
                .map(|place| bytes[number / bytes.len().pow(place) % bytes.len()])
                .collect();
            let mut last = Last::default();
            let mut parser: Parser = Parser::new();
            parser.advance(&mut last, &output);
            last.0 = false;
            parser.advance(&mut last, b"!\x07");

            let mut limit = OscLimit::default();
            assert_eq!(limit.next(&mut &output[..]), Some(Piece::Output(&output)));
            let in_osc = matches!(limit.0, State::Osc { .. });
            assert_eq!(in_osc, last.0, "{:?}", output.escape_ascii().to_string());
        }
    }
}
