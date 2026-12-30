//! The fonts to choose from.

use std::{fs, sync::OnceLock};

use objc2::MainThreadMarker;
use objc2_app_kit::{NSFont, NSFontManager, NSFontTraitMask};
use objc2_core_foundation::CFURL;
use objc2_core_text::{CTFontManagerRegisterFontsForURL, CTFontManagerScope};
use objc2_foundation::NSString;

/// Apple's Terminal keeps its fonts to itself: SF Mono, and in newer versions of macOS
/// also SF Mono Terminal, which has the Powerline symbols.
const TERMINAL_FONTS: &str = "/System/Applications/Utilities/Terminal.app/Contents/Resources/Fonts";

/// Makes the fonts of Apple's Terminal available, only to this process. Call it before
/// anything asks for a font, because macOS does not update a list it already made.
///
/// They cannot be part of Terminaltor, because Apple does not allow to pass them on.
pub fn add_from_terminal() {
    // Without the folder there is just less to choose from.
    for file in fs::read_dir(TERMINAL_FONTS).into_iter().flatten().flatten() {
        if let Some(url) = CFURL::from_file_path(file.path()) {
            // It fails for a font that is installed for all apps, which is just as good.
            // SAFETY: the function allows a null pointer for the error.
            unsafe {
                CTFontManagerRegisterFontsForURL(
                    &url,
                    CTFontManagerScope::Process,
                    std::ptr::null_mut(),
                )
            };
        }
    }
}

/// The font without a choice by the user: that of Apple's Terminal if this Mac has it.
pub fn standard() -> &'static str {
    static STANDARD: OnceLock<&str> = OnceLock::new();
    STANDARD.get_or_init(|| {
        ["SF Mono Terminal", "SF Mono"]
            .into_iter()
            // Asks for each by name, because a list of all fonts takes much longer.
            .find(|name| family(&NSString::from_str(name)).as_deref() == Some(*name))
            // Part of macOS since 10.6.
            .unwrap_or("Menlo")
    })
}

/// Names of the font families whose characters all have the same width.
pub fn fixed_width() -> Vec<String> {
    let Some(main_thread) = MainThreadMarker::new() else {
        return Vec::new();
    };
    let manager = NSFontManager::sharedFontManager(main_thread);
    let names = manager.availableFontNamesWithTraits(NSFontTraitMask::FixedPitchFontMask);
    let mut families: Vec<String> = names
        .iter()
        .flatten()
        .filter_map(|name| family(&name))
        // macOS hides its own fonts behind a dot.
        .filter(|family| !family.starts_with('.'))
        .collect();
    families.sort();
    families.dedup();
    families
}

fn family(name: &NSString) -> Option<String> {
    let family = NSFont::fontWithName_size(name, 12.0)?.familyName()?;
    Some(family.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_fonts_of_apples_terminal() {
        add_from_terminal();
        for style in ["Regular", "Bold", "RegularItalic", "BoldItalic"] {
            let name = NSString::from_str(&format!("SFMono-{style}"));
            // The italics of SF Mono Terminal have the same names.
            let family = family(&name).unwrap_or_default();
            assert!(family.starts_with("SF Mono"), "{name}: {family:?}");
        }
        // `standard` asks for families, not for a style.
        let name = NSString::from_str("SF Mono");
        assert_eq!(family(&name).as_deref(), Some("SF Mono"));
    }
}
