//! One shell: its pseudo terminal, the emulator state and the process behind it.

use std::{
    borrow::Cow,
    collections::HashMap,
    env,
    ffi::{CStr, OsStr, c_int, c_void},
    fs::File,
    io, mem,
    os::{fd::AsRawFd, unix::ffi::OsStrExt},
    path::PathBuf,
    sync::Arc,
};

use alacritty_terminal::{
    Term,
    event::{Event, EventListener, WindowSize},
    grid::Dimensions,
    sync::FairMutex,
    term::Config as TermConfig,
    tty,
};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

use crate::{
    config::{self, TerminalConfig},
    images::Images,
    reader::{self, Message, Sender},
};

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
    pub fn spawn(
        config: &TerminalConfig,
        directory: Option<PathBuf>,
        size: GridSize,
        id: u64,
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
        let term = Term::new(term_config(config), &size, listener.clone());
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
        process_directory(self.foreground_process()?)
    }

    /// Name of the program that runs in the shell, `None` while the shell waits.
    pub fn running_program(&self) -> Option<String> {
        let process = self.foreground_process()?;
        let (parent, name) = process_info(process)?;
        let is_shell = process == self.child || self.through_login && parent == self.child;
        (!is_shell).then_some(name)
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

/// Asks the kernel about a process. `None` when it is gone or belongs to someone else.
fn process_query<T>(process: c_int, flavor: c_int) -> Option<T> {
    // SAFETY: both structures used with this function are plain C data, for which all
    // zeros is a valid value.
    let mut info: T = unsafe { mem::zeroed() };
    let size = mem::size_of::<T>() as c_int;
    // SAFETY: the buffer is `size` bytes long and writable.
    let written =
        unsafe { libc::proc_pidinfo(process, flavor, 0, (&raw mut info).cast::<c_void>(), size) };
    (written == size).then_some(info)
}

/// Parent process and name.
fn process_info(process: c_int) -> Option<(c_int, String)> {
    let info: libc::proc_bsdinfo = process_query(process, libc::PROC_PIDTBSDINFO)?;
    // SAFETY: the kernel ends both names with a zero byte within the array.
    let name = unsafe { CStr::from_ptr(info.pbi_comm.as_ptr()) };
    Some((info.pbi_ppid as c_int, name.to_string_lossy().into_owned()))
}

fn process_directory(process: c_int) -> Option<PathBuf> {
    let info: libc::proc_vnodepathinfo = process_query(process, libc::PROC_PIDVNODEPATHINFO)?;
    // SAFETY: `vip_path` is a zero-terminated path of at most MAXPATHLEN bytes.
    let path = unsafe { CStr::from_ptr(info.pvi_cdir.vip_path.as_ptr().cast()) };
    let path = PathBuf::from(OsStr::from_bytes(path.to_bytes()));
    path.is_absolute().then_some(path)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use alacritty_terminal::index::{Column, Line, Point};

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
        Terminal::spawn(&config, Some("/usr".into()), SIZE, 1)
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
        let (terminal, _events) = Terminal::spawn(&config, None, SIZE, 1).unwrap();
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
        let (terminal, _events) = Terminal::spawn(&config, None, SIZE, 1).unwrap();
        terminal.write(b"sleep 300\r".as_slice());
        wait_for(|| (terminal.running_program()? == "sleep").then_some(()));
        let program = terminal.foreground_process().unwrap();
        drop(terminal);
        wait_for(|| process_info(program).is_none().then_some(()));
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
        let (_terminal, mut events) = Terminal::spawn(&config, None, SIZE, 1).unwrap();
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
    fn missing_shell_is_an_error() {
        let config = TerminalConfig {
            shell: vec!["/no/such/shell".into()],
            ..TerminalConfig::default()
        };
        assert!(Terminal::spawn(&config, None, SIZE, 1).is_err());
    }
}
