//! One pane: paints a terminal and feeds it keyboard and mouse input.

use std::{ops::Range, path::PathBuf, sync::Arc, time::Duration};

use alacritty_terminal::{
    event::Event,
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point as GridPoint, Side},
    selection::{Selection, SelectionType},
    term::{TermMode, viewport_to_point},
    vte::ansi::CursorShape,
};
use futures::{StreamExt, channel::mpsc::UnboundedReceiver};
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, CursorStyle, DispatchPhase,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, ExternalPaths, FocusHandle,
    FontId, IntoElement, KeyDownEvent, LineLayout, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Render, RenderImage, ScrollEvent, ShapedGlyph, ShapedGlyphs,
    ShapedLine, ShapedRun, SharedString, StrikethroughStyle, Subscription, Task, TextAlign,
    TextRun, UTF16Selection, UnderlineStyle, Window, canvas, div, fill, outline, point, prelude::*,
    px, size,
};

use crate::{
    agents::Conversation,
    config,
    grid::{self, Cursor, Frame, Run, Style},
    images,
    input::{self, MouseAction},
    links,
    search::{Go, Search},
    settings::{CellSize, Settings},
    terminal::{GridSize, Terminal},
    text_field::{FieldEvent, TextField},
    theme::{self, QUIET, hsla, mix},
};

const PADDING_X: Pixels = px(8.0);
const PADDING_Y: Pixels = px(6.0);
/// How often and how many times to look whether a shell is ready, or an agent has started.
const RESUME_INTERVAL: Duration = Duration::from_millis(200);
const RESUME_ATTEMPTS: usize = 150;

pub enum PaneEvent {
    /// The shell has ended.
    Exited,
    Bell,
    Problem(String),
}

enum State {
    /// Waits for the first layout, so the shell starts with the right size.
    Waiting,
    Running(Terminal),
    Failed(String),
}

struct SearchBar {
    field: Entity<TextField>,
    search: Search,
    _events: Subscription,
}

/// Where the grid was painted last.
#[derive(Clone, Copy)]
struct Geometry {
    origin: Point<Pixels>,
    cell: CellSize,
}

pub struct TerminalView {
    id: u64,
    state: State,
    focus: FocusHandle,
    title: Option<String>,
    /// The last known folder. macOS does not tell where a program of another user is,
    /// such as `sudo` or the `login` that starts the shell.
    directory: Option<PathBuf>,
    /// The conversation from last time, until its agent runs again or the user types.
    conversation: Option<Conversation>,
    geometry: Geometry,
    /// Text an input method or dead key is still composing.
    composing: Option<String>,
    selecting: bool,
    last_mouse_cell: Option<(usize, usize)>,
    scroll_remainder: Pixels,
    reported_focus: bool,
    /// The address on the screen, of the link under the mouse. See `address_under_mouse`.
    shown_address: Option<String>,
    search: Option<SearchBar>,
    _focus_changes: Vec<Subscription>,
    _events: Option<Task<()>>,
    _resuming: Option<Task<()>>,
}

impl EventEmitter<PaneEvent> for TerminalView {}

struct PaintedPicture {
    image: Arc<RenderImage>,
    /// Where the whole picture would be.
    whole: Bounds<Pixels>,
    /// The cells that show it.
    visible: Bounds<Pixels>,
}

struct Painted {
    frame: Frame,
    geometry: Geometry,
    pictures: Vec<PaintedPicture>,
    runs: Vec<(Point<Pixels>, ShapedLine)>,
    cursor_text: Option<(Point<Pixels>, ShapedLine)>,
    composing: Option<(Point<Pixels>, ShapedLine)>,
    message: Option<ShapedLine>,
    address: Option<PaintedAddress>,
    active: bool,
}

/// The address of a link, at the edge of the pane.
struct PaintedAddress {
    line: usize,
    columns: usize,
    parts: Vec<(Point<Pixels>, ShapedLine)>,
}

impl TerminalView {
    pub fn new(
        id: u64,
        directory: Option<PathBuf>,
        conversation: Option<Conversation>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.on_release(|this, cx| {
            for image in this
                .terminal()
                .map_or_else(Vec::new, |terminal| terminal.images.clear())
            {
                cx.drop_image(image, None);
            }
        })
        .detach();
        Self {
            id,
            state: State::Waiting,
            focus: cx.focus_handle(),
            title: None,
            directory,
            conversation,
            geometry: Geometry {
                origin: Point::default(),
                cell: CellSize {
                    width: px(8.0),
                    height: px(16.0),
                },
            },
            composing: None,
            selecting: false,
            last_mouse_cell: None,
            scroll_remainder: px(0.0),
            reported_focus: false,
            shown_address: None,
            search: None,
            _focus_changes: Vec::new(),
            _events: None,
            _resuming: None,
        }
    }

    pub fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    fn terminal(&self) -> Option<&Terminal> {
        match &self.state {
            State::Running(terminal) => Some(terminal),
            _ => None,
        }
    }

    /// The folder new tabs and splits start in.
    pub fn directory(&mut self) -> Option<PathBuf> {
        if let Some(directory) = self.terminal().and_then(Terminal::directory) {
            self.directory = Some(directory);
        }
        self.directory.clone()
    }

    /// The conversation with an AI agent that the next start should open again.
    pub fn conversation(&self) -> Option<Conversation> {
        let waiting = self.conversation.clone();
        waiting.or_else(|| self.terminal()?.conversation())
    }

    pub fn running_program(&self) -> Option<String> {
        self.terminal()?.running_program()
    }

    /// Text for the tab: the running program's title, or the folder of a waiting shell.
    pub fn label(&mut self, cx: &App) -> String {
        // All agents at once would take a lot of memory, so each one starts with its pane.
        if matches!(self.state, State::Waiting)
            && Settings::get(cx).config.terminal.resume_agents
            && let Some(name) = self.conversation.as_ref().and_then(Conversation::name)
        {
            return format!("{name} (paused)");
        }
        if let Some(program) = self.running_program() {
            return self.title.clone().unwrap_or(program);
        }
        self.title = None;
        match self.directory() {
            Some(directory) if directory == config::home() => "~".into(),
            Some(directory) => directory
                .file_name()
                .map_or_else(|| "/".into(), |name| name.to_string_lossy().into_owned()),
            None => "shell".into(),
        }
    }

    pub fn configure(&self, cx: &App) {
        if let Some(terminal) = self.terminal() {
            terminal.configure(&Settings::get(cx).config.terminal);
        }
    }

    /// Whether the user works in this pane: it is on screen and has the keyboard.
    fn is_active(&self, window: &Window) -> bool {
        self.focus.is_focused(window) && window.is_window_active()
    }

    /// Tells the program whether the user works in it, if it wants to know.
    fn report_focus(&mut self, window: &Window) {
        let active = self.is_active(window);
        if active == self.reported_focus {
            return;
        }
        self.reported_focus = active;
        if self.mode().contains(TermMode::FOCUS_IN_OUT)
            && let Some(terminal) = self.terminal()
        {
            let report: &[u8] = if active { b"\x1b[I" } else { b"\x1b[O" };
            terminal.write(report.to_vec());
        }
    }

    fn start(&mut self, size: GridSize, window: &mut Window, cx: &mut Context<Self>) {
        // The layout reports it as well, but there is none in a hidden tab or window.
        self._focus_changes = vec![
            cx.on_blur(&self.focus, window, |this, window, _| {
                this.report_focus(window);
            }),
            cx.observe_window_activation(window, |this, window, _| this.report_focus(window)),
        ];
        let directory = self.directory.clone();
        let mut config = Settings::get(cx).config.terminal.clone();
        let hint = self.conversation.as_ref().and_then(Conversation::hint);
        if hint.is_none() {
            self.conversation = None;
        }
        let intro = hint.filter(|_| !config.resume_agents).unwrap_or_default();
        let mut result = Terminal::spawn(&config, directory.clone(), size, self.id, &intro);
        if let Err(error) = &result
            && !config.shell.is_empty()
        {
            cx.emit(PaneEvent::Problem(format!(
                "terminal.shell: {error}. Using your login shell."
            )));
            config.shell.clear();
            result = Terminal::spawn(&config, directory, size, self.id, &intro);
        }
        match result {
            Ok((terminal, events)) => {
                self.state = State::Running(terminal);
                self._events = Some(Self::listen(events, window, cx));
                if config.resume_agents {
                    self._resuming = self.resume(cx);
                }
            }
            Err(error) => self.state = State::Failed(format!("Could not start a shell: {error}")),
        }
    }

    /// Opens the conversation from last time, unless the user types something first.
    fn resume(&self, cx: &mut Context<Self>) -> Option<Task<()>> {
        let mut command = Some(self.conversation.as_ref()?.command()? + "\r");
        Some(cx.spawn(async move |this, cx| {
            for _ in 0..RESUME_ATTEMPTS {
                cx.background_executor().timer(RESUME_INTERVAL).await;
                let runs = this.update(cx, |this, _| {
                    let Some(terminal) = this.terminal() else {
                        return false;
                    };
                    if command.is_some() {
                        if terminal.is_at_prompt()
                            && let Some(command) = command.take()
                        {
                            terminal.write(command.into_bytes());
                        }
                        return false;
                    }
                    terminal.conversation().is_some()
                });
                if runs.unwrap_or(true) {
                    break;
                }
            }
            let _ = this.update(cx, |this, _| this.conversation = None);
        }))
    }

    fn listen(
        mut events: UnboundedReceiver<Event>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.next().await {
                // Take everything that has piled up, so heavy output repaints once.
                let mut batch = vec![event];
                while let Ok(event) = events.try_recv() {
                    batch.push(event);
                }
                let handled = this.update_in(cx, |this, window, cx| {
                    for event in batch {
                        this.handle_event(event, window, cx);
                    }
                    cx.notify();
                });
                if handled.is_err() {
                    break;
                }
            }
        })
    }

    fn handle_event(&mut self, event: Event, window: &Window, cx: &mut Context<Self>) {
        let Some(terminal) = self.terminal() else {
            return;
        };
        match event {
            Event::PtyWrite(text) => terminal.write(text.into_bytes()),
            Event::ColorRequest(index, format) => {
                let color = Settings::get(cx)
                    .theme
                    .index(index, terminal.term.lock().colors());
                terminal.write(format(theme::unpack(color)).into_bytes());
            }
            Event::TextAreaSizeRequest(format) => {
                terminal.write(format(terminal.size().into()).into_bytes());
            }
            // From other panes it would go unnoticed until the user pastes it somewhere.
            Event::ClipboardStore(_, text) if self.is_active(window) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            Event::Title(title) => self.title = Some(title).filter(|title| !title.is_empty()),
            Event::ResetTitle => self.title = None,
            Event::Bell => cx.emit(PaneEvent::Bell),
            Event::Exit => {
                if terminal.has_failed() {
                    cx.emit(PaneEvent::Problem(
                        "A pane was closed, because Terminaltor could not handle its output."
                            .into(),
                    ));
                }
                cx.emit(PaneEvent::Exited);
            }
            // Programs may not read the clipboard.
            Event::ClipboardLoad(..)
            | Event::ClipboardStore(..)
            | Event::Wakeup
            | Event::ChildExit(_)
            | Event::CursorBlinkingChange
            | Event::MouseCursorDirty => {}
        }
    }

    /// Sends what the user typed and returns to the live screen.
    fn send(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        if let Some(terminal) = self.terminal() {
            let mut term = terminal.term.lock();
            term.selection = None;
            term.scroll_display(Scroll::Bottom);
            drop(term);
            terminal.write(bytes);
            self.conversation = None;
            self._resuming = None;
            cx.notify();
        }
    }

    fn mode(&self) -> TermMode {
        self.terminal()
            .map_or(TermMode::NONE, |terminal| *terminal.term.lock().mode())
    }

    pub fn copy(&self, cx: &mut Context<Self>) {
        let text = self
            .terminal()
            .and_then(|terminal| terminal.term.lock().selection_to_string())
            .map(|text| text.replace(images::PLACEHOLDER, ""));
        if let Some(text) = text.filter(|text| !text.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    pub fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.send(input::encode_paste(&text, self.mode()), cx);
        }
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        if let Some(terminal) = self.terminal() {
            let mut term = terminal.term.lock();
            let start = GridPoint::new(term.topmost_line(), Column(0));
            let end = GridPoint::new(term.bottommost_line(), term.last_column());
            let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
            selection.update(end, Side::Right);
            term.selection = Some(selection);
            cx.notify();
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        let Some(terminal) = self.terminal() else {
            return;
        };
        if terminal.running_program().is_none() {
            // The shell clears its screen and draws the prompt again.
            terminal.write(b"\x0c".as_slice());
        }
        cx.spawn(async move |this, cx| {
            // By then the old screen has moved into the history as well.
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            let _ = this.update(cx, |this, cx| {
                if let Some(terminal) = this.terminal() {
                    terminal.term.lock().grid_mut().clear_history();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub fn scroll(&mut self, scroll: Scroll, cx: &mut Context<Self>) {
        if let Some(terminal) = self.terminal() {
            terminal.term.lock().scroll_display(scroll);
            cx.notify();
        }
    }

    pub fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(bar) = &self.search {
            bar.field.update(cx, |field, cx| field.focus(window, cx));
            return;
        }
        let field = cx.new(|cx| TextField::new(String::new(), window, cx));
        let events = cx.subscribe_in(
            &field,
            window,
            |this, field, event, window, cx| match event {
                FieldEvent::Changed => {
                    let text = field.read(cx).text().to_string();
                    if let Some(bar) = &mut this.search {
                        bar.search.set_text(&text);
                    }
                    this.find(Go::Nearest, cx);
                }
                FieldEvent::Enter { shift: false } => this.find(Go::Above, cx),
                FieldEvent::Enter { shift: true } => this.find(Go::Below, cx),
                FieldEvent::Escape => this.close_search(window, cx),
                FieldEvent::Left => {}
            },
        );
        self.search = Some(SearchBar {
            field,
            search: Search::default(),
            _events: events,
        });
        cx.notify();
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn find(&mut self, to: Go, cx: &mut Context<Self>) {
        if let Some(bar) = &mut self.search
            && let State::Running(terminal) = &self.state
        {
            bar.search.go(&mut terminal.term.lock(), to);
            cx.notify();
        }
    }

    fn render_search(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bar = self.search.as_ref()?;
        let theme = &Settings::get(cx).theme;
        let line = hsla(mix(theme.background, theme.foreground, 0.2));
        let quiet = hsla(mix(theme.foreground, theme.background, 0.45));
        let bright = hsla(theme.foreground);
        let button = |id: &'static str, text: &'static str| {
            div()
                .id(id)
                .flex_none()
                .px(px(4.0))
                .text_color(quiet)
                .hover(|style| style.text_color(bright))
                .cursor_pointer()
                .child(text)
        };
        let bar = div()
            .id("search")
            .absolute()
            .top(px(6.0))
            .right(px(10.0))
            .occlude()
            .flex()
            .items_center()
            .gap(px(4.0))
            .pl(px(10.0))
            .pr(px(4.0))
            .py(px(4.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(line)
            .bg(hsla(mix(theme.background, theme.foreground, 0.06)))
            .text_size(px(12.0))
            .text_color(bright)
            .cursor_default()
            .child(div().w(px(180.0)).child(bar.field.clone()))
            .child(
                div()
                    .flex_none()
                    .min_w(px(60.0))
                    .text_color(quiet)
                    .child(bar.search.status()),
            )
            .child(button("match-above", "↑").on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.find(Go::Above, cx);
                }),
            ))
            .child(button("match-below", "↓").on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.find(Go::Below, cx);
                }),
            ))
            .child(button("close-search", "×").on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    this.close_search(window, cx);
                }),
            ));
        Some(bar.into_any_element())
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let option_as_meta = Settings::get(cx).config.terminal.option_as_meta;
        let for_vim = input::line_key_for_vim(&event.keystroke)
            .filter(|_| self.terminal().is_some_and(Terminal::runs_vim));
        let keystroke = for_vim.as_ref().unwrap_or(&event.keystroke);
        if let Some(bytes) = input::encode_key(keystroke, self.mode(), option_as_meta) {
            self.send(bytes, cx);
            cx.stop_propagation();
        }
    }

    /// Column and line on the screen, and which half of the cell. `None` without a shell.
    fn cell_at(&self, position: Point<Pixels>) -> Option<(usize, usize, Side)> {
        let size = self.terminal()?.size();
        let x = (position.x - self.geometry.origin.x) / self.geometry.cell.width;
        let y = (position.y - self.geometry.origin.y) / self.geometry.cell.height;
        let column = (x.max(0.0) as usize).min(size.columns - 1);
        let line = (y.max(0.0) as usize).min(size.lines - 1);
        let side = if x - column as f32 >= 0.5 {
            Side::Right
        } else {
            Side::Left
        };
        Some((column, line, side))
    }

    fn report_mouse(&self, action: MouseAction, column: usize, line: usize, window: &Window) {
        if let Some(terminal) = self.terminal()
            && let Some(bytes) =
                input::encode_mouse(action, column, line, window.modifiers(), self.mode())
        {
            terminal.write(bytes);
        }
    }

    /// Whether the program wants mouse events. Shift gives the mouse back to the user.
    fn program_uses_mouse(&self, shift: bool) -> bool {
        !shift && self.mode().intersects(TermMode::MOUSE_MODE)
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        let Some((column, line, side)) = self.cell_at(event.position) else {
            return;
        };
        self.last_mouse_cell = Some((column, line));

        if self.program_uses_mouse(event.modifiers.shift) && !event.modifiers.platform {
            if let Some(button) = button_code(event.button) {
                self.report_mouse(MouseAction::Press(button), column, line, window);
            }
            return;
        }
        if event.button != MouseButton::Left {
            return;
        }

        let Some(terminal) = self.terminal() else {
            return;
        };
        let mut term = terminal.term.lock();
        let offset = term.grid().display_offset();
        let clicked = viewport_to_point(offset, GridPoint::new(line, Column(column)));

        if event.modifiers.platform {
            let declared = links::declared(&term, clicked);
            let in_text = links::in_text(&term, clicked);
            drop(term);
            if declared.is_some() && declared != self.shown_address {
                // The user has not seen this address yet. Now it appears.
                cx.notify();
            } else if let Some(address) = declared.or(in_text) {
                cx.open_url(&address);
            }
            return;
        }

        if event.modifiers.shift
            && let Some(selection) = &mut term.selection
        {
            selection.update(clicked, side);
        } else {
            let kind = match event.click_count {
                2 => SelectionType::Semantic,
                count if count >= 3 => SelectionType::Lines,
                _ if event.modifiers.alt => SelectionType::Block,
                _ => SelectionType::Simple,
            };
            term.selection = Some(Selection::new(kind, clicked, side));
        }
        drop(term);
        self.selecting = true;
        cx.notify();
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, window: &Window, cx: &mut Context<Self>) {
        let Some((column, line, side)) = self.cell_at(event.position) else {
            return;
        };
        if self.selecting {
            let geometry = self.geometry;
            let Some(terminal) = self.terminal() else {
                return;
            };
            let bottom = geometry.origin.y + geometry.cell.height * terminal.size().lines as f32;
            let mut term = terminal.term.lock();
            if event.position.y < geometry.origin.y {
                term.scroll_display(Scroll::Delta(1));
            } else if event.position.y > bottom {
                term.scroll_display(Scroll::Delta(-1));
            }
            let offset = term.grid().display_offset();
            let current = viewport_to_point(offset, GridPoint::new(line, Column(column)));
            if let Some(selection) = &mut term.selection {
                selection.update(current, side);
            }
            drop(term);
            cx.notify();
            return;
        }

        if self.last_mouse_cell == Some((column, line)) {
            return;
        }
        self.last_mouse_cell = Some((column, line));
        let mode = self.mode();
        let button = event.pressed_button.and_then(button_code);
        let wanted = mode.contains(TermMode::MOUSE_MOTION)
            || mode.contains(TermMode::MOUSE_DRAG) && button.is_some();
        if wanted && !event.modifiers.shift {
            self.report_mouse(MouseAction::Move(button.unwrap_or(3)), column, line, window);
        }
    }

    fn on_mouse_up(&mut self, event: &MouseUpEvent, window: &Window, cx: &mut Context<Self>) {
        if self.selecting && event.button == MouseButton::Left {
            self.selecting = false;
            if let Some(terminal) = self.terminal() {
                let mut term = terminal.term.lock();
                if term.selection.as_ref().is_some_and(Selection::is_empty) {
                    term.selection = None;
                }
            }
            if Settings::get(cx).config.terminal.copy_on_select {
                self.copy(cx);
            }
            cx.notify();
        } else if self.program_uses_mouse(event.modifiers.shift)
            && let Some((column, line, _)) = self.cell_at(event.position)
            && let Some(button) = button_code(event.button)
        {
            self.report_mouse(MouseAction::Release(button), column, line, window);
        }
    }

    fn on_scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let height = self.geometry.cell.height;
        self.scroll_remainder += event.delta.pixel_delta(height).y;
        let lines = (self.scroll_remainder / height).trunc() as i32;
        if lines == 0 {
            return;
        }
        self.scroll_remainder -= height * lines as f32;

        let mode = self.mode();
        if self.program_uses_mouse(event.modifiers.shift) {
            let Some((column, line, _)) = self.cell_at(event.position) else {
                return;
            };
            let wheel = if lines > 0 {
                MouseAction::WheelUp
            } else {
                MouseAction::WheelDown
            };
            for _ in 0..lines.abs() {
                self.report_mouse(wheel, column, line, window);
            }
        } else if mode.contains(TermMode::ALT_SCREEN | TermMode::ALTERNATE_SCROLL)
            && !event.modifiers.shift
        {
            // Pagers and editors without mouse support scroll with the arrow keys.
            let start = if mode.contains(TermMode::APP_CURSOR) {
                "\x1bO"
            } else {
                "\x1b["
            };
            let arrow = if lines > 0 { "A" } else { "B" };
            if let Some(terminal) = self.terminal() {
                let keys = format!("{start}{arrow}").repeat(lines.unsigned_abs() as usize);
                terminal.write(keys.into_bytes());
            }
        } else {
            self.scroll(Scroll::Delta(lines), cx);
        }
    }

    /// The address that a program gave the text under the mouse. It is shown before a click,
    /// because the text can say something else.
    fn address_under_mouse(&self, bounds: Bounds<Pixels>, window: &Window) -> Option<String> {
        let mouse = window.mouse_position();
        if self.selecting || !bounds.contains(&mouse) {
            return None;
        }
        let (column, line, _) = self.cell_at(mouse)?;
        let term = self.terminal()?.term.lock();
        let offset = term.grid().display_offset();
        let point = viewport_to_point(offset, GridPoint::new(line, Column(column)));
        links::declared(&term, point)
    }

    /// Puts the address at the bottom, or at the top if the mouse is at the bottom.
    fn layout_address(&self, window: &Window, settings: &Settings) -> Option<PaintedAddress> {
        let address = self.shown_address.as_ref()?;
        let (_, mouse_line, _) = self.cell_at(window.mouse_position())?;
        let size = self.terminal()?.size();
        let line = if mouse_line + 2 < size.lines {
            size.lines - 1
        } else {
            0
        };
        let Geometry { origin, cell } = self.geometry;
        let theme = &settings.theme;
        let quiet = mix(theme.background, theme.foreground, QUIET);
        let mut columns = 1;
        let mut parts = Vec::new();
        let texts = links::shorten(address, size.columns.saturating_sub(2));
        for (text, color) in texts.iter().zip([quiet, theme.foreground, quiet]) {
            let style = Style {
                color,
                bold: false,
                italic: false,
                underline: None,
                strikeout: false,
            };
            parts.push((
                origin + point(cell.width * columns as f32, cell.height * line as f32),
                shape_run(text, style, cell.width, settings, window),
            ));
            columns += text.chars().count();
        }
        Some(PaintedAddress {
            line,
            columns: columns + 1,
            parts,
        })
    }

    fn on_drop(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        let quoted: Vec<String> = paths
            .paths()
            .iter()
            .map(|path| input::quote_path(&path.to_string_lossy()))
            .collect();
        let text = format!("{} ", quoted.join(" "));
        self.send(input::encode_paste(&text, self.mode()), cx);
        window.focus(&self.focus, cx);
    }

    fn layout(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Painted {
        let scale = window.scale_factor();
        let cell = Settings::get(cx).cell_size(scale, cx);
        let snap = |value: Pixels| (value * scale).round() / scale;
        let geometry = Geometry {
            origin: point(
                snap(bounds.left() + PADDING_X),
                snap(bounds.top() + PADDING_Y),
            ),
            cell,
        };
        self.geometry = geometry;

        let count = |space: Pixels, cell: Pixels, least: usize| {
            ((space / cell).floor().max(0.0) as usize).max(least)
        };
        let grid_size = GridSize {
            columns: count(bounds.size.width - PADDING_X * 2.0, cell.width, 2),
            lines: count(bounds.size.height - PADDING_Y * 2.0, cell.height, 1),
            cell_width: (f32::from(cell.width) * scale).round() as u16,
            cell_height: (f32::from(cell.height) * scale).round() as u16,
        };
        match &mut self.state {
            State::Waiting => self.start(grid_size, window, cx),
            State::Running(terminal) => terminal.resize(grid_size),
            State::Failed(_) => {}
        }

        self.report_focus(window);
        let active = self.reported_focus;
        self.shown_address = self.address_under_mouse(bounds, window);

        let settings = Settings::get(cx);
        let frame = match &self.state {
            State::Running(terminal) => {
                let term = terminal.term.lock();
                let search = self.search.as_mut();
                let matches = search.map_or_else(Vec::new, |bar| bar.search.visible(&term));
                grid::snapshot(&term, &settings.theme, &matches)
            }
            _ => Frame::default(),
        };
        let at = |line: usize, column: usize| {
            geometry.origin + point(cell.width * column as f32, cell.height * line as f32)
        };
        let mut pictures = Vec::new();
        if let State::Running(terminal) = &self.state {
            for item in &frame.pictures {
                // Without a picture, it was removed to save memory. Its cells stay empty.
                let Some(picture) = terminal.images.get(item.part.picture) else {
                    continue;
                };
                let first = at(item.line, item.column);
                let hidden = point(
                    cell.width * item.part.column as f32,
                    cell.height * item.part.row as f32,
                );
                pictures.push(PaintedPicture {
                    image: picture.image,
                    whole: Bounds::new(
                        first - hidden,
                        size(cell.width * picture.width, cell.height * picture.height),
                    ),
                    visible: Bounds::new(
                        first,
                        size(
                            cell.width * item.columns as f32,
                            cell.height * item.lines as f32,
                        ),
                    ),
                });
            }
            for image in terminal.images.take_dropped() {
                // Fails only when the graphics card did not have it.
                let _ = window.drop_image(image);
            }
        }
        let shape = |run: &Run| {
            (
                at(run.line, run.column),
                shape_run(&run.text, run.style, cell.width, settings, window),
            )
        };
        let runs = frame.runs.iter().map(shape).collect();
        let cursor_text = frame
            .cursor
            .as_ref()
            .filter(|cursor| active && cursor.shape == CursorShape::Block)
            .and_then(|cursor| cursor.text.as_ref())
            .map(shape);
        let plain = Style {
            color: settings.theme.foreground,
            bold: false,
            italic: false,
            underline: None,
            strikeout: false,
        };
        let composing = self.composing.as_ref().map(|text| {
            let position = frame
                .cursor
                .as_ref()
                .map_or(geometry.origin, |cursor| at(cursor.line, cursor.column));
            let underline = Some(grid::Underline {
                color: plain.color,
                wavy: false,
            });
            let style = Style { underline, ..plain };
            (
                position,
                shape_run(text, style, cell.width, settings, window),
            )
        });
        let message = match &self.state {
            State::Failed(message) => Some(shape_run(message, plain, cell.width, settings, window)),
            _ => None,
        };
        let address = self.layout_address(window, settings);
        Painted {
            frame,
            geometry,
            pictures,
            runs,
            cursor_text,
            composing,
            message,
            address,
            active,
        }
    }
}

fn button_code(button: MouseButton) -> Option<u8> {
    match button {
        MouseButton::Left => Some(0),
        MouseButton::Middle => Some(1),
        MouseButton::Right => Some(2),
        MouseButton::Navigate(_) => None,
    }
}

fn shape_run(
    text: &str,
    style: Style,
    cell_width: Pixels,
    settings: &Settings,
    window: &Window,
) -> ShapedLine {
    let run = TextRun {
        len: text.len(),
        font: settings.font(style.bold, style.italic),
        color: hsla(style.color),
        background_color: None,
        underline: style.underline.map(|underline| UnderlineStyle {
            thickness: px(1.0),
            color: Some(hsla(underline.color)),
            wavy: underline.wavy,
        }),
        strikethrough: style.strikeout.then(|| StrikethroughStyle {
            thickness: px(1.0),
            color: Some(hsla(style.color)),
        }),
    };
    let text_system = window.text_system();
    let shape = |text: SharedString, run: TextRun| {
        text_system.shape_line(text, px(settings.font_size), &[run], None)
    };
    let mut line = shape(text.to_string().into(), run.clone());
    let font = text_system.resolve_font(&run.font);
    if line.runs.iter().any(|run| run.font_id != font) {
        // Another font for symbols, or a mistake: GPUI knows the font of a shaped letter
        // only by name. The italics of SF Mono and SF Mono Terminal share their names, so
        // it takes the one it loaded last. A letter that every font has shows which.
        let probe = shape("m".into(), TextRun { len: 1, ..run });
        if let Some(namesake) = probe.runs.first().map(|run| run.font_id)
            && namesake != font
        {
            *line = Arc::new(replace_font(&line, namesake, font));
        }
    }
    // Lone symbols keep their own shape, everything else sticks to the grid.
    if text.chars().nth(1).is_some() {
        *line = Arc::new(align_to_cells(&line, cell_width));
    }
    line
}

fn replace_font(line: &LineLayout, from: FontId, to: FontId) -> LineLayout {
    let runs = line.runs.iter().map(|run| ShapedRun {
        font_id: if run.font_id == from { to } else { run.font_id },
        glyphs: ShapedGlyphs::from_vec(run.glyphs.iter().cloned().collect()),
    });
    LineLayout {
        runs: runs.collect(),
        ..*line
    }
}

/// Puts each letter at the start of its cell. GPUI can do that as well, but it leaves
/// letters that are up to one pixel off where they are. Without Retina that makes some of
/// them sharp and others blurry.
fn align_to_cells(line: &LineLayout, cell_width: Pixels) -> LineLayout {
    let mut column = 0;
    let mut letter = px(f32::NEG_INFINITY);
    let mut cell = px(0.0);
    let mut align = |glyph: &ShapedGlyph| {
        let mut glyph = glyph.clone();
        // An accent sits on its letter and does not take a cell.
        if glyph.position.x > letter + cell_width / 2.0 {
            letter = glyph.position.x;
            cell = cell_width * column as f32;
            column += 1;
        }
        glyph.position.x = cell + (glyph.position.x - letter);
        glyph
    };
    let runs = line.runs.iter().map(|run| ShapedRun {
        font_id: run.font_id,
        glyphs: ShapedGlyphs::from_vec(run.glyphs.iter().map(&mut align).collect()),
    });
    LineLayout {
        runs: runs.collect(),
        width: cell_width * column as f32,
        ..*line
    }
}

fn paint(painted: Painted, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
    let Painted {
        frame,
        geometry,
        pictures,
        runs,
        cursor_text,
        composing,
        message,
        address,
        active,
    } = painted;
    let Geometry { origin, cell } = geometry;
    let scale = window.scale_factor();
    let snap = |value: Pixels| (value * scale).round() / scale;
    let paint_text =
        |(position, line): (Point<Pixels>, ShapedLine), window: &mut Window, cx: &mut App| {
            // Fails only when a glyph cannot be drawn. The rest of the screen still can.
            let _ = line.paint(position, cell.height, TextAlign::Left, None, window, cx);
        };

    // Edges are rounded the same way everywhere, so neighbors meet without gaps.
    let area = |line: usize, left: f32, right: f32, top: f32, bottom: f32| {
        let y = origin.y + cell.height * line as f32;
        Bounds::from_corners(
            point(
                snap(origin.x + cell.width * left),
                snap(y + cell.height * top),
            ),
            point(
                snap(origin.x + cell.width * right),
                snap(y + cell.height * bottom),
            ),
        )
    };

    for item in &frame.fills {
        let (left, right) = (item.columns.start as f32, item.columns.end as f32);
        window.paint_quad(fill(
            area(item.line, left, right, 0.0, 1.0),
            hsla(item.color),
        ));
    }
    for picture in pictures {
        // Fails only when the graphics card has no room. The text still can be shown.
        let _ = window.paint_image(
            picture.visible,
            picture.whole,
            Default::default(),
            picture.image,
            0,
            false,
        );
    }
    for block in &frame.blocks {
        let [left, top, right, bottom] = block.area;
        let column = block.column as f32;
        let bounds = area(block.line, column + left, column + right, top, bottom);
        window.paint_quad(fill(bounds, hsla(block.color).opacity(block.alpha)));
    }
    for run in runs {
        paint_text(run, window, cx);
    }

    if let Some(Cursor {
        line,
        column,
        width,
        shape,
        color,
        ..
    }) = frame.cursor
    {
        let (left, right) = (column as f32, (column + width) as f32);
        let cell_area = area(line, left, right, 0.0, 1.0);
        let color = hsla(color);
        if composing.is_none() {
            match shape {
                _ if !active => {
                    window.paint_quad(outline(cell_area, color, Default::default()));
                }
                CursorShape::Block => window.paint_quad(fill(cell_area, color)),
                CursorShape::Beam => {
                    let beam = Bounds::new(cell_area.origin, size(px(2.0), cell_area.size.height));
                    window.paint_quad(fill(beam, color));
                }
                CursorShape::Underline => {
                    let top = cell_area.bottom() - px(2.0);
                    let line = Bounds::from_corners(
                        point(cell_area.left(), top),
                        cell_area.bottom_right(),
                    );
                    window.paint_quad(fill(line, color));
                }
                CursorShape::HollowBlock => {
                    window.paint_quad(outline(cell_area, color, Default::default()));
                }
                CursorShape::Hidden => {}
            }
            if let Some(text) = cursor_text {
                paint_text(text, window, cx);
            }
        }
    }

    if let Some((position, line)) = composing {
        let background = hsla(Settings::get(cx).theme.background);
        let covered = Bounds::new(position, size(line.width(), cell.height));
        window.paint_quad(fill(covered, background));
        paint_text((position, line), window, cx);
    }
    if let Some(address) = address {
        let theme = &Settings::get(cx).theme;
        let (background, line) = (hsla(theme.background), hsla(theme.foreground).opacity(0.2));
        let covered = area(address.line, 0.0, address.columns as f32, 0.0, 1.0);
        window.paint_quad(fill(covered, background));
        window.paint_quad(outline(covered, line, Default::default()));
        for part in address.parts {
            paint_text(part, window, cx);
        }
    }
    if let Some(line) = message {
        paint_text(
            (point(bounds.left() + PADDING_X, origin.y), line),
            window,
            cx,
        );
    }
}

impl Render for TerminalView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = cx.entity();
        let focus = self.focus.clone();
        let grid = canvas(
            {
                let view = view.clone();
                move |bounds, window, cx| {
                    view.update(cx, |view, cx| view.layout(bounds, window, cx))
                }
            },
            move |bounds, painted, window, cx| {
                window.handle_input(&focus, ElementInputHandler::new(bounds, view.clone()), cx);
                // Listen on the whole window, so a selection can leave the pane.
                window.on_mouse_event({
                    let view = view.clone();
                    move |event: &MouseMoveEvent, phase, window, cx| {
                        view.update(cx, |view, cx| {
                            if phase == DispatchPhase::Bubble
                                && (view.selecting || bounds.contains(&event.position))
                            {
                                view.on_mouse_move(event, window, cx);
                            }
                            // Also after it left the pane.
                            if phase == DispatchPhase::Bubble
                                && view.address_under_mouse(bounds, window) != view.shown_address
                            {
                                cx.notify();
                            }
                        });
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    view.update(cx, |view, cx| {
                        if phase == DispatchPhase::Bubble
                            && (view.selecting || bounds.contains(&event.position))
                        {
                            view.on_mouse_up(event, window, cx);
                        }
                    });
                });
                paint(painted, bounds, window, cx);
            },
        )
        .size_full();

        let screen = div()
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_drop(cx.listener(Self::on_drop))
            .child(grid);
        div()
            .relative()
            .size_full()
            .child(screen)
            .children(self.render_search(cx))
    }
}

/// Text input from macOS. A terminal has no editable document, so only the text that is
/// being composed counts as content.
impl EntityInputHandler for TerminalView {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        self.composing.clone()
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let end = self.composing.as_deref().map_or(0, utf16_length);
        Some(UTF16Selection {
            range: end..end,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.composing.as_deref().map(|text| 0..utf16_length(text))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.composing = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composing = None;
        self.send(text.as_bytes().to_vec(), cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composing = Some(text.to_string()).filter(|text| !text.is_empty());
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let term = self.terminal()?.term.lock();
        let cursor = term.grid().cursor.point;
        let line = (cursor.line - Line(0)).0.max(0) as f32;
        let Geometry { origin, cell } = self.geometry;
        Some(Bounds::new(
            origin + point(cell.width * cursor.column.0 as f32, cell.height * line),
            size(cell.width, cell.height),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

fn utf16_length(text: &str) -> usize {
    text.encode_utf16().count()
}

#[cfg(test)]
mod tests {
    use std::{thread, time::Instant};

    use gpui::{Empty, FontId, GlyphId, Modifiers, TestAppContext, VisualTestContext};

    use super::*;
    use crate::config::Config;

    /// Copies each line that it reads, and then makes it the title.
    const COPIES: &str = r"while read -r line; do
        printf '\033]52;c;%s\a\033]2;%s\a' $(printf %s $line | base64) $line
    done";

    /// Makes each report about the focus its title.
    const LISTENS: &str = r"stty raw -echo
    printf '\033[?1004h'
    while key=$(dd bs=3 count=1 2>/dev/null) && test -n $key; do
        printf '\033]2;%s\a' ${key#?}
    done";

    /// Shows a link with a text that looks like another address.
    const LINKS: &str = r"printf '\033]8;;https://example.org/real\033\\https://example.com'
    printf '\033]8;;\033\\\033]2;ready\a'
    read -r line";

    /// A pane that has the keyboard, with a program that copies what it is sent.
    fn copying_pane(
        cx: &mut TestAppContext,
        programs_can_copy: bool,
    ) -> (Entity<TerminalView>, &mut VisualTestContext) {
        pane(cx, COPIES, programs_can_copy)
    }

    /// A pane that has the keyboard.
    fn pane<'a>(
        cx: &'a mut TestAppContext,
        script: &str,
        programs_can_copy: bool,
    ) -> (Entity<TerminalView>, &'a mut VisualTestContext) {
        // The output of the program comes from another thread.
        cx.executor().allow_parking();
        let mut config = Config::default();
        config.terminal.programs_can_copy = programs_can_copy;
        config.terminal.shell = ["/bin/sh", "-c", script].map(String::from).to_vec();
        cx.set_global(Settings::new(config));
        let (view, cx) = cx.add_window_view(|_, cx| TerminalView::new(1, None, None, cx));
        cx.update(|window, _| window.activate_window());
        let pane = view.read_with(cx, |view, _| view.focus.clone());
        cx.update(|window, cx| window.focus(&pane, cx));
        (view, cx)
    }

    /// Sends a word to the program, and returns what is in the clipboard after that.
    fn clipboard_after(
        view: &Entity<TerminalView>,
        word: &str,
        cx: &mut VisualTestContext,
    ) -> String {
        cx.run_until_parked();
        view.update(cx, |view, _| {
            let line = format!("{word}\n");
            view.terminal().expect("it runs").write(line.into_bytes());
        });
        wait_for_title(view, word, cx);
        let item = cx.read_from_clipboard();
        item.and_then(|item| item.text()).unwrap_or_default()
    }

    fn wait_for_title(view: &Entity<TerminalView>, title: &str, cx: &mut VisualTestContext) {
        wait_for(view, title, cx, |view| view.title.as_deref() == Some(title));
    }

    fn wait_for(
        view: &Entity<TerminalView>,
        what: &str,
        cx: &mut VisualTestContext,
        check: impl Fn(&TerminalView) -> bool,
    ) {
        let start = Instant::now();
        cx.run_until_parked();
        while !view.read_with(cx, |view, _| check(view)) {
            let title = view.read_with(cx, |view, _| view.title.clone());
            let waited = start.elapsed();
            assert!(waited < Duration::from_secs(10), "{title:?}, not {what}");
            thread::sleep(Duration::from_millis(10));
            cx.run_until_parked();
        }
    }

    #[gpui::test]
    fn cmd_and_an_arrow_move_the_cursor_in_vim(cx: &mut TestAppContext) {
        let script = "/usr/bin/vim -n -u NONE -c 'call setline(1, \"version 41\")' \\
            -c 'set title titlestring=%{getline(1)}@%c' -c 'normal $'";
        let (view, cx) = pane(cx, script, true);
        wait_for_title(&view, "version 41@10", cx);
        cx.simulate_keystrokes("cmd-left");
        wait_for_title(&view, "version 41@1", cx);
        cx.simulate_keystrokes("cmd-right");
        wait_for_title(&view, "version 41@10", cx);
    }

    #[gpui::test]
    fn programs_know_when_their_tab_is_hidden(cx: &mut TestAppContext) {
        let (view, cx) = pane(cx, LISTENS, true);
        wait_for(&view, "listening", cx, |view| {
            view.reported_focus && view.mode().contains(TermMode::FOCUS_IN_OUT)
        });
        let focus = view.read_with(cx, |view, _| view.focus.clone());
        // Another tab, so this pane is not laid out any more.
        cx.update(|window, cx| {
            window.focus(&cx.focus_handle(), cx);
            window.replace_root(cx, |_, _| Empty);
        });
        wait_for_title(&view, "[O", cx);
        cx.update(|window, cx| {
            window.focus(&focus, cx);
            let view = view.clone();
            window.replace_root(cx, |_, _| Shows(view));
        });
        wait_for_title(&view, "[I", cx);
        cx.deactivate_window();
        wait_for_title(&view, "[O", cx);
    }

    struct Shows(Entity<TerminalView>);
    impl Render for Shows {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    #[gpui::test]
    fn a_link_opens_only_after_its_address_was_shown(cx: &mut TestAppContext) {
        let (view, cx) = pane(cx, LINKS, true);
        wait_for_title(&view, "ready", cx);
        let at = |column: f32, line: f32, cx: &mut VisualTestContext| {
            view.read_with(cx, |view, _| {
                let Geometry { origin, cell } = view.geometry;
                origin + point(cell.width * (column + 0.5), cell.height * (line + 0.5))
            })
        };
        let shown =
            |cx: &mut VisualTestContext| view.read_with(cx, |view, _| view.shown_address.clone());
        let (link, elsewhere) = (at(3.0, 0.0, cx), at(3.0, 2.0, cx));
        let real = Some("https://example.org/real".to_string());

        cx.simulate_mouse_move(link, None, Modifiers::none());
        assert_eq!(shown(cx), real);
        cx.simulate_mouse_move(elsewhere, None, Modifiers::none());
        assert_eq!(shown(cx), None);

        // The mouse was not there before the click.
        cx.simulate_click(link, Modifiers::command());
        assert_eq!(cx.opened_url(), None);
        assert_eq!(shown(cx), real);
        cx.simulate_click(link, Modifiers::command());
        assert_eq!(cx.opened_url(), real);
    }

    #[gpui::test]
    fn programs_copy_only_from_the_active_pane(cx: &mut TestAppContext) {
        let (view, cx) = copying_pane(cx, true);
        assert_eq!(clipboard_after(&view, "one", cx), "one");
        let move_keyboard = |to: &FocusHandle, cx: &mut VisualTestContext| {
            cx.update(|window, cx| window.focus(to, cx));
        };
        let pane = view.read_with(cx, |view, _| view.focus.clone());
        let elsewhere = cx.update(|_, cx| cx.focus_handle());

        // The user works in another pane.
        move_keyboard(&elsewhere, cx);
        assert_eq!(clipboard_after(&view, "two", cx), "one");
        move_keyboard(&pane, cx);
        assert_eq!(clipboard_after(&view, "three", cx), "three");
        // In another app.
        cx.deactivate_window();
        assert_eq!(clipboard_after(&view, "four", cx), "three");
        cx.update(|window, _| window.activate_window());
        assert_eq!(clipboard_after(&view, "five", cx), "five");
        // In another tab, which means that this pane is not even laid out.
        cx.update(|window, cx| {
            window.focus(&elsewhere, cx);
            window.replace_root(cx, |_, _| Empty);
        });
        assert_eq!(clipboard_after(&view, "six", cx), "five");
    }

    #[gpui::test]
    fn copying_by_programs_can_be_turned_off(cx: &mut TestAppContext) {
        let (view, cx) = copying_pane(cx, false);
        assert_eq!(clipboard_after(&view, "one", cx), "");
    }

    #[test]
    fn letters_start_at_their_cells() {
        // Letters 8.65 wide in cells of 9, with an accent on the third one.
        let glyph = |index: usize, x: f32| ShapedGlyph {
            id: GlyphId(1),
            position: point(px(x), px(0.0)),
            index,
            is_emoji: false,
        };
        let glyphs = [(0, 0.0), (1, 8.65), (2, 17.3), (3, 18.3), (5, 25.95)];
        let line = LineLayout {
            runs: vec![ShapedRun {
                font_id: FontId(0),
                glyphs: ShapedGlyphs::from_vec(glyphs.map(|(index, x)| glyph(index, x)).into()),
            }],
            ..LineLayout::default()
        };
        let aligned = align_to_cells(&line, px(9.0));
        let places: Vec<f32> = aligned.runs[0]
            .glyphs
            .iter()
            .map(|glyph| f32::from(glyph.position.x))
            .collect();
        assert_eq!(places[..3], [0.0, 9.0, 18.0]);
        assert!((places[3] - 19.0).abs() < 1e-3, "{places:?}");
        assert_eq!(places[4], 27.0);
        assert_eq!(aligned.width, px(36.0));
    }
}
