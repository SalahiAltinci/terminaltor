//! One shell: its pseudo terminal, the emulator state and the process behind it.

use std::{
    borrow::Cow, collections::HashMap, env, ffi::c_int, fs::File, io, os::fd::AsRawFd,
    path::PathBuf, sync::Arc,
};

use alacritty_terminal::{
    Term,
    event::{Event, EventListener, WindowSize},
    grid::Dimensions,
    sync::FairMutex,
    term::{Config as TermConfig, Osc52, TermMode},
    tty,
    vte::ansi::Processor,
};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

use crate::{
    agents::Conversation,
    config::{self, TerminalConfig},
    images::Images,
    process,
    reader::{self, Message, Sender},
};

/// The names under which Vim and Neovim run. Links such as `view` lead to these.
const VIM: [&str; 3] = ["vim", "nvim", "Vim"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GridSize {
    pub columns: usize,
    pub lines: usize,
    pub cell_width: u16,
    pub cell_height: u16,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.lines
    }

    fn screen_lines(&self) -> usize {
        self.lines
    }

    fn columns(&self) -> usize {
        self.columns
    }
}

impl From<GridSize> for WindowSize {
    fn from(size: GridSize) -> Self {
        let clamp = |value: usize| u16::try_from(value).unwrap_or(u16::MAX);
        Self {
            num_lines: clamp(size.lines),
            num_cols: clamp(size.columns),
            cell_width: size.cell_width,
            cell_height: size.cell_height,
        }
    }
}

/// Passes emulator events from the reader thread to the user interface.
#[derive(Clone)]
pub struct Listener(UnboundedSender<Event>);

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        // Fails only after the pane is gone.
        let _ = self.0.unbounded_send(event);
    }
}

pub struct Terminal {
    pub term: Arc<FairMutex<Term<Listener>>>,
    pub images: Images,
    sender: Sender,
    size: GridSize,
    /// Our own handle to the pseudo terminal, to ask for its foreground process.
    pty: File,
    child: c_int,
    /// The child is `login`, which then starts the shell.
    through_login: bool,
}

impl Terminal {
    /// `intro` appears above everything that the shell writes.
    pub fn spawn(
        config: &TerminalConfig,
        directory: Option<PathBuf>,
        size: GridSize,
        id: u64,
        intro: &str,
    ) -> io::Result<(Self, UnboundedReceiver<Event>)> {
        let options = tty::Options {
            shell: config
                .shell
                .split_first()
                .map(|(program, args)| tty::Shell::new(program.clone(), args.to_vec())),
            working_directory: Some(directory.unwrap_or_else(config::home)),
            drain_on_exit: true,
            env: environment(),
        };
        let pty = tty::new(&options, size.into(), id)?;
        let child = pty.child().id() as c_int;
        let handle = pty.file().try_clone()?;

        let (events, receiver) = unbounded();
        let listener = Listener(events);
        let mut term = Term::new(term_config(config), &size, listener.clone());
        // Before the shell can write anything.
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, intro.as_bytes());
        let term = Arc::new(FairMutex::new(term));
        let images = Images::default();
        let sender = reader::spawn(term.clone(), listener, pty, size.into(), images.clone())?;

        Ok((
            Self {
                term,
                images,
                sender,
                size,
                pty: handle,
                child,
                through_login: config.shell.is_empty(),
            },
            receiver,
        ))
    }

    pub fn configure(&self, config: &TerminalConfig) {
        self.term.lock().set_options(term_config(config));
    }

    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        if !bytes.is_empty() {
            self.sender.send(Message::Input(bytes));
        }
    }

    /// Whether it ended because of a mistake in the emulator.
    pub fn has_failed(&self) -> bool {
        self.sender.has_failed()
    }

    pub fn size(&self) -> GridSize {
        self.size
    }

    pub fn resize(&mut self, size: GridSize) {
        if self.size != size {
            self.size = size;
            self.term.lock().resize(size);
            self.sender.send(Message::Resize(size.into()));
        }
    }

    fn foreground_process(&self) -> Option<c_int> {
        // SAFETY: the descriptor is open for as long as `self.pty` lives.
        let group = unsafe { libc::tcgetpgrp(self.pty.as_raw_fd()) };
        (group > 0).then_some(group)
    }

    /// The folder of the shell, or of the program that runs in it.
    pub fn directory(&self) -> Option<PathBuf> {
        process::directory(self.foreground_process()?)
    }

    /// Name of the program that runs in the shell, `None` while the shell waits.
    pub fn running_program(&self) -> Option<String> {
        let process = self.foreground_process()?;
        let info = process::info(process)?;
        let is_shell = process == self.child || self.through_login && info.parent == self.child;
        (!is_shell).then_some(info.name)
    }

    /// Whether the keys go to Vim or Neovim, also when another program such as git opened it.
    pub fn runs_vim(&self) -> bool {
        self.foreground_process().is_some_and(|group| {
            process::members(group)
                .into_iter()
                .filter_map(process::info)
                .any(|process| VIM.contains(&process.name.as_str()))
        })
    }

    /// The conversation with an AI agent that is open in the shell.
    pub fn conversation(&self) -> Option<Conversation> {
        self.running_program()?;
        Conversation::of(self.foreground_process()?)
    }

    /// True once the shell shows its prompt. While it still starts, something else could
    /// read what is typed, such as a question in `.zshrc`.
    pub fn is_at_prompt(&self) -> bool {
        // Line editors turn this mode on for as long as they wait for a command.
        self.running_program().is_none()
            && self.term.lock().mode().contains(TermMode::BRACKETED_PASTE)
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        self.sender.send(Message::Stop);
    }
}

fn term_config(config: &TerminalConfig) -> TermConfig {
    TermConfig {
        scrolling_history: config.scrollback,
        kitty_keyboard: true,
        osc52: if config.programs_can_copy {
            Osc52::OnlyCopy
        } else {
            Osc52::Disabled
        },
        ..TermConfig::default()
    }
}

fn environment() -> HashMap<String, String> {
    let mut variables = HashMap::from([
        ("TERM".into(), "xterm-256color".into()),
        ("COLORTERM".into(), "truecolor".into()),
        ("TERM_PROGRAM".into(), "Terminaltor".into()),
        (
            "TERM_PROGRAM_VERSION".into(),
            env!("CARGO_PKG_VERSION").into(),
        ),
    ]);
    // Apps started from Finder get no locale, and then programs garble non-ASCII text.
    if ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .all(|name| env::var_os(name).is_none())
    {
        variables.insert("LANG".into(), "en_US.UTF-8".into());
    }
    variables
}

/// Removes variables that belong to the terminal this app was started from.
///
/// # Safety
/// Must run before any other thread starts.
pub unsafe fn clean_environment() {
    for name in [
        "TERM_SESSION_ID",
        "ITERM_SESSION_ID",
        "ITERM_PROFILE",
        "SHLVL",
        "OLDPWD",
    ] {
        // SAFETY: the caller promises that no other thread runs yet.
        unsafe { env::remove_var(name) };
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use alacritty_terminal::{
        event::VoidListener,
        index::{Column, Line, Point},
    };

    use super::*;

    const SIZE: GridSize = GridSize {
        columns: 80,
        lines: 24,
        cell_width: 8,
        cell_height: 16,
    };

    fn shell(script: &str) -> Terminal {
        let config = TerminalConfig {
            shell: vec!["/bin/sh".into(), "-c".into(), script.into()],
            ..TerminalConfig::default()
        };
        Terminal::spawn(&config, Some("/usr".into()), SIZE, 1, "")
            .unwrap()
            .0
    }

    fn wait_for<T>(mut check: impl FnMut() -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            if let Some(value) = check() {
                return value;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "timed out");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn screen(terminal: &Terminal) -> String {
        let term = terminal.term.lock();
        let end = Point::new(
            Line(term.screen_lines() as i32 - 1),
            Column(term.columns() - 1),
        );
        term.bounds_to_string(Point::new(Line(0), Column(0)), end)
    }

    #[test]
    fn runs_a_program_and_shows_its_output() {
        let terminal = shell("printf 'günaydın %s' \"$TERM_PROGRAM\"; sleep 5");
        wait_for(|| {
            screen(&terminal)
                .contains("günaydın Terminaltor")
                .then_some(())
        });
    }

    #[test]
    fn notices_vim() {
        let vim = "/usr/bin/vim -n -u NONE -c 'call setline(1, \"open\")'";
        // Like git, the second one waits for the editor that it opened.
        for script in [format!("exec {vim}"), format!("{vim}; true")] {
            let terminal = shell(&script);
            wait_for(|| screen(&terminal).contains("open").then_some(()));
            assert!(terminal.runs_vim(), "{script}");
        }
        let terminal = shell("echo vim; sleep 5");
        wait_for(|| screen(&terminal).contains("vim").then_some(()));
        assert!(!terminal.runs_vim());
    }

    #[test]
    fn shows_the_intro_first() {
        let config = TerminalConfig {
            shell: vec!["/bin/echo".into(), "ready".into()],
            ..TerminalConfig::default()
        };
        let intro = "\x1b[1mhello\x1b[0m\r\n";
        let (terminal, _events) = Terminal::spawn(&config, None, SIZE, 1, intro).unwrap();
        wait_for(|| screen(&terminal).starts_with("hello\nready").then_some(()));
    }

    #[test]
    fn sends_input_and_resizes() {
        let mut terminal = shell("read line; echo \"got $line\"; stty size; sleep 5");
        terminal.resize(GridSize {
            columns: 100,
            lines: 30,
            ..SIZE
        });
        terminal.write(b"hello\r".as_slice());
        wait_for(|| {
            let text = screen(&terminal);
            (text.contains("got hello") && text.contains("30 100")).then_some(())
        });
    }

    #[test]
    fn knows_the_folder() {
        let terminal = shell("sleep 5");
        assert_eq!(wait_for(|| terminal.directory()), PathBuf::from("/usr"));
    }

    fn names_only_programs(shell: &[&str]) {
        let config = TerminalConfig {
            shell: shell.iter().map(|part| part.to_string()).collect(),
            ..TerminalConfig::default()
        };
        let (terminal, _events) = Terminal::spawn(&config, None, SIZE, 1, "").unwrap();
        terminal.write(b"echo rea''dy\r".as_slice());
        wait_for(|| screen(&terminal).contains("ready").then_some(()));
        wait_for(|| terminal.running_program().is_none().then_some(()));
        terminal.write(b"sleep 5\r".as_slice());
        assert_eq!(wait_for(|| terminal.running_program()), "sleep");
    }

    #[test]
    fn names_programs_in_a_custom_shell() {
        names_only_programs(&["/bin/zsh", "-f", "-i"]);
    }

    #[test]
    fn names_programs_in_the_login_shell() {
        names_only_programs(&[]);
    }

    fn closing_ends(shell: &[&str]) {
        let config = TerminalConfig {
            shell: shell.iter().map(|part| part.to_string()).collect(),
            ..TerminalConfig::default()
        };
        let (terminal, _events) = Terminal::spawn(&config, None, SIZE, 1, "").unwrap();
        terminal.write(b"sleep 300\r".as_slice());
        wait_for(|| (terminal.running_program()? == "sleep").then_some(()));
        let program = terminal.foreground_process().unwrap();
        drop(terminal);
        wait_for(|| process::info(program).is_none().then_some(()));
    }

    #[test]
    fn closing_ends_a_custom_shell_and_its_program() {
        closing_ends(&["/bin/zsh", "-f", "-i"]);
    }

    #[test]
    fn closing_ends_the_login_shell_and_its_program() {
        closing_ends(&[]);
    }

    #[test]
    fn ends_with_the_shell_even_if_another_program_keeps_writing() {
        let config = TerminalConfig {
            shell: ["/bin/sh", "-c", "(trap '' HUP; exec yes) & sleep 0.3"]
                .map(String::from)
                .to_vec(),
            ..TerminalConfig::default()
        };
        let (_terminal, mut events) = Terminal::spawn(&config, None, SIZE, 1, "").unwrap();
        // All waiting events at once: such a program causes many.
        wait_for(|| {
            std::iter::from_fn(|| events.try_recv().ok())
                .any(|event| matches!(event, Event::Exit))
                .then_some(())
        });
    }

    #[test]
    fn shows_everything_a_program_wrote_before_it_ended() {
        let terminal = shell("seq 1 20000; printf 'the end'");
        wait_for(|| screen(&terminal).contains("20000\nthe end").then_some(()));
        assert_eq!(terminal.term.lock().grid().history_size(), 10_000);
    }

    #[test]
    fn any_number_of_keyboard_modes_is_fine() {
        let config = term_config(&TerminalConfig::default());
        let mut term = Term::new(config, &SIZE, VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, "\x1b[>1u".repeat(10_000).as_bytes());
        assert!(term.mode().contains(TermMode::DISAMBIGUATE_ESC_CODES));
    }

    #[test]
    fn missing_shell_is_an_error() {
        let config = TerminalConfig {
            shell: vec!["/no/such/shell".into()],
            ..TerminalConfig::default()
        };
        assert!(Terminal::spawn(&config, None, SIZE, 1, "").is_err());
    }
}
