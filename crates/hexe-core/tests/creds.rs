//! Credential store (S6) end to end: an action that uses a stored
//! credential runs a fake tool (`/bin/sh`, never a real security tool)
//! that echoes everything it was given. The secret reaches the tool only
//! through its 0600 file, its env var or (opted in) argv, and never the
//! stored argv, display command, output, results or the database file.
//! The keychain is [`MemoryBackend`]: tests never touch a real one.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use base64::Engine as _;
use hexe_core::actions::{
    ActionRegistry, Approval, Availability, BlockReason, CredEnv, PrepareEnv, TrustedActions,
};
use hexe_core::assets::{AssetOptions, AssetStore, Host, HostId, Proto, Service, ServiceId};
use hexe_core::creds::{
    live_files, CredKind, CredStore, CredentialDraft, MemoryBackend, Secret, CREDS_FILE,
};
use hexe_core::jobs::{JobId, JobManager, JobState, JobSummary, JobsConfig};
use hexe_core::tools::{AlwaysAllow, GenericToolConfig};

const CANARY: &str = "S6-Canary-pw!42";
const LIMIT: Duration = Duration::from_secs(30);

/// Held by every test here whose jobs write credential files: the count
/// of live secret files (`live_files()`) is process-wide, so a test that
/// compares it before and after must not overlap another one adding or
/// removing files.
static LIVE_FILES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "hexe-creds-{name}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn host() -> Host {
    Host {
        id: HostId(1),
        addresses: vec!["192.0.2.10".parse().unwrap()],
        mac: None,
        hostnames: Vec::new(),
        os: None,
        os_accuracy: None,
        os_cpe: Vec::new(),
        state: "up".into(),
        scripts: Vec::new(),
        first_seen: SystemTime::UNIX_EPOCH,
        last_seen: SystemTime::UNIX_EPOCH,
        last_import: None,
        notes: String::new(),
    }
}

fn smb() -> Service {
    Service {
        source: None,
        id: ServiceId(2),
        host_id: HostId(1),
        proto: Proto::Tcp,
        port: 445,
        state: "open".into(),
        name: Some("microsoft-ds".into()),
        product: None,
        version: None,
        extrainfo: None,
        ostype: None,
        tunnel: None,
        cpe: Vec::new(),
        scripts: Vec::new(),
        first_seen: SystemTime::UNIX_EPOCH,
        last_seen: SystemTime::UNIX_EPOCH,
        last_import: None,
        seen_in_last_import: true,
    }
}

/// The fake tool: prints the user, the secret file's mode and content,
/// the env var, the secret in argv (if any) and their base64/hex, and
/// where the file was. `$1` ip, `$2` user, `$3` file, `$4` argv secret.
const SCRIPT: &str = r#"echo "user=$2"; echo "mode=$(ls -l "$3" | cut -c1-10)"; echo "file=$(cat "$3")"; echo "env=$TOOL_PW"; echo "argv=$4"; printf %s "$(cat "$3")" | base64; printf %s "$TOOL_PW" | od -An -tx1 | tr -d ' \n'; echo; echo "path=$3""#;

fn registry(argv: bool) -> ActionRegistry {
    let pw = if argv { r#", "{creds.password}""# } else { "" };
    let flag = if argv { "secret_in_argv = true" } else { "" };
    let text = format!(
        r#"
        [[actions]]
        id = "u.smb.creds"
        label = "fake smb with creds"
        tool = "fakesmb"
        class = "active"
        match = {{ port = [445] }}
        args = ["-c", {script:?}, "sh", "{{ip}}", "{{creds.user}}", "{{creds.file}}"{pw}]
        output = "lines"
        secret_env = "TOOL_PW"
        {flag}
        "#,
        script = SCRIPT.replace('{', "{{").replace('}', "}}"),
    );
    let generic: BTreeMap<String, GenericToolConfig> = BTreeMap::new();
    ActionRegistry::load(Some(&text), &generic).unwrap()
}

fn tools() -> BTreeMap<String, Availability> {
    let sh = ["/bin/sh", "/usr/bin/sh"]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.exists())
        .expect("sh");
    BTreeMap::from([(
        "fakesmb".to_owned(),
        Availability::Present {
            path: sh,
            version: None,
        },
    )])
}

async fn finished(m: &JobManager, id: JobId) -> JobSummary {
    let start = Instant::now();
    loop {
        let rows = m.list(100).await.unwrap();
        if let Some(s) = rows.into_iter().find(|s| s.id == id) {
            if s.state.is_finished() {
                return s;
            }
        }
        assert!(start.elapsed() < LIMIT, "job {id} did not finish");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn leaks(text: &str) -> Vec<String> {
    let b64 = base64::engine::general_purpose::STANDARD.encode(CANARY);
    let hex: String = CANARY.bytes().map(|b| format!("{b:02x}")).collect();
    [CANARY.to_owned(), b64, hex]
        .into_iter()
        .filter(|f| text.contains(f.as_str()))
        .collect()
}

async fn run(argv: bool) {
    let _live = LIVE_FILES.lock().await;
    let dir = scratch(if argv { "argv" } else { "file" });
    let mem = Arc::new(MemoryBackend::new());
    let mut creds = CredStore::open(dir.join(CREDS_FILE), "proj", mem.clone()).unwrap();
    let cred = creds
        .add(
            &CredentialDraft {
                label: "lab admin".into(),
                kind: Some(CredKind::Password),
                username: "admin".into(),
                domain: "CORP".into(),
                key_file: String::new(),
                hosts: "192.0.2.10".into(),
            },
            &Secret::new(CANARY),
        )
        .unwrap();
    let reg = registry(argv);
    let tools = tools();
    let wordlists = BTreeMap::new();
    let trusted = TrustedActions::new();
    let mut env = PrepareEnv {
        session: None,
        policy: &AlwaysAllow,
        tools: &tools,
        wordlists: &wordlists,
        wordlist_problems: &std::collections::BTreeMap::new(),
        trusted: &trusted,
        creds: CredEnv {
            unavailable: None,
            refs: creds.list(),
            picked: None,
        },
    };
    let (h, s) = (host(), smb());

    // The menu row offers the credential, hinted for this host.
    let rows = reg.actions_for(&s, &h, &env);
    let row = rows.iter().find(|r| r.def.id == "u.smb.creds").unwrap();
    assert_eq!(row.blocked_reason, None);
    assert_eq!(row.credentials.len(), 1);
    assert!(row.credentials[0].for_host);
    // Not picked: refused.
    assert_eq!(
        reg.prepare("u.smb.creds", &h, &s, &env).unwrap_err().reason,
        BlockReason::CredentialRequired
    );
    env.creds.picked = Some(cred.id);
    let prepared = reg.prepare("u.smb.creds", &h, &s, &env).unwrap();
    assert!(!format!("{prepared:?}").contains(CANARY));
    assert!(prepared.display_command().contains("«cred-file:lab admin»"));
    assert!(prepared
        .display_command()
        .contains("TOOL_PW='«cred:lab admin»'"));
    assert_eq!(prepared.secret_in_argv(), argv);
    if argv {
        assert!(!prepared.may_offer_dont_ask());
        assert!(prepared.display_command().contains("'«cred:lab admin»'"));
    }

    let approved = prepared
        .approve(Approval {
            command_confirmed: true,
            scope_override: None,
        })
        .unwrap();
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let jobs_root = dir.join("jobs");
    std::fs::create_dir_all(&jobs_root).unwrap();
    let m = JobManager::open(
        JobsConfig {
            temp_dir: Some(jobs_root.clone()),
            ..JobsConfig::default()
        },
        Some(store),
    )
    .await;
    // Without the secret attached the job is refused, never run with
    // the literal marker.
    assert!(m.submit(approved.job_request()).await.is_err());

    let secret = creds.secret(cred.id).unwrap();
    let mut req = approved.job_request_with_secret(secret);
    // Not imported into this store: no asset links.
    req.meta.host_id = None;
    req.meta.service_id = None;
    assert!(!format!("{req:?}").contains(CANARY), "Debug of the request");
    let id = m.submit(req).await.unwrap();
    let sum = finished(&m, id).await;
    assert_eq!(sum.state, JobState::Done, "{sum:?}");
    assert!(!sum.rerunnable, "a command with a credential is never kept");
    let rec = m.record(id).await.unwrap();
    let lines: Vec<&str> = rec.transcript.iter().map(|l| l.text.as_str()).collect();
    let all = format!(
        "{} {:?} {:?} {} {:?}",
        rec.summary.display_command,
        rec.argv_redacted,
        lines,
        String::from_utf8_lossy(&rec.output),
        rec.summary.error,
    );
    assert!(leaks(&all).is_empty(), "leaked {:?}: {all}", leaks(&all));
    // The tool got everything it needed, scrubbed in what we kept.
    assert!(lines.contains(&"user=admin"), "{lines:?}");
    assert!(lines.contains(&"mode=-rw-------"), "{lines:?}");
    assert!(lines.contains(&"file=«cred:lab admin»"), "{lines:?}");
    assert!(lines.contains(&"env=«cred:lab admin»"), "{lines:?}");
    let want_argv = if argv {
        "argv=«cred:lab admin»"
    } else {
        "argv="
    };
    assert!(lines.contains(&want_argv), "{lines:?}");
    assert!(
        rec.argv_redacted
            .iter()
            .any(|a| a == "«cred-file:lab admin»"),
        "{:?}",
        rec.argv_redacted
    );
    // The file is gone, and so is the job directory.
    let path = lines
        .iter()
        .find_map(|l| l.strip_prefix("path="))
        .unwrap()
        .to_owned();
    assert!(!std::path::Path::new(&path).exists(), "{path}");
    assert_eq!(std::fs::read_dir(&jobs_root).unwrap().count(), 0);
    assert!(m.shutdown(Duration::from_secs(5)).await);
    drop(m);

    // Nothing on disk holds it: database, WAL, credential list.
    let mut bytes = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap().flatten() {
        if entry.path().is_file() {
            bytes.extend(std::fs::read(entry.path()).unwrap_or_default());
        }
    }
    assert!(!bytes.is_empty());
    let text = String::from_utf8_lossy(&bytes);
    assert!(leaks(&text).is_empty(), "on disk: {:?}", leaks(&text));
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_credential_reaches_the_tool_by_file_and_env_and_nothing_stores_it() {
    run(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_opted_in_argv_secret_is_redacted_everywhere() {
    run(true).await;
}

/// QA S6: once credentials are in use the process is not dumpable (no
/// core dump with a secret in it, no same-user ptrace), without `unsafe`;
/// its children still run normally.
#[cfg(target_os = "linux")]
#[test]
fn core_dumps_can_be_turned_off() {
    assert!(hexe_core::creds::forbid_core_dumps());
    assert!(hexe_core::creds::forbid_core_dumps(), "idempotent");
    assert_eq!(
        rustix::process::dumpable_behavior().unwrap(),
        rustix::process::DumpableBehavior::NotDumpable
    );
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    // Not dumpable: /proc/self is root's now, but still readable by us.
    assert!(status.contains("Name:"));
    assert!(std::process::Command::new("true")
        .status()
        .unwrap()
        .success());
}

#[test]
fn password_in_argv_needs_the_explicit_flag() {
    let text = r#"
        [[actions]]
        id = "u.x"
        label = "x"
        tool = "x"
        class = "active"
        match = { any = true }
        args = ["{ip}", "-p", "{creds.password}"]
    "#;
    let e = ActionRegistry::load(Some(text), &BTreeMap::new()).unwrap_err();
    assert!(e.message.contains("secret_in_argv"), "{e}");
    let flag_only = r#"
        [[actions]]
        id = "u.x"
        label = "x"
        tool = "x"
        class = "active"
        match = { any = true }
        args = ["{ip}"]
        secret_in_argv = true
    "#;
    assert!(ActionRegistry::load(Some(flag_only), &BTreeMap::new()).is_err());
}

/// A manager under `dir` running a slow job with a credential file:
/// the manager, the job and the file (on disk, holding the secret).
async fn slow_job_with_a_secret_file(dir: &std::path::Path) -> (JobManager, JobId, PathBuf) {
    let jobs_root = dir.join("jobs");
    std::fs::create_dir_all(&jobs_root).unwrap();
    let text = r#"
        [[actions]]
        id = "u.slow"
        label = "slow"
        tool = "fakesmb"
        class = "active"
        match = { any = true }
        args = ["-c", "echo started; sleep 30", "sh", "{ip}", "{creds.file}"]
    "#;
    let reg = ActionRegistry::load(Some(text), &BTreeMap::new()).unwrap();
    let mem = Arc::new(MemoryBackend::new());
    let mut creds = CredStore::open(dir.join(CREDS_FILE), "p", mem).unwrap();
    let cred = creds
        .add(
            &CredentialDraft {
                label: "t".into(),
                kind: Some(CredKind::Token),
                ..CredentialDraft::default()
            },
            &Secret::new(CANARY),
        )
        .unwrap();
    let tools = tools();
    let wordlists = BTreeMap::new();
    let trusted = TrustedActions::new();
    let env = PrepareEnv {
        session: None,
        policy: &AlwaysAllow,
        tools: &tools,
        wordlists: &wordlists,
        wordlist_problems: &std::collections::BTreeMap::new(),
        trusted: &trusted,
        creds: CredEnv {
            unavailable: None,
            refs: creds.list(),
            picked: Some(cred.id),
        },
    };
    let approved = reg
        .prepare("u.slow", &host(), &smb(), &env)
        .unwrap()
        .approve(Approval {
            command_confirmed: true,
            scope_override: None,
        })
        .unwrap();
    let m = JobManager::open(
        JobsConfig {
            temp_dir: Some(jobs_root.clone()),
            kill_grace: Duration::from_millis(200),
            ..JobsConfig::default()
        },
        None,
    )
    .await;
    let before = live_files();
    let id = m
        .submit(approved.job_request_with_secret(creds.secret(cred.id).unwrap()))
        .await
        .unwrap();
    // Wait for the file to exist.
    let start = Instant::now();
    let file = loop {
        let found = std::fs::read_dir(&jobs_root)
            .unwrap()
            .flatten()
            .find_map(|d| {
                std::fs::read_dir(d.path())
                    .ok()?
                    .flatten()
                    .find(|f| f.file_name().to_string_lossy().starts_with("cred-"))
                    .map(|f| f.path())
            });
        if let Some(f) = found {
            break f;
        }
        assert!(start.elapsed() < LIMIT, "no secret file");
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(std::fs::read_to_string(&file).unwrap(), CANARY);
    assert!(live_files() > before);
    (m, id, file)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn quitting_mid_run_removes_the_secret_file() {
    let _live = LIVE_FILES.lock().await;
    let dir = scratch("quit");
    let (m, id, file) = slow_job_with_a_secret_file(&dir).await;
    assert!(m.shutdown(Duration::from_secs(5)).await);
    let s = finished(&m, id).await;
    assert!(s.state.is_finished());
    assert!(!file.exists(), "quit removes the secret file");
    assert_eq!(m.wipe_secret_files(), 0, "nothing left to wipe");
    let _ = std::fs::remove_dir_all(dir);
}

/// The wipe after a cut-off shutdown takes the manager's own files only:
/// another manager in the process (another engine, a parallel test) never
/// deletes a running job's credential file (that made the S6 engine test
/// flaky under load: every engine shutdown wiped every file).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wiping_secret_files_takes_only_the_managers_own() {
    let _live = LIVE_FILES.lock().await;
    let dir = scratch("wipe");
    let (m, id, file) = slow_job_with_a_secret_file(&dir).await;
    let other_root = dir.join("other-jobs");
    std::fs::create_dir_all(&other_root).unwrap();
    let other = JobManager::open(
        JobsConfig {
            temp_dir: Some(other_root),
            ..JobsConfig::default()
        },
        None,
    )
    .await;
    assert_eq!(other.wipe_secret_files(), 0);
    assert!(other.shutdown(Duration::from_secs(5)).await);
    assert_eq!(other.wipe_secret_files(), 0);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), CANARY);
    // Its own manager's wipe (a job cut off at shutdown) removes it.
    assert_eq!(m.wipe_secret_files(), 1);
    assert!(!file.exists());
    assert!(m.shutdown(Duration::from_secs(5)).await);
    assert!(finished(&m, id).await.state.is_finished());
    let _ = std::fs::remove_dir_all(dir);
}

#[tokio::test]
async fn a_killed_sessions_job_dirs_are_swept_at_the_next_start() {
    let root = scratch("sweep");
    // A dead pid: a child that has exited and been reaped.
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let dead = child.id();
    child.wait().unwrap();
    let mut live = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .unwrap();
    let mk = |name: &str, owner: Option<u32>| {
        let d = root.join(name);
        std::fs::create_dir(&d).unwrap();
        std::fs::write(d.join("cred-0"), CANARY).unwrap();
        if let Some(pid) = owner {
            std::fs::write(d.join(".hexe-owner"), pid.to_string()).unwrap();
        }
        d
    };
    let stale = mk("hexe-job-stale", Some(dead));
    let running = mk("hexe-job-live", Some(live.id()));
    let unknown = mk("hexe-job-nomarker", None);
    let other = mk("not-a-job", Some(dead));
    let _m = JobManager::open(
        JobsConfig {
            temp_dir: Some(root.clone()),
            ..JobsConfig::default()
        },
        None,
    )
    .await;
    assert!(!stale.exists(), "a dead session's dir is removed");
    assert!(running.exists() && unknown.exists() && other.exists());
    let _ = live.kill();
    let _ = live.wait();
    let _ = std::fs::remove_dir_all(root);
}
