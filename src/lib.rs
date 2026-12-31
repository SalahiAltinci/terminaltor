//! Terminaltor, a drop-down terminal for macOS.

mod agents;
mod attributes;
pub mod config;
pub mod fonts;
pub mod grid;
pub mod hotkey;
mod image_protocol;
mod images;
mod input;
pub mod keymap;
mod links;
mod menu_bar;
mod osc_limit;
pub mod panel;
pub mod panes;
mod process;
mod reader;
pub mod search;
pub mod session;
pub mod settings;
pub mod settings_screen;
pub mod terminal;
pub mod text_field;
pub mod theme;
pub mod view;
pub mod workspace;

use std::{cell::OnceCell, rc::Rc};

use futures::{StreamExt, stream};
use gpui::{
    ActivationPolicy, App, AppContext, Bounds, WindowBackgroundAppearance, WindowBounds,
    WindowHandle, WindowKind, WindowOptions, px, size,
};

use crate::{
    config::Config,
    hotkey::Hotkeys,
    menu_bar::MenuBarButton,
    panel::Panel,
    settings::Settings,
    workspace::{Paths, Workspace},
};

/// What shows and hides the window from outside.
enum Action {
    Shortcut,
    Button,
}

/// Runs the app until it quits.
pub fn run() {
    // SAFETY: nothing has started a thread yet.
    unsafe { terminal::clean_environment() };

    let app = gpui_platform::application();
    let main_window: Rc<OnceCell<WindowHandle<Workspace>>> = Rc::default();
    // Opening the app again, for example from Finder or Spotlight, shows the window.
    app.on_reopen({
        let main_window = main_window.clone();
        move |cx| {
            if let Some(window) = main_window.get() {
                let _ = window.update(cx, |workspace, window, cx| workspace.show(window, cx));
            }
        }
    });
    app.run(move |cx| start(main_window, cx));
}

fn start(main_window: Rc<OnceCell<WindowHandle<Workspace>>>, cx: &mut App) {
    // No Dock icon and no menus: the app lives behind its shortcut and its button.
    cx.set_activation_policy(ActivationPolicy::Accessory);
    fonts::add_from_terminal();

    let paths = Paths {
        config: config::path(),
        session: session::path(),
    };
    let loaded = config::load(&paths.config);
    cx.set_global(Settings::new(Config::default()));

    let (hotkeys, presses) = Hotkeys::new();
    let (button, clicks) = MenuBarButton::new().unzip();
    let mut actions = stream::select(
        presses.map(|()| Action::Shortcut),
        stream::iter(clicks).flatten().map(|()| Action::Button),
    );
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(900.0), px(500.0)),
            cx,
        ))),
        titlebar: None,
        focus: false,
        show: false,
        kind: WindowKind::PopUp,
        is_movable: false,
        window_background: WindowBackgroundAppearance::Transparent,
        ..WindowOptions::default()
    };
    let opening = cx.open_window(options, |window, cx| {
        cx.new(|cx| {
            let mut workspace = Workspace::new(paths, Some(hotkeys), Panel::of(window), window, cx);
            workspace.apply_config(loaded, cx);
            workspace.restore_tabs(window, cx);
            workspace.show(window, cx);
            workspace
        })
    });

    cx.spawn(async move |cx| {
        let window = match opening.await {
            Ok(window) => window,
            Err(error) => {
                eprintln!("terminaltor: could not open a window: {error}");
                cx.update(|cx| cx.quit());
                return;
            }
        };
        let _ = main_window.set(window);
        // It disappears with this task.
        let _button = button;
        while let Some(action) = actions.next().await {
            let toggled = window.update(cx, |workspace, window, cx| match action {
                Action::Shortcut => workspace.toggle(window, cx),
                Action::Button => workspace.click_button(window, cx),
            });
            if toggled.is_err() {
                break;
            }
        }
    })
    .detach();
}
