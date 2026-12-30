//! Shortcuts inside the window: the list of commands, their default keys and the
//! `cmd+shift+d` notation used in the config file.

use std::collections::{BTreeMap, HashMap};

use gpui::{Action, App, KeyBinding, Keystroke};

use crate::{config::OneOrMany, panes::Direction};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    NewTab,
    ClosePane,
    NextTab,
    PreviousTab,
    MoveTabRight,
    MoveTabLeft,
    SelectTab(usize),
    LastTab,
    RenameTab,
    SplitRight,
    SplitDown,
    Focus(Direction),
    Resize(Direction),
    ZoomPane,
    Copy,
    Paste,
    SelectAll,
    Clear,
    ScrollPageUp,
    ScrollPageDown,
    ScrollToTop,
    ScrollToBottom,
    Find,
    FindAbove,
    FindBelow,
    IncreaseFont,
    DecreaseFont,
    ResetFont,
    ToggleFullHeight,
    OpenConfig,
    Hide,
    Quit,
}

/// The one GPUI action of the app. It carries the command to run.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = terminaltor, no_json)]
pub struct Run(pub Command);

impl Command {
    /// Whether holding the keys down runs the command again and again. Commands that
    /// open, close or switch something run once per press.
    pub fn repeats(self) -> bool {
        !matches!(
            self,
            Self::NewTab
                | Self::ClosePane
                | Self::RenameTab
                | Self::SplitRight
                | Self::SplitDown
                | Self::ZoomPane
                | Self::ToggleFullHeight
                | Self::Find
                | Self::OpenConfig
                | Self::Hide
                | Self::Quit
        )
    }
}

pub struct Entry {
    /// Name in the config file.
    pub name: &'static str,
    /// Name on the settings screen.
    pub label: &'static str,
    pub command: Command,
    pub defaults: &'static [&'static str],
}

const fn entry(
    name: &'static str,
    label: &'static str,
    command: Command,
    defaults: &'static [&'static str],
) -> Entry {
    Entry {
        name,
        label,
        command,
        defaults,
    }
}

/// All commands, grouped the way the settings screen shows them.
pub const GROUPS: &[(&str, &[Entry])] = &[
    (
        "Tabs",
        &[
            entry("new_tab", "New tab", Command::NewTab, &["cmd+t"]),
            entry(
                "close_pane",
                "Close pane, or tab with one pane",
                Command::ClosePane,
                &["cmd+w"],
            ),
            entry(
                "rename_tab",
                "Rename tab",
                Command::RenameTab,
                &["cmd+shift+r"],
            ),
            entry(
                "next_tab",
                "Next tab",
                Command::NextTab,
                &["ctrl+tab", "cmd+shift+right"],
            ),
            entry(
                "previous_tab",
                "Previous tab",
                Command::PreviousTab,
                &["ctrl+shift+tab", "cmd+shift+left"],
            ),
            entry(
                "move_tab_right",
                "Move tab right",
                Command::MoveTabRight,
                &["cmd+ctrl+shift+right"],
            ),
            entry(
                "move_tab_left",
                "Move tab left",
                Command::MoveTabLeft,
                &["cmd+ctrl+shift+left"],
            ),
            entry("tab_1", "Go to tab 1", Command::SelectTab(0), &["cmd+1"]),
            entry("tab_2", "Go to tab 2", Command::SelectTab(1), &["cmd+2"]),
            entry("tab_3", "Go to tab 3", Command::SelectTab(2), &["cmd+3"]),
            entry("tab_4", "Go to tab 4", Command::SelectTab(3), &["cmd+4"]),
            entry("tab_5", "Go to tab 5", Command::SelectTab(4), &["cmd+5"]),
            entry("tab_6", "Go to tab 6", Command::SelectTab(5), &["cmd+6"]),
            entry("tab_7", "Go to tab 7", Command::SelectTab(6), &["cmd+7"]),
            entry("tab_8", "Go to tab 8", Command::SelectTab(7), &["cmd+8"]),
            entry(
                "last_tab",
                "Go to the last tab",
                Command::LastTab,
                &["cmd+9"],
            ),
        ],
    ),
    (
        "Panes",
        &[
            entry(
                "split_right",
                "Split right",
                Command::SplitRight,
                &["cmd+d"],
            ),
            entry(
                "split_down",
                "Split down",
                Command::SplitDown,
                &["cmd+shift+d"],
            ),
            entry(
                "focus_left",
                "Go to the pane on the left",
                Command::Focus(Direction::Left),
                &["cmd+alt+left"],
            ),
            entry(
                "focus_right",
                "Go to the pane on the right",
                Command::Focus(Direction::Right),
                &["cmd+alt+right"],
            ),
            entry(
                "focus_up",
                "Go to the pane above",
                Command::Focus(Direction::Up),
                &["cmd+alt+up"],
            ),
            entry(
                "focus_down",
                "Go to the pane below",
                Command::Focus(Direction::Down),
                &["cmd+alt+down"],
            ),
            entry(
                "resize_left",
                "Move the divider left",
                Command::Resize(Direction::Left),
                &["cmd+ctrl+left"],
            ),
            entry(
                "resize_right",
                "Move the divider right",
                Command::Resize(Direction::Right),
                &["cmd+ctrl+right"],
            ),
            entry(
                "resize_up",
                "Move the divider up",
                Command::Resize(Direction::Up),
                &["cmd+ctrl+up"],
            ),
            entry(
                "resize_down",
                "Move the divider down",
                Command::Resize(Direction::Down),
                &["cmd+ctrl+down"],
            ),
            entry(
                "zoom_pane",
                "Show only this pane, and back",
                Command::ZoomPane,
                &["cmd+shift+enter"],
            ),
        ],
    ),
    (
        "Text",
        &[
            entry("copy", "Copy", Command::Copy, &["cmd+c"]),
            entry("paste", "Paste", Command::Paste, &["cmd+v"]),
            entry("select_all", "Select all", Command::SelectAll, &["cmd+a"]),
            entry("clear", "Clear", Command::Clear, &["cmd+k"]),
            entry(
                "scroll_page_up",
                "Scroll one page up",
                Command::ScrollPageUp,
                &["shift+pageup"],
            ),
            entry(
                "scroll_page_down",
                "Scroll one page down",
                Command::ScrollPageDown,
                &["shift+pagedown"],
            ),
            entry(
                "scroll_to_top",
                "Scroll to the top",
                Command::ScrollToTop,
                &["cmd+home"],
            ),
            entry(
                "scroll_to_bottom",
                "Scroll to the bottom",
                Command::ScrollToBottom,
                &["cmd+end"],
            ),
            entry("find", "Find", Command::Find, &["cmd+f"]),
            entry(
                "find_above",
                "Go to the match above",
                Command::FindAbove,
                &["cmd+shift+g"],
            ),
            entry(
                "find_below",
                "Go to the match below",
                Command::FindBelow,
                &["cmd+g"],
            ),
            entry(
                "increase_font",
                "Bigger text",
                Command::IncreaseFont,
                &["cmd+=", "cmd++", "cmd+*"],
            ),
            entry(
                "decrease_font",
                "Smaller text",
                Command::DecreaseFont,
                &["cmd+-"],
            ),
            entry(
                "reset_font",
                "Normal text size",
                Command::ResetFont,
                &["cmd+0"],
            ),
        ],
    ),
    (
        "Window",
        &[
            entry(
                "toggle_full_height",
                "Full height, and back",
                Command::ToggleFullHeight,
                &["cmd+enter"],
            ),
            entry("open_config", "Settings", Command::OpenConfig, &["cmd+,"]),
            entry("hide", "Hide", Command::Hide, &[]),
            entry("quit", "Quit", Command::Quit, &["cmd+q"]),
        ],
    ),
];

fn entries() -> impl Iterator<Item = &'static Entry> {
    GROUPS.iter().flat_map(|(_, entries)| *entries)
}

pub fn find(name: &str) -> Option<&'static Entry> {
    entries().find(|entry| entry.name == name)
}

const NAMED_KEYS: &[&str] = &[
    "backspace",
    "delete",
    "down",
    "end",
    "enter",
    "escape",
    "home",
    "insert",
    "left",
    "pagedown",
    "pageup",
    "right",
    "space",
    "tab",
    "up",
];

/// The shortcuts of a command as the config file writes them.
pub fn shortcuts<'a>(user: &'a BTreeMap<String, OneOrMany>, entry: &Entry) -> Vec<&'a str> {
    user.get(entry.name)
        .map_or_else(|| entry.defaults.to_vec(), OneOrMany::entries)
}

/// Shortcuts in GPUI's notation with their commands. Invalid entries are left out,
/// [`check`] reports them.
pub fn bindings(user: &BTreeMap<String, OneOrMany>) -> Vec<(String, Command)> {
    let mut result = Vec::new();
    for entry in entries() {
        for shortcut in shortcuts(user, entry) {
            if let Ok(keystroke) = to_gpui(shortcut) {
                result.push((keystroke, entry.command));
            }
        }
    }
    result
}

/// The command that has this shortcut.
pub fn owner(user: &BTreeMap<String, OneOrMany>, shortcut: &str) -> Option<&'static Entry> {
    entries().find(|entry| {
        shortcuts(user, entry)
            .iter()
            .any(|candidate| same(candidate, shortcut))
    })
}

/// Whether two shortcuts mean the same keys, however they are written.
pub fn same(one: &str, other: &str) -> bool {
    matches!((to_gpui(one), to_gpui(other)), (Ok(one), Ok(other)) if one == other)
}

/// Describes unknown command names, unreadable shortcuts and shortcuts used twice.
pub fn check(user: &BTreeMap<String, OneOrMany>) -> Vec<String> {
    let mut warnings = Vec::new();
    for (name, shortcuts) in user {
        if find(name).is_none() {
            warnings.push(format!("keys.{name}: there is no such command"));
            continue;
        }
        for shortcut in shortcuts.entries() {
            if let Err(problem) = to_gpui(shortcut) {
                warnings.push(format!("keys.{name}: {problem}"));
            }
        }
    }

    let name_of = |command: Command| {
        entries()
            .find(|entry| entry.command == command)
            .map_or("?", |entry| entry.name)
    };
    let mut owners: HashMap<String, Command> = HashMap::new();
    for (keystroke, command) in bindings(user) {
        match owners.get(&keystroke) {
            Some(owner) if *owner != command => warnings.push(format!(
                "{} is used by both {} and {}",
                keystroke.replace('-', "+"),
                name_of(*owner),
                name_of(command)
            )),
            _ => {
                owners.insert(keystroke, command);
            }
        }
    }
    warnings
}

/// Replaces all shortcuts of the app.
pub fn install(user: &BTreeMap<String, OneOrMany>, cx: &mut App) {
    let bindings: Vec<KeyBinding> = bindings(user)
        .into_iter()
        .filter_map(|(keystroke, command)| {
            KeyBinding::load(&keystroke, Box::new(Run(command)), None, false, None, cx).ok()
        })
        .collect();
    cx.clear_key_bindings();
    cx.bind_keys(bindings);
}

/// Writes a key press the way the config file does, or says why it cannot be a shortcut.
pub fn from_keystroke(typed: &Keystroke) -> Result<String, String> {
    let held = &typed.modifiers;
    let shortcut = join(
        [held.platform, held.control, held.alt, held.shift],
        &typed.key,
    );
    let expected = keystroke(
        [held.platform, held.control, held.alt, held.shift],
        &typed.key,
    );
    // Reading it back must give the same keys, or the shortcut would never fire.
    if held.function || to_gpui(&shortcut)? != expected {
        return Err(format!("{} cannot be a shortcut", pretty(&shortcut)));
    }
    Ok(shortcut)
}

/// Joins the held modifiers (cmd, ctrl, alt, shift) and the key with `+`.
pub fn join(held: [bool; 4], key: &str) -> String {
    let mut parts: Vec<&str> = ["cmd", "ctrl", "alt", "shift"]
        .into_iter()
        .zip(held)
        .filter_map(|(name, held)| held.then_some(name))
        .collect();
    parts.push(key);
    parts.join("+")
}

/// Turns `cmd+shift+left` into `Cmd+Shift+←` for the screen.
pub fn pretty(shortcut: &str) -> String {
    let (modifiers, key) = split(shortcut);
    let mut parts: Vec<String> = modifiers
        .iter()
        .map(|modifier| match modifier.to_ascii_lowercase().as_str() {
            "alt" | "option" | "opt" => "Option".into(),
            "command" | "super" => "Cmd".into(),
            "control" => "Ctrl".into(),
            other => capitalized(other),
        })
        .collect();
    parts.push(match key.to_lowercase().as_str() {
        "left" => "←".into(),
        "right" => "→".into(),
        "up" => "↑".into(),
        "down" => "↓".into(),
        "pageup" => "Page Up".into(),
        "pagedown" => "Page Down".into(),
        "escape" => "Esc".into(),
        other => capitalized(other),
    });
    parts.join("+")
}

/// Only the 26 basic letters change, so ı and i stay different.
fn capitalized(text: &str) -> String {
    let mut characters = text.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_ascii_uppercase().to_string() + characters.as_str()
    })
}

/// Splits `cmd+shift+d` into its modifiers and the key, which can be the plus key itself.
pub fn split(shortcut: &str) -> (Vec<String>, String) {
    let compact: String = shortcut
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    let (modifiers, key) = if compact == "+" {
        ("", "+")
    } else if let Some(modifiers) = compact.strip_suffix("++") {
        (modifiers, "+")
    } else {
        compact.rsplit_once('+').unwrap_or(("", &compact))
    };
    let modifiers = modifiers
        .split('+')
        .filter(|part| !part.is_empty())
        .map(String::from)
        .collect();
    (modifiers, key.to_string())
}

/// Turns `cmd+shift+d` into GPUI's `cmd-shift-d`, with the modifiers in a fixed order
/// so equal shortcuts compare equal.
fn to_gpui(shortcut: &str) -> Result<String, String> {
    let invalid = |reason: &str| format!("\"{shortcut}\" {reason}");
    let (modifiers, key) = split(shortcut);

    let (mut cmd, mut ctrl, mut alt, mut shift) = (false, false, false, false);
    for modifier in &modifiers {
        match modifier.to_ascii_lowercase().as_str() {
            "cmd" | "command" | "super" => cmd = true,
            "ctrl" | "control" => ctrl = true,
            "alt" | "option" | "opt" => alt = true,
            "shift" => shift = true,
            _ => return Err(invalid(&format!("has an unknown modifier \"{modifier}\""))),
        }
    }

    let key = match key.to_lowercase().as_str() {
        "plus" => "+".to_string(),
        "minus" => "-".to_string(),
        "comma" => ",".to_string(),
        "esc" => "escape".to_string(),
        "return" => "enter".to_string(),
        other => other.to_string(),
    };
    let is_function_key = key
        .strip_prefix('f')
        .and_then(|number| number.parse::<u8>().ok())
        .is_some_and(|number| (1..=35).contains(&number));
    if key.chars().count() != 1 && !NAMED_KEYS.contains(&key.as_str()) && !is_function_key {
        return Err(invalid("does not end with a known key"));
    }
    if !(cmd || ctrl || alt || is_function_key || shift && key.chars().count() > 1) {
        return Err(invalid(
            "needs cmd, ctrl or alt, or you could not type that key",
        ));
    }

    Ok(keystroke([cmd, ctrl, alt, shift], &key))
}

fn keystroke([cmd, ctrl, alt, shift]: [bool; 4], key: &str) -> String {
    let mut keystroke = String::new();
    for (pressed, name) in [
        (ctrl, "ctrl-"),
        (alt, "alt-"),
        (cmd, "cmd-"),
        (shift, "shift-"),
    ] {
        if pressed {
            keystroke.push_str(name);
        }
    }
    keystroke.push_str(key);
    keystroke
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(entries: &[(&str, &str)]) -> BTreeMap<String, OneOrMany> {
        entries
            .iter()
            .map(|(name, shortcut)| (name.to_string(), OneOrMany::One(shortcut.to_string())))
            .collect()
    }

    #[test]
    fn converts_notation() {
        assert_eq!(to_gpui("cmd+shift+d").unwrap(), "cmd-shift-d");
        assert_eq!(to_gpui("Shift + CMD + D").unwrap(), "cmd-shift-d");
        assert_eq!(to_gpui("option+cmd+left").unwrap(), "alt-cmd-left");
        assert_eq!(to_gpui("cmd++").unwrap(), "cmd-+");
        assert_eq!(to_gpui("cmd+plus").unwrap(), "cmd-+");
        assert_eq!(to_gpui("cmd+-").unwrap(), "cmd--");
        assert_eq!(to_gpui("f5").unwrap(), "f5");
    }

    #[test]
    fn every_shortcut_parses_in_gpui() {
        for (keystroke, _) in bindings(&BTreeMap::new()) {
            let parsed = gpui::Keystroke::parse(String::leak(keystroke.clone()));
            assert!(parsed.is_ok(), "{keystroke}");
        }
    }

    #[test]
    fn rejects_unusable_shortcuts() {
        assert!(to_gpui("d").is_err());
        assert!(to_gpui("shift+d").is_err());
        assert!(to_gpui("hyper+d").is_err());
        assert!(to_gpui("cmd+banana").is_err());
        assert!(to_gpui("cmd+").is_err());
    }

    #[test]
    fn defaults_have_no_conflicts() {
        assert_eq!(check(&BTreeMap::new()), Vec::<String>::new());
    }

    #[test]
    fn user_keys_replace_defaults_and_can_be_removed() {
        let keys = user(&[("new_tab", "cmd+n"), ("quit", "")]);
        let bindings = bindings(&keys);
        assert!(bindings.contains(&("cmd-n".into(), Command::NewTab)));
        assert!(!bindings.iter().any(|(key, _)| key == "cmd-t"));
        assert!(
            !bindings
                .iter()
                .any(|(_, command)| *command == Command::Quit)
        );
        assert!(check(&keys).is_empty());
    }

    #[test]
    fn reports_conflicts_and_typos() {
        let warnings = check(&user(&[("new_tab", "cmd+w"), ("nwe_tab", "cmd+n")]));
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("new_tab") && w.contains("close_pane"))
        );
        assert!(warnings.iter().any(|w| w.contains("nwe_tab")));
    }
    fn typed(keys: &'static str) -> Result<String, String> {
        from_keystroke(&Keystroke::parse(keys).unwrap())
    }

    #[test]
    fn records_key_presses_in_the_notation_of_the_config() {
        assert_eq!(typed("cmd-shift-d").unwrap(), "cmd+shift+d");
        assert_eq!(typed("ctrl-tab").unwrap(), "ctrl+tab");
        assert_eq!(typed("cmd-+").unwrap(), "cmd++");
        assert_eq!(typed("cmd--").unwrap(), "cmd+-");
        assert_eq!(typed("cmd-ş").unwrap(), "cmd+ş");
        assert_eq!(typed("f5").unwrap(), "f5");
        assert!(typed("d").is_err());
        assert!(typed("cmd-fn-d").is_err());
    }

    #[test]
    fn refuses_a_key_press_that_would_be_read_back_as_another_one() {
        // Shift with ı on a Turkish keyboard: the key arrives as a capital I without shift.
        let mut press = Keystroke::parse("cmd-i").unwrap();
        press.key = "I".into();
        assert!(from_keystroke(&press).is_err());
    }

    #[test]
    fn shows_shortcuts_like_the_keyboard() {
        assert_eq!(pretty("cmd+shift+left"), "Cmd+Shift+←");
        assert_eq!(pretty("ctrl+alt+t"), "Ctrl+Option+T");
        assert_eq!(pretty("cmd++"), "Cmd++");
        assert_eq!(pretty("cmd+ı"), "Cmd+ı");
        assert_eq!(pretty("ctrl+f12"), "Ctrl+F12");
    }

    #[test]
    fn finds_the_owner_of_a_shortcut() {
        let keys = user(&[("new_tab", "cmd+n")]);
        assert_eq!(owner(&keys, "cmd+n").unwrap().name, "new_tab");
        assert_eq!(owner(&keys, "shift+cmd+d").unwrap().name, "split_down");
        assert!(owner(&keys, "cmd+t").is_none());
    }

    #[test]
    fn names_are_unique() {
        for entry in entries() {
            assert_eq!(entries().filter(|it| it.name == entry.name).count(), 1);
        }
    }
}
