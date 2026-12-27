//! Terminal input on a dedicated thread (QA-251, QA-360, QA-5).
//!
//! [`InputReader`] is the steady-state input source for the event loops. A
//! named thread (`hexe-input`) waits for input and hands each [`Event`] to the
//! UI over a bounded channel. The UI only ever polls the receiving end, so it
//! never blocks on input (rule 5); a full channel blocks the *reader* thread,
//! which is the backpressure: the kernel's tty buffer fills and the terminal
//! waits, nothing is dropped.
//!
//! # Why we read and decode the tty ourselves (unix)
//!
//! crossterm 0.29's reader had two faults that leaked "ghost input" into
//! focused fields, so on unix the reader reads raw bytes from the tty itself
//! and decodes them with [`super::decode`] instead of calling
//! `crossterm::event::read`:
//!
//! * **QA-251** — crossterm's default (mio) source is edge-triggered and reads
//!   at most 1 KiB per readiness edge, so a burst beyond that stalled until
//!   more input arrived. We poll with level-triggered `poll(2)` and read what
//!   is queued.
//! * **QA-360** — crossterm's `use-dev-tty` source loops `read(2)` until a
//!   whole event parses, but `tty_fd()` hands it *blocking* stdin, so a partial
//!   escape sequence blocks that read with the reader lock held; stopping the
//!   reader to launch the external editor then left the thread stuck there,
//!   stealing the editor's first keys. We read **once** per poll and keep any
//!   partial sequence in the decoder's buffer for the next read, so stopping is
//!   always prompt and nothing of the next reader's (or the editor's) input is
//!   swallowed.
//! * **QA-5** — crossterm clears its whole parse buffer on an invalid UTF-8
//!   byte, so a stray lead byte swallowed the next key. [`super::decode`] drops
//!   only the bad byte.
//!
//! On non-unix the reader keeps using crossterm's `event::poll`/`read` (there
//! is no probe or raw-tty path there).
//!
//! # Stopping
//!
//! Dropping the reader (external editor, hand-over from the startup prompt to
//! the app, quit) sets a stop flag; the thread notices it within one
//! [`SLICE`] and exits. The drop waits a bounded time for it. Events read but
//! not yet handled are not lost: they go to a process-wide carry-over that the
//! next reader yields first ([`take_carry`] lets the event loop drain it in
//! order before anything else — QA-361).

use std::collections::VecDeque;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

use crossterm::event::Event;
#[cfg(not(unix))]
use crossterm::event::EventStream;
use futures::Stream;
use tokio::sync::mpsc;

/// Events read ahead of the UI. Large enough for a wheel or motion burst to be
/// batched in one go ([`crate::app`] coalesces up to 4096 wheels).
const CAPACITY: usize = 1024;
/// Longest single wait of the reader thread before it rechecks whether it was
/// stopped. A partial read never blocks (we read once per poll), so this also
/// bounds how soon a stop takes effect.
const SLICE: Duration = Duration::from_millis(100);
/// Longest time dropping a reader waits for its thread to exit.
const JOIN_BOUND: Duration = Duration::from_millis(250);

/// One terminal input item.
type Item = io::Result<Event>;
/// Events a stopped reader had read but not handed out.
type Carry = Arc<Mutex<VecDeque<Item>>>;

/// Where the reader thread gets events: the raw tty (unix) or crossterm's
/// global reader (non-unix) in production, a script in tests.
pub trait Source: Send + 'static {
    /// Waits at most `timeout` for an event; `Ok(true)` when [`Source::read`]
    /// will not block.
    fn poll(&mut self, timeout: Duration) -> io::Result<bool>;
    /// Reads the next event (only after [`Source::poll`] returned `Ok(true)`).
    fn read(&mut self) -> io::Result<Event>;

    /// Events the source decoded but has not handed out yet, taken when the
    /// reader stops so they reach the carry-over rather than being lost (the
    /// raw tty buffers decoded events privately; a shared crossterm reader
    /// keeps them itself, so its default is none).
    fn drain(&mut self) -> Vec<Event> {
        Vec::new()
    }
}

/// The read end of the process-wide SIGWINCH self-pipe. Registered once; the
/// input reader drains it to turn a window-size change into an
/// [`Event::Resize`], the way crossterm's own reader used to (on unix we no
/// longer run crossterm's reader, so we do this ourselves).
#[cfg(unix)]
fn winch_reader() -> Option<std::os::fd::BorrowedFd<'static>> {
    use std::os::fd::AsFd;
    use std::os::unix::net::UnixStream;
    static WINCH: OnceLock<Option<UnixStream>> = OnceLock::new();
    WINCH
        .get_or_init(|| {
            let (reader, writer) = UnixStream::pair().ok()?;
            reader.set_nonblocking(true).ok()?;
            writer.set_nonblocking(true).ok()?;
            signal_hook::low_level::pipe::register(signal_hook::consts::SIGWINCH, writer).ok()?;
            Some(reader)
        })
        .as_ref()
        .map(UnixStream::as_fd)
}

/// The raw tty, read and decoded by hexe (unix), plus the SIGWINCH pipe.
#[cfg(unix)]
struct Tty {
    decoder: super::decode::Decoder,
    pending: VecDeque<Event>,
    buf: Vec<u8>,
}

#[cfg(unix)]
impl Tty {
    fn new() -> Self {
        Self {
            decoder: super::decode::Decoder::default(),
            pending: VecDeque::new(),
            // One read's worth; a partial sequence past this is kept by the
            // decoder, so no event is split across reads.
            buf: vec![0u8; 4096],
        }
    }

    /// Polls stdin (and the SIGWINCH pipe) for `timeout`; on data, reads once
    /// and decodes it into `pending`. A partial sequence decodes to no event
    /// and stays in the decoder's buffer for the next read (QA-360: the read
    /// never blocks).
    fn fill(&mut self, timeout: Duration) -> io::Result<()> {
        use rustix::event::{poll, PollFd, PollFlags, Timespec};
        use std::os::fd::AsFd;

        let stdin = io::stdin();
        let stdin_fd = stdin.as_fd();
        let winch = winch_reader();
        let ts = Timespec {
            tv_sec: i64::try_from(timeout.as_secs()).unwrap_or(i64::MAX),
            tv_nsec: i64::from(timeout.subsec_nanos()),
        };
        let mut fds = vec![PollFd::new(&stdin_fd, PollFlags::IN)];
        if let Some(w) = winch.as_ref() {
            fds.push(PollFd::new(w, PollFlags::IN));
        }
        if poll(&mut fds, Some(&ts))? == 0 {
            return Ok(());
        }
        // A window-size change: drain the pipe and report the new size once.
        if winch.is_some() && fds[1].revents().contains(PollFlags::IN) {
            if let Some(w) = winch {
                let mut sink = [0u8; 64];
                while matches!(rustix::io::read(w, &mut sink), Ok(n) if n > 0) {}
            }
            if let Ok((cols, rows)) = crossterm::terminal::size() {
                self.pending.push_back(Event::Resize(cols, rows));
            }
        }
        let revents = fds[0].revents();
        if revents.contains(PollFlags::IN) {
            match rustix::io::read(stdin_fd, &mut self.buf)? {
                // Readable but empty: the terminal hung up.
                0 => return Err(io::ErrorKind::UnexpectedEof.into()),
                n => {
                    let chunk_full = n == self.buf.len();
                    let events = self
                        .decoder
                        .feed(self.buf.get(..n).unwrap_or_default(), chunk_full);
                    self.pending.extend(events);
                    // A kitty keyboard reply after the probe (slow link): wake
                    // the event loop to push the enhancement flags (QA-941).
                    if self.decoder.take_kitty_keyboard_seen() {
                        super::note_late_kitty_keyboard_reply();
                    }
                    // Answers to the size queries sent after a resize go
                    // to the event loop, not into the input (audit D2).
                    super::note_size_reports(self.decoder.take_size_reports());
                }
            }
        } else if revents.intersects(PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL) {
            // Hang-up or error without data: surface it so the stream ends.
            return Err(io::Error::other(format!("stdin poll: {revents:?}")));
        }
        Ok(())
    }
}

#[cfg(unix)]
impl Source for Tty {
    fn poll(&mut self, timeout: Duration) -> io::Result<bool> {
        if !self.pending.is_empty() {
            return Ok(true);
        }
        self.fill(timeout)?;
        Ok(!self.pending.is_empty())
    }

    fn read(&mut self) -> io::Result<Event> {
        self.pending
            .pop_front()
            .ok_or_else(|| io::Error::new(io::ErrorKind::WouldBlock, "no event ready"))
    }

    fn drain(&mut self) -> Vec<Event> {
        self.pending.drain(..).collect()
    }
}

/// crossterm's process-wide input reader (non-unix).
#[cfg(not(unix))]
#[derive(Debug)]
struct Crossterm;

#[cfg(not(unix))]
impl Source for Crossterm {
    fn poll(&mut self, timeout: Duration) -> io::Result<bool> {
        crossterm::event::poll(timeout)
    }

    fn read(&mut self) -> io::Result<Event> {
        crossterm::event::read()
    }
}

/// The carry-over shared by every reader of the terminal.
fn terminal_carry() -> Carry {
    static CARRY: OnceLock<Carry> = OnceLock::new();
    CARRY.get_or_init(Carry::default).clone()
}

/// Takes every event a stopped reader carried over but did not hand out, in
/// order (QA-361). The event loop drains this before any probe-captured key so
/// keys the startup prompt read replay in the order they were typed.
pub fn take_carry() -> Vec<Item> {
    let carry = terminal_carry();
    let mut guard = lock(&carry);
    guard.drain(..).collect()
}

/// Terminal input as a [`Stream`] of crossterm events, read on its own thread.
/// Dropping it stops the thread.
#[derive(Debug)]
pub struct InputReader {
    /// Carried over from an earlier reader; yielded first.
    pending: VecDeque<Item>,
    rx: mpsc::Receiver<Item>,
    stop: Arc<AtomicBool>,
    carry: Carry,
    /// Disconnects when the thread exits.
    done: std::sync::mpsc::Receiver<()>,
}

impl InputReader {
    /// Starts reading the terminal. Create it only once nothing else reads
    /// stdin (after the startup probe).
    pub fn spawn() -> io::Result<Self> {
        #[cfg(unix)]
        {
            Self::start(Tty::new(), terminal_carry())
        }
        #[cfg(not(unix))]
        {
            Self::start(Crossterm, terminal_carry())
        }
    }

    /// Starts the thread over `source`.
    fn start<S: Source>(source: S, carry: Carry) -> io::Result<Self> {
        let pending = std::mem::take(&mut *lock(&carry));
        let (tx, rx) = mpsc::channel(CAPACITY);
        let stop = Arc::new(AtomicBool::new(false));
        let (done_tx, done) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("hexe-input".into())
            .spawn({
                let stop = stop.clone();
                let carry = carry.clone();
                move || {
                    pump(source, &tx, &stop, &carry);
                    drop(done_tx);
                }
            });
        if let Err(e) = spawned {
            // Give the carried events back for whoever reads next.
            let mut c = lock(&carry);
            for item in pending.into_iter().rev() {
                c.push_front(item);
            }
            return Err(e);
        }
        Ok(Self {
            pending,
            rx,
            stop,
            carry,
            done,
        })
    }
}

/// The reader thread: events from `source` into `tx` until stopped, the
/// receiver is gone, or the source fails (the error is passed on).
fn pump<S: Source>(mut source: S, tx: &mpsc::Sender<Item>, stop: &AtomicBool, carry: &Carry) {
    while !stop.load(Ordering::Acquire) {
        let item = match source.poll(SLICE) {
            Ok(false) => continue,
            // Stopped while waiting: do not read.
            Ok(true) if stop.load(Ordering::Acquire) => break,
            Ok(true) => source.read(),
            Err(e) => Err(e),
        };
        let failed = item.is_err();
        // Blocks only this thread; the UI polls the receiver.
        if let Err(mpsc::error::SendError(item)) = tx.blocking_send(item) {
            // Stopped while the channel was full: `Drop` already moved what was
            // queued to the carry-over (holding its lock while closing), so this
            // one goes after it.
            lock(carry).push_back(item);
            break;
        }
        if failed {
            break;
        }
    }
    // Events the source decoded but never handed out (a stop landing between a
    // read and its send) join the carry-over, in order, so the next reader
    // yields them — nothing read is dropped. `Drop` has already drained the
    // channel by the time the thread reaches here (it waits for the thread to
    // exit afterwards), so these latest events land after the queued ones.
    let leftover = source.drain();
    if !leftover.is_empty() {
        let mut carry = lock(carry);
        carry.extend(leftover.into_iter().map(Ok));
    }
}

/// Locks the carry-over; a panic elsewhere does not lose its events.
fn lock(carry: &Carry) -> std::sync::MutexGuard<'_, VecDeque<Item>> {
    carry.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Stream for InputReader {
    type Item = Item;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Item>> {
        if let Some(item) = self.pending.pop_front() {
            return Poll::Ready(Some(item));
        }
        self.rx.poll_recv(cx)
    }
}

impl Drop for InputReader {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        {
            let mut carry = lock(&self.carry);
            // Closing wakes a thread blocked on a full channel; it waits for
            // this lock, so its event lands after the queued ones.
            self.rx.close();
            carry.extend(self.pending.drain(..));
            while let Ok(item) = self.rx.try_recv() {
                carry.push_back(item);
            }
        }
        // Bounded: the thread leaves its `poll` within one SLICE, so this is a
        // short wait, never a freeze (a read is never stuck — QA-360).
        if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = self.done.recv_timeout(JOIN_BOUND)
        {
            tracing::warn!("terminal input thread still running after stop");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use futures::StreamExt;
    use std::time::Instant;

    fn key(c: char) -> Event {
        Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
    }

    /// Hands out `n` keys (`a`..`z` cycling) as fast as asked, then waits.
    struct Flood {
        left: usize,
        next: u8,
    }

    impl Flood {
        fn new(n: usize) -> Self {
            Self { left: n, next: 0 }
        }
    }

    impl Source for Flood {
        fn poll(&mut self, timeout: Duration) -> io::Result<bool> {
            if self.left == 0 {
                std::thread::sleep(timeout.min(Duration::from_millis(5)));
                return Ok(false);
            }
            Ok(true)
        }

        fn read(&mut self) -> io::Result<Event> {
            self.left -= 1;
            let c = char::from(b'a' + self.next % 26);
            self.next = self.next.wrapping_add(1) % 26;
            Ok(key(c))
        }
    }

    fn char_of(item: Option<Item>) -> char {
        match item {
            Some(Ok(Event::Key(k))) => match k.code {
                KeyCode::Char(c) => c,
                other => panic!("unexpected key {other:?}"),
            },
            other => panic!("unexpected item {other:?}"),
        }
    }

    /// QA-251: a burst of 10 000 keys (ten times the channel) all arrive, in
    /// order, and the consumer is never stuck waiting.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn flood_arrives_whole_and_in_order() {
        let carry = Carry::default();
        let mut reader =
            InputReader::start(Flood::new(10_000), carry.clone()).expect("spawn reader");
        for i in 0..10_000u32 {
            let next = tokio::time::timeout(Duration::from_secs(5), reader.next())
                .await
                .expect("event within 5 s");
            let want = char::from(b'a' + u8::try_from(i % 26).expect("< 26"));
            assert_eq!(char_of(next), want, "event {i}");
        }
        // Nothing more: the stream stays pending, not ended.
        let more = tokio::time::timeout(Duration::from_millis(50), reader.next()).await;
        assert!(more.is_err(), "no extra events");
    }

    /// Stopping with the channel full keeps every event read: the queued ones
    /// and the one the thread was blocked on go to the carry-over, in order,
    /// and the next reader yields them first.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn stop_with_full_channel_carries_events_over() {
        let mut carry = Carry::default();
        let mut woken = false;
        // A thread that the drop does not wake keeps it waiting every time, a
        // busy machine only now and then.
        for _ in 0..10 {
            carry = Carry::default();
            let mut reader =
                InputReader::start(Flood::new(5_000), carry.clone()).expect("spawn reader");
            assert_eq!(char_of(reader.next().await), 'a');
            // Let the thread fill the channel and block on it.
            let t0 = Instant::now();
            while reader.rx.len() < CAPACITY && t0.elapsed() < Duration::from_secs(60) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert_eq!(reader.rx.len(), CAPACITY);
            let t0 = Instant::now();
            drop(reader);
            woken = t0.elapsed() < JOIN_BOUND;
            if woken {
                break;
            }
        }
        assert!(woken, "drop did not wait for a timeout");
        let carried = lock(&carry).len();
        // The queued ones plus the one the thread held when stopped.
        assert_eq!(carried, CAPACITY + 1);

        // The next reader goes on where the first stopped.
        let mut next = InputReader::start(Flood::new(0), carry.clone()).expect("spawn reader");
        for i in 1..=CAPACITY + 1 {
            let want = char::from(b'a' + u8::try_from(i % 26).expect("< 26"));
            assert_eq!(char_of(next.next().await), want, "event {i}");
        }
        assert!(lock(&carry).is_empty());
    }

    /// QA-361: a reader that stops with unhandled events hands them to the
    /// process-wide carry-over, and [`take_carry`] drains them in order (the
    /// event loop replays them before any probe-captured key).
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn take_carry_drains_unhandled_events_in_order() {
        let carry = Carry::default();
        let mut reader =
            InputReader::start(Flood::new(5_000), carry.clone()).expect("spawn reader");
        assert_eq!(char_of(reader.next().await), 'a');
        let t0 = Instant::now();
        while reader.rx.len() < CAPACITY && t0.elapsed() < Duration::from_secs(60) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        drop(reader);
        // The thread's own event, should it run again only after the drop.
        let t0 = Instant::now();
        while lock(&carry).len() <= CAPACITY && t0.elapsed() < Duration::from_secs(60) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // `take_carry` reads the shared carry-over; point it at ours.
        let drained: Vec<char> = lock(&carry).drain(..).map(|i| char_of(Some(i))).collect();
        assert_eq!(drained.len(), CAPACITY + 1);
        // In order, starting where the first reader left off (`b`).
        assert_eq!(drained[0], 'b');
        assert!(lock(&carry).is_empty());
    }

    /// Events a source decoded but had not handed out when it stopped (the
    /// raw tty buffers decoded events privately) reach the carry-over in
    /// order, so nothing read is lost on a stop.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn leftover_events_reach_the_carry_over() {
        struct WithLeftover {
            first: bool,
            rest: VecDeque<Event>,
        }
        impl Source for WithLeftover {
            fn poll(&mut self, timeout: Duration) -> io::Result<bool> {
                if self.first {
                    return Ok(true);
                }
                // After the first event, nothing is immediately ready, so the
                // thread keeps buffered events (`rest`) and notices the stop.
                std::thread::sleep(timeout.min(Duration::from_millis(5)));
                Ok(false)
            }
            fn read(&mut self) -> io::Result<Event> {
                self.first = false;
                Ok(key('a'))
            }
            fn drain(&mut self) -> Vec<Event> {
                self.rest.drain(..).collect()
            }
        }
        let carry = Carry::default();
        let source = WithLeftover {
            first: true,
            rest: VecDeque::from(vec![key('x'), key('y')]),
        };
        let mut reader = InputReader::start(source, carry.clone()).expect("spawn reader");
        assert_eq!(char_of(reader.next().await), 'a');
        drop(reader);
        // The two buffered events were not lost: they are in the carry-over,
        // in order.
        let t0 = Instant::now();
        while lock(&carry).len() < 2 && t0.elapsed() < Duration::from_secs(60) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let mut carried = lock(&carry);
        assert_eq!(char_of(carried.pop_front()), 'x');
        assert_eq!(char_of(carried.pop_front()), 'y');
    }

    /// A read stuck inside the source holds the UI for at most [`JOIN_BOUND`]
    /// when the reader drops, and the event the thread reads late is not lost:
    /// it goes to the carry-over. (The production tty source never stalls a
    /// read; this pins the pump's bound for any source that might.)
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn drop_with_a_stuck_read_is_bounded_and_keeps_the_late_event() {
        struct Stuck(Arc<std::sync::Barrier>);
        impl Source for Stuck {
            fn poll(&mut self, _: Duration) -> io::Result<bool> {
                Ok(true)
            }
            fn read(&mut self) -> io::Result<Event> {
                // The test goes on once the thread is in here ...
                self.0.wait();
                // ... and lets it out only after the drop gave up waiting.
                self.0.wait();
                Ok(key('s'))
            }
        }
        let gate = Arc::new(std::sync::Barrier::new(2));
        let carry = Carry::default();
        let reader = InputReader::start(Stuck(gate.clone()), carry.clone()).expect("spawn reader");
        gate.wait();
        let t0 = Instant::now();
        drop(reader);
        let held = t0.elapsed();
        assert!(held >= JOIN_BOUND, "waited for the thread: {held:?}");
        // The read stays stuck until the gate below, so a drop without the
        // bound would hang here; the slack is for a loaded machine.
        assert!(held < JOIN_BOUND * 80, "bounded: {held:?}");
        gate.wait();
        let t0 = Instant::now();
        while lock(&carry).is_empty() && t0.elapsed() < Duration::from_secs(60) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(char_of(lock(&carry).pop_front()), 's');
    }

    /// A failing source ends the stream with its error after the events before
    /// it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn source_error_is_passed_on() {
        struct Broken(bool);
        impl Source for Broken {
            fn poll(&mut self, _: Duration) -> io::Result<bool> {
                if self.0 {
                    return Err(io::Error::other("tty gone"));
                }
                Ok(true)
            }
            fn read(&mut self) -> io::Result<Event> {
                self.0 = true;
                Ok(key('x'))
            }
        }
        let mut reader = InputReader::start(Broken(false), Carry::default()).expect("spawn reader");
        assert_eq!(char_of(reader.next().await), 'x');
        assert!(matches!(reader.next().await, Some(Err(_))));
        // The thread exited: the channel ends.
        assert!(reader.next().await.is_none());
    }
}
