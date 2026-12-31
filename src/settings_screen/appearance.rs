//! The pages for the appearance and the window.

use gpui::{Entity, Subscription};

use super::*;
use crate::{
    config::{ColorConfig, Config, parse_hex},
    text_field::{FieldEvent, TextField},
    theme,
};

pub(super) struct Editing {
    name: &'static str,
    field: Entity<TextField>,
    _events: Subscription,
}

/// The next multiple of `step` above or below, so 0.96 goes to 0.95 and not to 0.91.
fn stepped(value: f32, step: f32, up: bool) -> f32 {
    let steps = value / step;
    let steps = if up {
        (steps + 0.01).floor() + 1.0
    } else {
        (steps - 0.01).ceil() - 1.0
    };
    steps * step
}

struct Number {
    table: &'static str,
    name: &'static str,
    label: &'static str,
    value: fn(&Config) -> f32,
    step: f32,
    limits: (f32, f32),
    percent: bool,
}

const TEXT: &[Number] = &[
    Number {
        table: "font",
        name: "size",
        label: "Text size",
        value: |config| config.font.size,
        step: 1.0,
        limits: (6.0, 72.0),
        percent: false,
    },
    Number {
        table: "font",
        name: "line_height",
        label: "Line height",
        value: |config| config.font.line_height,
        step: 0.1,
        limits: (0.8, 2.0),
        percent: false,
    },
];

const WINDOW: &[Number] = &[
    Number {
        table: "window",
        name: "height",
        label: "Height",
        value: |config| config.window.height,
        step: 0.05,
        limits: (0.1, 1.0),
        percent: true,
    },
    Number {
        table: "window",
        name: "width",
        label: "Width",
        value: |config| config.window.width,
        step: 0.05,
        limits: (0.2, 1.0),
        percent: true,
    },
    Number {
        table: "window",
        name: "opacity",
        label: "Opacity of the background",
        value: |config| config.window.opacity,
        step: 0.05,
        limits: (0.2, 1.0),
        percent: true,
    },
];

struct Switch {
    table: &'static str,
    name: &'static str,
    label: &'static str,
    /// Small text below the label.
    note: Option<&'static str>,
    value: fn(&Config) -> bool,
}

const SWITCHES: &[Switch] = &[
    Switch {
        table: "window",
        name: "hide_on_focus_loss",
        label: "Close when it loses the focus",
        note: None,
        value: |config| config.window.hide_on_focus_loss,
    },
    Switch {
        table: "window",
        name: "animation",
        label: "Slide in and out",
        note: None,
        value: |config| config.window.animation,
    },
    Switch {
        table: "terminal",
        name: "copy_on_select",
        label: "Copy text as soon as you select it",
        note: None,
        value: |config| config.terminal.copy_on_select,
    },
    Switch {
        table: "terminal",
        name: "programs_can_copy",
        label: "Let programs copy to the clipboard",
        note: Some(
            "Only in the pane you are typing in, for example Vim on a server. They can never read it.",
        ),
        value: |config| config.terminal.programs_can_copy,
    },
    Switch {
        table: "terminal",
        name: "restore_tabs",
        label: "Open the tabs from last time when it starts",
        note: None,
        value: |config| config.terminal.restore_tabs,
    },
    Switch {
        table: "terminal",
        name: "resume_agents",
        label: "Continue conversations with AI agents in these tabs",
        note: Some(
            "Claude Code, Codex, Gemini CLI and OpenCode. Each one starts when you open its tab.",
        ),
        value: |config| config.terminal.resume_agents,
    },
];

struct SingleColor {
    name: &'static str,
    label: &'static str,
    value: fn(&ColorConfig) -> &str,
}

const COLORS: &[SingleColor] = &[
    SingleColor {
        name: "background",
        label: "Background",
        value: |colors| &colors.background,
    },
    SingleColor {
        name: "foreground",
        label: "Text",
        value: |colors| &colors.foreground,
    },
    SingleColor {
        name: "cursor",
        label: "Cursor",
        value: |colors| &colors.cursor,
    },
    SingleColor {
        name: "selection",
        label: "Selected text",
        value: |colors| &colors.selection,
    },
    SingleColor {
        name: "accent",
        label: "Active tab and search results",
        value: |colors| &colors.accent,
    },
];

impl SettingsScreen {
    pub(super) fn render_appearance(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![self.title("Theme", cx), self.render_themes(cx)];
        rows.push(self.title("Text", cx));
        rows.push(self.render_fonts(cx));
        rows.extend(TEXT.iter().map(|number| self.render_number(number, cx)));
        rows.push(self.title("Colors", cx));
        rows.extend(COLORS.iter().map(|color| self.render_color(color, cx)));
        rows
    }

    pub(super) fn render_window(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![self.title("Behavior", cx)];
        rows.extend(SWITCHES.iter().map(|switch| self.render_switch(switch, cx)));
        rows.push(self.title("Size and opacity", cx));
        rows.extend(WINDOW.iter().map(|number| self.render_number(number, cx)));
        rows
    }

    /// A button that is marked while it shows the active choice.
    fn choice(&self, id: String, active: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = &Settings::get(cx).theme;
        let accent = hsla(theme.accent);
        let line = hsla(theme.foreground).opacity(LINE);
        div()
            .id(SharedString::from(id))
            .flex_none()
            .px(px(8.0))
            .py(px(2.0))
            .rounded(px(5.0))
            .border_1()
            .border_color(if active { accent } else { line })
            .hover(|style| style.border_color(accent))
            .cursor_pointer()
    }

    fn render_themes(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = Settings::get(cx).config.colors.clone();
        let hex = |text: &str| hsla(parse_hex(text).unwrap_or_default());
        let themes: Vec<_> = theme::presets()
            .into_iter()
            .map(|(name, colors)| {
                let samples = colors.ansi[1..7]
                    .iter()
                    .map(|color| div().size(px(10.0)).rounded(px(2.0)).bg(hex(color)));
                self.choice(format!("theme-{name}"), colors == current, cx)
                    .py(px(6.0))
                    .bg(hex(&colors.background))
                    .text_color(hex(&colors.foreground))
                    .child(name)
                    .child(div().pt(px(4.0)).flex().gap(px(3.0)).children(samples))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.stop(cx);
                            this.save(Change::colors(&colors), cx);
                        }),
                    )
            })
            .collect();
        div()
            .px(px(8.0))
            .py(px(4.0))
            .flex()
            .flex_wrap()
            .gap(px(8.0))
            .children(themes)
            .into_any_element()
    }

    fn render_fonts(&self, cx: &mut Context<Self>) -> AnyElement {
        let current = Settings::get(cx).font_family().to_string();
        let mut fonts = self.fonts.clone();
        if !fonts.contains(&current) {
            fonts.insert(0, current.clone());
        }
        let fonts: Vec<_> = fonts
            .into_iter()
            .map(|family| {
                self.choice(format!("font-{family}"), family == current, cx)
                    .font_family(family.clone())
                    .child(family.clone())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.stop(cx);
                            this.save(vec![Change::new("font", "family", &family)], cx);
                        }),
                    )
            })
            .collect();
        div()
            .px(px(8.0))
            .py(px(4.0))
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .children(fonts)
            .into_any_element()
    }

    fn render_number(&self, number: &'static Number, cx: &mut Context<Self>) -> AnyElement {
        let Number { table, name, .. } = *number;
        let value = (number.value)(&Settings::get(cx).config);
        let default = (number.value)(&Config::default());
        let shown = match number {
            Number { percent: true, .. } => format!("{:.0} %", value * 100.0),
            Number { step, .. } if *step < 1.0 => format!("{value:.1}"),
            _ => format!("{value}"),
        };
        let button = |text: &'static str, up: bool, cx: &mut Context<Self>| {
            let (least, most) = number.limits;
            let next = stepped(value, number.step, up).clamp(least, most);
            self.choice(format!("{name}-{text}"), false, cx)
                .child(text)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.stop(cx);
                        this.save(vec![Change::number(table, name, next)], cx);
                    }),
                )
                .into_any_element()
        };
        let controls = vec![
            button("−", false, cx),
            div()
                .w(px(48.0))
                .flex()
                .justify_center()
                .child(shown)
                .into_any_element(),
            button("+", true, cx),
        ];
        let reset = (value != default).then(|| vec![Change::number(table, name, default)]);
        self.row(name, number.label, reset, controls, cx)
    }

    fn render_switch(&self, switch: &'static Switch, cx: &mut Context<Self>) -> AnyElement {
        let Switch { table, name, .. } = *switch;
        let value = (switch.value)(&Settings::get(cx).config);
        let button = self
            .choice(format!("{name}-switch"), value, cx)
            .child(if value { "On" } else { "Off" })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.stop(cx);
                    this.save(vec![Change::new(table, name, !value)], cx);
                }),
            )
            .into_any_element();
        let quiet = {
            let theme = &Settings::get(cx).theme;
            hsla(theme.foreground).opacity(QUIET)
        };
        div()
            .child(self.row(name, switch.label, None, vec![button], cx))
            .children(switch.note.map(|note| {
                div()
                    .px(px(8.0))
                    .text_size(px(11.0))
                    .text_color(quiet)
                    .child(note)
            }))
            .into_any_element()
    }

    fn render_color(&self, color: &'static SingleColor, cx: &mut Context<Self>) -> AnyElement {
        let name = color.name;
        let value = (color.value)(&Settings::get(cx).config.colors).to_string();
        let line = {
            let theme = &Settings::get(cx).theme;
            hsla(theme.foreground).opacity(LINE)
        };
        let sample = div()
            .size(px(16.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(line)
            .bg(hsla(parse_hex(&value).unwrap_or_default()))
            .into_any_element();
        let editing = self.editing.as_ref().filter(|editing| editing.name == name);
        let text = match editing {
            Some(editing) => self
                .choice(format!("{name}-field"), true, cx)
                .w(px(90.0))
                .child(editing.field.clone())
                .into_any_element(),
            None => self
                .choice(format!("{name}-value"), false, cx)
                .w(px(90.0))
                .child(value.clone())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.edit_color(name, value.clone(), window, cx);
                    }),
                )
                .into_any_element(),
        };
        self.row(name, color.label, None, vec![sample, text], cx)
    }

    fn edit_color(
        &mut self,
        name: &'static str,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.message = None;
        let field = cx.new(|cx| TextField::new(value, window, cx));
        let events = cx.subscribe(&field, |this, field, event, cx| match event {
            FieldEvent::Changed => {}
            FieldEvent::Escape => this.stop(cx),
            FieldEvent::Enter { .. } | FieldEvent::Left => {
                let text = field.read(cx).text().trim().trim_start_matches('#');
                let color = format!("#{}", text.to_lowercase());
                if parse_hex(&color).is_some() {
                    if let Some(name) = this.editing.as_ref().map(|editing| editing.name) {
                        this.save(vec![Change::new("colors", name, color)], cx);
                    }
                    this.stop(cx);
                } else if matches!(event, FieldEvent::Left) {
                    this.stop(cx);
                } else {
                    this.message = Some("Write a color as #rrggbb, for example #1e1e2e.".into());
                    cx.notify();
                }
            }
        });
        self.editing = Some(Editing {
            name,
            field,
            _events: events,
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::stepped;

    #[test]
    fn steps_go_to_round_values() {
        let close = |value: f32, expected: f32| (value - expected).abs() < 1e-4;
        assert!(close(stepped(0.96, 0.05, false), 0.95));
        assert!(close(stepped(0.96, 0.05, true), 1.0));
        assert!(close(stepped(0.95, 0.05, false), 0.9));
        assert!(close(stepped(13.0, 1.0, true), 14.0));
        assert!(close(stepped(1.1, 0.1, true), 1.2));
        assert!(close(stepped(0.3, 0.05, false), 0.25));
    }
}
