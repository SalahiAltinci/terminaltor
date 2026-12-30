//! Drives the real interface off screen and saves pictures of it:
//!
//!     cargo run --example screenshot -- <folder>
//!
//! It needs no Screen Recording permission, because the window renders into memory.

use std::{fs, path::PathBuf, thread, time::Duration};

use gpui::{AnyWindowHandle, AppContext, VisualTestAppContext, WindowHandle, px, size};
use terminaltor::{
    config::{self, Config},
    settings::Settings,
    workspace::Workspace,
};

struct Driver {
    cx: VisualTestAppContext,
    window: WindowHandle<Workspace>,
    folder: PathBuf,
}

impl Driver {
    /// Lets shells run in real time while the app itself runs on simulated time.
    fn wait(&mut self, milliseconds: u64) {
        for _ in 0..milliseconds / 20 {
            thread::sleep(Duration::from_millis(20));
            self.cx.advance_clock(Duration::from_millis(20));
            self.cx.run_until_parked();
        }
    }

    fn any(&self) -> AnyWindowHandle {
        self.window.into()
    }

    fn press(&mut self, keys: &str) {
        let window = self.any();
        self.cx.simulate_keystrokes(window, keys);
        self.wait(100);
    }

    fn enter(&mut self, command: &str) {
        let window = self.any();
        self.cx.simulate_input(window, command);
        self.press("enter");
        self.wait(700);
    }

    fn save(&mut self, name: &str) {
        self.wait(300);
        let window = self.any();
        let image = self
            .cx
            .capture_screenshot(window)
            .expect("the window renders");
        let path = self.folder.join(format!("{name}.png"));
        image.save(&path).expect("the folder is writable");
        println!("{}", path.display());
    }

    fn check(&mut self, tabs: usize, panes: usize) {
        let counts = self.window.update(&mut self.cx, |workspace, _, _| {
            (workspace.tab_count(), workspace.pane_count())
        });
        assert_eq!(
            counts.expect("the window is open"),
            (tabs, panes),
            "(tabs, panes)"
        );
    }
}

fn main() {
    let folder = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "target/screenshots".into()),
    );
    fs::create_dir_all(&folder).expect("the folder can be created");

    let mut cx = VisualTestAppContext::new(gpui_platform::current_platform(false));
    let config_path = folder.join("config.toml");
    let shell = r#"shell = ["/bin/zsh", "-f", "-i"]"#;
    let text = config::DEFAULT_CONFIG
        .replace("shell = []", shell)
        .replace("animation_ms = 140", "animation_ms = 0")
        .replace("opacity = 0.96", "opacity = 1.0");
    fs::write(&config_path, &text).expect("the folder is writable");

    cx.set_global(Settings::new(Config::default()));
    let window = cx
        .open_offscreen_window(size(px(1200.0), px(560.0)), |window, cx| {
            cx.new(|cx| {
                let mut workspace = Workspace::new(config_path.clone(), None, None, window, cx);
                workspace.apply_config(config::parse(&text), cx);
                workspace.show(window, cx);
                workspace
            })
        })
        .expect("a window opens");
    let mut driver = Driver { cx, window, folder };
    driver.wait(600);
    driver.check(1, 1);

    let prompt = "PS1='%F{4}%1~%f %F{3}❯%f ' && clear";
    let examples = concat!(env!("CARGO_MANIFEST_DIR"), "/examples");
    driver.enter(&format!("cd '{examples}' && {prompt}"));
    driver.enter("sh demo.sh");
    driver.save("1-single");

    // Splits start in the folder of the pane they come from.
    driver.press("cmd-d");
    driver.check(1, 2);
    driver.enter(&format!("cd .. && {prompt} && ls && ls src"));
    driver.press("cmd-shift-d");
    driver.check(1, 3);
    driver.enter(&format!("{prompt} && less assets/default_config.toml"));
    driver.press("cmd-t");
    driver.check(2, 4);
    driver.enter(prompt);
    driver.press("ctrl-shift-tab");
    driver.save("2-splits");

    // Closing a busy pane asks first, the second press closes it.
    driver.press("cmd-w");
    driver.check(2, 4);
    driver.save("3-confirm");
    driver.press("cmd-w");
    driver.check(2, 3);

    driver.press("cmd-shift-enter");
    driver.save("4-zoomed");
    driver.press("cmd-shift-enter");
    driver.press("cmd-w");
    driver.check(2, 2);

    // A shell that ends takes its pane along, the last pane takes the tab.
    driver.enter("exit");
    driver.check(1, 1);
    driver.press("ctrl-d");
    driver.wait(500);
    driver.check(0, 0);
    println!("all checks passed");
}
