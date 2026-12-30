//! The button in the menu bar that shows and hides the window.

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, NSObject},
    sel,
};
use objc2_app_kit::{NSEventMask, NSImage, NSStatusBar, NSStatusItem, NSVariableStatusItemLength};
use objc2_foundation::NSString;

define_class!(
    // SAFETY: NSObject has no rules for subclasses, and `Target` does not implement `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = UnboundedSender<()>]
    struct Target;

    impl Target {
        // SAFETY: an action gets its sender and returns nothing.
        #[unsafe(method(click:))]
        fn click(&self, _sender: Option<&AnyObject>) {
            // Fails only while the app quits.
            let _ = self.ivars().unbounded_send(());
        }
    }
);

/// The button is there as long as this value.
pub struct MenuBarButton {
    item: Retained<NSStatusItem>,
    /// The button does not keep it alive.
    _target: Retained<Target>,
}

impl MenuBarButton {
    /// The receiver gets one message per click. `None` outside of the main thread.
    pub fn new() -> Option<(Self, UnboundedReceiver<()>)> {
        let marker = MainThreadMarker::new()?;
        let (sender, clicks) = unbounded();
        let target = Target::alloc(marker).set_ivars(sender);
        // SAFETY: `init` of NSObject has this signature.
        let target: Retained<Target> = unsafe { msg_send![super(target), init] };

        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        let button = item.button(marker)?;
        let name = NSString::from_str("Terminaltor");
        // macOS draws its symbols in the color that fits the menu bar.
        let symbol = NSString::from_str("terminal");
        match NSImage::imageWithSystemSymbolName_accessibilityDescription(&symbol, Some(&name)) {
            Some(image) => button.setImage(Some(&image)),
            None => button.setTitle(&NSString::from_str(">_")),
        }
        button.setToolTip(Some(&name));
        // Like a menu, and before the window can lose the keyboard for long.
        button.sendActionOn(NSEventMask::LeftMouseDown);
        // SAFETY: `target` has a method `click:` for actions and lives as long as the button.
        unsafe {
            button.setTarget(Some(&target));
            button.setAction(Some(sel!(click:)));
        }
        let button = Self {
            item,
            _target: target,
        };
        Some((button, clicks))
    }
}

impl Drop for MenuBarButton {
    fn drop(&mut self) {
        NSStatusBar::systemStatusBar().removeStatusItem(&self.item);
    }
}
