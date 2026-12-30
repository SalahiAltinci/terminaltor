//! The active settings, shared by all views.

use gpui::{App, Font, FontFallbacks, FontStyle, FontWeight, Global, Pixels, font, px};

use crate::{config::Config, fonts, theme::Theme};

pub struct Settings {
    pub config: Config,
    pub theme: Theme,
    /// Starts at the configured size, the zoom shortcuts change it.
    pub font_size: f32,
}

impl Global for Settings {}

/// Size of one character cell. The width is a whole number of pixels on the display, so
/// every letter looks the same in each column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellSize {
    pub width: Pixels,
    pub height: Pixels,
}

impl Settings {
    pub fn new(config: Config) -> Self {
        Self {
            theme: Theme::new(&config.colors),
            font_size: config.font.size,
            config,
        }
    }

    pub fn get(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    pub fn font_family(&self) -> &str {
        match self.config.font.family.as_str() {
            "" => fonts::standard(),
            family => family,
        }
    }

    pub fn font(&self, bold: bool, italic: bool) -> Font {
        let mut font = font(self.font_family().to_string());
        if !self.config.font.fallbacks.is_empty() {
            font.fallbacks = Some(FontFallbacks::from_fonts(
                self.config.font.fallbacks.clone(),
            ));
        }
        if bold {
            font.weight = FontWeight::BOLD;
        }
        if italic {
            font.style = FontStyle::Italic;
        }
        font
    }

    /// `scale` is how many pixels of the display a point has.
    pub fn cell_size(&self, scale: f32, cx: &App) -> CellSize {
        let text = cx.text_system();
        let size = px(self.font_size);
        let font = text.resolve_font(&self.font(false, false));
        let width = text
            .advance(font, size, '0')
            .map_or(size * 0.6, |advance| advance.width);
        let natural = text.ascent(font, size) + text.descent(font, size).abs();
        CellSize {
            width: (width * scale).round().max(px(1.0)) / scale,
            height: (natural * self.config.font.line_height).ceil().max(px(1.0)),
        }
    }
}
