//! ffuf with your session (L11) end to end: a Proxy request in history →
//! the session template found for the service's origin → a prepared
//! `-request` run → the request file built at submit → a job that reads it
//! → nothing secret in argv, the stored command, the output or the
//! database file, and the 0600 file gone afterwards.
//!
//! Safety: "ffuf" is a fake `/bin/sh` script in a `bin/` directory built
//! for the test (resolved with a PATH holding only that directory); it
//! only reads its request file and prints. Nothing connects anywhere.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use hexe_core::actions::{
    session, ActionRegistry, Approval, Availability, CredEnv, PrepareEnv, RunOptions,
    TrustedActions,
};
use hexe_core::assets::{AssetOptions, AssetStore, Host, ImportOutcome, Service};
use hexe_core::history::{HistoryStore, NewEntry, StoreOptions, ToolSource};
use hexe_core::http::HttpMessage;
use hexe_core::jobs::{JobError, JobManager, JobState, JobsConfig};
use hexe_core::net::{Scheme, Target};
use hexe_core::tools::{AlwaysAllow, Decision, TargetPolicy};

const SCAN: &str = include_str!("fixtures/assets/scan1.xml");
const LIMIT: Duration = Duration::from_secs(30);
const CANARY_SID: &str = "L11CanarySid-a1b2c3d4e5";
const CANARY_TOK: &str = "L11CanaryTok-f6g7h8i9j0";

static NO_PROBLEMS: BTreeMap<String, &str> = BTreeMap::new();

/// The fake ffuf: records where its request file is and its mode (in
/// `@SIDE@`, outside the database directory), prints the request's
/// session to stdout and stderr (as a careless tool would) and writes a
/// JSON report that echoes the headers (as ffuf's `config.headers` does).
const FAKE_FFUF: &str = r#"#!/bin/sh
out=""; req=""; proto=""
while [ $# -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift 2 ;;
    -request) req="$2"; shift 2 ;;
    -request-proto) proto="$2"; shift 2 ;;
    *) shift ;;
  esac
done
side="@SIDE@"
printf '%s\n' "$req" > "$side/path"
stat -c %a "$req" > "$side/mode"
head -n 1 "$req" | tr -d '\r' > "$side/line"
clean=$(tr -d '\r' < "$req")
host=$(printf '%s\n' "$clean" | sed -n 's/^Host: //p')
cookie=$(printf '%s\n' "$clean" | sed -n 's/^Cookie: //p')
auth=$(printf '%s\n' "$clean" | sed -n 's/^Authorization: //p')
printf '%s\n' "$host" > "$side/host"
echo "fake ffuf: $proto://$host cookie=$cookie"
echo "auth=$auth" >&2
printf '{"commandline":"ffuf -request %s","config":{"headers":{"Cookie":"%s","Authorization":"%s"},"url":"%s://%s/FUZZ"},"results":[{"url":"%s://%s/admin","status":200,"length":10,"words":1,"lines":1,"input":{"FUZZ":"admin"}}]}' "$req" "$cookie" "$auth" "$proto" "$host" "$proto" "$host" > "$out"
"#;

fn scratch(name: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "hexe-l11-{name}-{}-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Writes an executable script through a `/bin/sh` child (no ETXTBSY).
fn install(bin: &Path, name: &str, script: &str) -> PathBuf {
    let path = bin.join(name);
    let mut child = Command::new("/bin/sh")
        .arg("-c")
        .arg("cat > \"$1\" && chmod 755 \"$1\"")
        .arg("sh")
        .arg(&path)
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success());
    let out = Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("command -v {name}"))
        .env_clear()
        .env("PATH", bin)
        .output()
        .unwrap();
    let found = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    assert_eq!(found, path, "{name} must resolve to the fake");
    found
}

fn contains(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

struct Fx {
    base: PathBuf,
    db: PathBuf,
    side: PathBuf,
    store: AssetStore,
    history: HistoryStore,
    host: Host,
    https: Service,
    tools: BTreeMap<String, Availability>,
    wordlists: BTreeMap<String, PathBuf>,
}

async fn fixture(name: &str) -> Fx {
    fixture_with(name, FAKE_FFUF).await
}

async fn fixture_with(name: &str, fake: &str) -> Fx {
    let base = scratch(name);
    let (bin, db, side) = (base.join("bin"), base.join("db"), base.join("side"));
    for d in [&bin, &db, &side] {
        std::fs::create_dir_all(d).unwrap();
    }
    let script = fake.replace("@SIDE@", side.to_str().unwrap());
    let ffuf = install(&bin, "ffuf", &script);
    let mut tools = BTreeMap::new();
    tools.insert(
        "ffuf".to_owned(),
        Availability::Present {
            path: ffuf,
            version: Some("fake".into()),
        },
    );
    let words = base.join("words.txt");
    std::fs::write(&words, "admin\n").unwrap();
    let mut wordlists = BTreeMap::new();
    wordlists.insert("common".to_owned(), words);
    let store = AssetStore::open(db.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let out = store
        .import_bytes("scan1.xml", SCAN.as_bytes().to_vec())
        .await
        .unwrap();
    assert!(matches!(out, ImportOutcome::Imported(_)));
    let host = store
        .hosts()
        .await
        .unwrap()
        .into_iter()
        .find(|h| h.addresses.first().map(ToString::to_string).as_deref() == Some("192.0.2.10"))
        .unwrap();
    let https = store
        .services(Some(host.id))
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.port == 443)
        .unwrap();
    let history = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    Fx {
        base,
        db,
        side,
        store,
        history,
        host,
        https,
        tools,
        wordlists,
    }
}

/// Records a Proxy request to `https://host` with the canary session.
async fn record(history: &HistoryStore, host: &str) {
    let raw = format!(
        "GET /account HTTP/1.1\r\nHost: {host}\r\nUser-Agent: Mozilla/5.0\r\nCookie: sid={CANARY_SID}; theme=dark\r\nAuthorization: Bearer {CANARY_TOK}\r\nContent-Length: 0\r\n\r\n"
    );
    let resp = HttpMessage::response(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec());
    history
        .insert(vec![NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Https, host, 443),
            HttpMessage::request(raw.into_bytes()),
            Some(resp),
        )])
        .await
        .unwrap();
}

impl Fx {
    fn env<'a>(
        &'a self,
        trusted: &'a TrustedActions,
        policy: &'a dyn TargetPolicy,
        session: Option<&'a session::SessionSource>,
    ) -> PrepareEnv<'a> {
        PrepareEnv {
            session,
            policy,
            tools: &self.tools,
            wordlists: &self.wordlists,
            wordlist_problems: &NO_PROBLEMS,
            trusted,
            creds: CredEnv::NONE,
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ffuf_runs_with_the_session_and_no_secret_is_kept() {
    let fx = fixture("run").await;
    record(&fx.history, "www.example").await;
    let reg = ActionRegistry::builtin().unwrap();
    let trusted = TrustedActions::new();

    // The template for https://www.example/ is the Proxy request.
    let src = session::find_session(&fx.history, &fx.host, &fx.https, &AlwaysAllow)
        .await
        .expect("a session template");
    assert_eq!(src.path, "/account");
    assert_eq!(src.carried, ["Cookie", "Authorization"]);

    let options = RunOptions {
        session: true,
        record_live: false,
        ..RunOptions::default()
    };
    let p = reg
        .prepare_with(
            "http.ffuf.common",
            &fx.host,
            &fx.https,
            &fx.env(&trusted, &AlwaysAllow, Some(&src)),
            &options,
        )
        .unwrap();
    // Argv: no secret, no path yet, never `-u`.
    for a in std::iter::once(p.spec().program.to_string_lossy().into_owned())
        .chain(p.spec().args.iter().cloned())
    {
        assert!(!a.contains(CANARY_SID) && !a.contains(CANARY_TOK), "{a}");
    }
    let approved = p
        .approve(Approval {
            command_confirmed: true,
            scope_override: None,
        })
        .unwrap();
    let use_ = approved.prepared().session().unwrap();
    let bytes = session::session_request(&fx.history, use_, &AlwaysAllow)
        .await
        .unwrap();
    let text = String::from_utf8_lossy(&bytes).into_owned();
    // Host and request line: where `-u https://www.example/FUZZ` went.
    assert!(
        text.starts_with("GET /FUZZ HTTP/1.1\r\nHost: www.example\r\n"),
        "{text}"
    );
    assert!(text.contains(&format!("Cookie: sid={CANARY_SID}")));
    assert!(!text.contains("Content-Length"), "{text}");

    let jobs = JobManager::open(JobsConfig::default(), Some(fx.store.clone())).await;
    // Without its request the job is refused (no literal marker reaches
    // the tool).
    let refused = jobs.submit(approved.job_request()).await.unwrap_err();
    assert!(matches!(refused, JobError::InvalidCommand(_)), "{refused}");

    let req = approved.job_request_with(None, Some(bytes));
    assert_eq!(hexe_core::jobs::vet(&req, &AlwaysAllow), Decision::Allowed);
    let id = jobs.submit(req).await.unwrap();
    let start = Instant::now();
    let summary = loop {
        let rows = jobs.list(100).await.unwrap();
        if let Some(s) = rows.into_iter().find(|s| s.id == id) {
            if s.state.is_finished() {
                break s;
            }
        }
        assert!(start.elapsed() < LIMIT, "job did not finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(summary.state, JobState::Done, "{summary:?}");
    assert!(
        !summary.rerunnable,
        "a session run is never kept for re-runs"
    );
    assert!(
        summary
            .display_command
            .contains("-request '«session template #"),
        "{}",
        summary.display_command
    );
    assert!(summary.display_command.ends_with("-request-proto https"));

    // The fake saw a 0600 file in the job's directory, with the right Host.
    let read = |n: &str| {
        std::fs::read_to_string(fx.side.join(n))
            .unwrap()
            .trim()
            .to_owned()
    };
    assert_eq!(read("mode"), "600");
    assert_eq!(read("line"), "GET /FUZZ HTTP/1.1");
    assert_eq!(read("host"), "www.example");
    let path = PathBuf::from(read("path"));
    assert!(path.ends_with("session-request.http"), "{path:?}");
    assert!(!path.exists(), "the request file is removed with the job");
    assert!(
        !path.parent().unwrap().exists(),
        "and so is the job directory"
    );
    // This job's session/secret file is deregistered from the live set too
    // (so the panic/quit wipe has nothing left to do for it). Scoped to this
    // exact path, not the process-global count, which a concurrent test
    // holding its own secret file would otherwise perturb (QA-760).
    assert!(
        !hexe_core::creds::is_live_file(&path),
        "the session file is still tracked as live: {path:?}"
    );

    // Stored forms: argv, command, output, transcript: masked.
    let rec = jobs.record(id).await.unwrap();
    let stored = format!(
        "{} {} {} {}",
        rec.argv_redacted.join(" "),
        rec.summary.display_command,
        String::from_utf8_lossy(&rec.output),
        rec.transcript
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert!(!stored.contains(CANARY_SID), "{stored}");
    assert!(!stored.contains(CANARY_TOK), "{stored}");
    assert!(stored.contains("«redacted»"), "{stored}");
    // The hit still files under the service.
    let urls = fx.store.discovered_urls(fx.https.id).await.unwrap();
    assert_eq!(
        urls.iter().map(|u| u.url.as_str()).collect::<Vec<_>>(),
        ["https://www.example/admin"]
    );

    // The raw database files (WAL and journal too) never hold it.
    assert!(jobs.shutdown(Duration::from_secs(5)).await);
    drop(jobs);
    drop(fx.store);
    let mut bytes = Vec::new();
    for entry in std::fs::read_dir(&fx.db).unwrap() {
        bytes.extend(std::fs::read(entry.unwrap().path()).unwrap_or_default());
    }
    assert!(!bytes.is_empty());
    assert!(!contains(&bytes, CANARY_SID), "cookie in the database file");
    assert!(!contains(&bytes, CANARY_TOK), "token in the database file");
    let _ = std::fs::remove_dir_all(&fx.base);
}

/// The template must be same-origin and in scope: another host's session,
/// or this one's once it left the scope, is never used.
#[tokio::test]
async fn no_template_from_another_origin_or_out_of_scope() {
    let fx = fixture("scope").await;
    record(&fx.history, "other.example").await;
    assert_eq!(
        session::find_session(&fx.history, &fx.host, &fx.https, &AlwaysAllow).await,
        None
    );
    record(&fx.history, "www.example").await;
    #[derive(Debug)]
    struct NotWww;
    impl TargetPolicy for NotWww {
        fn check(&self, host: &str) -> Decision {
            if host == "www.example" {
                Decision::NeedsConfirmation
            } else {
                Decision::Allowed
            }
        }
    }
    assert_eq!(
        session::find_session(&fx.history, &fx.host, &fx.https, &NotWww).await,
        None
    );
    let src = session::find_session(&fx.history, &fx.host, &fx.https, &AlwaysAllow)
        .await
        .unwrap();
    // Confirmed while in scope, then the scope changed: no request file.
    let reg = ActionRegistry::builtin().unwrap();
    let trusted = TrustedActions::new();
    let p = reg
        .prepare_with(
            "http.ffuf.common",
            &fx.host,
            &fx.https,
            &fx.env(&trusted, &AlwaysAllow, Some(&src)),
            &RunOptions {
                session: true,
                record_live: false,
                ..RunOptions::default()
            },
        )
        .unwrap();
    let e = session::session_request(&fx.history, p.session().unwrap(), &NotWww)
        .await
        .unwrap_err();
    assert!(e.contains("not in scope"), "{e}");
    let _ = std::fs::remove_dir_all(&fx.base);
}

// ---- QA review (L11) ----------------------------------------------------

/// A careless ffuf (QA L11): saves its own `/proc/<pid>/cmdline` and
/// environment, then prints the session cookie's value and the bearer
/// token in base64, every byte percent-escaped and as-is, on stdout and
/// stderr.
const LEAKY_FFUF: &str = r#"#!/bin/sh
out=""; req=""
while [ $# -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift 2 ;;
    -request) req="$2"; shift 2 ;;
    *) shift ;;
  esac
done
side="@SIDE@"
tr '\0' ' ' < /proc/$$/cmdline > "$side/cmdline"
env > "$side/env"
clean=$(tr -d '\r' < "$req")
sid=$(printf '%s\n' "$clean" | sed -n 's/^Cookie: sid=\([^;]*\).*/\1/p')
tok=$(printf '%s\n' "$clean" | sed -n 's/^Authorization: Bearer //p')
echo "cmdline: $(cat "$side/cmdline")"
echo "b64 sid: $(printf '%s' "$sid" | base64 -w0)"
echo "b64 tok: $(printf '%s' "$tok" | base64 -w0)" >&2
echo "pct sid: $(printf '%s' "$sid" | od -An -tx1 | tr -d ' \n' | sed 's/../%&/g')"
echo "raw: sid=$sid tok=$tok"
printf '{"results":[]}' > "$out"
"#;

async fn approved_session(fx: &Fx) -> (hexe_core::actions::ApprovedAction, Vec<u8>) {
    let reg = ActionRegistry::builtin().unwrap();
    let trusted = TrustedActions::new();
    let src = session::find_session(&fx.history, &fx.host, &fx.https, &AlwaysAllow)
        .await
        .expect("a session template");
    let p = reg
        .prepare_with(
            "http.ffuf.common",
            &fx.host,
            &fx.https,
            &fx.env(&trusted, &AlwaysAllow, Some(&src)),
            &RunOptions {
                session: true,
                record_live: false,
                ..RunOptions::default()
            },
        )
        .unwrap();
    // L10 batches key off this: a session run carries a secret.
    assert!(p.uses_session());
    assert!(p.needs_command_confirmation() && !p.may_offer_dont_ask());
    let approved = p
        .approve(Approval {
            command_confirmed: true,
            scope_override: None,
        })
        .unwrap();
    let bytes = session::session_request(
        &fx.history,
        approved.prepared().session().unwrap(),
        &AlwaysAllow,
    )
    .await
    .unwrap();
    (approved, bytes)
}

async fn finish(jobs: &JobManager, id: hexe_core::jobs::JobId) -> hexe_core::jobs::JobSummary {
    let start = Instant::now();
    loop {
        let rows = jobs.list(100).await.unwrap();
        if let Some(s) = rows.into_iter().find(|s| s.id == id) {
            if s.state.is_finished() {
                return s;
            }
        }
        assert!(start.elapsed() < LIMIT, "job did not finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// QA L11: the tool's own cmdline and env never hold the session, and its
/// encoded echoes (base64, percent-escaped) are scrubbed like the raw one
/// from Output, the transcript and the database files.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn qa_cmdline_env_and_encoded_echoes_hold_no_session() {
    use base64::Engine as _;
    let fx = fixture_with("leaky", LEAKY_FFUF).await;
    record(&fx.history, "www.example").await;
    let (approved, bytes) = approved_session(&fx).await;
    let jobs = JobManager::open(JobsConfig::default(), Some(fx.store.clone())).await;
    let id = jobs
        .submit(approved.job_request_with(None, Some(bytes)))
        .await
        .unwrap();
    let summary = finish(&jobs, id).await;
    assert_eq!(summary.state, JobState::Done, "{summary:?}");
    let cmdline = std::fs::read_to_string(fx.side.join("cmdline")).unwrap();
    assert!(cmdline.contains("session-request.http"), "{cmdline}");
    for side in ["cmdline", "env"] {
        let text = std::fs::read_to_string(fx.side.join(side)).unwrap();
        assert!(!text.contains(CANARY_SID), "{side}: {text}");
        assert!(!text.contains(CANARY_TOK), "{side}: {text}");
    }
    let rec = jobs.record(id).await.unwrap();
    let stored = format!(
        "{}\n{}",
        String::from_utf8_lossy(&rec.output),
        rec.transcript
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert!(stored.contains("b64 sid:"), "{stored}");
    let b64 = base64::engine::general_purpose::STANDARD;
    let pct: String = CANARY_SID.bytes().map(|b| format!("%{b:02x}")).collect();
    for needle in [
        CANARY_SID.to_owned(),
        CANARY_TOK.to_owned(),
        b64.encode(CANARY_SID),
        b64.encode(CANARY_TOK),
        pct,
    ] {
        assert!(!stored.contains(&needle), "{needle} in {stored}");
    }
    assert!(jobs.shutdown(Duration::from_secs(5)).await);
    drop(jobs);
    drop(fx.store);
    let mut db = Vec::new();
    for entry in std::fs::read_dir(&fx.db).unwrap() {
        db.extend(std::fs::read(entry.unwrap().path()).unwrap_or_default());
    }
    assert!(!contains(&db, CANARY_SID) && !contains(&db, CANARY_TOK));
    assert!(!contains(&db, &b64.encode(CANARY_SID)));
    let _ = std::fs::remove_dir_all(&fx.base);
}

/// QA L11: a job session whose file argument is not hexe's marker (a
/// crafted `-request /etc/passwd` in hexe's exact shape), whose
/// `-request-proto` is not http/https, or whose marker appears twice is
/// refused at submit.
#[tokio::test]
async fn qa_a_forged_session_shape_is_refused() {
    let fx = fixture("forged").await;
    record(&fx.history, "www.example").await;
    let (approved, bytes) = approved_session(&fx).await;
    let jobs = JobManager::open(JobsConfig::default(), None).await;
    let good = approved.job_request_with(None, Some(bytes));
    let s = good.meta.session.clone().unwrap();
    let mut other_file = good.clone();
    other_file.spec.args[s.file_arg] = "/etc/passwd".into();
    let mut proto = good.clone();
    let last = proto.spec.args.len() - 1;
    proto.spec.args[last] = "file".into();
    let mut twice = good.clone();
    twice.spec.args.push("-w".into());
    twice.spec.args.push(hexe_core::jobs::REQUEST_FILE.into());
    for (what, req) in [("file", other_file), ("proto", proto), ("twice", twice)] {
        let e = jobs.submit(req).await.unwrap_err();
        assert!(matches!(e, JobError::InvalidCommand(_)), "{what}: {e}");
    }
    let _ = std::fs::remove_dir_all(&fx.base);
}

/// QA L11: the template is read again at queue time: a row whose own
/// `Host` names another site (recorded on this origin's connection), or a
/// row deleted since the confirm, never becomes a request file.
#[tokio::test]
async fn qa_queue_time_reread_refuses_gone_and_foreign_host_rows() {
    let fx = fixture("reread").await;
    let raw =
        format!("GET /account HTTP/1.1\r\nHost: evil.example\r\nCookie: sid={CANARY_SID}\r\n\r\n");
    let ids = fx
        .history
        .insert(vec![NewEntry::new(
            ToolSource::Proxy,
            Target::new(Scheme::Https, "www.example", 443),
            HttpMessage::request(raw.into_bytes()),
            None,
        )])
        .await
        .unwrap();
    assert_eq!(
        session::find_session(&fx.history, &fx.host, &fx.https, &AlwaysAllow).await,
        None,
        "a foreign Host is never offered"
    );
    // Even named explicitly (a stale confirm), it is refused.
    let foreign = session::SessionSource {
        id: ids[0].id,
        method: "GET".into(),
        path: "/account".into(),
        carried: vec!["Cookie".into()],
    };
    let reg = ActionRegistry::builtin().unwrap();
    let trusted = TrustedActions::new();
    let on = RunOptions {
        session: true,
        record_live: false,
        ..RunOptions::default()
    };
    let p = reg
        .prepare_with(
            "http.ffuf.common",
            &fx.host,
            &fx.https,
            &fx.env(&trusted, &AlwaysAllow, Some(&foreign)),
            &on,
        )
        .unwrap();
    let e = session::session_request(&fx.history, p.session().unwrap(), &AlwaysAllow)
        .await
        .unwrap_err();
    assert!(e.starts_with("session template"), "{e}");

    // A good row, confirmed, then deleted before the queue.
    record(&fx.history, "www.example").await;
    let src = session::find_session(&fx.history, &fx.host, &fx.https, &AlwaysAllow)
        .await
        .unwrap();
    let p = reg
        .prepare_with(
            "http.ffuf.common",
            &fx.host,
            &fx.https,
            &fx.env(&trusted, &AlwaysAllow, Some(&src)),
            &on,
        )
        .unwrap();
    fx.history.delete(vec![src.id]).await.unwrap();
    let e = session::session_request(&fx.history, p.session().unwrap(), &AlwaysAllow)
        .await
        .unwrap_err();
    assert!(e.starts_with("session template"), "{e}");
    let _ = std::fs::remove_dir_all(&fx.base);
}

/// QA-460 regression: after a `kill -9` of hexe the next start sweeps the
/// dead session's job directory and overwrites the session request file
/// (as it does `cred-*` files), not just unlinks it.
#[tokio::test]
async fn qa_a_killed_sessions_request_file_is_overwritten_by_the_sweep() {
    let root = scratch("sweep");
    let mut child = Command::new("true").spawn().unwrap();
    let dead = child.id();
    child.wait().unwrap();
    let dir = root.join("hexe-job-killed");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join(".hexe-owner"), dead.to_string()).unwrap();
    let file = dir.join("session-request.http");
    let body = format!("GET /FUZZ HTTP/1.1\r\nHost: a\r\nCookie: sid={CANARY_SID}\r\n\r\n");
    std::fs::write(&file, &body).unwrap();
    // Keep the inode open to see what the sweep left in it.
    let held = std::fs::File::open(&file).unwrap();
    let _m = JobManager::open(
        JobsConfig {
            temp_dir: Some(root.clone()),
            ..JobsConfig::default()
        },
        None,
    )
    .await;
    assert!(!dir.exists(), "the dead session's dir is removed");
    let mut left = Vec::new();
    std::io::Read::read_to_end(&mut &held, &mut left).unwrap();
    assert_eq!(left.len(), body.len());
    assert!(left.iter().all(|b| *b == 0), "overwritten before unlink");
    let _ = std::fs::remove_dir_all(root);
}

/// QA-462 regression: a batch (L10) refuses a run that uses the session,
/// in core (`BatchPlan::new`), not only because the engine never offers
/// one to a batch.
#[tokio::test]
async fn qa_a_batch_refuses_a_session_run() {
    use hexe_core::actions::{BatchItem, BatchPlan, BatchRefusal};
    let fx = fixture("batch").await;
    record(&fx.history, "www.example").await;
    let (approved, _) = approved_session(&fx).await;
    let reg = ActionRegistry::builtin().unwrap();
    let def = reg.get("http.ffuf.common").unwrap();
    let item = BatchItem::new(&fx.host, &fx.https, Ok(approved.prepared().clone()));
    assert_eq!(
        BatchPlan::new(def, vec![item]).unwrap_err(),
        BatchRefusal::Session
    );
    let _ = std::fs::remove_dir_all(&fx.base);
}
