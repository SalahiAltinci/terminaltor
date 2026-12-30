//! The window content: tabs, split panes, the tab bar and the slide animation.

use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant, SystemTime},
};

use alacritty_terminal::grid::Scroll;
use gpui::{
    AnyElement, Bounds, Context, CursorStyle, Entity, FocusHandle, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, Pixels, Render, SharedString, Subscription, Task, Window,
    canvas, div, prelude::*, px, relative,
};

use crate::{
    agents::Conversation,
    config,
    hotkey::Hotkeys,
    keymap::{self, Command, Run},
    panel::{self, Panel, Placement},
    panes::{Axis, Direction, Divider, PaneId, Tree},
    search::Go,
    session::{self, Layout, SavedTab, Session},
    settings::Settings,
    settings_screen::{ScreenEvent, SettingsScreen},
    text_field::{FieldEvent, TextField},
    theme::{QUIET, hsla, mix},
    view::{PaneEvent, TerminalView},
};

const TAB_BAR_HEIGHT: Pixels = px(30.0);
/// Width of the area around a divider that reacts to the mouse.
const DIVIDER_GRIP: Pixels = px(7.0);
const RESIZE_STEP: f32 = 0.04;
/// How long a second key press confirms closing.
const CONFIRM_TIME: Duration = Duration::from_secs(3);
/// Losing the keyboard this short before a click on the button is part of the click.
const CLICK_TIME: Duration = Duration::from_millis(300);

struct Tab {
    id: u64,
    tree: Tree,
    active: PaneId,
    zoomed: bool,
    /// A bell rang while the tab was out of sight.
    attention: bool,
    /// What runs in the tab, or its folder.
    label: SharedString,
    /// The name the user gave it. Takes the place of the label.
    name: Option<SharedString>,
}

/// The tab whose name is being edited.
struct Renaming {
    tab: u64,
    old_title: String,
    field: Entity<TextField>,
    _events: Subscription,
}

impl Tab {
    fn title(&self) -> SharedString {
        self.name.clone().unwrap_or_else(|| self.label.clone())
    }
}

struct Pane {
    view: Entity<TerminalView>,
    _events: Subscription,
}

/// The files the window reads and writes.
pub struct Paths {
    pub config: PathBuf,
    pub session: PathBuf,
}

/// What a second press within [`CONFIRM_TIME`] closes.
#[derive(Clone, Copy, PartialEq)]
enum Closing {
    Pane(PaneId),
    Tab(u64),
    App,
}

pub struct Workspace {
    tabs: Vec<Tab>,
    active: usize,
    panes: HashMap<PaneId, Pane>,
    next_id: u64,
    /// Has the keyboard on the settings screen, and while there is no pane.
    focus: FocusHandle,
    screen: Option<(Entity<SettingsScreen>, Subscription)>,
    renaming: Option<Renaming>,

    panel: Option<Panel>,
    hotkeys: Option<Hotkeys>,
    /// A shortcut is being recorded, so the system-wide ones are off.
    hotkeys_paused: bool,
    visible: bool,
    /// 0 is hidden, 1 is fully open.
    progress: f32,
    last_frame: Option<Instant>,
    full_height: bool,
    /// When the window was hidden because it lost the keyboard.
    lost_focus: Option<Instant>,

    notice: Option<SharedString>,
    confirm: Option<(Closing, Instant)>,
    config_path: PathBuf,
    config_time: Option<SystemTime>,
    session_path: PathBuf,
    /// What is in the session file.
    saved: Session,

    /// Path of the divider being dragged.
    dragging: Option<Vec<bool>>,
    pane_area: Rc<Cell<Bounds<Pixels>>>,
    _activation: Subscription,
    _keys: Subscription,
    _tick: Task<()>,
}

impl Workspace {
    pub fn new(
        paths: Paths,
        hotkeys: Option<Hotkeys>,
        panel: Option<Panel>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        if let Some(panel) = panel.clone() {
            cx.spawn(async move |_, _| panel.configure()).detach();
        }
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            let hide = Settings::get(cx).config.window.hide_on_focus_loss;
            if hide && this.visible && !window.is_window_active() {
                this.lost_focus = Some(Instant::now());
                this.hide(cx);
            }
        });
        let workspace = cx.weak_entity();
        let keys = cx.intercept_keystrokes(move |event, _, cx| {
            let taken = workspace.update(cx, |this, cx| {
                let screen = this.screen.as_ref().map(|(screen, _)| screen.clone());
                screen.is_some_and(|screen| {
                    screen.update(cx, |screen, cx| screen.on_key(&event.keystroke, cx))
                })
            });
            if taken.unwrap_or(false) {
                cx.stop_propagation();
            }
        });
        Self {
            tabs: Vec::new(),
            active: 0,
            panes: HashMap::new(),
            next_id: 1,
            focus: cx.focus_handle(),
            screen: None,
            renaming: None,
            panel,
            hotkeys,
            hotkeys_paused: false,
            visible: false,
            progress: 0.0,
            last_frame: None,
            full_height: false,
            lost_focus: None,
            notice: None,
            confirm: None,
            config_time: config::modified(&paths.config),
            config_path: paths.config,
            session_path: paths.session,
            saved: Session::default(),
            dragging: None,
            pane_area: Rc::default(),
            _activation: activation,
            _keys: keys,
            _tick: Self::tick(cx),
        }
    }

    /// Twice a second while the window is open: follow the config file and the tab names,
    /// and save the tabs in case the app does not end with `quit`.
    fn tick(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let updated = this.update(cx, |this, cx| {
                    if this.visible {
                        this.reload_config_if_changed(cx);
                        this.refresh_labels(cx);
                        this.save_tabs(cx);
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        })
    }

    pub fn tab_count(&self) -> usize {
        self.tabs.len()
    }

    pub fn pane_count(&self) -> usize {
        self.panes.len()
    }

    /// The texts on the tabs, from left to right.
    pub fn tab_titles(&self) -> Vec<SharedString> {
        self.tabs.iter().map(Tab::title).collect()
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    // Showing and hiding

    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open_without_keyboard = self.progress == 1.0 && !window.is_window_active();
        if self.visible && !open_without_keyboard {
            self.hide(cx);
        } else {
            self.show(window, cx);
        }
    }

    /// The button in the menu bar. The click itself can take the keyboard away, so other
    /// than the shortcut it also hides a window without the keyboard.
    pub fn click_button(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let just_hidden = self
            .lost_focus
            .is_some_and(|time| time.elapsed() < CLICK_TIME);
        if self.visible {
            self.hide(cx);
        } else if !just_hidden {
            self.show(window, cx);
        }
    }

    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reload_config_if_changed(cx);
        if self.tabs.is_empty() {
            self.new_tab(window, cx);
        }
        self.visible = true;
        self.last_frame = None;
        self.clear_attention();
        self.refresh_labels(cx);
        self.focus_active(window, cx);
        let placement = self.placement(cx);
        self.with_panel(cx, move |panel| panel.show(placement));
        cx.notify();
    }

    pub fn hide(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.last_frame = None;
        self.dragging = None;
        self.finish_renaming(cx);
        // Without its system-wide shortcut the terminal could not come back.
        if let Some((screen, _)) = &self.screen {
            screen.update(cx, |screen, cx| screen.stop(cx));
        }
        self.resume_hotkeys(cx);
        self.save_tabs(cx);
        cx.notify();
    }

    fn with_panel(&self, cx: &mut Context<Self>, action: impl FnOnce(&Panel) + 'static) {
        if let Some(panel) = self.panel.clone() {
            cx.spawn(async move |_, _| action(&panel)).detach();
        }
    }

    fn placement(&self, cx: &Context<Self>) -> Placement {
        let window = &Settings::get(cx).config.window;
        Placement {
            width: window.width,
            height: if self.full_height { 1.0 } else { window.height },
        }
    }

    /// Moves the slide forward by the time since the last frame.
    fn animate(&mut self, window: &Window, cx: &mut Context<Self>) {
        let target = if self.visible { 1.0 } else { 0.0 };
        if self.progress == target {
            return;
        }
        let now = Instant::now();
        let elapsed = now - self.last_frame.unwrap_or(now);
        self.last_frame = Some(now);
        let config = &Settings::get(cx).config.window;
        let step = if config.animation && config.animation_ms > 0 {
            elapsed.as_secs_f32() * 1000.0 / config.animation_ms as f32
        } else {
            1.0
        };
        self.progress = if self.visible {
            (self.progress + step).min(1.0)
        } else {
            (self.progress - step).max(0.0)
        };
        if self.progress != target {
            window.request_animation_frame();
        } else if !self.visible {
            self.with_panel(cx, Panel::hide);
        }
    }

    // Settings

    fn reload_config_if_changed(&mut self, cx: &mut Context<Self>) {
        let time = config::modified(&self.config_path);
        // A missing file is usually an editor in the middle of saving.
        if time.is_none() || time == self.config_time {
            return;
        }
        self.config_time = time;
        let loaded = config::load(&self.config_path);
        if loaded.readable {
            self.apply_config(loaded, cx);
        } else {
            // A typo must not take away the shortcuts and colors in use.
            let problem = loaded.warnings.join(" ");
            self.notice = Some(format!("{problem} (keeping the previous settings)").into());
            cx.notify();
        }
    }

    pub fn apply_config(&mut self, loaded: config::Loaded, cx: &mut Context<Self>) {
        let config::Loaded {
            config,
            mut warnings,
            ..
        } = loaded;
        if let Some(hotkeys) = &mut self.hotkeys {
            warnings.extend(hotkeys.set(&config.hotkey.entries()));
            self.hotkeys_paused = false;
        }
        keymap::install(&config.keys, cx);
        let previous = Settings::get(cx);
        let zoomed = (previous.config.font.size == config.font.size).then_some(previous.font_size);
        let mut settings = Settings::new(config);
        // The text size chosen with the shortcuts lasts until the file sets another one.
        settings.font_size = zoomed.unwrap_or(settings.font_size);
        cx.set_global(settings);
        for pane in self.panes.values() {
            pane.view.read(cx).configure(cx);
        }
        if self.visible {
            let placement = self.placement(cx);
            self.with_panel(cx, move |panel| panel.place(placement));
        }
        self.notice = match warnings.as_slice() {
            [] => None,
            [only] => Some(only.clone().into()),
            [first, rest @ ..] => Some(format!("{first} (and {} more)", rest.len()).into()),
        };
        self.repaint_all(cx);
    }

    fn change_font_size(&mut self, change: impl FnOnce(&Settings) -> f32, cx: &mut Context<Self>) {
        let size = change(Settings::get(cx)).clamp(6.0, 72.0);
        cx.global_mut::<Settings>().font_size = size;
        self.repaint_all(cx);
    }

    fn repaint_all(&self, cx: &mut Context<Self>) {
        for pane in self.panes.values() {
            pane.view.update(cx, |_, cx| cx.notify());
        }
        if let Some((screen, _)) = &self.screen {
            screen.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
    }

    fn pause_hotkeys(&mut self) {
        if let Some(hotkeys) = &mut self.hotkeys {
            hotkeys.set(&[]);
            self.hotkeys_paused = true;
        }
    }

    fn resume_hotkeys(&mut self, cx: &mut Context<Self>) {
        if self.hotkeys_paused
            && let Some(hotkeys) = &mut self.hotkeys
        {
            self.hotkeys_paused = false;
            let problems = hotkeys.set(&Settings::get(cx).config.hotkey.entries());
            if !problems.is_empty() {
                self.notice = Some(problems.join(" ").into());
                cx.notify();
            }
        }
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let screen = cx.new(|_| SettingsScreen::default());
        let events = cx.subscribe_in(&screen, window, |this, _, event, window, cx| match event {
            ScreenEvent::Recording(true) => this.pause_hotkeys(),
            ScreenEvent::Recording(false) => this.resume_hotkeys(cx),
            ScreenEvent::Save(changes) => this.save_settings(changes, cx),
            ScreenEvent::ReturnKeyboard => this.focus_active(window, cx),
            ScreenEvent::OpenFile => this.open_config(cx),
            ScreenEvent::Close => this.close_settings(window, cx),
        });
        self.notice = None;
        self.screen = Some((screen, events));
        self.focus_active(window, cx);
        cx.notify();
    }

    fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.screen.take().is_some() {
            self.resume_hotkeys(cx);
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    fn save_settings(&mut self, changes: &[config::Change], cx: &mut Context<Self>) {
        match config::save(&self.config_path, changes) {
            Ok(()) => {
                self.config_time = None;
                self.reload_config_if_changed(cx);
            }
            Err(problem) => {
                self.notice = Some(problem.into());
                cx.notify();
            }
        }
        // Reloading turns them on again, unless the file has a mistake.
        self.resume_hotkeys(cx);
    }

    fn open_config(&self, cx: &mut Context<Self>) {
        let path = self.config_path.clone();
        cx.background_executor()
            .spawn(async move {
                let open = |arguments: &[&str]| {
                    std::process::Command::new("/usr/bin/open")
                        .args(arguments)
                        .arg(&path)
                        .stderr(std::process::Stdio::null())
                        .status()
                        .is_ok_and(|status| status.success())
                };
                // Without an app for .toml files, use the default text editor.
                if !open(&[]) {
                    open(&["-t"]);
                }
            })
            .detach();
    }

    // The tabs of the last time

    /// Opens the saved tabs. Each shell starts when its pane is on screen for the first time.
    pub fn restore_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !Settings::get(cx).config.terminal.restore_tabs {
            return;
        }
        let session = session::load(&self.session_path);
        let mut open = HashSet::new();
        for saved in &session.tabs {
            let tree = self.restore_layout(&saved.layout, &mut open, window, cx);
            let panes = tree.panes();
            let tab = Tab {
                id: self.new_id(),
                active: panes.get(saved.active).unwrap_or(&panes[0]).0,
                zoomed: saved.zoomed && matches!(tree, Tree::Split { .. }),
                tree,
                attention: false,
                label: SharedString::default(),
                name: saved.name.clone().map(SharedString::from),
            };
            self.tabs.push(tab);
        }
        self.active = session.active.min(self.tabs.len().saturating_sub(1));
        self.saved = session;
        self.refresh_labels(cx);
        cx.notify();
    }

    fn restore_layout(
        &mut self,
        layout: &Layout,
        open: &mut HashSet<(PathBuf, Conversation)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Tree {
        match layout {
            Layout::Pane {
                directory,
                conversation,
            } => {
                // The folder may be gone by now.
                let directory = directory.clone().filter(|directory| directory.is_dir());
                // Conversations belong to a folder. Two agents in the same one would get
                // into each other's way.
                let conversation = conversation.clone().filter(|conversation| {
                    directory
                        .clone()
                        .is_some_and(|directory| open.insert((directory, conversation.clone())))
                });
                Tree::Pane(self.new_pane(directory, conversation, window, cx))
            }
            Layout::Split {
                axis,
                ratio,
                first,
                second,
            } => {
                let first = self.restore_layout(first, open, window, cx);
                let second = self.restore_layout(second, open, window, cx);
                Tree::join(*axis, *ratio, first, second)
            }
        }
    }

    fn layout(&self, tree: &Tree, cx: &mut Context<Self>) -> Layout {
        match tree {
            Tree::Pane(id) => {
                let (directory, conversation) = self.panes.get(id).map_or((None, None), |pane| {
                    pane.view
                        .update(cx, |view, _| (view.directory(), view.conversation()))
                });
                Layout::Pane {
                    // The file can only hold text.
                    directory: directory.filter(|directory| directory.to_str().is_some()),
                    conversation,
                }
            }
            Tree::Split {
                axis,
                ratio,
                first,
                second,
            } => Layout::Split {
                axis: *axis,
                ratio: *ratio,
                first: Box::new(self.layout(first, cx)),
                second: Box::new(self.layout(second, cx)),
            },
        }
    }

    fn save_tabs(&mut self, cx: &mut Context<Self>) {
        if !Settings::get(cx).config.terminal.restore_tabs {
            return;
        }
        let tabs = self.tabs.iter().map(|tab| SavedTab {
            name: tab.name.as_ref().map(SharedString::to_string),
            active: tab
                .tree
                .panes()
                .iter()
                .position(|(id, _)| *id == tab.active)
                .unwrap_or(0),
            zoomed: tab.zoomed,
            layout: self.layout(&tab.tree, cx),
        });
        let session = Session {
            tabs: tabs.collect(),
            active: self.active,
        };
        if session != self.saved {
            if let Err(error) = session::save(&self.session_path, &session) {
                let path = self.session_path.display();
                self.notice = Some(format!("could not save the tabs in {path}: {error}").into());
                cx.notify();
            }
            // After a problem, the next change tries again.
            self.saved = session;
        }
    }

    // Tabs and panes

    fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn new_pane(
        &mut self,
        directory: Option<PathBuf>,
        conversation: Option<Conversation>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PaneId {
        let id = self.new_id();
        let view = cx.new(|cx| TerminalView::new(id, directory, conversation, cx));
        let events = cx.subscribe_in(
            &view,
            window,
            move |this, _, event, window, cx| match event {
                PaneEvent::Exited => this.remove_pane(id, window, cx),
                PaneEvent::Bell => this.ring(id, cx),
                PaneEvent::Problem(problem) => {
                    this.notice = Some(problem.clone().into());
                    cx.notify();
                }
            },
        );
        self.panes.insert(
            id,
            Pane {
                view,
                _events: events,
            },
        );
        id
    }

    fn active_view(&self) -> Option<&Entity<TerminalView>> {
        let tab = self.tabs.get(self.active)?;
        self.panes.get(&tab.active).map(|pane| &pane.view)
    }

    fn active_directory(&self, cx: &mut Context<Self>) -> Option<PathBuf> {
        self.active_view()?.update(cx, |view, _| view.directory())
    }

    fn focus_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_renaming(cx);
        let pane = self.active_view().filter(|_| self.screen.is_none());
        let focus = pane.map_or_else(
            || self.focus.clone(),
            |view| view.read(cx).focus_handle().clone(),
        );
        window.focus(&focus, cx);
    }

    fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let directory = self.active_directory(cx);
        let pane = self.new_pane(directory, None, window, cx);
        let tab = Tab {
            id: self.new_id(),
            tree: Tree::Pane(pane),
            active: pane,
            zoomed: false,
            attention: false,
            label: SharedString::default(),
            name: None,
        };
        let index = if self.tabs.is_empty() {
            0
        } else {
            self.active + 1
        };
        self.tabs.insert(index, tab);
        self.select_tab(index, window, cx);
    }

    fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index < self.tabs.len() {
            self.close_settings(window, cx);
            self.active = index;
            self.clear_attention();
            self.refresh_labels(cx);
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    /// Goes `step` tabs further and wraps around at the ends.
    fn cycle_tab(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        if !self.tabs.is_empty() {
            let index = (self.active as isize + step).rem_euclid(self.tabs.len() as isize);
            self.select_tab(index as usize, window, cx);
        }
    }

    fn move_tab(&mut self, step: isize, cx: &mut Context<Self>) {
        let target = self.active.checked_add_signed(step);
        if let Some(target) = target.filter(|target| *target < self.tabs.len()) {
            self.tabs.swap(self.active, target);
            self.active = target;
            cx.notify();
        }
    }

    fn start_renaming(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_renaming(cx);
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        let title = tab.title().to_string();
        let field = cx.new(|cx| TextField::new(title.clone(), window, cx));
        let events = cx.subscribe_in(&field, window, |this, _, event, window, cx| {
            match event {
                FieldEvent::Changed => return,
                FieldEvent::Escape => this.renaming = None,
                FieldEvent::Enter { .. } | FieldEvent::Left => {}
            }
            // Moving the keyboard away also keeps the new name.
            this.focus_active(window, cx);
            cx.notify();
        });
        self.renaming = Some(Renaming {
            tab: id,
            old_title: title,
            field,
            _events: events,
        });
        cx.notify();
    }

    /// Keeps the name in the field. An empty one brings the automatic title back.
    fn finish_renaming(&mut self, cx: &mut Context<Self>) {
        let Some(Renaming {
            tab,
            old_title,
            field,
            ..
        }) = self.renaming.take()
        else {
            return;
        };
        let name = field.read(cx).text().trim().to_string();
        if let Some(tab) = self.tabs.iter_mut().find(|it| it.id == tab)
            && old_title != name
        {
            tab.name = (!name.is_empty()).then(|| name.into());
        }
        cx.notify();
    }

    fn split(&mut self, axis: Axis, window: &mut Window, cx: &mut Context<Self>) {
        let directory = self.active_directory(cx);
        if self.tabs.is_empty() {
            return;
        }
        let new = self.new_pane(directory, None, window, cx);
        let tab = &mut self.tabs[self.active];
        tab.tree.split(tab.active, axis, new);
        tab.active = new;
        tab.zoomed = false;
        self.focus_active(window, cx);
        cx.notify();
    }

    fn focus_pane(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.get_mut(self.active)
            && tab.active != id
            && tab.tree.contains(id)
        {
            tab.active = id;
            tab.zoomed = false;
            self.focus_active(window, cx);
            self.refresh_labels(cx);
            cx.notify();
        }
    }

    fn focus_neighbor(&mut self, to: Direction, window: &mut Window, cx: &mut Context<Self>) {
        let neighbor = self
            .tabs
            .get(self.active)
            .and_then(|tab| tab.tree.neighbor(tab.active, to));
        if let Some(neighbor) = neighbor {
            self.focus_pane(neighbor, window, cx);
        }
    }

    fn remove_pane(&mut self, id: PaneId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.tree.contains(id)) else {
            return;
        };
        self.panes.remove(&id);
        let tab = &mut self.tabs[index];
        let tree = std::mem::replace(&mut tab.tree, Tree::Pane(id));
        match tree.without(id) {
            Some(tree) => {
                tab.tree = tree;
                tab.zoomed = false;
                if tab.active == id {
                    tab.active = tab.tree.panes()[0].0;
                }
                self.focus_active(window, cx);
                cx.notify();
            }
            None => self.remove_tab(index, window, cx),
        }
    }

    fn remove_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let tab = self.tabs.remove(index);
        for (pane, _) in tab.tree.panes() {
            self.panes.remove(&pane);
        }
        if index < self.active || self.active == self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        if self.tabs.is_empty() {
            // The next time the window opens it gets a new shell.
            self.hide(cx);
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    /// Asks for a second key press when programs would be lost. True means go ahead.
    fn confirmed(&mut self, closing: Closing, panes: &[PaneId], cx: &mut Context<Self>) -> bool {
        let now = Instant::now();
        if let Some((asked, time)) = self.confirm.take()
            && asked == closing
            && now - time < CONFIRM_TIME
        {
            self.notice = None;
            return true;
        }
        let programs: Vec<String> = panes
            .iter()
            .filter_map(|id| self.panes.get(id)?.view.read(cx).running_program())
            .collect();
        let subject = match programs.as_slice() {
            [] => return true,
            [program] => format!("{program} is still running"),
            _ => format!("{} programs are still running", programs.len()),
        };
        let action = if closing == Closing::App {
            "quit"
        } else {
            "close"
        };
        self.notice = Some(format!("{subject}. Do that again to {action} anyway.").into());
        self.confirm = Some((closing, now));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(CONFIRM_TIME).await;
            let _ = this.update(cx, |this, cx| {
                if this.confirm.is_some_and(|(_, time)| time == now) {
                    this.confirm = None;
                    this.notice = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
        false
    }

    fn close_active_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let pane = tab.active;
        if self.confirmed(Closing::Pane(pane), &[pane], cx) {
            self.remove_pane(pane, window, cx);
        }
    }

    fn close_tab(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        let panes: Vec<PaneId> = self.tabs[index]
            .tree
            .panes()
            .iter()
            .map(|pane| pane.0)
            .collect();
        if self.confirmed(Closing::Tab(id), &panes, cx) {
            self.remove_tab(index, window, cx);
        }
    }

    fn quit(&mut self, cx: &mut Context<Self>) {
        let panes: Vec<PaneId> = self.panes.keys().copied().collect();
        if self.confirmed(Closing::App, &panes, cx) {
            self.finish_renaming(cx);
            self.save_tabs(cx);
            cx.quit();
        }
    }

    fn ring(&mut self, pane: PaneId, cx: &mut Context<Self>) {
        let on_screen = self.visible.then_some(self.active);
        if let Some(index) = self.tabs.iter().position(|tab| tab.tree.contains(pane))
            && on_screen != Some(index)
        {
            self.tabs[index].attention = true;
            cx.notify();
        }
    }

    fn clear_attention(&mut self) {
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.attention = false;
        }
    }

    fn refresh_labels(&mut self, cx: &mut Context<Self>) {
        for tab in &mut self.tabs {
            if let Some(pane) = self.panes.get(&tab.active) {
                let label = pane.view.update(cx, |view, cx| view.label(cx));
                if tab.label != label {
                    tab.label = label.into();
                    cx.notify();
                }
            }
        }
    }

    fn run(&mut self, Run(command): &Run, window: &mut Window, cx: &mut Context<Self>) {
        // Holding cmd+w must not close one tab after the other, or confirm its own question.
        if !command.repeats() && panel::key_press().is_some_and(|press| press.repeated) {
            return;
        }
        if self.screen.is_some() {
            match command {
                Command::OpenConfig | Command::ClosePane => {
                    self.close_settings(window, cx);
                    return;
                }
                // Going to a tab leaves the settings.
                Command::NewTab
                | Command::NextTab
                | Command::PreviousTab
                | Command::SelectTab(_)
                | Command::LastTab
                | Command::ToggleFullHeight
                | Command::Hide
                | Command::Quit => {}
                _ => return,
            }
        }
        match *command {
            Command::NewTab => self.new_tab(window, cx),
            Command::ClosePane => self.close_active_pane(window, cx),
            Command::NextTab => self.cycle_tab(1, window, cx),
            Command::PreviousTab => self.cycle_tab(-1, window, cx),
            Command::MoveTabRight => self.move_tab(1, cx),
            Command::MoveTabLeft => self.move_tab(-1, cx),
            Command::SelectTab(index) => self.select_tab(index, window, cx),
            Command::LastTab => self.select_tab(self.tabs.len().saturating_sub(1), window, cx),
            Command::RenameTab => {
                if let Some(id) = self.tabs.get(self.active).map(|tab| tab.id) {
                    self.start_renaming(id, window, cx);
                }
            }
            Command::SplitRight => self.split(Axis::Horizontal, window, cx),
            Command::SplitDown => self.split(Axis::Vertical, window, cx),
            Command::Focus(direction) => self.focus_neighbor(direction, window, cx),
            Command::Resize(direction) => {
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    tab.tree.nudge(tab.active, direction, RESIZE_STEP);
                    cx.notify();
                }
            }
            Command::ZoomPane => {
                if let Some(tab) = self.tabs.get_mut(self.active) {
                    tab.zoomed = !tab.zoomed && matches!(tab.tree, Tree::Split { .. });
                    cx.notify();
                }
            }
            Command::IncreaseFont => self.change_font_size(|now| now.font_size + 1.0, cx),
            Command::DecreaseFont => self.change_font_size(|now| now.font_size - 1.0, cx),
            Command::ResetFont => self.change_font_size(|now| now.config.font.size, cx),
            Command::ToggleFullHeight => {
                self.full_height = !self.full_height;
                let placement = self.placement(cx);
                self.with_panel(cx, move |panel| panel.place(placement));
                cx.notify();
            }
            Command::OpenConfig => self.open_settings(window, cx),
            Command::Hide => self.hide(cx),
            Command::Quit => self.quit(cx),
            Command::Copy
            | Command::Paste
            | Command::SelectAll
            | Command::Clear
            | Command::ScrollPageUp
            | Command::ScrollPageDown
            | Command::ScrollToTop
            | Command::ScrollToBottom
            | Command::Find
            | Command::FindAbove
            | Command::FindBelow => self.run_in_pane(*command, window, cx),
        }
    }

    fn run_in_pane(&self, command: Command, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.active_view().cloned() else {
            return;
        };
        view.update(cx, |view, cx| match command {
            Command::Copy => view.copy(cx),
            Command::Paste => view.paste(cx),
            Command::SelectAll => view.select_all(cx),
            Command::Clear => view.clear(cx),
            Command::ScrollPageUp => view.scroll(Scroll::PageUp, cx),
            Command::ScrollPageDown => view.scroll(Scroll::PageDown, cx),
            Command::ScrollToTop => view.scroll(Scroll::Top, cx),
            Command::ScrollToBottom => view.scroll(Scroll::Bottom, cx),
            Command::Find => view.open_search(window, cx),
            Command::FindAbove => view.find(Go::Above, cx),
            Command::FindBelow => view.find(Go::Below, cx),
            _ => {}
        });
    }

    fn on_drag(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.dragging.clone() else {
            return;
        };
        if !event.dragging() {
            self.dragging = None;
            return;
        }
        let area = self.pane_area.get();
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        if let Some(divider) = tab.tree.dividers().into_iter().find(|it| it.path == path) {
            let ratio = match divider.axis {
                Axis::Horizontal => {
                    let x = (event.position.x - area.left()) / area.size.width;
                    (x - divider.area.x) / divider.area.width
                }
                Axis::Vertical => {
                    let y = (event.position.y - area.top()) / area.size.height;
                    (y - divider.area.y) / divider.area.height
                }
            };
            if ratio.is_finite() {
                tab.tree.set_ratio(&path, ratio);
                cx.notify();
            }
        }
    }

    // Rendering

    fn render_panes(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(tab) = self.tabs.get(self.active) else {
            return Vec::new();
        };
        let theme = &Settings::get(cx).theme;
        let shade = hsla(theme.background).opacity(0.35);
        let line = hsla(theme.foreground).opacity(0.16);

        if tab.zoomed {
            return self
                .panes
                .get(&tab.active)
                .map(|pane| {
                    div()
                        .size_full()
                        .child(pane.view.clone())
                        .into_any_element()
                })
                .into_iter()
                .collect();
        }

        let mut elements = Vec::new();
        for (id, area) in tab.tree.panes() {
            let Some(pane) = self.panes.get(&id) else {
                continue;
            };
            elements.push(
                div()
                    .id(("pane", id))
                    .absolute()
                    .left(relative(area.x))
                    .top(relative(area.y))
                    .w(relative(area.width))
                    .h(relative(area.height))
                    .capture_any_mouse_down(cx.listener(move |this, _, window, cx| {
                        this.focus_pane(id, window, cx);
                    }))
                    .child(pane.view.clone())
                    // Inactive panes step back a little.
                    .when(id != tab.active, |this| {
                        this.child(div().absolute().inset_0().bg(shade))
                    })
                    .into_any_element(),
            );
        }
        for (index, divider) in tab.tree.dividers().into_iter().enumerate() {
            let Divider {
                path,
                axis,
                area,
                ratio,
            } = divider;
            let grip = div()
                .id(("divider", index))
                .absolute()
                .occlude()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, _| this.dragging = Some(path.clone())),
                );
            let half = -DIVIDER_GRIP / 2.0;
            elements.push(match axis {
                Axis::Horizontal => grip
                    .left(relative(area.x + area.width * ratio))
                    .top(relative(area.y))
                    .h(relative(area.height))
                    .w(DIVIDER_GRIP)
                    .ml(half)
                    .flex()
                    .justify_center()
                    .cursor(CursorStyle::ResizeLeftRight)
                    .child(div().h_full().w(px(1.0)).bg(line))
                    .into_any_element(),
                Axis::Vertical => grip
                    .top(relative(area.y + area.height * ratio))
                    .left(relative(area.x))
                    .w(relative(area.width))
                    .h(DIVIDER_GRIP)
                    .mt(half)
                    .flex()
                    .flex_col()
                    .justify_center()
                    .cursor(CursorStyle::ResizeUpDown)
                    .child(div().w_full().h(px(1.0)).bg(line))
                    .into_any_element(),
            });
        }
        elements
    }

    fn render_tab(&self, index: usize, tab: &Tab, cx: &mut Context<Self>) -> AnyElement {
        let theme = &Settings::get(cx).theme;
        let accent = hsla(theme.accent);
        let bright = hsla(theme.foreground);
        let quiet = hsla(theme.foreground).opacity(QUIET);
        let hover = hsla(theme.foreground).opacity(0.08);
        let active = index == self.active;
        let id = tab.id;
        let group = SharedString::from(format!("tab-{id}"));
        let field = self
            .renaming
            .as_ref()
            .filter(|renaming| renaming.tab == id)
            .map(|renaming| renaming.field.clone());
        let renaming = field.is_some();

        div()
            .id(("tab", id))
            .group(group.clone())
            .relative()
            .h_full()
            .min_w(px(96.0))
            .max_w(px(220.0))
            .when(renaming, |this| this.w(px(220.0)))
            .pl(px(12.0))
            .pr(px(6.0))
            .flex()
            .items_center()
            .gap(px(8.0))
            .text_color(if active { bright } else { quiet })
            .when(!active, |this| this.hover(|style| style.bg(hover)))
            // The mark touches the terminal above, the tab hangs from it.
            .when(active, |this| {
                this.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(2.0))
                        .bg(accent),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.select_tab(index, window, cx);
                    if event.click_count == 2 {
                        this.start_renaming(id, window, cx);
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| this.close_tab(id, window, cx)),
            )
            .when(tab.attention, |this| {
                this.child(div().flex_none().size(px(6.0)).rounded_full().bg(accent))
            })
            .child(match field {
                Some(field) => div().flex_1().min_w_0().child(field),
                None => div().flex_1().truncate().child(tab.title()),
            })
            .child(
                div()
                    .id(("close-tab", id))
                    .flex_none()
                    .size(px(16.0))
                    .rounded(px(4.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(quiet)
                    .invisible()
                    .group_hover(group, |style| style.visible())
                    .hover(|style| style.bg(hover).text_color(bright))
                    .child("×")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.close_tab(id, window, cx);
                        }),
                    ),
            )
            .into_any_element()
    }

    fn render_tab_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = &Settings::get(cx).theme;
        let line = hsla(theme.foreground).opacity(0.12);
        let quiet = hsla(theme.foreground).opacity(QUIET);
        let bright = hsla(theme.foreground);
        let tabs: Vec<AnyElement> = self
            .tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| self.render_tab(index, tab, cx))
            .collect();
        div()
            .flex_none()
            .h(TAB_BAR_HEIGHT)
            .w_full()
            .flex()
            .border_t_1()
            .border_color(line)
            .text_size(px(12.0))
            .child(
                div()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .overflow_hidden()
                    .children(tabs),
            )
            .child(
                div()
                    .id("new-tab")
                    .flex_none()
                    .h_full()
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .text_size(px(15.0))
                    .text_color(quiet)
                    .hover(|style| style.text_color(bright))
                    .child("+")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| this.new_tab(window, cx)),
                    ),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("open-settings")
                    .flex_none()
                    .h_full()
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .text_color(if self.screen.is_some() { bright } else { quiet })
                    .hover(|style| style.text_color(bright))
                    .child("Settings")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            if this.screen.is_some() {
                                this.close_settings(window, cx);
                            } else {
                                this.open_settings(window, cx);
                            }
                        }),
                    ),
            )
            .into_any_element()
    }

    fn render_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let notice = self.notice.clone()?;
        let theme = &Settings::get(cx).theme;
        Some(
            div()
                .id("notice")
                // Floats above the panes. Taking space would resize every program.
                .absolute()
                .bottom_0()
                .left_0()
                .w_full()
                .occlude()
                .px(px(12.0))
                .py(px(5.0))
                .bg(hsla(mix(theme.background, theme.accent, 0.18)))
                .text_size(px(12.0))
                .text_color(hsla(theme.foreground))
                .child(notice)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.notice = None;
                        cx.notify();
                    }),
                )
                .into_any_element(),
        )
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.animate(window, cx);
        // Fast start, soft landing.
        let eased = 1.0 - (1.0 - self.progress).powi(3);
        let settings = Settings::get(cx);
        let background = hsla(settings.theme.background).opacity(settings.config.window.opacity);
        let full_size = self.full_height || settings.config.window.height >= 1.0;
        let pane_area = self.pane_area.clone();

        div()
            .id("workspace")
            // Otherwise a click on the tab bar would take the keyboard from the pane.
            .when(self.screen.is_some() || self.tabs.is_empty(), |this| {
                this.track_focus(&self.focus)
            })
            .on_action(cx.listener(Self::run))
            .on_mouse_move(cx.listener(Self::on_drag))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.dragging = None),
            )
            .relative()
            .size_full()
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .left_0()
                    .top(relative(eased - 1.0))
                    .size_full()
                    .flex()
                    .flex_col()
                    .bg(background)
                    .when(!full_size, |this| this.rounded_b(px(10.0)))
                    .overflow_hidden()
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .child(
                                canvas(move |bounds, _, _| pane_area.set(bounds), |_, _, _, _| {})
                                    .absolute()
                                    .size_full(),
                            )
                            // Not both: the settings are as see-through as the terminal, so
                            // its opacity can be judged while changing it.
                            .children(match &self.screen {
                                Some((screen, _)) => vec![screen.clone().into_any_element()],
                                None => self.render_panes(cx),
                            })
                            .children(self.render_notice(cx)),
                    )
                    .child(self.render_tab_bar(cx)),
            )
    }
}
