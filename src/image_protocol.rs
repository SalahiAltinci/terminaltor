//! Finds pictures in the output of programs. Two protocols are understood: the graphics
//! protocol of kitty and the inline images of iTerm2.
//!
//! The emulator knows neither, so their escape sequences are taken out of the output
//! before it gets there. The same is done with a question that it would not answer.

use std::{borrow::Cow, mem};

const KITTY: &[u8] = b"\x1b_G";
const ITERM: &[u8] = b"\x1b]1337;";
/// The whole question for the text attributes.
const ATTRIBUTES: &[u8] = b"\x1bP$qm\x1b\\";

const BELL: u8 = 0x07;
const CANCEL: u8 = 0x18;
const SUBSTITUTE: u8 = 0x1a;
const ESCAPE: u8 = 0x1b;

/// Longer sequences are skipped.
pub const MAX_LENGTH: usize = 64 << 20;

#[derive(Debug, PartialEq)]
pub enum Part<'a> {
    /// Everything that is for the emulator.
    Text(Cow<'a, [u8]>),
    /// A command and its base64 data.
    Kitty(Kitty, Vec<u8>),
    Iterm(Iterm),
    /// The program asks which text attributes are set.
    Attributes,
}

#[derive(Default)]
pub struct Scanner(State);

#[derive(Default)]
enum State {
    #[default]
    Text,
    /// The start of an escape sequence that may still become a picture or the question.
    Start(Vec<u8>),
    Picture {
        kitty: bool,
        data: Vec<u8>,
        too_long: bool,
        /// The last byte was an escape, so a backslash ends the sequence.
        ending: bool,
    },
}

fn is_wanted(start: &[u8]) -> bool {
    [KITTY, ITERM, ATTRIBUTES]
        .iter()
        .any(|marker| marker.starts_with(start) || start.starts_with(marker))
}

impl Scanner {
    /// Takes the next part from the start of `input`. `None` when more output is needed.
    pub fn next<'a>(&mut self, input: &mut &'a [u8]) -> Option<Part<'a>> {
        while !input.is_empty() {
            match &mut self.0 {
                State::Text => {
                    let start =
                        (0..input.len()).find(|&at| input[at] == ESCAPE && is_wanted(&input[at..]));
                    let (text, rest) = input.split_at(start.unwrap_or(input.len()));
                    *input = rest;
                    if start.is_some() {
                        self.0 = State::Start(Vec::new());
                    }
                    if !text.is_empty() {
                        return Some(Part::Text(text.into()));
                    }
                }
                State::Start(held) => {
                    held.push(input[0]);
                    if held == KITTY || held == ITERM {
                        self.0 = State::Picture {
                            kitty: held == KITTY,
                            data: Vec::new(),
                            too_long: false,
                            ending: false,
                        };
                    } else if held == ATTRIBUTES {
                        self.0 = State::Text;
                        *input = &input[1..];
                        return Some(Part::Attributes);
                    } else if !is_wanted(held) {
                        // The last byte is looked at again: it may start the next sequence.
                        held.pop();
                        let text = mem::take(held);
                        self.0 = State::Text;
                        return Some(Part::Text(text.into()));
                    }
                    *input = &input[1..];
                }
                State::Picture { ending: true, .. } if input[0] != b'\\' => {
                    // The program was stopped in the middle, and this is something new.
                    self.0 = State::Start(vec![ESCAPE]);
                }
                State::Picture {
                    kitty,
                    data,
                    too_long,
                    ending,
                } => {
                    let end = input.iter().position(|&byte| {
                        matches!(byte, ESCAPE | CANCEL | SUBSTITUTE) || byte == BELL && !*kitty
                    });
                    let mut finished = *ending;
                    if !finished {
                        let more = &input[..end.unwrap_or(input.len())];
                        *too_long |= data.len() + more.len() > MAX_LENGTH;
                        if *too_long {
                            *data = Vec::new();
                        } else {
                            data.extend_from_slice(more);
                        }
                        let Some(end) = end else {
                            *input = &[];
                            return None;
                        };
                        *input = &input[end..];
                        match input[0] {
                            ESCAPE => *ending = true,
                            BELL => finished = true,
                            _ => self.0 = State::Text,
                        }
                    }
                    *input = &input[1..];
                    if finished && let State::Picture { kitty, data, .. } = mem::take(&mut self.0) {
                        let part = if kitty {
                            Some(Kitty::parse(&data))
                        } else {
                            Iterm::parse(&data).map(Part::Iterm)
                        };
                        if part.is_some() {
                            return part;
                        }
                    }
                }
            }
        }
        None
    }
}

/// Splits at the first `separator`. Without one, everything is on the left.
fn split(data: &[u8], separator: u8) -> (&[u8], &[u8]) {
    match data.iter().position(|&byte| byte == separator) {
        Some(at) => (&data[..at], &data[at + 1..]),
        None => (data, &[]),
    }
}

/// <https://sw.kovidgoyal.net/kitty/graphics-protocol/>
#[derive(Clone, Debug, PartialEq)]
pub struct Kitty {
    pub action: u8,
    /// Bits per pixel, or 100 for PNG.
    pub format: u32,
    /// Where the data is. `d` is in the sequence itself.
    pub medium: u8,
    pub compressed: bool,
    /// Size of raw pixel data.
    pub width: u32,
    pub height: u32,
    pub id: u32,
    pub number: u32,
    pub placement: u32,
    pub quiet: u32,
    /// The next command continues the data of this one.
    pub more: bool,
    pub delete: u8,
    /// Left, top, width and height of the part to show. No width or height is all of it.
    pub crop: [u32; 4],
    pub columns: u32,
    pub rows: u32,
    pub keeps_cursor: bool,
}

impl Default for Kitty {
    fn default() -> Self {
        Self {
            action: b't',
            format: 32,
            medium: b'd',
            compressed: false,
            width: 0,
            height: 0,
            id: 0,
            number: 0,
            placement: 0,
            quiet: 0,
            more: false,
            delete: b'a',
            crop: [0; 4],
            columns: 0,
            rows: 0,
            keeps_cursor: false,
        }
    }
}

impl Kitty {
    fn parse(data: &[u8]) -> Part<'static> {
        let (settings, payload) = split(data, b';');
        let mut command = Self::default();
        for setting in settings.split(|&byte| byte == b',') {
            let ([key], value) = split(setting, b'=') else {
                continue;
            };
            let number = str::from_utf8(value)
                .ok()
                .and_then(|text| text.parse::<u32>().ok())
                .unwrap_or(0);
            let letter = value.first().copied().unwrap_or(0);
            match key {
                b'a' => command.action = letter,
                b'f' => command.format = number,
                b't' => command.medium = letter,
                b'o' => command.compressed = letter == b'z',
                b's' => command.width = number,
                b'v' => command.height = number,
                b'i' => command.id = number,
                b'I' => command.number = number,
                b'p' => command.placement = number,
                b'q' => command.quiet = number,
                b'm' => command.more = number == 1,
                b'd' => command.delete = letter,
                b'x' => command.crop[0] = number,
                b'y' => command.crop[1] = number,
                b'w' => command.crop[2] = number,
                b'h' => command.crop[3] = number,
                b'c' => command.columns = number,
                b'r' => command.rows = number,
                b'C' => command.keeps_cursor = number == 1,
                _ => {}
            }
        }
        Part::Kitty(command, payload.to_vec())
    }
}

/// <https://iterm2.com/documentation-images.html>
#[derive(Clone, Debug, PartialEq)]
pub enum Iterm {
    /// A whole picture.
    File(File, Vec<u8>),
    /// A picture that comes in parts.
    Begin(File),
    Part(Vec<u8>),
    End,
}

#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub width: Length,
    pub height: Length,
    pub keeps_ratio: bool,
    pub keeps_cursor: bool,
    /// Otherwise it is a download, which this terminal does not do.
    pub inline: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Length {
    Auto,
    Cells(f32),
    Pixels(f32),
    /// Of the terminal.
    Percent(f32),
}

impl Length {
    fn parse(text: &str) -> Self {
        let (number, unit): (&str, fn(f32) -> Self) = if let Some(number) = text.strip_suffix("px")
        {
            (number, Self::Pixels)
        } else if let Some(number) = text.strip_suffix('%') {
            (number, Self::Percent)
        } else {
            (text, Self::Cells)
        };
        match number.parse::<u16>() {
            Ok(number) if number > 0 => unit(number.into()),
            _ => Self::Auto,
        }
    }
}

impl Iterm {
    fn parse(data: &[u8]) -> Option<Self> {
        if data == b"FileEnd" {
            return Some(Self::End);
        }
        let (name, rest) = split(data, b'=');
        match name {
            b"File" => {
                let (settings, payload) = split(rest, b':');
                Some(Self::File(File::parse(settings), payload.to_vec()))
            }
            b"MultipartFile" => Some(Self::Begin(File::parse(rest))),
            b"FilePart" => Some(Self::Part(rest.to_vec())),
            _ => None,
        }
    }
}

impl File {
    fn parse(settings: &[u8]) -> Self {
        let mut file = Self {
            width: Length::Auto,
            height: Length::Auto,
            keeps_ratio: true,
            keeps_cursor: false,
            inline: false,
        };
        for setting in settings.split(|&byte| byte == b';') {
            let (key, value) = split(setting, b'=');
            let value = str::from_utf8(value).unwrap_or_default();
            match key {
                b"width" => file.width = Length::parse(value),
                b"height" => file.height = Length::parse(value),
                b"preserveAspectRatio" => file.keeps_ratio = value != "0",
                b"doNotMoveCursor" => file.keeps_cursor = value == "1",
                b"inline" => file.inline = value == "1",
                _ => {}
            }
        }
        file
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All parts, with neighboring text joined.
    fn scan(chunks: &[&[u8]]) -> Vec<Part<'static>> {
        let mut scanner = Scanner::default();
        let mut parts: Vec<Part> = Vec::new();
        for mut chunk in chunks.iter().copied() {
            while let Some(part) = scanner.next(&mut chunk) {
                match (parts.last_mut(), part) {
                    (Some(Part::Text(before)), Part::Text(text)) => {
                        before.to_mut().extend_from_slice(&text);
                    }
                    (_, Part::Text(text)) => parts.push(Part::Text(text.into_owned().into())),
                    (_, Part::Kitty(command, data)) => parts.push(Part::Kitty(command, data)),
                    (_, Part::Iterm(command)) => parts.push(Part::Iterm(command)),
                    (_, Part::Attributes) => parts.push(Part::Attributes),
                }
            }
        }
        parts
    }

    fn text(text: &'static str) -> Part<'static> {
        Part::Text(text.as_bytes().into())
    }

    #[test]
    fn finds_the_question_for_the_attributes() {
        // Other questions are for the emulator, also one that was stopped at its end.
        let output =
            b"a\x1b[4:3m\x1bP$qm\x1b\\b\x1bP$q q\x1b\\\x1bP$qm\x1b\x1bP$qm\x1b\\\x1bP$qm\x1b[1mc";
        let whole = [
            text("a\x1b[4:3m"),
            Part::Attributes,
            text("b\x1bP$q q\x1b\\\x1bP$qm\x1b"),
            Part::Attributes,
            text("\x1bP$qm\x1b[1mc"),
        ];
        for at in 0..output.len() {
            let (first, second) = output.split_at(at);
            assert_eq!(scan(&[first, second]), whole, "cut at {at}");
        }
        let bytes: Vec<&[u8]> = output.chunks(1).collect();
        assert_eq!(scan(&bytes), whole);
    }

    #[test]
    fn finds_pictures_however_the_output_is_cut() {
        let output = b"a\x1b[1mb\x1b]0;title\x07\x1b_Ga=T,i=7,f=100;QUJD\x1b\\c\x1b\x1b]1337;File=inline=1;width=50%:QQ==\x07d";
        let whole = scan(&[output]);
        let picture = Kitty {
            action: b'T',
            id: 7,
            format: 100,
            ..Kitty::default()
        };
        let file = File {
            width: Length::Percent(50.0),
            height: Length::Auto,
            keeps_ratio: true,
            keeps_cursor: false,
            inline: true,
        };
        assert_eq!(
            whole,
            [
                text("a\x1b[1mb\x1b]0;title\x07"),
                Part::Kitty(picture, b"QUJD".to_vec()),
                text("c\x1b"),
                Part::Iterm(Iterm::File(file, b"QQ==".to_vec())),
                text("d"),
            ]
        );
        let bytes: Vec<&[u8]> = output.chunks(1).collect();
        assert_eq!(scan(&bytes), whole);
        for at in 0..output.len() {
            let (first, second) = output.split_at(at);
            assert_eq!(scan(&[first, second]), whole, "cut at {at}");
        }
    }

    #[test]
    fn other_sequences_stay_as_they_are() {
        let output = "\x1b_other\x1b\\ \x1b]133;A\x07 \x1b]1338;x\x07 \x1b(B ğ\x1b[0m";
        assert_eq!(scan(&[output.as_bytes()]), [text(output)]);
    }

    #[test]
    fn a_stopped_program_does_not_swallow_what_follows() {
        assert_eq!(
            scan(&[b"\x1b_Ga=T;QUJD", b"QUJD\x1b[0mprompt"]),
            [text("\x1b[0mprompt")]
        );
        assert_eq!(scan(&[b"\x1b]1337;File=:QUJD\x18prompt"]), [text("prompt")]);
    }

    #[test]
    fn unknown_commands_of_iterm_are_dropped() {
        assert_eq!(scan(&[b"a\x1b]1337;SetMark\x1b\\b"]), [text("ab")]);
    }

    #[test]
    fn pictures_in_parts() {
        let parts = scan(&[
            b"\x1b]1337;MultipartFile=inline=1;height=3\x07\x1b]1337;FilePart=QUJD\x07",
            b"\x1b]1337;FileEnd\x07",
        ]);
        assert!(matches!(
            parts.as_slice(),
            [
                Part::Iterm(Iterm::Begin(File {
                    height: Length::Cells(3.0),
                    inline: true,
                    ..
                })),
                Part::Iterm(Iterm::Part(_)),
                Part::Iterm(Iterm::End),
            ]
        ));
    }
}
