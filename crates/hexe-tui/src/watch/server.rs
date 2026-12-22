//! The tree watch's socket: `$XDG_RUNTIME_DIR/hexe/tree-<pid>.sock` (else
//! `~/.local/state/hexe/`), directory 0700, socket 0600, peers of this uid
//! only. A listener thread accepts; each client gets a thread that reads
//! one request line and answers from [`Shared`] only.
//!
//! The protocol is newline-delimited JSON. A request is one line,
//! `{"req":"snapshot"|"focus"|"watch","redact":bool,"since":seconds}`
//! (`since` for `watch` only); unknown fields and other requests are
//! refused with `{"ok":false,"error":…}`: there is no request that acts.
//! `snapshot` and `focus` answer one line and close; `watch` streams one
//! event per line until the client or HEXE goes, with
//! `{"kind":"dropped","n":N}` where a slow client missed `N` events.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

use super::Shared;

/// Clients served at once; more are refused.
pub const MAX_CLIENTS: usize = 8;
/// The longest request line read.
const MAX_REQUEST: u64 = 4096;
/// How long a client may take to send its request, or to take a write.
const IO_TIMEOUT: Duration = Duration::from_secs(5);
/// How often idle threads look at the stop flag and the client.
const IDLE: Duration = Duration::from_millis(250);

/// The socket open now, for the panic hook (rule 6).
static LIVE: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Removes the open socket's file (the panic hook; idempotent).
pub fn remove_live_socket() {
    if let Ok(mut live) = LIVE.lock() {
        if let Some(p) = live.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// The socket's directory: `$XDG_RUNTIME_DIR/hexe`, else
/// `~/.local/state/hexe`.
pub fn default_dir() -> Option<PathBuf> {
    dir_from(
        std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
        std::env::var_os("HOME").map(PathBuf::from),
    )
}

fn dir_from(runtime: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    match runtime.filter(|r| r.is_absolute()) {
        Some(r) => Some(r.join("hexe")),
        None => home
            .filter(|h| h.is_absolute())
            .map(|h| h.join(".local/state/hexe")),
    }
}

/// The socket's file name for process `pid`.
pub fn socket_name(pid: u32) -> String {
    format!("tree-{pid}.sock")
}

/// This process's uid.
pub fn own_uid() -> u32 {
    rustix::process::getuid().as_raw()
}

/// True when a peer with uid `peer` may read the watch.
pub fn peer_allowed(peer: u32, own: u32) -> bool {
    peer == own
}

/// Makes `dir` (0700) or checks it: a real directory of this uid, its
/// group and other bits cleared.
pub fn prepare_dir(dir: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let meta = std::fs::symlink_metadata(dir)?;
    if !meta.is_dir() {
        return Err(io::Error::other(format!(
            "{} is not a directory",
            dir.display()
        )));
    }
    if meta.uid() != own_uid() {
        return Err(io::Error::other(format!(
            "{} belongs to another user",
            dir.display()
        )));
    }
    if meta.mode() & 0o077 != 0 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// The open socket and its listener thread. Dropping it stops the
/// threads and removes the socket's file.
#[derive(Debug)]
pub struct Server {
    path: PathBuf,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// Opens `dir/tree-<pid>.sock` and starts listening.
    pub fn start(dir: &Path, shared: Arc<Shared>) -> io::Result<Self> {
        prepare_dir(dir)?;
        let path = dir.join(socket_name(std::process::id()));
        // A file of ours from a process with this pid that did not clean
        // up (a SIGKILL): nothing listens on it.
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        listener.set_nonblocking(true)?;
        if let Ok(mut live) = LIVE.lock() {
            *live = Some(path.clone());
        }
        let worker = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("hexe-watch".into())
            .spawn(move || listen(&listener, &worker))?;
        Ok(Self {
            path,
            shared,
            thread: Some(thread),
        })
    }

    /// The socket's path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// What the threads read.
    pub fn shared(&self) -> &Shared {
        &self.shared
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        self.shared.cond.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        let _ = std::fs::remove_file(&self.path);
        if let Ok(mut live) = LIVE.lock() {
            if live.as_deref() == Some(self.path.as_path()) {
                *live = None;
            }
        }
    }
}

fn listen(listener: &UnixListener, shared: &Arc<Shared>) {
    let clients = Arc::new(AtomicUsize::new(0));
    let own = own_uid();
    while !shared.stop.load(Ordering::SeqCst) {
        let stream = match listener.accept() {
            Ok((s, _)) => s,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            Err(e) => {
                tracing::warn!(%e, "tree watch: accept failed");
                std::thread::sleep(IDLE);
                continue;
            }
        };
        match rustix::net::sockopt::socket_peercred(&stream) {
            Ok(cred) if peer_allowed(cred.uid.as_raw(), own) => {}
            Ok(cred) => {
                tracing::warn!(
                    uid = cred.uid.as_raw(),
                    "tree watch: peer of another uid refused"
                );
                continue;
            }
            Err(e) => {
                tracing::warn!(%e, "tree watch: no peer credentials, refused");
                continue;
            }
        }
        if clients.fetch_add(1, Ordering::SeqCst) >= MAX_CLIENTS {
            clients.fetch_sub(1, Ordering::SeqCst);
            let mut s = stream;
            let _ = s.set_nonblocking(false);
            let _ = s.set_write_timeout(Some(IO_TIMEOUT));
            let _ = writeln!(s, "{}", error("too many clients"));
            continue;
        }
        let shared = Arc::clone(shared);
        let count = Arc::clone(&clients);
        let spawned = std::thread::Builder::new()
            .name("hexe-watch-client".into())
            .spawn(move || {
                serve(stream, &shared);
                count.fetch_sub(1, Ordering::SeqCst);
            });
        if spawned.is_err() {
            clients.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// One request line.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    req: String,
    #[serde(default)]
    redact: bool,
    #[serde(default)]
    since: Option<u64>,
}

fn error(why: &str) -> Value {
    json!({ "ok": false, "error": why })
}

/// Serves one client: reads its request and answers it.
pub fn serve(stream: UnixStream, shared: &Shared) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));
    let Ok(reader) = stream.try_clone() else {
        return;
    };
    let mut line = String::new();
    let read = BufReader::new(reader.take(MAX_REQUEST)).read_line(&mut line);
    let mut out = stream;
    if read.is_err() || !line.ends_with('\n') {
        let _ = writeln!(out, "{}", error("one request line, at most 4 KiB"));
        return;
    }
    let answer = match serde_json::from_str::<Request>(line.trim()) {
        Err(e) => error(&format!("bad request: {e}")),
        Ok(r) => match r.req.as_str() {
            "snapshot" => frame(shared, |f| f.snapshot_json(r.redact)),
            "focus" => frame(shared, |f| f.focus_json(r.redact)),
            "watch" => {
                stream_events(&mut out, shared, r.since, r.redact);
                return;
            }
            _ => error("unknown request: snapshot, focus and watch only (the watch is read-only)"),
        },
    };
    let _ = writeln!(out, "{answer}");
}

fn frame(shared: &Shared, f: impl FnOnce(&super::Frame) -> Value) -> Value {
    let frame = shared.frame.lock().ok().and_then(|g| g.clone());
    match frame {
        Some(fr) => f(&fr),
        None => error("no frame drawn yet"),
    }
}

/// `watch`: the events of the last `since` seconds, then each new one.
fn stream_events(out: &mut UnixStream, shared: &Shared, since: Option<u64>, redact: bool) {
    let mut cursor = match shared.events.lock() {
        Ok(ring) => match since.filter(|s| *s > 0) {
            Some(s) => ring.first_since(super::now_ms().saturating_sub(s.saturating_mul(1000))),
            None => ring.next_seq(),
        },
        Err(_) => return,
    };
    loop {
        let (dropped, batch) = {
            let Ok(mut ring) = shared.events.lock() else {
                return;
            };
            loop {
                if shared.stop.load(Ordering::SeqCst) {
                    return;
                }
                let (dropped, batch) = ring.since_seq(cursor);
                if dropped > 0 || !batch.is_empty() {
                    break (dropped, batch);
                }
                ring = match shared.cond.wait_timeout(ring, IDLE) {
                    Ok((r, t)) => {
                        if t.timed_out() && client_gone(out) {
                            return;
                        }
                        r
                    }
                    Err(_) => return,
                };
            }
        };
        let text = batch_text(dropped, &batch, redact);
        if out
            .write_all(text.as_bytes())
            .and_then(|()| out.flush())
            .is_err()
        {
            return;
        }
        cursor = batch.last().map_or(cursor + dropped, |e| e.seq + 1);
    }
}

/// The lines a watcher gets for one batch: `{"kind":"dropped","n":N}`
/// first when it missed `N` events, then one line per event.
pub fn batch_text(dropped: u64, batch: &[super::Event], redact: bool) -> String {
    let mut text = String::new();
    if dropped > 0 {
        text.push_str(&json!({ "kind": "dropped", "n": dropped }).to_string());
        text.push('\n');
    }
    for e in batch {
        text.push_str(&e.json(redact).to_string());
        text.push('\n');
    }
    text
}

/// True when the client hung up (it sends nothing after its request, so
/// anything readable is its end).
fn client_gone(stream: &UnixStream) -> bool {
    use rustix::event::{poll, PollFd, PollFlags, Timespec};
    let mut fds = [PollFd::new(stream, PollFlags::IN)];
    let zero = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    matches!(poll(&mut fds, Some(&zero)), Ok(n) if n > 0)
}

#[cfg(test)]
pub(super) fn dir_for_test(runtime: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    dir_from(runtime, home)
}
