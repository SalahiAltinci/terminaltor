//! The native side of the drop-down window: where it sits, and showing and hiding it
//! without activating the app, so the previous app gets the keyboard back.
//!
//! AppKit answers these calls with events that GPUI handles at once. Call them only from
//! a spawned task, never while GPUI is updating.

use gpui::Window;
use objc2::{MainThreadMarker, msg_send, rc::Retained};
use objc2_app_kit::{
    NSApplication, NSEvent, NSScreen, NSView, NSWindow, NSWindowAnimationBehavior,
    NSWindowCollectionBehavior, NSWindowStyleMask,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// Just below the menu bar (24) and above the windows of other apps.
const WINDOW_LEVEL: isize = 23;

#[derive(Clone)]
pub struct Panel {
    window: Retained<NSWindow>,
    view: Retained<NSView>,
}

#[derive(Clone, Copy, Debug)]
pub struct Placement {
    pub width: f32,
    pub height: f32,
}

impl Panel {
    pub fn of(window: &Window) -> Option<Self> {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return None;
        };
        // SAFETY: GPUI hands out its live NSView, and windows live on the main thread,
        // where this runs because `Window` cannot leave it.
        let view = unsafe { Retained::retain(handle.ns_view.as_ptr().cast::<NSView>()) }?;
        let window = view.window()?;
        Some(Self { window, view })
    }

    pub fn configure(&self) {
        let window = &self.window;
        // Without a title bar macOS does not round the corners or reserve space.
        window.setStyleMask(NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel);
        window.setLevel(WINDOW_LEVEL);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        window.setHasShadow(false);
        window.setMovable(false);
        window.setHidesOnDeactivate(false);
        window.setAnimationBehavior(NSWindowAnimationBehavior::None);
        // Changing the style mask takes the keyboard away from the content.
        window.makeFirstResponder(Some(&self.view));
    }

    /// Shows the window on the screen with the mouse pointer and gives it the keyboard.
    pub fn show(&self, placement: Placement) {
        self.place(placement);
        if let Some(app) = app()
            && app.isHidden()
        {
            app.unhideWithoutActivation();
        }
        self.window.makeKeyAndOrderFront(None);
    }

    pub fn place(&self, placement: Placement) {
        let Some(area) = screen_area() else { return };
        self.window.setFrame_display(frame(area, placement), true);
    }

    pub fn hide(&self) {
        // SAFETY: `orderOut:` takes an optional sender and returns nothing.
        let _: () = unsafe { msg_send![&*self.window, orderOut: None::<&NSWindow>] };
        // Opening the app from Finder or Spotlight activates it. Then only hiding the
        // whole app gives the keyboard back to the previous one.
        if let Some(app) = app()
            && app.isActive()
        {
            app.hide(None);
        }
    }
}

fn app() -> Option<Retained<NSApplication>> {
    MainThreadMarker::new().map(NSApplication::sharedApplication)
}

/// The usable part of the screen with the mouse pointer.
fn screen_area() -> Option<NSRect> {
    let marker = MainThreadMarker::new()?;
    let mouse = NSEvent::mouseLocation();
    let screens = NSScreen::screens(marker);
    let contains = |rect: NSRect| {
        (rect.origin.x..=rect.origin.x + rect.size.width).contains(&mouse.x)
            && (rect.origin.y..=rect.origin.y + rect.size.height).contains(&mouse.y)
    };
    screens
        .iter()
        .find(|screen| contains(screen.frame()))
        .or_else(|| NSScreen::mainScreen(marker))
        .map(|screen| screen.visibleFrame())
}

/// Centered at the top. AppKit's vertical axis points up.
fn frame(area: NSRect, placement: Placement) -> NSRect {
    let width = (area.size.width * f64::from(placement.width)).round();
    let height = (area.size.height * f64::from(placement.height)).round();
    NSRect::new(
        NSPoint::new(
            (area.origin.x + (area.size.width - width) / 2.0).round(),
            area.origin.y + area.size.height - height,
        ),
        NSSize::new(width, height),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sits_centered_at_the_top_of_the_screen() {
        let area = NSRect::new(NSPoint::new(100.0, 50.0), NSSize::new(1000.0, 800.0));
        let frame = frame(
            area,
            Placement {
                width: 0.5,
                height: 0.25,
            },
        );
        assert_eq!(frame.origin, NSPoint::new(350.0, 650.0));
        assert_eq!(frame.size, NSSize::new(500.0, 200.0));
    }
}
