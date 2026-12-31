//! Turns key presses, pasted text and mouse events into the bytes a terminal
//! program expects.

use alacritty_terminal::term::TermMode;
use gpui::{Keystroke, Modifiers};

/// The bytes for a key press.
///
/// `None` means the key types text. Then macOS delivers it as text input, which keeps
/// dead keys, Option characters and input methods working.
pub fn encode_key(keystroke: &Keystroke, mode: TermMode, option_as_meta: bool) -> Option<Vec<u8>> {
    let modifiers = keystroke.modifiers;
    let key = keystroke.key.as_str();

    if modifiers.platform {
        // Line editing keys as in other Mac text fields.
        return match key {
            "left" => Some(b"\x01".to_vec()),
            "right" => Some(b"\x05".to_vec()),
            "backspace" => Some(b"\x15".to_vec()),
            _ => None,
        };
    }

    let kitty = mode.contains(TermMode::DISAMBIGUATE_ESC_CODES);
    let report_all = mode.contains(TermMode::REPORT_ALL_KEYS_AS_ESC);
    let plain = !(modifiers.control || modifiers.alt || modifiers.shift);

    let special = |code: u32, legacy: &[u8]| {
        Some(if report_all || kitty && (!plain || code == 27) {
            csi_u(code, modifiers)
        } else {
            legacy.to_vec()
        })
    };

    match key {
        "enter" if modifiers.shift || modifiers.alt => return special(13, b"\x1b\r"),
        "enter" => return special(13, b"\r"),
        "tab" if modifiers.shift => return special(9, b"\x1b[Z"),
        "tab" => return special(9, b"\t"),
        "backspace" if modifiers.alt => return special(127, b"\x1b\x7f"),
        "backspace" if modifiers.control => return special(127, b"\x08"),
        "backspace" => return special(127, b"\x7f"),
        "escape" if modifiers.alt => return special(27, b"\x1b\x1b"),
        "escape" => return special(27, b"\x1b"),
        "space" if modifiers.control => return special(32, b"\0"),
        "space" if modifiers.alt && option_as_meta => return special(32, b"\x1b "),
        // Option+Space types an invisible non-breaking space, which breaks commands.
        "space" if modifiers.alt => return Some(b" ".to_vec()),
        _ => {}
    }

    if let Some(bytes) = encode_function_key(key, modifiers, mode, kitty) {
        return Some(bytes);
    }

    let mut characters = key.chars();
    let (Some(character), None) = (characters.next(), characters.next()) else {
        return None;
    };
    if modifiers.control {
        if kitty {
            return Some(csi_u(u32::from(character), modifiers));
        }
        let mut bytes = Vec::new();
        if let Some(code) = control_code(character) {
            if modifiers.alt && option_as_meta {
                bytes.push(0x1b);
            }
            bytes.push(code);
        }
        // An empty result still swallows the key, so nothing is typed by accident.
        return Some(bytes);
    }
    if modifiers.alt && option_as_meta {
        if kitty {
            return Some(csi_u(u32::from(character), modifiers));
        }
        let mut text = String::from('\x1b');
        if modifiers.shift {
            text.extend(character.to_uppercase());
        } else {
            text.push(character);
        }
        return Some(text.into_bytes());
    }
    None
}

/// Cmd+Left and Cmd+Right as Vim knows them. The keys that shells understand change the
/// number under the cursor and scroll there.
pub fn line_key_for_vim(keystroke: &Keystroke) -> Option<Keystroke> {
    let key = match keystroke.key.as_str() {
        "left" => "home",
        "right" => "end",
        _ => return None,
    };
    keystroke.modifiers.platform.then(|| Keystroke {
        key: key.into(),
        ..Keystroke::default()
    })
}

fn encode_function_key(
    key: &str,
    modifiers: Modifiers,
    mode: TermMode,
    kitty: bool,
) -> Option<Vec<u8>> {
    let code = modifier_code(modifiers);

    // Word jumps, as Terminal.app and iTerm2 send them. Shells understand these.
    if !kitty && modifiers.alt && !modifiers.control && !modifiers.shift {
        match key {
            "left" => return Some(b"\x1bb".to_vec()),
            "right" => return Some(b"\x1bf".to_vec()),
            _ => {}
        }
    }

    let letter = match key {
        "up" => Some('A'),
        "down" => Some('B'),
        "right" => Some('C'),
        "left" => Some('D'),
        "home" => Some('H'),
        "end" => Some('F'),
        _ => None,
    };
    if let Some(letter) = letter {
        return Some(if code > 1 {
            format!("\x1b[1;{code}{letter}").into_bytes()
        } else if mode.contains(TermMode::APP_CURSOR) {
            format!("\x1bO{letter}").into_bytes()
        } else {
            format!("\x1b[{letter}").into_bytes()
        });
    }

    let letter = match key {
        "f1" => Some('P'),
        "f2" => Some('Q'),
        "f3" => Some('R'),
        "f4" => Some('S'),
        _ => None,
    };
    if let Some(letter) = letter {
        return Some(match (letter, code) {
            // With the kitty protocol this would look like a cursor position report.
            ('R', _) if kitty && code > 1 => format!("\x1b[13;{code}~").into_bytes(),
            (_, 1) => format!("\x1bO{letter}").into_bytes(),
            _ => format!("\x1b[1;{code}{letter}").into_bytes(),
        });
    }

    let number = match key {
        "insert" => 2,
        "delete" => 3,
        "pageup" => 5,
        "pagedown" => 6,
        "f5" => 15,
        "f6" => 17,
        "f7" => 18,
        "f8" => 19,
        "f9" => 20,
        "f10" => 21,
        "f11" => 23,
        "f12" => 24,
        "f13" => 25,
        "f14" => 26,
        "f15" => 28,
        "f16" => 29,
        "f17" => 31,
        "f18" => 32,
        "f19" => 33,
        "f20" => 34,
        _ => return None,
    };
    Some(if code > 1 {
        format!("\x1b[{number};{code}~").into_bytes()
    } else {
        format!("\x1b[{number}~").into_bytes()
    })
}

/// xterm's modifier parameter: 1 + shift + 2 * alt + 4 * control.
fn modifier_code(modifiers: Modifiers) -> u8 {
    1 + u8::from(modifiers.shift) + 2 * u8::from(modifiers.alt) + 4 * u8::from(modifiers.control)
}

fn csi_u(code: u32, modifiers: Modifiers) -> Vec<u8> {
    match modifier_code(modifiers) {
        1 => format!("\x1b[{code}u").into_bytes(),
        modifier => format!("\x1b[{code};{modifier}u").into_bytes(),
    }
}

fn control_code(character: char) -> Option<u8> {
    Some(match character.to_ascii_lowercase() {
        letter @ 'a'..='z' => letter as u8 & 0x1f,
        // The key labelled I on Turkish keyboards.
        'ı' => b'i' & 0x1f,
        '@' | '2' => 0x00,
        '[' | '3' => 0x1b,
        '\\' | '4' => 0x1c,
        ']' | '5' => 0x1d,
        '^' | '6' => 0x1e,
        '_' | '/' | '-' | '7' => 0x1f,
        '?' | '8' => 0x7f,
        _ => return None,
    })
}

pub fn encode_paste(text: &str, mode: TermMode) -> Vec<u8> {
    if mode.contains(TermMode::BRACKETED_PASTE) {
        // Without escape characters the text cannot end the bracketed paste early.
        let safe = text
            .replace('\x1b', "")
            .replace("\r\n", "\n")
            .replace('\n', "\r");
        format!("\x1b[200~{safe}\x1b[201~").into_bytes()
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}

/// Quotes a dropped file path for the shell.
pub fn quote_path(path: &str) -> String {
    let is_plain = |character: char| {
        character.is_alphanumeric() || matches!(character, '/' | '.' | '-' | '_' | '+' | ',' | '@')
    };
    if !path.is_empty() && path.chars().all(is_plain) {
        path.to_string()
    } else {
        format!("'{}'", path.replace('\'', r"'\''"))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MouseAction {
    Press(u8),
    Release(u8),
    /// Movement with the held button, 3 for none.
    Move(u8),
    WheelUp,
    WheelDown,
}

/// A mouse report for the cell at `column` and `line`, both starting at 0.
pub fn encode_mouse(
    action: MouseAction,
    column: usize,
    line: usize,
    modifiers: Modifiers,
    mode: TermMode,
) -> Option<Vec<u8>> {
    let modifier_bits = 4 * u8::from(modifiers.shift)
        + 8 * u8::from(modifiers.alt)
        + 16 * u8::from(modifiers.control);
    let (button, released) = match action {
        MouseAction::Press(button) => (button, false),
        MouseAction::Release(button) => (button, true),
        MouseAction::Move(button) => (button + 32, false),
        MouseAction::WheelUp => (64, false),
        MouseAction::WheelDown => (65, false),
    };

    if mode.contains(TermMode::SGR_MOUSE) {
        let end = if released { 'm' } else { 'M' };
        let button = button + modifier_bits;
        return Some(format!("\x1b[<{button};{};{}{end}", column + 1, line + 1).into_bytes());
    }

    // The old format sends 32 + value in one byte and cannot name the released button.
    let button = if released { 3 } else { button } + modifier_bits;
    let position = |value: usize| u8::try_from(value + 33).ok();
    Some(vec![
        0x1b,
        b'[',
        b'M',
        32 + button,
        position(column)?,
        position(line)?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(keystroke: &'static str, mode: TermMode) -> Option<String> {
        encode(keystroke, mode, false)
    }

    fn encode(keystroke: &'static str, mode: TermMode, option_as_meta: bool) -> Option<String> {
        encode_key(&Keystroke::parse(keystroke).unwrap(), mode, option_as_meta)
            .map(|bytes| String::from_utf8(bytes).unwrap())
    }

    const LEGACY: TermMode = TermMode::NONE;
    const KITTY: TermMode = TermMode::DISAMBIGUATE_ESC_CODES;

    #[test]
    fn text_is_left_to_the_input_method() {
        for key in ["a", "shift-a", "ğ", "ı", "alt-q", "space", "cmd-x"] {
            assert_eq!(press(key, LEGACY), None, "{key}");
        }
    }

    #[test]
    fn control_keys() {
        assert_eq!(press("ctrl-c", LEGACY).unwrap(), "\x03");
        assert_eq!(press("ctrl-shift-c", LEGACY).unwrap(), "\x03");
        assert_eq!(press("ctrl-space", LEGACY).unwrap(), "\0");
        assert_eq!(press("ctrl-[", LEGACY).unwrap(), "\x1b");
        assert_eq!(press("ctrl-ı", LEGACY).unwrap(), "\t");
        assert_eq!(press("ctrl-ğ", LEGACY).unwrap(), "");
    }

    #[test]
    fn enter_variants() {
        assert_eq!(press("enter", LEGACY).unwrap(), "\r");
        assert_eq!(press("shift-enter", LEGACY).unwrap(), "\x1b\r");
        assert_eq!(press("enter", KITTY).unwrap(), "\r");
        assert_eq!(press("shift-enter", KITTY).unwrap(), "\x1b[13;2u");
    }

    #[test]
    fn arrows() {
        assert_eq!(press("up", LEGACY).unwrap(), "\x1b[A");
        assert_eq!(press("up", TermMode::APP_CURSOR).unwrap(), "\x1bOA");
        assert_eq!(
            press("shift-up", TermMode::APP_CURSOR).unwrap(),
            "\x1b[1;2A"
        );
        assert_eq!(press("ctrl-left", LEGACY).unwrap(), "\x1b[1;5D");
        assert_eq!(press("alt-left", LEGACY).unwrap(), "\x1bb");
        assert_eq!(press("alt-left", KITTY).unwrap(), "\x1b[1;3D");
        assert_eq!(press("cmd-left", LEGACY).unwrap(), "\x01");
    }

    #[test]
    fn line_keys_for_vim() {
        let press = |keystroke, mode| {
            let key = line_key_for_vim(&Keystroke::parse(keystroke).unwrap())?;
            Some(String::from_utf8(encode_key(&key, mode, false)?).unwrap())
        };
        assert_eq!(press("cmd-left", LEGACY).unwrap(), "\x1b[H");
        assert_eq!(press("cmd-right", KITTY).unwrap(), "\x1b[F");
        assert_eq!(press("cmd-left", TermMode::APP_CURSOR).unwrap(), "\x1bOH");
        for key in ["left", "alt-right", "cmd-up", "cmd-backspace"] {
            assert_eq!(press(key, LEGACY), None, "{key}");
        }
    }

    #[test]
    fn function_keys() {
        assert_eq!(press("f1", LEGACY).unwrap(), "\x1bOP");
        assert_eq!(press("shift-f1", LEGACY).unwrap(), "\x1b[1;2P");
        assert_eq!(press("f5", LEGACY).unwrap(), "\x1b[15~");
        assert_eq!(press("f12", LEGACY).unwrap(), "\x1b[24~");
        assert_eq!(press("delete", LEGACY).unwrap(), "\x1b[3~");
        assert_eq!(press("ctrl-delete", LEGACY).unwrap(), "\x1b[3;5~");
    }

    #[test]
    fn option_as_meta() {
        assert_eq!(encode("alt-f", LEGACY, true).unwrap(), "\x1bf");
        assert_eq!(encode("alt-shift-f", LEGACY, true).unwrap(), "\x1bF");
        assert_eq!(encode("ctrl-alt-f", LEGACY, true).unwrap(), "\x1b\x06");
        assert_eq!(encode("alt-space", LEGACY, false).unwrap(), " ");
    }

    #[test]
    fn kitty_protocol() {
        assert_eq!(press("escape", KITTY).unwrap(), "\x1b[27u");
        assert_eq!(press("ctrl-c", KITTY).unwrap(), "\x1b[99;5u");
        assert_eq!(press("shift-tab", KITTY).unwrap(), "\x1b[9;2u");
        assert_eq!(press("a", KITTY), None);
        let all = KITTY | TermMode::REPORT_ALL_KEYS_AS_ESC;
        assert_eq!(press("enter", all).unwrap(), "\x1b[13u");
    }

    #[test]
    fn paste() {
        assert_eq!(encode_paste("a\r\nb\nc", LEGACY), b"a\rb\rc");
        assert_eq!(
            encode_paste("a\x1b[201~b", TermMode::BRACKETED_PASTE),
            b"\x1b[200~a[201~b\x1b[201~"
        );
    }

    #[test]
    fn paths() {
        assert_eq!(quote_path("/tmp/a-b.txt"), "/tmp/a-b.txt");
        assert_eq!(quote_path("/tmp/a b"), "'/tmp/a b'");
        assert_eq!(quote_path("/tmp/it's"), r"'/tmp/it'\''s'");
    }

    #[test]
    fn mouse_reports() {
        let none = Modifiers::default();
        let sgr = TermMode::SGR_MOUSE;
        let report = |action, mode| encode_mouse(action, 4, 9, none, mode).unwrap();
        assert_eq!(report(MouseAction::Press(0), sgr), b"\x1b[<0;5;10M");
        assert_eq!(report(MouseAction::Release(0), sgr), b"\x1b[<0;5;10m");
        assert_eq!(report(MouseAction::WheelUp, sgr), b"\x1b[<64;5;10M");
        assert_eq!(report(MouseAction::Move(0), sgr), b"\x1b[<32;5;10M");
        assert_eq!(
            report(MouseAction::Press(0), LEGACY),
            [0x1b, b'[', b'M', 32, 37, 42]
        );
        assert_eq!(
            encode_mouse(MouseAction::Press(0), 500, 0, none, LEGACY),
            None
        );
    }
}
