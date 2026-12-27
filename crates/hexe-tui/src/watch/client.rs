//! `hexe ui …`: reads (and, with `--fully-controlled`, drives) a running
//! HEXE over its tree watch and prints it (what a local Claude session
//! runs). Without `--pid` it picks the newest socket that answers.

use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{json, Value};

use crate::cli::{UiCommand, UiOptions};

/// Runs `hexe ui …`; prints to stdout, problems to stderr.
pub fn run(opts: &UiOptions) -> ExitCode {
    let Some(dir) = super::server::default_dir() else {
        eprintln!("hexe ui: no XDG_RUNTIME_DIR or HOME to look for HEXE in");
        return ExitCode::FAILURE;
    };
    let stdout = io::stdout();
    let mut out = stdout.lock();
    match query(&dir, opts, &mut out) {
        Ok(()) => ExitCode::SUCCESS,
        // The reader went away (`| head`): not an error.
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hexe ui: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Connects (see [`connect`]), sends the request and prints the answer.
pub fn query(dir: &Path, opts: &UiOptions, out: &mut dyn Write) -> io::Result<()> {
    let mut stream = connect(dir, opts.pid)?;
    let mut request = match &opts.command {
        UiCommand::Snapshot => json!({ "req": "snapshot", "redact": opts.redact }),
        UiCommand::Nodes => json!({ "req": "nodes", "redact": opts.redact }),
        UiCommand::Focus => json!({ "req": "focus", "redact": opts.redact }),
        UiCommand::Watch => json!({ "req": "watch", "redact": opts.redact }),
        UiCommand::Act { node, action } => json!({ "req": "act", "node": node, "action": action }),
        UiCommand::Key(keys) => json!({ "req": "key", "keys": keys }),
        UiCommand::Type(text) => json!({ "req": "type", "text": text }),
        UiCommand::Click { x, y, right } => {
            json!({ "req": "click", "x": x, "y": y, "right": right })
        }
        UiCommand::Screen => json!({ "req": "screen" }),
    };
    if let Some(s) = opts.since {
        request["since"] = json!(s);
    }
    writeln!(stream, "{request}")?;
    let reader = BufReader::new(stream);
    for line in reader.lines() {
        let line = line?;
        let v: Value = serde_json::from_str(&line)
            .map_err(|e| io::Error::other(format!("bad answer: {e}")))?;
        if v["ok"] == json!(false) {
            return Err(io::Error::other(
                v["error"].as_str().unwrap_or("refused").to_owned(),
            ));
        }
        match &opts.command {
            UiCommand::Snapshot => print_snapshot(&v, out)?,
            UiCommand::Nodes => print_nodes(&v, out)?,
            UiCommand::Screen => write!(out, "{}", s(&v, "screen"))?,
            UiCommand::Focus
            | UiCommand::Act { .. }
            | UiCommand::Key(_)
            | UiCommand::Type(_)
            | UiCommand::Click { .. } => print_focus(&v, out)?,
            UiCommand::Watch => {
                writeln!(out, "{}", event_line(&v))?;
                out.flush()?;
            }
        }
    }
    Ok(())
}

/// The socket of `pid`, or the newest one that answers, served by a
/// process of this uid.
pub fn connect(dir: &Path, pid: Option<u32>) -> io::Result<UnixStream> {
    connect_as(dir, pid, super::server::own_uid())
}

/// [`connect`] for a server that must run as `uid`. A socket served by
/// another uid is refused (its answer would reach this terminal as is),
/// whatever the directory or a symlink in it says.
pub fn connect_as(dir: &Path, pid: Option<u32>, uid: u32) -> io::Result<UnixStream> {
    if let Some(pid) = pid {
        let path = dir.join(super::server::socket_name(pid));
        return open(&path, uid).map_err(|e| {
            io::Error::new(
                e.kind(),
                format!(
                    "no tree watch for pid {pid} at {} ({e}); is [ui] tree_watch on?",
                    path.display()
                ),
            )
        });
    }
    for path in sockets(dir) {
        if let Ok(s) = open(&path, uid) {
            return Ok(s);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!(
            "no running HEXE with the tree watch on (looked in {}); turn on Settings › Display › Tree watch (local)",
            dir.display()
        ),
    ))
}

/// Connects to `path` and checks its server runs as `uid` (`SO_PEERCRED`).
fn open(path: &Path, uid: u32) -> io::Result<UnixStream> {
    let s = UnixStream::connect(path)?;
    let peer = rustix::net::sockopt::socket_peercred(&s)?.uid.as_raw();
    if !super::server::peer_allowed(peer, uid) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("served by uid {peer}, not {uid}: refused"),
        ));
    }
    Ok(s)
}

/// `tree-*.sock` in `dir`, newest first.
fn sockets(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|e| {
            let n = e.file_name();
            let n = n.to_string_lossy();
            n.starts_with("tree-") && n.ends_with(".sock")
        })
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.into_iter().map(|(_, p)| p).collect()
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

fn print_snapshot(v: &Value, out: &mut dyn Write) -> io::Result<()> {
    writeln!(
        out,
        "# hexe pid {} · {}x{} · {}{}",
        v["pid"],
        v["size"][0],
        v["size"][1],
        clock(v["at"].as_u64().unwrap_or(0)),
        v["overlay"]
            .as_str()
            .map(|o| format!(" · overlay {o}"))
            .unwrap_or_default()
    )?;
    writeln!(out, "# view:  {}", s(&v["view"], "line"))?;
    writeln!(
        out,
        "# focus: {}  ({})",
        s(&v["focus"], "line"),
        s(&v["focus"], "path")
    )?;
    write!(out, "{}", s(v, "tree"))?;
    writeln!(out, "# shell")?;
    write!(out, "{}", s(v, "shell"))
}

fn print_nodes(v: &Value, out: &mut dyn Write) -> io::Result<()> {
    if let Some(o) = v["overlay"].as_str() {
        writeln!(out, "# overlay {o} is open (it is not in the tree yet)")?;
    }
    for n in v["nodes"].as_array().into_iter().flatten() {
        writeln!(out, "{} {}", s(n, "id"), s(n, "line"))?;
    }
    Ok(())
}

fn print_focus(v: &Value, out: &mut dyn Write) -> io::Result<()> {
    if let Some(o) = v["overlay"].as_str() {
        writeln!(out, "# overlay {o} is open (it is not in the tree yet)")?;
    }
    let path = v["path"].as_array().cloned().unwrap_or_default();
    for (depth, n) in path.iter().enumerate() {
        writeln!(
            out,
            "{}{}  [id {}]",
            "  ".repeat(depth),
            s(n, "line"),
            s(n, "id")
        )?;
    }
    if let Some(last) = path.last() {
        writeln!(out, "# path: {}", s(last, "path"))?;
    }
    Ok(())
}

/// One watch event as a line: `12:03:04.123 focus  <node line>  (path)`.
pub fn event_line(v: &Value) -> String {
    let at = clock(v["at"].as_u64().unwrap_or(0));
    let node = |v: &Value| format!("{}  ({})", s(v, "line"), s(v, "path"));
    match s(v, "kind") {
        "focus" => format!("{at} focus   {}", node(&v["node"])),
        "view" => format!("{at} view    {}", node(&v["node"])),
        "action" => {
            let on = if v["node"].is_null() {
                String::new()
            } else {
                format!(" → {}", node(&v["node"]))
            };
            let by = if v["agent"] == json!(true) {
                "agent "
            } else {
                ""
            };
            format!(
                "{at} action  {} [{by}{}]{on}",
                s(v, "action"),
                s(v, "source")
            )
        }
        "open" => format!("{at} open    {}", s(v, "overlay")),
        "close" => format!("{at} close   {}", s(v, "overlay")),
        "toast" => format!("{at} toast   {} {}", s(v, "level"), s(v, "text")),
        "dropped" => format!("-- dropped {} events (the client fell behind) --", v["n"]),
        other => format!("{at} {other}"),
    }
}

/// `HH:MM:SS.mmm` UTC of Unix milliseconds.
fn clock(ms: u64) -> String {
    let secs = ms / 1000;
    format!(
        "{:02}:{:02}:{:02}.{:03}Z",
        (secs / 3600) % 24,
        (secs / 60) % 60,
        secs % 60,
        ms % 1000
    )
}
