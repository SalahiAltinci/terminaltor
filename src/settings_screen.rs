//! The settings screen, with pages for the shortcuts, the appearance and the window.
//!
//! It only decides what should change. The workspace writes the config file and turns the
//! system-wide shortcuts off while a shortcut is recorded, because macOS would otherwise
//! keep those key presses for itself.

mod appearance;
mod shortcuts;

use gpui::{
    AnyElement, Context, Div, EventEmitter, Hsla, IntoElement, Keystroke, MouseButton, Render,
    SharedString, Stateful, Window, div, prelude::*, px,
};

use crate::{
    config::Change,
    fonts,
    settings::Settings,
    theme::{hsla, mix},
};
use appearance::Editing;
use shortcuts::Recording;

const WIDTH: f32 = 640.0;

pub enum ScreenEvent {
    /// Recording starts or ends without a change.
    Recording(bool),
    Save(Vec<Change>),
    /// A text field had the keyboard and is done.
    ReturnKeyboard,
    OpenFile,
    Close,
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Page {
    #[default]
    Shortcuts,
    Appearance,
    Window,
}

#[derive(Default)]
pub struct SettingsScreen {
    page: Page,
    message: Option<SharedString>,
    recording: Option<Recording>,
    /// The color that is being typed.
    editing: Option<Editing>,
    /// Font families with a fixed width, listed when the page opens.
    fonts: Vec<String>,
}

impl EventEmitter<ScreenEvent> for SettingsScreen {}

impl SettingsScreen {
    fn open_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.stop(cx);
        if page == Page::Appearance && self.fonts.is_empty() {
            self.fonts = fonts::fixed_width();
        }
        self.page = page;
    }

    /// Ends recording a shortcut and typing a color.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        self.message = None;
        if self.recording.take().is_some() {
            cx.emit(ScreenEvent::Recording(false));
        }
        if self.editing.take().is_some() {
            cx.emit(ScreenEvent::ReturnKeyboard);
        }
        cx.notify();
    }

    fn save(&mut self, changes: Vec<Change>, cx: &mut Context<Self>) {
        self.recording = None;
        self.message = None;
        cx.emit(ScreenEvent::Save(changes));
        cx.notify();
    }

    // The parts that both pages use

    fn title(&self, text: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let theme = &Settings::get(cx).theme;
        div()
            .px(px(8.0))
            .pt(px(14.0))
            .pb(px(4.0))
            .text_color(hsla(mix(theme.foreground, theme.background, 0.45)))
            .child(text)
            .into_any_element()
    }

    /// A small text button that shows up while the mouse is over its row.
    fn row_link(
        &self,
        row: &'static str,
        id: &'static str,
        text: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = &Settings::get(cx).theme;
        let quiet = hsla(mix(theme.foreground, theme.background, 0.45));
        let bright = hsla(theme.foreground);
        div()
            .id(SharedString::from(format!("{row}-{id}")))
            .flex_none()
            .px(px(4.0))
            .text_color(quiet)
            .hover(|style| style.text_color(bright))
            .cursor_pointer()
            .invisible()
            .group_hover(row, |style| style.visible())
            .child(text)
    }

    /// `reset` holds the changes that bring the default back, if it is not the default.
    fn row(
        &self,
        id: &'static str,
        label: &'static str,
        reset: Option<Vec<Change>>,
        controls: Vec<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = &Settings::get(cx).theme;
        let hover = hsla(mix(theme.background, theme.foreground, 0.05));
        let reset = reset.map(|changes| {
            self.row_link(id, "reset", "Reset", cx).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.save(changes.clone(), cx);
                }),
            )
        });
        div()
            .id(id)
            .group(id)
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(5.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .hover(|style| style.bg(hover))
            .child(div().flex_1().truncate().child(label))
            .children(reset)
            .children(controls)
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
            (None, None) if self.page == Page::Shortcuts => "Click a shortcut to change it.".into(),
            (None, None) => "".into(),
        };
        let line = hsla(mix(theme.background, theme.foreground, 0.2));
        let tabs = [
            ("Shortcuts", Page::Shortcuts),
            ("Appearance", Page::Appearance),
            ("Window", Page::Window),
        ];
        let tabs = tabs.map(|(name, page)| {
            div()
                .id(name)
                .flex_none()
                .px(px(12.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(if page == self.page { accent } else { line })
                .hover(|style| style.border_color(accent))
                .cursor_pointer()
                .child(name)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.open_page(page, cx);
                    }),
                )
        });
        let link = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .flex_none()
                .pl(px(8.0))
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
            .gap(px(8.0))
            .children(tabs)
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

impl Render for SettingsScreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = &Settings::get(cx).theme;
        let background = hsla(theme.background);
        let foreground = hsla(theme.foreground);
        let rows = match self.page {
            Page::Shortcuts => self.render_shortcuts(cx),
            Page::Appearance => self.render_appearance(cx),
            Page::Window => self.render_window(cx),
        };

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
                    // Every page keeps its own scroll position.
                    .id(match self.page {
                        Page::Shortcuts => "shortcuts",
                        Page::Appearance => "appearance",
                        Page::Window => "window",
                    })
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
