//! Shortcuts inside the window: the list of commands, their default keys and the
//! `cmd+shift+d` notation used in the config file.

use std::collections::{BTreeMap, HashMap};

use gpui::{Action, App, KeyBinding};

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

/// Config name, command, default shortcuts.
const COMMANDS: &[(&str, Command, &[&str])] = &[
    ("new_tab", Command::NewTab, &["cmd+t"]),
    ("close_pane", Command::ClosePane, &["cmd+w"]),
    (
        "next_tab",
        Command::NextTab,
        &["ctrl+tab", "cmd+shift+right"],
    ),
    (
        "previous_tab",
        Command::PreviousTab,
        &["ctrl+shift+tab", "cmd+shift+left"],
    ),
    (
        "move_tab_right",
        Command::MoveTabRight,
        &["cmd+ctrl+shift+right"],
    ),
    (
        "move_tab_left",
        Command::MoveTabLeft,
        &["cmd+ctrl+shift+left"],
    ),
    ("tab_1", Command::SelectTab(0), &["cmd+1"]),
    ("tab_2", Command::SelectTab(1), &["cmd+2"]),
    ("tab_3", Command::SelectTab(2), &["cmd+3"]),
    ("tab_4", Command::SelectTab(3), &["cmd+4"]),
    ("tab_5", Command::SelectTab(4), &["cmd+5"]),
    ("tab_6", Command::SelectTab(5), &["cmd+6"]),
    ("tab_7", Command::SelectTab(6), &["cmd+7"]),
    ("tab_8", Command::SelectTab(7), &["cmd+8"]),
    ("last_tab", Command::LastTab, &["cmd+9"]),
    ("split_right", Command::SplitRight, &["cmd+d"]),
    ("split_down", Command::SplitDown, &["cmd+shift+d"]),
    (
        "focus_left",
        Command::Focus(Direction::Left),
        &["cmd+alt+left"],
    ),
    (
        "focus_right",
        Command::Focus(Direction::Right),
        &["cmd+alt+right"],
    ),
    ("focus_up", Command::Focus(Direction::Up), &["cmd+alt+up"]),
    (
        "focus_down",
        Command::Focus(Direction::Down),
        &["cmd+alt+down"],
    ),
    (
        "resize_left",
        Command::Resize(Direction::Left),
        &["cmd+ctrl+left"],
    ),
    (
        "resize_right",
        Command::Resize(Direction::Right),
        &["cmd+ctrl+right"],
    ),
    (
        "resize_up",
        Command::Resize(Direction::Up),
        &["cmd+ctrl+up"],
    ),
    (
        "resize_down",
        Command::Resize(Direction::Down),
        &["cmd+ctrl+down"],
    ),
    ("zoom_pane", Command::ZoomPane, &["cmd+shift+enter"]),
    ("copy", Command::Copy, &["cmd+c"]),
    ("paste", Command::Paste, &["cmd+v"]),
    ("select_all", Command::SelectAll, &["cmd+a"]),
    ("clear", Command::Clear, &["cmd+k"]),
    ("scroll_page_up", Command::ScrollPageUp, &["shift+pageup"]),
    (
        "scroll_page_down",
        Command::ScrollPageDown,
        &["shift+pagedown"],
    ),
    ("scroll_to_top", Command::ScrollToTop, &["cmd+home"]),
    ("scroll_to_bottom", Command::ScrollToBottom, &["cmd+end"]),
    (
        "increase_font",
        Command::IncreaseFont,
        &["cmd+=", "cmd++", "cmd+*"],
    ),
    ("decrease_font", Command::DecreaseFont, &["cmd+-"]),
    ("reset_font", Command::ResetFont, &["cmd+0"]),
    (
        "toggle_full_height",
        Command::ToggleFullHeight,
        &["cmd+enter"],
    ),
    ("open_config", Command::OpenConfig, &["cmd+,"]),
    ("hide", Command::Hide, &[]),
    ("quit", Command::Quit, &["cmd+q"]),
];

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

/// Shortcuts in GPUI's notation with their commands. Invalid entries are left out,
/// [`check`] reports them.
pub fn bindings(user: &BTreeMap<String, OneOrMany>) -> Vec<(String, Command)> {
    let mut result = Vec::new();
    for (name, command, defaults) in COMMANDS {
        let shortcuts = user
            .get(*name)
            .map_or_else(|| defaults.to_vec(), OneOrMany::entries);
        for shortcut in shortcuts {
            if let Ok(keystroke) = to_gpui(shortcut) {
                result.push((keystroke, *command));
            }
        }
    }
    result
}

/// Describes unknown command names, unreadable shortcuts and shortcuts used twice.
pub fn check(user: &BTreeMap<String, OneOrMany>) -> Vec<String> {
    let mut warnings = Vec::new();
    for (name, shortcuts) in user {
        if !COMMANDS.iter().any(|(known, ..)| known == name) {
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
        COMMANDS
            .iter()
            .find(|(_, candidate, _)| *candidate == command)
            .map_or("?", |(name, ..)| name)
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

/// Turns `cmd+shift+d` into GPUI's `cmd-shift-d`, with the modifiers in a fixed order
/// so equal shortcuts compare equal.
fn to_gpui(shortcut: &str) -> Result<String, String> {
    let invalid = |reason: &str| format!("\"{shortcut}\" {reason}");
    let compact: String = shortcut
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();

    // The plus key itself: "cmd++" or just "+".
    let (modifiers, key) = if compact == "+" {
        ("", "+")
    } else if let Some(modifiers) = compact.strip_suffix("++") {
        (modifiers, "+")
    } else {
        compact.rsplit_once('+').unwrap_or(("", &compact))
    };

    let (mut cmd, mut ctrl, mut alt, mut shift) = (false, false, false, false);
    for modifier in modifiers.split('+').filter(|part| !part.is_empty()) {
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
    keystroke.push_str(&key);
    Ok(keystroke)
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
}
