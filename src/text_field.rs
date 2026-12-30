//! A one-line text field: names a tab, searches, and edits a color.

use std::ops::Range;

use gpui::{
    Bounds, ClipboardItem, Context, CursorStyle, ElementInputHandler, EntityInputHandler,
    EventEmitter, FocusHandle, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, Pixels,
    Point, Render, ShapedLine, Subscription, TextAlign, TextRun, UTF16Selection, Window, canvas,
    div, fill, point, prelude::*, px, size,
};

use crate::{
    keymap::{Command, Run},
    settings::Settings,
    theme::hsla,
};

pub enum FieldEvent {
    Changed,
    Enter {
        shift: bool,
    },
    Escape,
    /// Something else has the keyboard now.
    Left,
}

pub struct TextField {
    focus: FocusHandle,
    text: String,
    /// Byte positions. The selection lies between them, the caret blinks at `caret`.
    anchor: usize,
    caret: usize,
    /// Text that an input method or a dead key has not finished yet.
    composing: Option<Range<usize>>,
    /// The line on the screen and where it starts.
    painted: Option<(Point<Pixels>, ShapedLine)>,
    _blur: Subscription,
}

impl EventEmitter<FieldEvent> for TextField {}

impl TextField {
    /// Starts with the keyboard and everything selected, so typing replaces the text.
    pub fn new(text: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let blur = cx.on_blur(&focus, window, |_, _, cx| cx.emit(FieldEvent::Left));
        Self {
            focus,
            anchor: 0,
            caret: text.len(),
            text,
            composing: None,
            painted: None,
            _blur: blur,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        self.select_all(cx);
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        self.anchor = 0;
        self.move_to(self.text.len(), true, cx);
    }

    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    fn move_to(&mut self, position: usize, select: bool, cx: &mut Context<Self>) {
        self.caret = position;
        if !select {
            self.anchor = position;
        }
        cx.notify();
    }

    fn before(&self, position: usize) -> usize {
        self.text[..position]
            .char_indices()
            .next_back()
            .map_or(0, |(index, _)| index)
    }

    fn after(&self, position: usize) -> usize {
        self.text[position..]
            .chars()
            .next()
            .map_or(position, |character| position + character.len_utf8())
    }

    /// Puts `new` in place of `range` and returns where it ended up.
    fn replace(&mut self, range: Range<usize>, new: &str, cx: &mut Context<Self>) -> Range<usize> {
        let new: String = new.chars().filter(|it| !it.is_control()).collect();
        let end = range.start + new.len();
        self.text.replace_range(range.clone(), &new);
        self.composing = None;
        self.move_to(end, false, cx);
        cx.emit(FieldEvent::Changed);
        range.start..end
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let held = event.keystroke.modifiers;
        let selection = self.selection();
        match event.keystroke.key.as_str() {
            "enter" => cx.emit(FieldEvent::Enter { shift: held.shift }),
            "escape" => cx.emit(FieldEvent::Escape),
            "backspace" | "delete" if !selection.is_empty() => {
                self.replace(selection, "", cx);
            }
            "backspace" if held.platform => {
                self.replace(0..self.caret, "", cx);
            }
            "backspace" => {
                self.replace(self.before(self.caret)..self.caret, "", cx);
            }
            "delete" => {
                self.replace(self.caret..self.after(self.caret), "", cx);
            }
            "home" | "up" => self.move_to(0, held.shift, cx),
            "end" | "down" => self.move_to(self.text.len(), held.shift, cx),
            "left" if held.platform => self.move_to(0, held.shift, cx),
            "right" if held.platform => self.move_to(self.text.len(), held.shift, cx),
            // Without shift the caret leaves a selection at its edge.
            "left" if !selection.is_empty() && !held.shift => {
                self.move_to(selection.start, false, cx);
            }
            "right" if !selection.is_empty() && !held.shift => {
                self.move_to(selection.end, false, cx);
            }
            "left" => self.move_to(self.before(self.caret), held.shift, cx),
            "right" => self.move_to(self.after(self.caret), held.shift, cx),
            // Everything else is text and arrives through the input handler.
            _ => return,
        }
        cx.stop_propagation();
    }

    /// The text shortcuts work on the name, the others are for the window.
    fn run(&mut self, Run(command): &Run, _: &mut Window, cx: &mut Context<Self>) {
        match command {
            Command::Copy => {
                let selected = self.text[self.selection()].to_string();
                if !selected.is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(selected));
                }
            }
            Command::Paste => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    self.replace(self.selection(), &text, cx);
                }
            }
            Command::SelectAll => self.select_all(cx),
            Command::RenameTab => cx.emit(FieldEvent::Enter { shift: false }),
            _ => cx.propagate(),
        }
    }

    fn on_mouse_down(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        if event.click_count > 1 {
            self.select_all(cx);
        } else if let Some((origin, line)) = &self.painted {
            let position = line.closest_index_for_x(event.position.x - origin.x);
            self.move_to(position.min(self.text.len()), event.modifiers.shift, cx);
        }
    }

    fn layout(&mut self, bounds: Bounds<Pixels>, window: &mut Window) {
        let style = window.text_style();
        let run = TextRun {
            len: self.text.len(),
            font: style.font(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line =
            window
                .text_system()
                .shape_line(self.text.clone().into(), font_size, &[run], None);
        // A long name scrolls so the caret stays in sight.
        let hidden = (line.x_for_index(self.caret) + px(2.0) - bounds.size.width).max(px(0.0));
        self.painted = Some((point(bounds.left() - hidden, bounds.top()), line));
    }

    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut gpui::App) {
        let Some((origin, line)) = &self.painted else {
            return;
        };
        let theme = &Settings::get(cx).theme;
        let (selected, accent) = (hsla(theme.selection), hsla(theme.accent));
        let height = bounds.size.height;
        let area = |from: usize, width: Pixels| {
            let left = origin.x + line.x_for_index(from);
            Bounds::new(point(left, origin.y), size(width, height))
        };
        let selection = self.selection();
        let width = line.x_for_index(selection.end) - line.x_for_index(selection.start);
        window.paint_quad(fill(area(selection.start, width), selected));
        // Fails only when a glyph cannot be drawn. The field still works.
        let _ = line.paint(*origin, height, TextAlign::Left, None, window, cx);
        window.paint_quad(fill(area(self.caret, px(1.5)), accent));
    }

    fn to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        let convert = |position: usize| self.text[..position].encode_utf16().count();
        convert(range.start)..convert(range.end)
    }

    fn to_bytes(&self, range: &Range<usize>) -> Range<usize> {
        utf8_position(&self.text, range.start)..utf8_position(&self.text, range.end)
    }
}

/// The byte position of a UTF-16 position, which macOS uses.
fn utf8_position(text: &str, utf16: usize) -> usize {
    let mut units = 0;
    for (index, character) in text.char_indices() {
        if units >= utf16 {
            return index;
        }
        units += character.len_utf16();
    }
    text.len()
}

impl Render for TextField {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = cx.entity();
        let focus = self.focus.clone();
        let line = canvas(
            {
                let field = field.clone();
                move |bounds, window, cx| field.update(cx, |field, _| field.layout(bounds, window))
            },
            move |bounds, (), window, cx| {
                window.handle_input(&focus, ElementInputHandler::new(bounds, field.clone()), cx);
                field.update(cx, |field, cx| field.paint(bounds, window, cx));
            },
        )
        .size_full();
        div()
            .w_full()
            .h(px(18.0))
            .overflow_hidden()
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::run))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .child(line)
    }
}

impl EntityInputHandler for TextField {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        actual: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.to_bytes(&range);
        *actual = Some(self.to_utf16(&range));
        Some(self.text[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.to_utf16(&self.selection()),
            reversed: self.caret < self.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.composing.as_ref().map(|range| self.to_utf16(range))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.composing = None;
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|range| self.to_bytes(&range))
            .or(self.composing.take())
            .unwrap_or_else(|| self.selection());
        self.replace(range, text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range
            .map(|range| self.to_bytes(&range))
            .or(self.composing.take())
            .unwrap_or_else(|| self.selection());
        let composed = self.replace(range, text, cx);
        self.composing = Some(composed).filter(|range| !range.is_empty());
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let range = self.to_bytes(&range);
        let (origin, line) = self.painted.as_ref()?;
        let (left, right) = (line.x_for_index(range.start), line.x_for_index(range.end));
        Some(Bounds::new(
            point(origin.x + left, bounds.top()),
            size(right - left, bounds.size.height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let (origin, line) = self.painted.as_ref()?;
        let index = line.closest_index_for_x(position.x - origin.x);
        Some(self.to_utf16(&(0..index.min(self.text.len()))).end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_positions_from_macos() {
        let text = "aş😀b";
        assert_eq!(utf8_position(text, 0), 0);
        assert_eq!(utf8_position(text, 1), 1);
        assert_eq!(utf8_position(text, 2), 3);
        assert_eq!(utf8_position(text, 4), 7);
        assert_eq!(utf8_position(text, 99), text.len());
    }
}
