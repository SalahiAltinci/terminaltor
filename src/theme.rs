//! Terminal colors.

use alacritty_terminal::{
    term::{cell::Flags, color::Colors},
    vte::ansi::{Color, NamedColor, Rgb},
};
use gpui::{Hsla, rgb};

use crate::config::{ColorConfig, parse_hex};

#[derive(Clone, Debug)]
pub struct Theme {
    pub background: u32,
    pub foreground: u32,
    pub cursor: u32,
    pub selection: u32,
    pub accent: u32,
    ansi: [u32; 16],
}

/// The ready-made color sets: name, then background, foreground, cursor, selection and
/// accent, then the 16 ANSI colors.
#[rustfmt::skip]
const PRESETS: &[(&str, [&str; 5], [&str; 16])] = &[
    ("Light", ["#fafafa", "#383a42", "#b4741a", "#d5dbe8", "#b4741a"], [
        "#383a42", "#c8322b", "#3f8f3a", "#a66a00", "#2f6fe0", "#a026a4", "#0b7c93", "#a0a1a7",
        "#696c77", "#df4a43", "#50a14f", "#c18401", "#4078f2", "#b84fbb", "#0997b3", "#ffffff",
    ]),
    ("Solarized Dark", ["#002b36", "#93a1a1", "#93a1a1", "#0f4350", "#b58900"], [
        "#073642", "#dc322f", "#859900", "#b58900", "#268bd2", "#d33682", "#2aa198", "#eee8d5",
        "#586e75", "#cb4b16", "#586e75", "#657b83", "#839496", "#6c71c4", "#93a1a1", "#fdf6e3",
    ]),
    ("Solarized Light", ["#fdf6e3", "#586e75", "#586e75", "#e4dcc4", "#b58900"], [
        "#073642", "#dc322f", "#859900", "#b58900", "#268bd2", "#d33682", "#2aa198", "#93a1a1",
        "#586e75", "#cb4b16", "#586e75", "#657b83", "#839496", "#6c71c4", "#93a1a1", "#002b36",
    ]),
    ("Dracula", ["#282a36", "#f8f8f2", "#f8f8f2", "#44475a", "#bd93f9"], [
        "#21222c", "#ff5555", "#50fa7b", "#f1fa8c", "#bd93f9", "#ff79c6", "#8be9fd", "#f8f8f2",
        "#6272a4", "#ff6e6e", "#69ff94", "#ffffa5", "#d6acff", "#ff92df", "#a4ffff", "#ffffff",
    ]),
    ("Nord", ["#2e3440", "#d8dee9", "#d8dee9", "#434c5e", "#88c0d0"], [
        "#3b4252", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead", "#88c0d0", "#e5e9f0",
        "#4c566a", "#bf616a", "#a3be8c", "#ebcb8b", "#81a1c1", "#b48ead", "#8fbcbb", "#eceff4",
    ]),
    ("Gruvbox Dark", ["#282828", "#ebdbb2", "#ebdbb2", "#504945", "#fabd2f"], [
        "#282828", "#cc241d", "#98971a", "#d79921", "#458588", "#b16286", "#689d6a", "#a89984",
        "#928374", "#fb4934", "#b8bb26", "#fabd2f", "#83a598", "#d3869b", "#8ec07c", "#ebdbb2",
    ]),
    // The profile "Clear Dark", the default of Apple's Terminal in macOS 27.
    ("macOS Terminal", ["#212734", "#e6e6e6", "#e6e6e6", "#334e5e", "#67b5ed"], [
        "#35424c", "#b45648", "#6caa71", "#c4ac62", "#6d96b4", "#bd7bcd", "#7ccbcd", "#dee5eb",
        "#465c6d", "#df6c5a", "#79be7e", "#e5c872", "#67b5ed", "#d389e5", "#84dde0", "#e5eff5",
    ]),
];

pub fn presets() -> Vec<(&'static str, ColorConfig)> {
    let mut presets = vec![("Terminaltor", ColorConfig::default())];
    for (name, [background, foreground, cursor, selection, accent], ansi) in PRESETS {
        let colors = ColorConfig {
            background: background.to_string(),
            foreground: foreground.to_string(),
            cursor: cursor.to_string(),
            selection: selection.to_string(),
            accent: accent.to_string(),
            ansi: ansi.map(String::from).to_vec(),
        };
        presets.push((name, colors));
    }
    presets
}

impl Theme {
    pub fn new(config: &ColorConfig) -> Self {
        let color = |text: &str| parse_hex(text).unwrap_or(0xff00ff);
        Self {
            background: color(&config.background),
            foreground: color(&config.foreground),
            cursor: color(&config.cursor),
            selection: color(&config.selection),
            accent: color(&config.accent),
            ansi: std::array::from_fn(|index| {
                config.ansi.get(index).map_or(0xff00ff, |text| color(text))
            }),
        }
    }

    /// Foreground and background of a cell. The background is `None` where the window
    /// background shows through.
    pub fn cell_colors(
        &self,
        fg: Color,
        bg: Color,
        flags: Flags,
        overrides: &Colors,
    ) -> (u32, Option<u32>) {
        let mut foreground = self.resolve(fg, overrides);
        let background = self.resolve(bg, overrides);
        if flags.contains(Flags::DIM) {
            foreground = mix(foreground, background, 0.4);
        }
        if flags.contains(Flags::INVERSE) {
            return (background, Some(foreground));
        }
        let default = matches!(bg, Color::Named(NamedColor::Background));
        (
            foreground,
            (!default || background != self.background).then_some(background),
        )
    }

    pub fn resolve(&self, color: Color, overrides: &Colors) -> u32 {
        match color {
            Color::Spec(color) => pack(color),
            Color::Indexed(index) => self.index(usize::from(index), overrides),
            Color::Named(name) => self.index(name as usize, overrides),
        }
    }

    /// Indexes follow [`NamedColor`]: 0 to 255 are the palette, 256 and up are special.
    pub fn index(&self, index: usize, overrides: &Colors) -> u32 {
        if index < alacritty_terminal::term::color::COUNT
            && let Some(color) = overrides[index]
        {
            return pack(color);
        }
        const DIM_BLACK: usize = NamedColor::DimBlack as usize;
        const DIM_WHITE: usize = NamedColor::DimWhite as usize;
        match index {
            0..=15 => self.ansi[index],
            16..=231 => {
                let index = index as u32 - 16;
                let level = |value: u32| if value == 0 { 0 } else { 55 + 40 * value };
                level(index / 36) << 16 | level(index / 6 % 6) << 8 | level(index % 6)
            }
            232..=255 => {
                let gray = 8 + 10 * (index as u32 - 232);
                gray << 16 | gray << 8 | gray
            }
            _ if index == NamedColor::Background as usize => self.background,
            _ if index == NamedColor::Cursor as usize => self.cursor,
            _ if index == NamedColor::DimForeground as usize => {
                mix(self.foreground, self.background, 0.4)
            }
            DIM_BLACK..=DIM_WHITE => mix(self.ansi[index - DIM_BLACK], self.background, 0.4),
            _ => self.foreground,
        }
    }
}

pub fn hsla(color: u32) -> Hsla {
    rgb(color).into()
}

pub fn unpack(color: u32) -> Rgb {
    Rgb {
        r: (color >> 16) as u8,
        g: (color >> 8) as u8,
        b: color as u8,
    }
}

fn pack(color: Rgb) -> u32 {
    u32::from(color.r) << 16 | u32::from(color.g) << 8 | u32::from(color.b)
}

/// Opacity of the text color for less important text. Mixed with the background color
/// instead, it would be hard to read when the window is see-through.
pub const QUIET: f32 = 0.55;

/// Moves `from` toward `to` by `amount`, 0.0 to 1.0.
pub fn mix(from: u32, to: u32, amount: f32) -> u32 {
    let channel = |shift: u32| {
        let a = (from >> shift & 0xff) as f32;
        let b = (to >> shift & 0xff) as f32;
        ((a + (b - a) * amount).round() as u32) << shift
    };
    channel(16) | channel(8) | channel(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme() -> Theme {
        Theme::new(&ColorConfig::default())
    }

    #[test]
    fn palette() {
        let none = Colors::default();
        let theme = theme();
        assert_eq!(theme.index(16, &none), 0x000000);
        assert_eq!(theme.index(196, &none), 0xff0000);
        assert_eq!(theme.index(231, &none), 0xffffff);
        assert_eq!(theme.index(232, &none), 0x080808);
        assert_eq!(theme.index(255, &none), 0xeeeeee);
        assert_eq!(
            theme.index(NamedColor::Background as usize, &none),
            0x16181d
        );
        assert_eq!(
            theme.index(NamedColor::Foreground as usize, &none),
            0xd7dae0
        );
    }

    #[test]
    fn programs_can_override_colors() {
        let mut colors = Colors::default();
        colors[1] = Some(Rgb { r: 1, g: 2, b: 3 });
        assert_eq!(theme().index(1, &colors), 0x010203);
    }

    #[test]
    fn default_background_is_see_through_and_inverse_is_not() {
        let none = Colors::default();
        let fg = Color::Named(NamedColor::Foreground);
        let bg = Color::Named(NamedColor::Background);
        assert_eq!(
            theme().cell_colors(fg, bg, Flags::empty(), &none),
            (0xd7dae0, None)
        );
        assert_eq!(
            theme().cell_colors(fg, bg, Flags::INVERSE, &none),
            (0x16181d, Some(0xd7dae0))
        );
    }

    #[test]
    fn presets_are_valid_colors() {
        for (name, colors) in presets() {
            let single = [
                &colors.background,
                &colors.foreground,
                &colors.cursor,
                &colors.selection,
                &colors.accent,
            ];
            let mut all = single.into_iter().chain(&colors.ansi);
            assert!(all.all(|color| parse_hex(color).is_some()), "{name}");
        }
    }

    #[test]
    fn mixing() {
        assert_eq!(mix(0x000000, 0xffffff, 0.0), 0x000000);
        assert_eq!(mix(0x000000, 0xffffff, 1.0), 0xffffff);
        assert_eq!(mix(0x000000, 0x204060, 0.5), 0x102030);
    }
}
