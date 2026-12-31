//! Loads `~/.config/terminaltor/config.toml`.
//!
//! A broken file never stops the terminal: every problem becomes a warning that
//! the window shows, and the affected setting keeps its default.

use std::{
    collections::BTreeMap,
    env, fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use serde::Deserialize;
use toml_edit::{Array, DocumentMut, Item, TableLike, Value};

use crate::{hotkey, keymap};

pub const DEFAULT_CONFIG: &str = include_str!("../assets/default_config.toml");

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    /// System-wide shortcuts that show and hide the window.
    pub hotkey: OneOrMany,
    pub window: WindowConfig,
    pub font: FontConfig,
    pub terminal: TerminalConfig,
    pub colors: ColorConfig,
    /// Action name to shortcuts. Only holds what the user changed.
    pub keys: BTreeMap<String, OneOrMany>,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum OneOrMany {
    One(String),
    Many(Vec<String>),
}

impl OneOrMany {
    /// The non-empty entries. `""` and `[]` both mean "no shortcut".
    pub fn entries(&self) -> Vec<&str> {
        let all: Vec<&str> = match self {
            Self::One(one) => vec![one],
            Self::Many(many) => many.iter().map(String::as_str).collect(),
        };
        all.into_iter()
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .collect()
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct WindowConfig {
    /// Share of the screen height, 0.1 to 1.0.
    pub height: f32,
    /// Share of the screen width, 0.2 to 1.0.
    pub width: f32,
    /// Background opacity, 0.2 to 1.0.
    pub opacity: f32,
    /// Slides the window in and out.
    pub animation: bool,
    pub animation_ms: u64,
    pub hide_on_focus_loss: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct FontConfig {
    /// Empty is [`crate::fonts::standard`].
    pub family: String,
    pub fallbacks: Vec<String>,
    pub size: f32,
    /// Multiplies the font's own line height.
    pub line_height: f32,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct TerminalConfig {
    /// Program and arguments. Empty means the login shell.
    pub shell: Vec<String>,
    pub scrollback: usize,
    /// Makes Option send Escape. Off by default, because many keyboard layouts
    /// need Option to type characters such as `@`, `#` and `{`.
    pub option_as_meta: bool,
    pub copy_on_select: bool,
    /// Lets programs write to the clipboard, but only from the active pane. They can never
    /// read it.
    pub programs_can_copy: bool,
    /// Opens the tabs of the last time when the app starts.
    pub restore_tabs: bool,
    /// Continues the conversations with AI agents in these tabs. Otherwise the terminal
    /// tells how to.
    pub resume_agents: bool,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(default)]
pub struct ColorConfig {
    pub background: String,
    pub foreground: String,
    pub cursor: String,
    pub selection: String,
    pub accent: String,
    /// The 16 ANSI colors.
    pub ansi: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hotkey: OneOrMany::One(hotkey::DEFAULT.into()),
            window: WindowConfig::default(),
            font: FontConfig::default(),
            terminal: TerminalConfig::default(),
            colors: ColorConfig::default(),
            keys: BTreeMap::new(),
        }
    }
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            height: 0.5,
            width: 1.0,
            opacity: 0.96,
            animation: false,
            animation_ms: 140,
            hide_on_focus_loss: true,
        }
    }
}

impl Default for FontConfig {
    fn default() -> Self {
        Self {
            family: String::new(),
            fallbacks: Vec::new(),
            size: 13.0,
            line_height: 1.0,
        }
    }
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            shell: Vec::new(),
            scrollback: 10_000,
            option_as_meta: false,
            copy_on_select: false,
            programs_can_copy: true,
            restore_tabs: true,
            resume_agents: false,
        }
    }
}

impl Default for ColorConfig {
    fn default() -> Self {
        Self {
            background: "#16181d".into(),
            foreground: "#d7dae0".into(),
            cursor: "#e8b04b".into(),
            selection: "#3a4256".into(),
            accent: "#e8b04b".into(),
            ansi: [
                "#2a2e37", "#e06c75", "#8cc265", "#d9a84e", "#5fa8f5", "#c678dd", "#4fb8c4",
                "#c3c8d1", "#666d7c", "#f0848c", "#a5d982", "#efc26b", "#82bdfa", "#d794ea",
                "#6fd0db", "#f2f4f8",
            ]
            .map(String::from)
            .to_vec(),
        }
    }
}

pub struct Loaded {
    pub config: Config,
    pub warnings: Vec<String>,
    /// False when the file could not be read at all and `config` is just the defaults.
    pub readable: bool,
}

pub fn path() -> PathBuf {
    let base = env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home().join(".config"));
    base.join("terminaltor").join("config.toml")
}

pub fn home() -> PathBuf {
    env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

pub fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

/// Reads the config, first writing the commented default one if there is none.
pub fn load(path: &Path) -> Loaded {
    match fs::read_to_string(path) {
        Ok(text) => parse(&text),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let mut loaded = parse(DEFAULT_CONFIG);
            if let Err(error) = write_default(path) {
                loaded
                    .warnings
                    .push(format!("could not create {}: {error}", path.display()));
            }
            loaded
        }
        Err(error) => Loaded {
            config: Config::default(),
            warnings: vec![format!("could not read {}: {error}", path.display())],
            readable: false,
        },
    }
}

fn write_default(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, DEFAULT_CONFIG)
}

/// A new value for one setting in the config file.
#[derive(Clone, Debug)]
pub struct Change {
    /// Name of the table, empty for the settings at the top.
    table: &'static str,
    name: &'static str,
    value: Value,
}

impl Change {
    pub fn new(table: &'static str, name: &'static str, value: impl Into<Value>) -> Self {
        Self {
            table,
            name,
            value: value.into(),
        }
    }

    /// A number without the noise that `f32` has after the second digit.
    pub fn number(table: &'static str, name: &'static str, value: f32) -> Self {
        Self::new(table, name, (f64::from(value) * 100.0).round() / 100.0)
    }

    /// The name is `hotkey` or a command.
    pub fn shortcuts(name: &'static str, shortcuts: &[String]) -> Self {
        let table = if name == hotkey::NAME { "" } else { "keys" };
        let value = match shortcuts {
            [] => Value::from(""),
            [one] => Value::from(one),
            many => Value::from_iter(many),
        };
        Self::new(table, name, value)
    }

    pub fn colors(colors: &ColorConfig) -> Vec<Self> {
        let mut ansi = Array::from_iter(&colors.ansi);
        for (index, color) in ansi.iter_mut().enumerate() {
            let before = if index % 8 == 0 { "\n  " } else { " " };
            color.decor_mut().set_prefix(before);
        }
        ansi.set_trailing_comma(true);
        ansi.set_trailing("\n");
        vec![
            Self::new("colors", "background", &colors.background),
            Self::new("colors", "foreground", &colors.foreground),
            Self::new("colors", "cursor", &colors.cursor),
            Self::new("colors", "selection", &colors.selection),
            Self::new("colors", "accent", &colors.accent),
            Self::new("colors", "ansi", ansi),
        ]
    }
}

pub fn save(path: &Path, changes: &[Change]) -> Result<(), String> {
    let problem = |error: io::Error| format!("could not change {}: {error}", path.display());
    let text = match fs::read_to_string(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            write_default(path).map_err(problem)?;
            DEFAULT_CONFIG.to_string()
        }
        other => other.map_err(problem)?,
    };
    fs::write(path, change(&text, changes)?).map_err(problem)
}

/// Changes settings in the text of a config file. Everything else stays as it is,
/// comments included.
fn change(text: &str, changes: &[Change]) -> Result<String, String> {
    let mut document: DocumentMut = text
        .parse()
        .map_err(|_| "config.toml has a mistake. Correct it first, then change settings here.")?;
    for Change { table, name, value } in changes {
        let settings: &mut dyn TableLike = if table.is_empty() {
            document.as_table_mut()
        } else {
            document
                .entry(table)
                .or_insert_with(toml_edit::table)
                .as_table_like_mut()
                .ok_or_else(|| format!("{table} in config.toml is not a table"))?
        };
        let mut value = value.clone();
        match settings.get_mut(name) {
            Some(item) => {
                if let Some(old) = item.as_value() {
                    // Spaces before and the comment after the value.
                    value.decor_mut().clone_from(old.decor());
                }
                *item = Item::Value(value);
            }
            None => {
                settings.insert(name, Item::Value(value));
            }
        }
    }
    Ok(document.to_string())
}

pub fn parse(text: &str) -> Loaded {
    match toml::from_str::<Config>(text) {
        Ok(mut config) => {
            let warnings = config.sanitize();
            Loaded {
                config,
                warnings,
                readable: true,
            }
        }
        Err(error) => {
            let line = error.span().map_or(1, |span| {
                text[..span.start.min(text.len())].matches('\n').count() + 1
            });
            Loaded {
                config: Config::default(),
                warnings: vec![format!(
                    "config.toml line {line}: {}",
                    error.message().replace('\n', " ")
                )],
                readable: false,
            }
        }
    }
}

impl Config {
    fn sanitize(&mut self) -> Vec<String> {
        let mut warnings = Vec::new();
        let mut clamp = |name: &str, value: &mut f32, min: f32, max: f32, default: f32| {
            let fixed = if value.is_finite() {
                value.clamp(min, max)
            } else {
                default
            };
            if fixed != *value {
                warnings.push(format!("{name} must be between {min} and {max}"));
                *value = fixed;
            }
        };
        let window = WindowConfig::default();
        let font = FontConfig::default();
        clamp(
            "window.height",
            &mut self.window.height,
            0.1,
            1.0,
            window.height,
        );
        clamp(
            "window.width",
            &mut self.window.width,
            0.2,
            1.0,
            window.width,
        );
        clamp(
            "window.opacity",
            &mut self.window.opacity,
            0.2,
            1.0,
            window.opacity,
        );
        clamp("font.size", &mut self.font.size, 6.0, 72.0, font.size);
        clamp(
            "font.line_height",
            &mut self.font.line_height,
            0.8,
            2.0,
            font.line_height,
        );
        self.window.animation_ms = self.window.animation_ms.min(1_000);
        self.terminal.scrollback = self.terminal.scrollback.min(1_000_000);

        let defaults = ColorConfig::default();
        let colors = &mut self.colors;
        for (name, value, default) in [
            ("background", &mut colors.background, &defaults.background),
            ("foreground", &mut colors.foreground, &defaults.foreground),
            ("cursor", &mut colors.cursor, &defaults.cursor),
            ("selection", &mut colors.selection, &defaults.selection),
            ("accent", &mut colors.accent, &defaults.accent),
        ] {
            if parse_hex(value).is_none() {
                warnings.push(format!("colors.{name}: \"{value}\" is not a #rrggbb color"));
                value.clone_from(default);
            }
        }
        if colors.ansi.len() != 16 || colors.ansi.iter().any(|color| parse_hex(color).is_none()) {
            warnings.push("colors.ansi needs 16 colors written as #rrggbb".into());
            colors.ansi = defaults.ansi;
        }

        warnings.extend(keymap::check(&self.keys));
        warnings
    }
}

/// Parses `#rrggbb`.
pub fn parse_hex(text: &str) -> Option<u32> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shipped_config_matches_the_built_in_defaults() {
        let loaded = parse(DEFAULT_CONFIG);
        assert_eq!(loaded.warnings, Vec::<String>::new());
        let mut config = loaded.config;
        // The file spells out every shortcut, the built-in defaults live in `keymap`.
        assert_eq!(
            keymap::bindings(&config.keys),
            keymap::bindings(&BTreeMap::new())
        );
        config.keys.clear();
        assert_eq!(config, Config::default());
    }

    #[test]
    fn empty_config_is_valid() {
        let loaded = parse("");
        assert!(loaded.warnings.is_empty());
        assert_eq!(loaded.config, Config::default());
    }

    #[test]
    fn syntax_error_names_the_line_and_keeps_defaults() {
        let loaded = parse("hotkey = \"ctrl+f12\"\n[font]\nsize = = 3\n");
        assert_eq!(loaded.config, Config::default());
        assert!(!loaded.readable);
        assert!(
            loaded.warnings[0].contains("line 3"),
            "{:?}",
            loaded.warnings
        );
    }

    #[test]
    fn out_of_range_values_are_clamped_with_a_warning() {
        let loaded = parse("[window]\nheight = 5.0\nopacity = nan\n[colors]\ncursor = \"red\"\n");
        assert_eq!(loaded.config.window.height, 1.0);
        assert_eq!(
            loaded.config.window.opacity,
            WindowConfig::default().opacity
        );
        assert_eq!(loaded.config.colors.cursor, ColorConfig::default().cursor);
        assert_eq!(loaded.warnings.len(), 3);
    }

    #[test]
    fn hotkey_accepts_one_or_many() {
        assert_eq!(parse("hotkey = \"f12\"").config.hotkey.entries(), ["f12"]);
        assert_eq!(
            parse("hotkey = [\"f12\", \"alt+space\"]")
                .config
                .hotkey
                .entries(),
            ["f12", "alt+space"]
        );
        assert!(parse("hotkey = \"\"").config.hotkey.entries().is_empty());
    }

    #[test]
    fn hex_colors() {
        assert_eq!(parse_hex("#ff8000"), Some(0xff8000));
        assert_eq!(parse_hex("ff8000"), None);
        assert_eq!(parse_hex("#ff80"), None);
        assert_eq!(parse_hex("#+f8000"), None);
    }
    fn changed(text: &str, name: &'static str, shortcuts: &[&str]) -> String {
        let shortcuts: Vec<String> = shortcuts.iter().map(|it| it.to_string()).collect();
        change(text, &[Change::shortcuts(name, &shortcuts)]).unwrap()
    }

    #[test]
    fn changing_a_shortcut_keeps_the_rest_of_the_file() {
        let text = changed(DEFAULT_CONFIG, "close_pane", &["cmd+x", "f3"]);
        assert_eq!(
            text,
            DEFAULT_CONFIG.replace(
                "close_pane = \"cmd+w\" ",
                "close_pane = [\"cmd+x\", \"f3\"] "
            )
        );
        let text = changed(DEFAULT_CONFIG, hotkey::NAME, &["f12"]);
        assert_eq!(
            text,
            DEFAULT_CONFIG.replace("\nhotkey = \"ctrl+f12\"", "\nhotkey = \"f12\"")
        );
    }

    #[test]
    fn changing_a_shortcut_works_in_a_short_file() {
        let text = changed("[font]\nsize = 15.0\n", "new_tab", &["cmd+n"]);
        let text = changed(&text, "quit", &[]);
        let text = changed(&text, hotkey::NAME, &["f12", "alt+space"]);
        let loaded = parse(&text);
        assert!(loaded.warnings.is_empty(), "{:?}", loaded.warnings);
        assert_eq!(loaded.config.font.size, 15.0);
        assert_eq!(loaded.config.hotkey.entries(), ["f12", "alt+space"]);
        assert_eq!(loaded.config.keys["new_tab"].entries(), ["cmd+n"]);
        assert!(loaded.config.keys["quit"].entries().is_empty());
    }

    #[test]
    fn a_broken_file_is_not_changed() {
        let quit = Change::shortcuts("quit", &[]);
        assert!(change("size = = 3", &[quit]).is_err());
    }
    #[test]
    fn changing_numbers_and_colors_keeps_the_layout_of_the_file() {
        let height = Change::number("window", "height", 0.1 + 0.2);
        let text = change(DEFAULT_CONFIG, &[height]).unwrap();
        assert_eq!(
            text,
            DEFAULT_CONFIG.replace("height = 0.5  ", "height = 0.3  ")
        );
        // Writing the default colors over themselves changes nothing at all.
        let colors = Change::colors(&ColorConfig::default());
        assert_eq!(change(DEFAULT_CONFIG, &colors).unwrap(), DEFAULT_CONFIG);
    }
}
