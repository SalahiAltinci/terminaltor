//! The system-wide shortcut that shows and hides the window.

use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use global_hotkey::{
    Error, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{HotKey, Modifiers},
};
use gpui::Keystroke;

use crate::{
    keymap,
    panel::{self, KeyPress},
};

/// Name of this shortcut in the config file. The commands of the window have their own
/// names, see [`keymap::GROUPS`].
pub const NAME: &str = "hotkey";
pub const DEFAULT: &str = "ctrl+f12";

/// Position on the keyboard and name in the config file. macOS registers system-wide
/// shortcuts by position, so the names are those of a US keyboard.
#[rustfmt::skip]
const KEYS: &[(u16, &str)] = &[
    (0x00, "a"), (0x0b, "b"), (0x08, "c"), (0x02, "d"), (0x0e, "e"), (0x03, "f"),
    (0x05, "g"), (0x04, "h"), (0x22, "i"), (0x26, "j"), (0x28, "k"), (0x25, "l"),
    (0x2e, "m"), (0x2d, "n"), (0x1f, "o"), (0x23, "p"), (0x0c, "q"), (0x0f, "r"),
    (0x01, "s"), (0x11, "t"), (0x20, "u"), (0x09, "v"), (0x0d, "w"), (0x07, "x"),
    (0x10, "y"), (0x06, "z"),
    (0x1d, "0"), (0x12, "1"), (0x13, "2"), (0x14, "3"), (0x15, "4"), (0x17, "5"),
    (0x16, "6"), (0x1a, "7"), (0x1c, "8"), (0x19, "9"),
    (0x32, "backquote"), (0x0a, "intlbackslash"), (0x1b, "minus"), (0x18, "equal"),
    (0x21, "bracketleft"), (0x1e, "bracketright"), (0x2a, "backslash"),
    (0x29, "semicolon"), (0x27, "quote"), (0x2b, "comma"), (0x2f, "period"),
    (0x2c, "slash"),
    (0x7a, "f1"), (0x78, "f2"), (0x63, "f3"), (0x76, "f4"), (0x60, "f5"), (0x61, "f6"),
    (0x62, "f7"), (0x64, "f8"), (0x65, "f9"), (0x6d, "f10"), (0x67, "f11"), (0x6f, "f12"),
    (0x69, "f13"), (0x6b, "f14"), (0x71, "f15"), (0x6a, "f16"), (0x40, "f17"),
    (0x4f, "f18"), (0x50, "f19"), (0x5a, "f20"),
    (0x7b, "left"), (0x7c, "right"), (0x7d, "down"), (0x7e, "up"),
    (0x31, "space"), (0x30, "tab"), (0x24, "enter"), (0x35, "escape"),
    (0x33, "backspace"), (0x75, "delete"), (0x73, "home"), (0x77, "end"),
    (0x74, "pageup"), (0x79, "pagedown"),
];

pub struct Hotkeys {
    manager: Option<GlobalHotKeyManager>,
    registered: Vec<HotKey>,
}

impl Hotkeys {
    /// Must run on the main thread. The receiver gets one message per key press.
    pub fn new() -> (Self, UnboundedReceiver<()>) {
        let (sender, receiver) = unbounded();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.state() == HotKeyState::Pressed {
                // Fails only while the app quits.
                let _ = sender.unbounded_send(());
            }
        }));
        let hotkeys = Self {
            manager: GlobalHotKeyManager::new().ok(),
            registered: Vec::new(),
        };
        (hotkeys, receiver)
    }

    /// Replaces the shortcuts and describes the ones that do not work.
    pub fn set(&mut self, shortcuts: &[&str]) -> Vec<String> {
        let Some(manager) = &self.manager else {
            return vec!["macOS refused system-wide shortcuts".into()];
        };
        for hotkey in self.registered.drain(..) {
            // It was registered by us, so there is nothing to handle.
            let _ = manager.unregister(hotkey);
        }
        let mut warnings = Vec::new();
        for shortcut in shortcuts {
            match parse(shortcut) {
                Err(problem) => warnings.push(format!("hotkey: {problem}")),
                Ok(hotkey) => match manager.register(hotkey) {
                    Ok(()) => self.registered.push(hotkey),
                    Err(Error::AlreadyRegistered(_)) => {
                        warnings.push(format!("hotkey: another app already uses {shortcut}"));
                    }
                    Err(error) => warnings.push(format!("hotkey: {shortcut}: {error}")),
                },
            }
        }
        warnings
    }
}

/// Writes a key press the way the config file does, or says why it cannot be used.
/// Without the native key press the name of the typed key has to do.
pub fn from_keystroke(typed: &Keystroke, press: Option<&KeyPress>) -> Result<String, String> {
    let key = match press {
        Some(press) => KEYS
            .iter()
            .find(|(code, _)| *code == press.code)
            .map(|(_, name)| *name)
            .ok_or("That key cannot be a system-wide shortcut")?,
        None => &typed.key,
    };
    let held = &typed.modifiers;
    // GPUI drops shift when it changes the character, such as 7 to /.
    let shift = press.map_or(held.shift, |press| press.shift);
    let shortcut = keymap::join([held.platform, held.control, held.alt, shift], key);
    parse(&shortcut)?;
    Ok(shortcut)
}

/// Whether two shortcuts mean the same keys, however they are written.
pub fn same(one: &str, other: &str) -> bool {
    matches!((parse(one), parse(other)), (Ok(one), Ok(other)) if one == other)
}

/// The shortcut with the character that the user's keyboard has in that position.
pub fn pretty(shortcut: &str) -> String {
    let (modifiers, key) = keymap::split(shortcut);
    let key = key.to_lowercase();
    let printed = KEYS
        .iter()
        .find(|(_, name)| *name == key)
        .and_then(|(code, _)| panel::character_at(*code))
        .unwrap_or(key);
    keymap::pretty(&[modifiers, vec![printed]].concat().join("+"))
}

fn parse(shortcut: &str) -> Result<HotKey, String> {
    let hotkey: HotKey = shortcut
        .parse()
        .map_err(|_| format!("\"{shortcut}\" is not a shortcut"))?;
    let is_function_key = hotkey
        .key
        .to_string()
        .strip_prefix('F')
        .is_some_and(|number| number.parse::<u8>().is_ok());
    let types_text = !hotkey
        .mods
        .intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META);
    if types_text && !is_function_key {
        return Err(format!("\"{shortcut}\" needs cmd, ctrl or alt"));
    }
    Ok(hotkey)
}

#[cfg(test)]
mod tests {
    use global_hotkey::hotkey::Code;

    use super::*;

    #[test]
    fn reads_shortcuts() {
        let default = parse("ctrl+f12").unwrap();
        assert_eq!((default.mods, default.key), (Modifiers::CONTROL, Code::F12));
        assert_eq!(parse("alt+space").unwrap().key, Code::Space);
        assert_eq!(
            parse("cmd+shift+t").unwrap().mods,
            Modifiers::META | Modifiers::SHIFT
        );
        assert_eq!(parse("ctrl+backquote").unwrap().key, Code::Backquote);
        assert_eq!(
            parse("ctrl+intlbackslash").unwrap().key,
            Code::IntlBackslash
        );
        assert_eq!(parse("f12").unwrap().key, Code::F12);
    }

    #[test]
    fn refuses_keys_you_need_for_typing() {
        assert!(parse("a").is_err());
        assert!(parse("shift+a").is_err());
        assert!(parse("space").is_err());
        assert!(parse("ctrl+nonsense").is_err());
    }
    #[test]
    fn every_key_name_is_known() {
        for (_, name) in KEYS {
            assert!(parse(&format!("ctrl+{name}")).is_ok(), "{name}");
        }
    }

    #[test]
    fn records_the_position_of_the_key() {
        // The key left of 1 on a Turkish keyboard.
        let typed = Keystroke::parse("ctrl-\"").unwrap();
        let press = KeyPress {
            code: 0x0a,
            shift: false,
            repeated: false,
        };
        let shortcut = from_keystroke(&typed, Some(&press)).unwrap();
        assert_eq!(shortcut, "ctrl+intlbackslash");
        assert!(same(&shortcut, "Control+IntlBackslash"));
        assert!(!same(&shortcut, "ctrl+backquote"));

        let plain = Keystroke::parse("a").unwrap();
        assert!(from_keystroke(&plain, None).is_err());
    }
}
