//! The thread that moves bytes between a program and the emulator.

use std::{
    borrow::Cow,
    collections::VecDeque,
    io::{self, ErrorKind, Read, Write},
    panic::{self, AssertUnwindSafe},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::Instant,
};

use alacritty_terminal::{
    Term,
    event::{Event, EventListener, OnResize, WindowSize},
    sync::FairMutex,
    tty::{ChildEvent, EventedPty, EventedReadWrite, Pty},
    vte::ansi::Processor,
};
use polling::{Event as Interest, Events, PollMode, Poller};

use crate::{
    attributes,
    image_protocol::{Part, Scanner},
    images::{Images, Painter},
    osc_limit::{OscLimit, Piece},
};

/// The key under which the emulator's `Pty` reports that its program ended.
const CHILD: usize = 1;

/// How much is read before the emulator gets it.
const BUFFER: usize = 64 << 10;

/// How much is read after the shell ended. Another program may never stop writing.
const LAST_OUTPUT: usize = 4 << 20;

pub enum Message {
    Input(Cow<'static, [u8]>),
    Resize(WindowSize),
    Stop,
}

#[derive(Clone)]
pub struct Sender {
    messages: mpsc::Sender<Message>,
    poller: Arc<Poller>,
    failed: Arc<AtomicBool>,
}

impl Sender {
    /// Does nothing once the program has ended.
    pub fn send(&self, message: Message) {
        if self.messages.send(message).is_ok() {
            let _ = self.poller.notify();
        }
    }

    /// Whether the thread ended because of a mistake in the emulator, and not because the
    /// program did.
    pub fn has_failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }
}

struct Reader<L: EventListener> {
    term: Arc<FairMutex<Term<L>>>,
    listener: L,
    pty: Pty,
    size: WindowSize,
    poller: Arc<Poller>,
    messages: Receiver<Message>,
    /// Input that the program has not taken yet.
    input: VecDeque<u8>,
    parser: Processor,
    osc_limit: OscLimit,
    scanner: Scanner,
    painter: Painter,
}

pub fn spawn<L: EventListener + Clone + Send + 'static>(
    term: Arc<FairMutex<Term<L>>>,
    listener: L,
    pty: Pty,
    size: WindowSize,
    images: Images,
) -> io::Result<Sender> {
    let (sender, messages) = mpsc::channel();
    let poller = Arc::new(Poller::new()?);
    let failed = Arc::new(AtomicBool::new(false));
    let sender = Sender {
        messages: sender,
        poller: poller.clone(),
        failed: failed.clone(),
    };
    let mut reader = Reader {
        term,
        listener,
        pty,
        size,
        poller,
        messages,
        input: VecDeque::new(),
        parser: Processor::new(),
        osc_limit: OscLimit::default(),
        scanner: Scanner::default(),
        painter: Painter::new(images),
    };
    thread::Builder::new()
        .name("terminal".into())
        .spawn(move || {
            // An error means that the program is gone, a panic that its output was too much
            // for the emulator. The pane closes then too, because nothing moves in it.
            let result = panic::catch_unwind(AssertUnwindSafe(|| reader.run()));
            failed.store(result.is_err(), Ordering::Relaxed);
            if !matches!(result, Ok(Ok(()))) {
                reader.term.lock().exit();
            }
            let _ = reader.pty.deregister(&reader.poller);
        })?;
    Ok(sender)
}

impl<L: EventListener> Reader<L> {
    fn run(&mut self) -> io::Result<()> {
        let mut interest = Interest::readable(0);
        // SAFETY: `spawn` removes the pseudo terminal from the poller before it is dropped.
        unsafe {
            self.pty.register(&self.poller, interest, PollMode::Level)?;
        }
        let mut events = Events::new();
        let mut buffer = vec![0; BUFFER];
        loop {
            // Programs can ask to show several changes at once, but not for how long.
            let deadline = self.parser.sync_timeout().sync_timeout();
            let timeout = deadline.map(|it| it.saturating_duration_since(Instant::now()));
            events.clear();
            match self.poller.wait(&mut events, timeout) {
                Err(error) if error.kind() != ErrorKind::Interrupted => return Err(error),
                _ => {}
            }
            if deadline.is_some_and(|it| it <= Instant::now()) {
                self.parser.stop_sync(&mut *self.term.lock());
                self.listener.send_event(Event::Wakeup);
            }

            while let Ok(message) = self.messages.try_recv() {
                match message {
                    Message::Input(bytes) => self.input.extend(bytes.iter()),
                    Message::Resize(size) => {
                        self.size = size;
                        self.pty.on_resize(size);
                    }
                    Message::Stop => return Ok(()),
                }
            }

            let ended = events.iter().any(|event| event.key == CHILD) && self.report_exit();
            if ended
                || events
                    .iter()
                    .any(|event| event.key != CHILD && event.readable)
            {
                self.read(&mut buffer, ended)?;
            }
            if ended {
                self.term.lock().exit();
                self.listener.send_event(Event::Wakeup);
                return Ok(());
            }

            self.write()?;
            if interest.writable == self.input.is_empty() {
                interest.writable = !self.input.is_empty();
                self.pty
                    .reregister(&self.poller, interest, PollMode::Level)?;
            }
        }
    }

    fn report_exit(&mut self) -> bool {
        let Some(ChildEvent::Exited(status)) = self.pty.next_child_event() else {
            return false;
        };
        if let Some(status) = status {
            self.listener.send_event(Event::ChildExit(status));
        }
        true
    }

    fn write(&mut self) -> io::Result<()> {
        while !self.input.is_empty() {
            match self.pty.writer().write(self.input.as_slices().0) {
                Ok(0) => break,
                Ok(count) => drop(self.input.drain(..count)),
                Err(error) => match error.kind() {
                    ErrorKind::WouldBlock => break,
                    ErrorKind::Interrupted => {}
                    _ => return Err(error),
                },
            }
        }
        Ok(())
    }

    /// Reads what there is. The interface gets a turn after one full buffer, unless the
    /// shell `ended` and this is the last time.
    fn read(&mut self, buffer: &mut [u8], ended: bool) -> io::Result<()> {
        let mut total = 0;
        let mut shown = 0;
        let most = if ended { LAST_OUTPUT } else { BUFFER };
        while total < most {
            let length = match self.pty.reader().read(buffer) {
                Ok(length) => length,
                Err(error) => match error.kind() {
                    ErrorKind::Interrupted => continue,
                    ErrorKind::WouldBlock => 0,
                    _ if ended => 0,
                    _ => return Err(error),
                },
            };
            if length == 0 {
                break;
            }
            total += length;
            shown += self.process(&buffer[..length]);
        }
        // Changes that are held back do not need a new frame.
        if shown > self.parser.sync_bytes_count() {
            self.listener.send_event(Event::Wakeup);
        }
        Ok(())
    }

    /// Returns how much of it was for the screen.
    fn process(&mut self, mut output: &[u8]) -> usize {
        let mut shown = 0;
        while let Some(part) = self.scanner.next(&mut output) {
            match part {
                Part::Text(text) => {
                    self.show(&text);
                    shown += text.len();
                }
                Part::Kitty(command, data) => {
                    let reply = self.painter.kitty(command, data, self.size, || {
                        lock_after_output(&self.term, &mut self.parser)
                    });
                    if let Some(reply) = reply {
                        // The same way as the emulator's replies, so they stay in order.
                        self.listener.send_event(Event::PtyWrite(reply));
                    }
                    shown += 1;
                }
                Part::Iterm(command) => {
                    self.painter.iterm(command, self.size, || {
                        lock_after_output(&self.term, &mut self.parser)
                    });
                    shown += 1;
                }
                Part::Attributes => {
                    let term = lock_after_output(&self.term, &mut self.parser);
                    let reply = attributes::report(&term.grid().cursor.template);
                    drop(term);
                    self.listener.send_event(Event::PtyWrite(reply));
                }
            }
        }
        shown
    }

    fn show(&mut self, mut text: &[u8]) {
        while let Some(piece) = self.osc_limit.next(&mut text) {
            match piece {
                Piece::Output(bytes) => self.parser.advance(&mut *self.term.lock(), bytes),
                Piece::TooLong => {
                    // The parser itself could only end the sequence by doing what it says.
                    drop(lock_after_output(&self.term, &mut self.parser));
                    self.parser = Processor::new();
                }
            }
        }
    }
}

/// The emulator, after everything that came before, also what it holds back.
fn lock_after_output<'a, L: EventListener>(
    term: &'a FairMutex<Term<L>>,
    parser: &mut Processor,
) -> impl std::ops::DerefMut<Target = Term<L>> + 'a {
    let mut term = term.lock();
    if parser.sync_timeout().sync_timeout().is_some() {
        parser.stop_sync(&mut *term);
    }
    term
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use alacritty_terminal::{
        index::{Column, Line, Point},
        term::{Config, test::TermSize},
        tty,
    };

    use super::*;

    /// Fails like a mistake in the emulator when a bell rings.
    #[derive(Clone)]
    struct Fragile(mpsc::Sender<Event>);

    impl EventListener for Fragile {
        fn send_event(&self, event: Event) {
            assert!(!matches!(event, Event::Bell), "the bell of the test");
            let _ = self.0.send(event);
        }
    }

    /// Runs a script until its end. Returns the sender, the events and the first line.
    fn run(script: &str) -> (Sender, Vec<Event>, String) {
        let size = WindowSize {
            num_lines: 4,
            num_cols: 20,
            cell_width: 8,
            cell_height: 16,
        };
        let options = tty::Options {
            shell: Some(tty::Shell::new(
                "/bin/sh".into(),
                vec!["-c".into(), script.into()],
            )),
            ..tty::Options::default()
        };
        let pty = tty::new(&options, size, 1).unwrap();
        let (events, received) = mpsc::channel();
        let listener = Fragile(events);
        let term = Term::new(Config::default(), &TermSize::new(20, 4), listener.clone());
        let term = Arc::new(FairMutex::new(term));
        let sender = spawn(term.clone(), listener, pty, size, Images::default()).unwrap();
        let mut happened = Vec::new();
        while !matches!(happened.last(), Some(Event::Exit)) {
            happened.push(received.recv_timeout(Duration::from_secs(10)).unwrap());
        }
        let term = term.lock();
        let line = term.bounds_to_string(
            Point::new(Line(0), Column(0)),
            Point::new(Line(0), Column(19)),
        );
        (sender, happened, line)
    }

    #[test]
    fn a_mistake_in_the_emulator_ends_the_program() {
        assert!(run("printf '\\a'; sleep 60").0.has_failed());
        assert!(!run("true").0.has_failed());
    }

    #[test]
    fn questions_are_answered_in_order() {
        // The second one is inside an update that is held back.
        let ask = "\\033P$qm\\033\\\\";
        let (_, events, line) = run(&format!(
            "printf 'a\\033[4:3m{ask}\\033[?2026h\\033[0;1m{ask}\\033[?2026l\\033[5nb'"
        ));
        assert_eq!(line, "ab");
        let replies: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                Event::PtyWrite(reply) => Some(reply.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            replies,
            ["\x1bP1$r0;4:3m\x1b\\", "\x1bP1$r0;1m\x1b\\", "\x1b[0n"]
        );
    }

    #[test]
    fn a_title_that_is_too_long_is_left_out() {
        let title = "head -c 1000000 /dev/zero | tr '\\0' x";
        let (sender, events, line) = run(&format!(
            "printf 'a\\033]2;'; {title}; printf '\\033\\\\b\\033]2;short\\007c'"
        ));
        assert!(!sender.has_failed());
        assert_eq!(line, "abc");
        let titles: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                Event::Title(title) => Some(title.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(titles, ["short"]);
    }
}
