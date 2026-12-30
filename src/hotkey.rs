//! The system-wide shortcut that shows and hides the window.

use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use global_hotkey::{
    Error, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{HotKey, Modifiers},
};

pub struct Hotkeys {
    manager: Option<GlobalHotKeyManager>,
    registered: Vec<HotKey>,
}

impl Hotkeys {
    /// Must run on the main thread. The receiver gets one message per key press.
    pub fn new() -> (Self, UnboundedReceiver<()>) {
        let (sender, receiver) = unbounded();
        GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
            if event.state() == HotKeyState::Pressed {
                // Fails only while the app quits.
                let _ = sender.unbounded_send(());
            }
        }));
        let hotkeys = Self {
            manager: GlobalHotKeyManager::new().ok(),
            registered: Vec::new(),
        };
        (hotkeys, receiver)
    }

    /// Replaces the shortcuts and describes the ones that do not work.
    pub fn set(&mut self, shortcuts: &[&str]) -> Vec<String> {
        let Some(manager) = &self.manager else {
            return vec!["macOS refused system-wide shortcuts".into()];
        };
        for hotkey in self.registered.drain(..) {
            // It was registered by us, so there is nothing to handle.
            let _ = manager.unregister(hotkey);
        }
        let mut warnings = Vec::new();
        for shortcut in shortcuts {
            match parse(shortcut) {
                Err(problem) => warnings.push(format!("hotkey: {problem}")),
                Ok(hotkey) => match manager.register(hotkey) {
                    Ok(()) => self.registered.push(hotkey),
                    Err(Error::AlreadyRegistered(_)) => {
                        warnings.push(format!("hotkey: another app already uses {shortcut}"));
                    }
                    Err(error) => warnings.push(format!("hotkey: {shortcut}: {error}")),
                },
            }
        }
        warnings
    }
}

fn parse(shortcut: &str) -> Result<HotKey, String> {
    let hotkey: HotKey = shortcut
        .parse()
        .map_err(|_| format!("\"{shortcut}\" is not a shortcut"))?;
    let is_function_key = hotkey
        .key
        .to_string()
        .strip_prefix('F')
        .is_some_and(|number| number.parse::<u8>().is_ok());
    let types_text = !hotkey
        .mods
        .intersects(Modifiers::CONTROL | Modifiers::ALT | Modifiers::META);
    if types_text && !is_function_key {
        return Err(format!("\"{shortcut}\" needs cmd, ctrl or alt"));
    }
    Ok(hotkey)
}

#[cfg(test)]
mod tests {
    use global_hotkey::hotkey::Code;

    use super::*;

    #[test]
    fn reads_shortcuts() {
        let default = parse("ctrl+f12").unwrap();
        assert_eq!((default.mods, default.key), (Modifiers::CONTROL, Code::F12));
        assert_eq!(parse("alt+space").unwrap().key, Code::Space);
        assert_eq!(
            parse("cmd+shift+t").unwrap().mods,
            Modifiers::META | Modifiers::SHIFT
        );
        assert_eq!(parse("ctrl+backquote").unwrap().key, Code::Backquote);
        assert_eq!(
            parse("ctrl+intlbackslash").unwrap().key,
            Code::IntlBackslash
        );
        assert_eq!(parse("f12").unwrap().key, Code::F12);
    }

    #[test]
    fn refuses_keys_you_need_for_typing() {
        assert!(parse("a").is_err());
        assert!(parse("shift+a").is_err());
        assert!(parse("space").is_err());
        assert!(parse("ctrl+nonsense").is_err());
    }
}
