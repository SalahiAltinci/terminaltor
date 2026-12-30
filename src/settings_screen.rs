//! The settings screen: lists every shortcut and records new ones.
//!
//! It only decides what should change. The workspace writes the config file and turns the
//! system-wide shortcuts off while a shortcut is recorded, because macOS would otherwise
//! keep those key presses for itself.

use gpui::{
    AnyElement, Context, EventEmitter, Hsla, IntoElement, Keystroke, MouseButton, Render,
    SharedString, Window, div, prelude::*, px,
};

use crate::{
    config::Change,
    hotkey, keymap,
    panel::{self, KeyPress},
    settings::Settings,
    theme::{hsla, mix},
};

const WIDTH: f32 = 640.0;

pub enum ScreenEvent {
    /// Recording starts or ends without a change.
    Recording(bool),
    Save(Vec<Change>),
    OpenFile,
    Close,
}

#[derive(Default)]
pub struct SettingsScreen {
    recording: Option<Recording>,
    message: Option<SharedString>,
}

struct Recording {
    /// `hotkey` or a command.
    name: &'static str,
    /// Which of its shortcuts is replaced. One past the end adds one.
    slot: usize,
    /// A shortcut that needs a second press, because it takes something away.
    doubted: Option<String>,
}

impl EventEmitter<ScreenEvent> for SettingsScreen {}

fn shortcuts_of(name: &str, cx: &gpui::App) -> Vec<String> {
    let config = &Settings::get(cx).config;
    let shortcuts = if name == hotkey::NAME {
        config.hotkey.entries()
    } else {
        keymap::find(name).map_or_else(Vec::new, |entry| keymap::shortcuts(&config.keys, entry))
    };
    shortcuts.into_iter().map(String::from).collect()
}

fn defaults_of(name: &str) -> Vec<String> {
    let defaults = if name == hotkey::NAME {
        &[hotkey::DEFAULT]
    } else {
        keymap::find(name).map_or(&[] as &[&str], |entry| entry.defaults)
    };
    defaults.iter().map(|it| it.to_string()).collect()
}

fn pretty(name: &str, shortcut: &str) -> String {
    if name == hotkey::NAME {
        hotkey::pretty(shortcut)
    } else {
        keymap::pretty(shortcut)
    }
}

impl SettingsScreen {
    fn record(&mut self, name: &'static str, slot: usize, cx: &mut Context<Self>) {
        self.recording = Some(Recording {
            name,
            slot,
            doubted: None,
        });
        self.message = None;
        cx.emit(ScreenEvent::Recording(true));
        cx.notify();
    }

    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.message = None;
        if self.recording.take().is_some() {
            cx.emit(ScreenEvent::Recording(false));
        }
        cx.notify();
    }

    fn save(&mut self, changes: Vec<Change>, cx: &mut Context<Self>) {
        self.recording = None;
        self.message = None;
        cx.emit(ScreenEvent::Save(changes));
        cx.notify();
    }

    /// Sees every key press before the rest of the app. True means it was for this screen.
    pub fn on_key(&mut self, typed: &Keystroke, cx: &mut Context<Self>) -> bool {
        let press = panel::key_press();
        // Holding the keys down must not count as pressing them again.
        if press.is_some_and(|press| press.repeated) {
            return true;
        }
        let plain = !typed.modifiers.modified();
        let key = typed.key.as_str();
        let Some(Recording { name, slot, .. }) = self.recording else {
            if plain && key == "escape" {
                cx.emit(ScreenEvent::Close);
                return true;
            }
            return false;
        };

        match key {
            // GPUI reports a modifier that was pressed and released on its own.
            "shift" | "control" | "alt" | "platform" | "function" => {}
            "escape" if plain => self.stop(cx),
            "backspace" | "delete" if plain => self.remove(name, slot, cx),
            _ => {
                if let Err(message) = self.accept(typed, press.as_ref(), cx) {
                    self.message = Some(message.into());
                    cx.notify();
                }
            }
        }
        true
    }

    fn remove(&mut self, name: &'static str, slot: usize, cx: &mut Context<Self>) {
        let mut shortcuts = shortcuts_of(name, cx);
        if slot >= shortcuts.len() {
            self.stop(cx);
        } else if name == hotkey::NAME && shortcuts.len() == 1 {
            self.message = Some("The terminal needs a shortcut to open.".into());
            cx.notify();
        } else {
            shortcuts.remove(slot);
            self.save(vec![Change { name, shortcuts }], cx);
        }
    }

    /// Saves the pressed shortcut, or says what is wrong with it.
    fn accept(
        &mut self,
        typed: &Keystroke,
        press: Option<&KeyPress>,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let Some(recording) = &mut self.recording else {
            return Ok(());
        };
        let name = recording.name;
        let config = &Settings::get(cx).config;
        let in_window = keymap::from_keystroke(typed);
        let system_wide = hotkey::from_keystroke(typed, press);

        let shortcut = if name == hotkey::NAME {
            system_wide?
        } else {
            let opens = |pressed: &String| {
                let mut hotkeys = config.hotkey.entries().into_iter();
                hotkeys.any(|hotkey| hotkey::same(hotkey, pressed))
            };
            if system_wide.is_ok_and(|pressed| opens(&pressed)) {
                return Err("These keys open and close the terminal. Press others.".into());
            }
            in_window.clone()?
        };

        let owner = in_window
            .ok()
            .and_then(|pressed| keymap::owner(&config.keys, &pressed).zip(Some(pressed)))
            .filter(|(owner, _)| owner.name != name);
        let shown = pretty(name, &shortcut);
        let doubt = match &owner {
            Some((owner, _)) => Some(format!("{shown} is already used for “{}”.", owner.label)),
            None => loses_text(typed).map(|lost| match lost {
                Lost::Character(it) => format!("{shown} types {it} on your keyboard."),
                Lost::Control => format!("Programs in the terminal use {shown}."),
            }),
        };
        if let Some(doubt) = doubt
            && recording.doubted.as_ref() != Some(&shortcut)
        {
            recording.doubted = Some(shortcut);
            return Err(format!("{doubt} Press it again to use it here."));
        }

        let slot = recording.slot;
        let mut changes = Vec::new();
        if let Some((owner, pressed)) = owner {
            let mut left = shortcuts_of(owner.name, cx);
            left.retain(|it| !keymap::same(it, &pressed));
            changes.push(Change {
                name: owner.name,
                shortcuts: left,
            });
        }
        let mut shortcuts = shortcuts_of(name, cx);
        if slot < shortcuts.len() {
            shortcuts[slot] = shortcut;
        } else {
            shortcuts.push(shortcut);
        }
        // Pressing a shortcut that the command already has would list it twice.
        let mut unique: Vec<String> = Vec::new();
        for shortcut in shortcuts {
            if !unique.contains(&shortcut) {
                unique.push(shortcut);
            }
        }
        changes.push(Change {
            name,
            shortcuts: unique,
        });
        self.save(changes, cx);
        Ok(())
    }

    // Rendering

    fn render_shortcut(
        &self,
        name: &'static str,
        slot: usize,
        text: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = &Settings::get(cx).theme;
        let line = hsla(mix(theme.background, theme.foreground, 0.2));
        let quiet = hsla(mix(theme.foreground, theme.background, 0.45));
        let accent = hsla(theme.accent);
        let recording = self
            .recording
            .as_ref()
            .is_some_and(|it| it.name == name && it.slot == slot);
        let color: Hsla = match (&text, recording) {
            (_, true) => accent,
            (Some(_), false) => hsla(theme.foreground),
            (None, false) => quiet,
        };
        let text = if recording {
            "Press the new keys".to_string()
        } else {
            text.unwrap_or_else(|| "None".into())
        };
        div()
            .id(SharedString::from(format!("{name}-{slot}")))
            .flex_none()
            .px(px(8.0))
            .py(px(2.0))
            .rounded(px(5.0))
            .border_1()
            .border_color(if recording { accent } else { line })
            .text_color(color)
            .hover(|style| style.border_color(accent))
            .cursor_pointer()
            .child(text)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.record(name, slot, cx);
                }),
            )
            .into_any_element()
    }

    fn render_row(
        &self,
        name: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = &Settings::get(cx).theme;
        let quiet = hsla(mix(theme.foreground, theme.background, 0.45));
        let bright = hsla(theme.foreground);
        let hover = hsla(mix(theme.background, theme.foreground, 0.05));
        let shortcuts = shortcuts_of(name, cx);
        let changed = shortcuts != defaults_of(name);
        let count = shortcuts.len();
        let adding = self
            .recording
            .as_ref()
            .is_some_and(|it| it.name == name && it.slot == count);

        let mut chips: Vec<AnyElement> = shortcuts
            .iter()
            .enumerate()
            .map(|(slot, it)| self.render_shortcut(name, slot, Some(pretty(name, it)), cx))
            .collect();
        if count == 0 || adding {
            chips.push(self.render_shortcut(name, count, None, cx));
        }

        let link = |id: String, text: &'static str| {
            div()
                .id(SharedString::from(id))
                .flex_none()
                .px(px(4.0))
                .text_color(quiet)
                .hover(|style| style.text_color(bright))
                .cursor_pointer()
                .invisible()
                .group_hover(name, |style| style.visible())
                .child(text)
        };
        div()
            .id(name)
            .group(name)
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(5.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .hover(|style| style.bg(hover))
            .child(div().flex_1().truncate().child(label))
            .when(changed, |this| {
                this.child(link(format!("{name}-reset"), "Reset").on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        let shortcuts = defaults_of(name);
                        this.save(vec![Change { name, shortcuts }], cx);
                    }),
                ))
            })
            .when(count > 0, |this| {
                this.child(link(format!("{name}-add"), "+").on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.record(name, count, cx);
                    }),
                ))
            })
            .children(chips)
            .into_any_element()
    }

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = &Settings::get(cx).theme;
        let quiet = hsla(mix(theme.foreground, theme.background, 0.45));
        let bright = hsla(theme.foreground);
        let accent = hsla(theme.accent);
        let hint = match (&self.message, &self.recording) {
            (Some(message), _) => message.clone(),
            (None, Some(_)) => "Esc cancels, Backspace removes the shortcut.".into(),
            (None, None) => "Click a shortcut to change it.".into(),
        };
        let link = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .flex_none()
                .text_color(quiet)
                .hover(|style| style.text_color(bright))
                .cursor_pointer()
                .child(text)
        };
        div()
            .flex_none()
            .w(px(WIDTH))
            .max_w_full()
            .px(px(8.0))
            .pt(px(14.0))
            .pb(px(8.0))
            .flex()
            .items_center()
            .gap(px(16.0))
            .child(div().flex_none().text_size(px(15.0)).child("Shortcuts"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(if self.message.is_some() {
                        accent
                    } else {
                        quiet
                    })
                    .child(hint),
            )
            .child(link("open-file", "Open settings file").on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.stop(cx);
                    cx.emit(ScreenEvent::OpenFile);
                }),
            ))
            .child(link("close", "Close").on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.emit(ScreenEvent::Close)),
            ))
            .into_any_element()
    }
}

/// What a shortcut takes away from the programs in the terminal.
enum Lost {
    Character(String),
    Control,
}

fn loses_text(typed: &Keystroke) -> Option<Lost> {
    let held = &typed.modifiers;
    if held.platform {
        return None;
    }
    if held.alt && !held.control {
        return typed
            .key_char
            .clone()
            .filter(|text| !text.trim().is_empty() && !text.contains(char::is_control))
            .map(Lost::Character);
    }
    let control =
        matches!(typed.key.as_bytes(), [b'a'..=b'z' | b'[' | b'\\' | b']']) || typed.key == "space";
    (held.control && !held.alt && !held.shift && control).then_some(Lost::Control)
}

impl Render for SettingsScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &Settings::get(cx).theme;
        let background = hsla(theme.background);
        let foreground = hsla(theme.foreground);
        let quiet = hsla(mix(theme.foreground, theme.background, 0.45));
        let title = |text: &'static str| {
            div()
                .px(px(8.0))
                .pt(px(14.0))
                .pb(px(4.0))
                .text_color(quiet)
                .child(text)
                .into_any_element()
        };

        let mut rows = vec![
            self.render_row(
                hotkey::NAME,
                "Open and close the terminal, from any app",
                cx,
            ),
            div()
                .px(px(8.0))
                .text_size(px(11.0))
                .text_color(quiet)
                .child("On Mac keyboards, hold fn to press F1 to F12.")
                .into_any_element(),
        ];
        for (group, entries) in keymap::GROUPS {
            rows.push(title(group));
            for entry in *entries {
                rows.push(self.render_row(entry.name, entry.label, cx));
            }
        }

        div()
            .id("settings")
            .absolute()
            .inset_0()
            .occlude()
            .bg(background)
            .text_size(px(12.0))
            .text_color(foreground)
            .flex()
            .flex_col()
            .items_center()
            // A click next to the shortcuts ends recording.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.stop(cx)),
            )
            .child(self.render_header(cx))
            .child(
                div()
                    .id("shortcuts")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .flex_none()
                            .w(px(WIDTH))
                            .max_w_full()
                            .pb(px(20.0))
                            .children(rows),
                    ),
            )
    }
}
