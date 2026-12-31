//! Drives the real interface off screen and saves pictures of it:
//!
//!     cargo run --example screenshot -- <folder>   # also checks how it behaves
//!     cargo run --example screenshot -- readme     # takes the pictures for the README
//!
//! It needs no Screen Recording permission, because the window renders into memory.

use std::{
    env, fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use gpui::{
    AnyWindowHandle, AppContext, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    ScrollDelta, ScrollEvent, VisualTestAppContext, WindowHandle, point, px, size,
};
use terminaltor::{
    config::{self, Config},
    fonts,
    settings::Settings,
    workspace::{Paths, Workspace},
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

    fn click(&mut self, x: f32, y: f32, click_count: usize) {
        let window = self.any();
        let event = MouseDownEvent {
            button: MouseButton::Left,
            position: point(px(x), px(y)),
            modifiers: Modifiers::none(),
            click_count,
            first_mouse: false,
        };
        self.cx.simulate_event(window, event);
        self.wait(100);
    }

    fn hover(&mut self, x: f32, y: f32) {
        let window = self.any();
        let event = MouseMoveEvent {
            position: point(px(x), px(y)),
            pressed_button: None,
            modifiers: Modifiers::none(),
        };
        self.cx.simulate_event(window, event);
        self.wait(100);
    }

    fn scroll(&mut self, distance: f32) {
        let window = self.any();
        let event = ScrollEvent {
            position: point(px(600.0), px(300.0)),
            delta: ScrollDelta::Pixels(point(px(0.0), px(distance))),
            ..ScrollEvent::default()
        };
        self.cx.simulate_event(window, event);
        self.wait(100);
    }

    fn type_text(&mut self, text: &str) {
        let window = self.any();
        self.cx.simulate_input(window, text);
    }

    fn titles(&mut self) -> Vec<String> {
        let titles = self
            .window
            .update(&mut self.cx, |workspace, _, _| workspace.tab_titles());
        let titles = titles.expect("the window is open");
        titles.iter().map(|title| title.to_string()).collect()
    }

    /// The line of the config file that sets `name`.
    fn setting(&self, name: &str) -> String {
        let text = fs::read_to_string(self.folder.join("config.toml")).expect("a config file");
        text.lines()
            .find(|line| line.starts_with(&format!("{name} =")))
            .expect("the setting is in the file")
            .to_string()
    }

    /// True when the shell in the focused pane receives what is typed.
    fn shell_has_keyboard(&mut self) -> bool {
        let file = self.folder.join("typed");
        let _ = fs::remove_file(&file);
        self.enter(&format!("touch '{}' && clear", file.display()));
        file.exists()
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

const PROMPT: &str = "PS1='%F{4}%1~%f %F{3}❯%f ' && clear";

fn main() {
    let folder = env::args()
        .nth(1)
        .unwrap_or_else(|| "target/screenshots".into());
    if folder == "readme" {
        readme(&mut start(PathBuf::from("target/readme")));
    } else {
        let folder = PathBuf::from(folder);
        let agents = stand_in_agents(&folder);
        check_everything(start(folder.clone()));
        restart(start(folder.join("restart")), &agents);
        println!("all checks passed");
    }
}

/// The conversation that the stand-in for Claude Code opens.
const CONVERSATION: &str = "3a32a027-bf35-4f7d-b4be-66004a7a3ce2";

/// Puts programs with the names of AI agents into the search path, so the checks do not
/// touch real conversations. Returns the file in which they note how they were started.
fn stand_in_agents(folder: &Path) -> PathBuf {
    fs::create_dir_all(folder).expect("the folder can be created");
    let agents = fs::canonicalize(folder)
        .expect("the folder exists")
        .join("agents");
    let _ = fs::remove_dir_all(&agents);
    for name in ["bin", "sessions", "projects/x"] {
        fs::create_dir_all(agents.join(name)).expect("the folder is writable");
    }
    let log = agents.join("log");
    let note = format!("echo \"$(basename $0) $*\" >> '{}'", log.display());
    // What Claude Code writes when it starts, and with the first message.
    let claude = format!(
        r#"cd "$CLAUDE_CONFIG_DIR"
        touch projects/x/{CONVERSATION}.jsonl
        echo '{{"sessionId":"{CONVERSATION}","kind":"interactive","startedAt":'$(date +%s)'000}}' > sessions/$$.json"#
    );
    for (name, script) in [("claude", claude.as_str()), ("opencode", ":")] {
        let path = agents.join("bin").join(name);
        // The kernel runs scripts as `sh <script>`, but OpenCode is a program of its own.
        let wait = format!("exec -a {name} sleep 60");
        let text = format!("#!/bin/bash\n{note}\n(\n{script}\n)\n{wait}\n");
        fs::write(&path, text).expect("the folder is writable");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("it is ours");
    }
    let path = env::var("PATH").expect("a search path");
    // SAFETY: nothing has started a thread yet.
    unsafe {
        env::set_var("PATH", format!("{}:{path}", agents.join("bin").display()));
        env::set_var("CLAUDE_CONFIG_DIR", &agents);
    }
    log
}

fn start(folder: PathBuf) -> Driver {
    fs::create_dir_all(&folder).expect("the folder can be created");

    fonts::add_from_terminal();
    let mut cx = VisualTestAppContext::new(gpui_platform::current_platform(false));
    let config_path = folder.join("config.toml");
    let shell = r#"shell = ["/bin/zsh", "-f", "-i"]"#;
    let text = config::DEFAULT_CONFIG
        .replace("shell = []", shell)
        .replace("opacity = 0.96", "opacity = 1.0");
    fs::write(&config_path, &text).expect("the folder is writable");
    // The tabs of an earlier run.
    let _ = fs::remove_file(folder.join("session.toml"));

    cx.set_global(Settings::new(Config::default()));
    let window = open(&mut cx, &folder);
    let mut driver = Driver { cx, window, folder };
    driver.wait(600);
    driver.check(1, 1);
    driver
}

/// What the app does when it starts.
fn open(cx: &mut VisualTestAppContext, folder: &Path) -> WindowHandle<Workspace> {
    let paths = Paths {
        config: folder.join("config.toml"),
        session: folder.join("session.toml"),
    };
    let loaded = config::load(&paths.config);
    cx.open_offscreen_window(size(px(1200.0), px(560.0)), |window, cx| {
        cx.new(|cx| {
            let mut workspace = Workspace::new(paths, None, None, window, cx);
            workspace.apply_config(loaded, cx);
            workspace.restore_tabs(window, cx);
            workspace.show(window, cx);
            workspace
        })
    })
    .expect("a window opens")
}

/// Takes the pictures for the README and puts them into `assets`.
fn readme(driver: &mut Driver) {
    let project = env!("CARGO_MANIFEST_DIR");
    let show = "show() { printf '\\e]1337;File=inline=1;%s:%s\\a\\n' \"$2\" \"$(base64 -i $1)\"; }";
    let name = |driver: &mut Driver, name: &str| {
        driver.press("cmd-shift-r");
        driver.type_text(name);
        driver.press("enter");
    };
    let keep = |driver: &mut Driver, name: &str| {
        driver.save(name);
        let from = driver.folder.join(format!("{name}.png"));
        fs::copy(from, format!("{project}/assets/{name}.png")).expect("assets is writable");
    };

    driver.enter(&format!("cd '{project}' && export LESS=R && {PROMPT}"));
    driver.press("cmd-d");
    driver.enter(PROMPT);
    driver.enter("git log --oneline --color -12 | cat");
    driver.press("cmd-shift-d");
    driver.enter(PROMPT);
    driver.enter("git diff --color v0.2.0 v0.3.0 src/lib.rs | tail -12");
    driver.press("cmd-alt-left");
    driver.enter(&format!("{show}; clear"));
    driver.enter("show assets/logo.png height=9");
    driver.enter("sh examples/demo.sh");
    name(driver, "project");
    for tab in ["server", "notes"] {
        driver.press("cmd-t");
        name(driver, tab);
    }
    driver.press("cmd-1");
    keep(driver, "screenshot");

    driver.press("cmd-2");
    driver.enter(&format!("{PROMPT}; cat assets/default_config.toml"));
    driver.press("cmd-f");
    driver.type_text("tab");
    for _ in 0..12 {
        driver.press("enter");
    }
    keep(driver, "search");
    driver.press("escape");

    driver.press("cmd-,");
    keep(driver, "shortcuts");
    driver.click(420.0, 27.0, 1);
    keep(driver, "appearance");
    driver.click(515.0, 27.0, 1);
    keep(driver, "window");
}

fn check_everything(mut driver: Driver) {
    let examples = concat!(env!("CARGO_MANIFEST_DIR"), "/examples");
    driver.enter(&format!("cd '{examples}' && {PROMPT}"));
    driver.enter("sh demo.sh");
    driver.save("1-single");

    // The page shows SF Mono, whose italics have the same names as those of SF Mono Terminal.
    let italics = |driver: &mut Driver| {
        driver.wait(300);
        let window = driver.any();
        let image = driver.cx.capture_screenshot(window);
        let image = image.expect("the window renders");
        image::imageops::crop_imm(&image, 90, 44, 110, 32).to_image()
    };
    let before = italics(&mut driver);
    driver.press("cmd-,");
    driver.click(420.0, 27.0, 1);
    driver.press("escape");
    let after = italics(&mut driver);
    driver.save("1-single-after-settings");
    assert!(before == after, "the italics changed");

    // Splits start in the folder of the pane they come from.
    driver.press("cmd-d");
    driver.check(1, 2);
    driver.enter(&format!("cd .. && {PROMPT} && ls && ls src"));
    driver.press("cmd-shift-d");
    driver.check(1, 3);
    driver.enter(&format!("{PROMPT} && less assets/default_config.toml"));
    driver.press("cmd-t");
    driver.check(2, 4);
    driver.enter(PROMPT);
    driver.press("ctrl-shift-tab");
    driver.save("2-splits");

    // The button in the menu bar.
    for visible in [false, true] {
        let clicked = driver
            .window
            .update(&mut driver.cx, |workspace, window, cx| {
                workspace.click_button(window, cx);
                workspace.is_visible()
            });
        assert_eq!(clicked.expect("the window is open"), visible);
        driver.wait(300);
    }

    names_and_shortcuts(&mut driver);
    search(&mut driver);
    pictures(&mut driver);
    links(&mut driver);
    appearance(&mut driver);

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
    // The tab on the right takes over, but the next checks need the first one.
    driver.press("ctrl-shift-tab");
    driver.check(1, 1);
    driver.press("ctrl-d");
    driver.wait(500);
    driver.check(0, 0);
}

/// Tabs come back with their names, splits, folders and conversations with AI agents.
/// `agents` is the file in which these note how they were started.
fn restart(mut driver: Driver, agents: &Path) {
    let started = || fs::read_to_string(agents).unwrap_or_default();
    // The folder of the shell in the focused pane.
    let folder = |driver: &mut Driver| {
        let file = fs::canonicalize(&driver.folder)
            .expect("the folder exists")
            .join("place");
        driver.enter(&format!("pwd > '{}'", file.display()));
        fs::read_to_string(file).expect("the shell wrote it")
    };
    let gone = driver.folder.join("gone");
    fs::create_dir_all(&gone).expect("the folder is writable");
    let gone = fs::canonicalize(gone).expect("the folder exists");

    driver.enter("cd /usr/share");
    driver.press("cmd-d");
    driver.enter("cd /usr/lib");
    driver.press("cmd-shift-d");
    driver.enter(&format!("cd '{}'", gone.display()));
    driver.press("cmd-alt-up");
    driver.press("cmd-ctrl-left");
    driver.press("cmd-t");
    driver.enter("cd /private/tmp");
    driver.press("cmd-shift-r");
    driver.type_text("sunucu ğ");
    driver.press("enter");
    driver.enter("claude");
    // Two agents without their own conversation in the same folder.
    driver.press("cmd-t");
    driver.enter("cd /private/tmp && opencode");
    driver.press("cmd-d");
    driver.enter("opencode");
    driver.press("cmd-alt-left");
    driver.press("cmd-1");
    driver.wait(1000);
    driver.save("19-before-restart");
    let titles = driver.titles();
    // The stand-in for OpenCode is `sleep` with another name.
    assert_eq!(titles, ["lib", "sunucu ğ", "sleep"]);
    assert_eq!(started(), "claude \nopencode \nopencode \n");
    fs::remove_file(agents).expect("the agents have started");

    let reopen = |driver: &mut Driver| {
        let window = driver.any();
        let closed = driver
            .cx
            .update_window(window, |_, window, _| window.remove_window());
        closed.expect("the window is open");
        driver.window = open(&mut driver.cx, &driver.folder);
        driver.wait(1000);
        driver.check(3, 6);
    };
    fs::remove_dir(&gone).expect("the folder is empty");
    reopen(&mut driver);
    assert_eq!(driver.titles(), ["lib", "sunucu ğ", "tmp"]);
    driver.save("20-after-restart");
    assert_eq!(folder(&mut driver), "/usr/lib\n");
    driver.press("cmd-alt-left");
    assert_eq!(folder(&mut driver), "/usr/share\n");
    // A folder that is gone.
    driver.press("cmd-alt-right");
    driver.press("cmd-alt-down");
    let home = std::env::var("HOME").expect("a home folder");
    assert_eq!(folder(&mut driver), format!("{home}\n"));

    // Without the setting there is only a hint.
    let session = |driver: &Driver| {
        fs::read_to_string(driver.folder.join("session.toml")).expect("a session file")
    };
    driver.press("cmd-2");
    driver.wait(2000);
    driver.save("21-hint");
    assert_eq!(started(), "");
    assert!(session(&driver).contains(CONVERSATION));

    // With it, agents start when their tab is on screen.
    let config = driver.folder.join("config.toml");
    let text = fs::read_to_string(&config).expect("a config file");
    let text = text.replace("resume_agents = false", "resume_agents = true");
    fs::write(&config, text).expect("the folder is writable");
    driver.press("cmd-1");
    reopen(&mut driver);
    assert_eq!(driver.titles()[1..], ["sunucu ğ", "OpenCode (paused)"]);
    driver.save("23-paused");
    assert_eq!(started(), "");
    assert!(session(&driver).contains(CONVERSATION));
    driver.press("cmd-2");
    driver.wait(2000);
    assert_eq!(started(), format!("claude --resume {CONVERSATION}\n"));
    assert!(session(&driver).contains(CONVERSATION));
    driver.save("22-conversation");
    driver.press("ctrl-c");
    driver.wait(1000);
    assert!(!session(&driver).contains(CONVERSATION));
    assert_eq!(folder(&mut driver), "/private/tmp\n");
    driver.press("cmd-3");
    driver.wait(2000);
    assert!(
        started().ends_with("\nopencode --continue\n"),
        "{}",
        started()
    );
    assert_eq!(started().lines().count(), 2);

    // Closed tabs stay closed.
    for _ in 0..8 {
        driver.press("cmd-w");
    }
    driver.check(0, 0);
    let saved = session(&driver);
    assert!(!saved.contains("directory"), "{saved}");
}

/// Starts and ends on the first of two tabs.
fn names_and_shortcuts(driver: &mut Driver) {
    const TAB_BAR: f32 = 545.0;
    let automatic = driver.titles();

    // Clicking a tab leaves the keyboard with its shell.
    driver.click(150.0, TAB_BAR, 1);
    assert!(driver.shell_has_keyboard(), "after a click on a tab");

    // Names: a double click starts, Enter keeps, Escape does not.
    driver.click(150.0, TAB_BAR, 1);
    driver.click(150.0, TAB_BAR, 2);
    driver.type_text("sunucu ğ1");
    driver.press("backspace");
    driver.save("5-renaming");
    driver.press("enter");
    assert_eq!(driver.titles()[1], "sunucu ğ");
    assert!(driver.shell_has_keyboard(), "after naming a tab");
    driver.press("cmd-shift-r");
    driver.type_text("other");
    driver.press("escape");
    assert_eq!(driver.titles()[1], "sunucu ğ");
    // Leaving the tab keeps the name as well.
    driver.press("cmd-shift-r");
    driver.press("right");
    driver.type_text(" 2");
    driver.press("ctrl-shift-tab");
    assert_eq!(driver.titles()[1], "sunucu ğ 2");
    // Opening the field without a change does not fix the automatic title.
    driver.press("cmd-shift-r");
    driver.press("enter");
    assert_eq!(driver.titles()[0], automatic[0]);

    // Shortcuts: the first row opens the terminal, the second one is a new tab.
    const SHORTCUT: f32 = 890.0;
    driver.press("cmd-,");
    driver.save("6-settings");
    driver.click(SHORTCUT, 64.0, 1);
    driver.press("ctrl-alt-t");
    assert_eq!(driver.setting("hotkey"), "hotkey = \"ctrl+alt+t\"");

    driver.click(SHORTCUT, 152.0, 1);
    driver.save("7-recording");
    driver.press("ctrl-alt-t");
    assert_eq!(
        driver.setting("new_tab"),
        "new_tab = \"cmd+t\"",
        "opens the terminal"
    );
    driver.press("cmd-d");
    assert_eq!(
        driver.setting("new_tab"),
        "new_tab = \"cmd+t\"",
        "asks first"
    );
    driver.save("8-conflict");
    driver.press("cmd-d");
    assert_eq!(driver.setting("new_tab"), "new_tab = \"cmd+d\"");
    assert_eq!(driver.setting("split_right"), "split_right = \"\"");
    driver.save("9-changed");
    // The settings are still open: Escape closes them, and the new shortcut works.
    driver.press("escape");
    driver.check(2, 4);
    driver.press("cmd-d");
    driver.check(3, 5);
    driver.press("cmd-w");
    driver.check(2, 4);
    driver.press("cmd-1");
}

/// In a tab of its own, with more output than fits on the screen.
fn search(driver: &mut Driver) {
    // The shortcut for a new tab since the check above.
    driver.press("cmd-d");
    driver.enter("PS1='> ' && clear && seq 1 200");
    driver.press("cmd-f");
    driver.type_text("14");
    // 14, 114 and 140 to 149. The search starts at the bottom.
    driver.press("enter");
    driver.press("shift-enter");
    driver.press("enter");
    driver.save("10-search");
    driver.press("escape");
    assert!(driver.shell_has_keyboard(), "after a search");
    driver.press("cmd-w");
    driver.press("cmd-1");
}

fn appearance(driver: &mut Driver) {
    driver.press("cmd-,");
    driver.click(400.0, 27.0, 1);
    driver.save("11-appearance");
    // A theme writes all colors, and the text size goes up by one.
    driver.click(435.0, 111.0, 1);
    driver.click(899.0, 320.0, 1);
    assert_eq!(driver.setting("background"), "background = \"#fafafa\"");
    assert_eq!(driver.setting("size"), "size = 14.0");
    // The font of Apple's Terminal, which macOS does not list.
    driver.click(356.0, 286.0, 1);
    let family = driver.setting("family");
    assert!(
        family.starts_with("family = \"SF Mono Terminal\""),
        "{family}"
    );

    // The first color, at the end of the page.
    driver.scroll(-2000.0);
    driver.save("12-colors");
    const BACKGROUND: f32 = 365.0;
    driver.click(870.0, BACKGROUND, 1);
    driver.type_text("nonsense");
    driver.press("enter");
    driver.save("13-wrong-color");
    assert_eq!(driver.setting("background"), "background = \"#fafafa\"");
    driver.press("cmd-a");
    driver.type_text("FFF8E7");
    driver.press("enter");
    assert_eq!(driver.setting("background"), "background = \"#fff8e7\"");
    // Escape leaves the field first and the screen after that.
    driver.click(870.0, BACKGROUND, 1);
    driver.type_text("#000000");
    driver.press("escape");
    assert_eq!(driver.setting("background"), "background = \"#fff8e7\"");
    driver.press("escape");
    driver.save("14-light");

    driver.press("cmd-,");
    driver.click(480.0, 27.0, 1);
    driver.save("17-window");
    let closes = |driver: &Driver| driver.setting("hide_on_focus_loss").contains("= true");
    assert!(closes(driver));
    driver.click(894.0, 97.0, 1);
    assert!(!closes(driver));
    // The opacity shows while it changes: less of the light background is left.
    let brightness = |driver: &mut Driver| {
        let window = driver.any();
        let image = driver.cx.capture_screenshot(window);
        image.expect("the window renders").get_pixel(100, 100).0[0]
    };
    let before = brightness(driver);
    for _ in 0..8 {
        driver.click(813.0, 447.0, 1);
    }
    assert!(driver.setting("opacity").starts_with("opacity = 0.6"));
    assert!(brightness(driver) < before - 50);
    driver.save("17-window-see-through");
    for _ in 0..8 {
        driver.click(899.0, 447.0, 1);
    }
    assert_eq!(brightness(driver), before);
    driver.press("escape");

    // All styles of the new font, and the symbols that only it has.
    let demo = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/demo.sh");
    driver.press("cmd-d");
    driver.enter(&format!("{PROMPT} && sh '{demo}'"));
    driver.enter("print '\\e[1;3mbold italic\\e[0m  \\ue0a0 main \\ue0b0 \\ue0b2'");
    driver.save("18-font");
    driver.enter("exit");
    driver.press("cmd-1");
}

/// Shows a picture with both protocols.
/// The address of a link appears at the edge, because the text can say something else.
fn links(driver: &mut Driver) {
    // The shortcut for a new tab, see `search`.
    driver.press("cmd-d");
    driver.enter("PS1='> '; link() { printf '\\e]8;;%s\\e\\\\%s\\e]8;;\\e\\\\\\n' $1 $2 }");
    let address = "https://bank.com@login.example.org/a/page?with=more";
    let picture = |driver: &mut Driver| {
        let window = driver.any();
        let image = driver.cx.capture_screenshot(window);
        image.expect("the window renders")
    };
    for (command, y, name) in [
        ("clear; seq 1 5", 94.0, "24-link"),
        ("clear; seq 1 40", 494.0, "25-link-at-the-bottom"),
    ] {
        driver.enter(&format!("{command}; link '{address}' https://bank.com"));
        driver.hover(600.0, y);
        let before = picture(driver);
        driver.hover(60.0, y);
        assert!(before != picture(driver), "no address of a link");
        driver.save(name);
        driver.hover(600.0, y);
        assert!(before == picture(driver), "the address stays");
    }
    driver.press("cmd-w");
    driver.press("cmd-1");
}

fn pictures(driver: &mut Driver) {
    // A gradient in a circle, transparent around it.
    let picture = image::RgbaImage::from_fn(320, 320, |x, y| {
        let distance = (x as f32 - 160.0).hypot(y as f32 - 160.0);
        let alpha = ((159.0 - distance).clamp(0.0, 1.0) * 255.0) as u8;
        image::Rgba([(x * 255 / 320) as u8, (y * 255 / 320) as u8, 160, alpha])
    });
    let path = driver.folder.join("picture.png");
    picture.save(&path).expect("the folder is writable");
    let path = path.display();
    driver.press("cmd-d");
    driver.enter(&format!("PS1='> '; icon=$(base64 -i '{path}'); clear"));
    driver.enter("printf '\\e]1337;File=inline=1;height=8:%s\\a iTerm2\\n' $icon");
    // The kitty protocol takes the data in small pieces.
    driver.enter(
        "kitty() { local rest=$icon keys=a=T,f=100,q=2,$1; while (( $#rest )); do \
         printf '\\e_G%s,m=%d;%s\\e\\\\' $keys $(( $#rest > 4096 )) $rest[1,4096]; \
         rest=${rest:4096}; keys=q=2; done }",
    );
    driver.enter("kitty r=6; print ' kitty'; kitty c=8,r=3; print ' stretched'");
    driver.save("15-pictures");
    driver.enter("printf '\\e[3;5Htext on top\\e[20;1H'");
    driver.enter("seq 1 12");
    driver.save("16-scrolled-pictures");
    driver.enter("exit");
    // The tab on the right takes over, but the next checks need the first one.
    driver.press("ctrl-shift-tab");
}
