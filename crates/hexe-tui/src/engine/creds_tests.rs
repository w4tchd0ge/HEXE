//! Credentials through the engine (S6): add / list / test / delete over
//! request ids with an in-memory keychain (never the user's), then an
//! action that uses the credential runs `sh` (a fake tool) and nothing
//! the engine keeps holds the secret.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use hexe_core::actions::{ActionRegistry, Approval, PreparedAction};
use hexe_core::creds::{CredKind, CredentialDraft, MemoryBackend, Secret, SecretBackend};
use hexe_core::project::{OpenMode, Project};
use hexe_core::scope::{Scope, ScopeRule};
use tokio::sync::mpsc;

use super::actions::{ActionSetup, ActionsReply};
use super::assets::AssetsReply;
use super::creds::{CredStatus, CredsDone, CredsReply, KeychainChoice};
use super::jobs::JobsReply;
use super::notice::{self, EngineNotice, RequestId};
use super::{DataPaths, Engine, EngineOptions, SHUTDOWN_BOUND};

type R = Result<(), Box<dyn std::error::Error>>;

const WAIT: Duration = Duration::from_secs(20);
const CANARY: &str = "S6-engine-Canary#7";

const SCAN: &str = r#"<nmaprun scanner="nmap" args="nmap -sV 192.0.2.10" start="1793527200" version="7.94">
<host><status state="up"/><address addr="192.0.2.10" addrtype="ipv4"/>
<ports><port protocol="tcp" portid="445"><state state="open"/><service name="microsoft-ds"/></port></ports>
</host></nmaprun>"#;

/// `sh` prints the user, the secret file's content and the env var.
const USER: &str = r#"
[[actions]]
id = "u.creds"
label = "sh with creds"
tool = "sh"
class = "active"
match = { port = [445] }
args = ["-c", "echo \"u=$2\"; echo \"f=$(cat \"$3\")\"; echo \"e=$S6PW\"", "sh", "{ip}", "{creds.user}", "{creds.file}"]
secret_env = "S6PW"
output = "lines"
"#;

fn options(
    paths: DataPaths,
    keychain: KeychainChoice,
    jobs_tmp: &std::path::Path,
) -> EngineOptions {
    EngineOptions {
        paths: Some(paths),
        listen: SocketAddr::from(([127, 0, 0, 1], 0)),
        intercept_on_start: false,
        upstream_tls_verify: true,
        oracle: None,
        jobs: hexe_core::jobs::JobsConfig {
            temp_dir: Some(jobs_tmp.to_path_buf()),
            ..Default::default()
        },
        keychain,
        plugins_dir: None,
        data_dir: None,
        checks_dir: None,
        casts_dir: None,
        recipes_dir: None,
        vars_file: None,
        hooks_file: None,
        intrusive_checks: false,
        apprentice: Default::default(),
        upstream: Default::default(),
        example: None,
    }
}

async fn wait<T>(
    rx: &mut mpsc::Receiver<EngineNotice>,
    mut pick: impl FnMut(EngineNotice) -> Option<T>,
) -> Result<T, String> {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(n)) => {
                if let Some(t) = pick(n) {
                    return Ok(t);
                }
            }
            Ok(None) => return Err("channel closed".into()),
            Err(_) => return Err("timed out".into()),
        }
    }
}

async fn creds(
    rx: &mut mpsc::Receiver<EngineNotice>,
    request: RequestId,
) -> Result<CredsReply, String> {
    wait(rx, |n| match n {
        EngineNotice::Creds { request: r, result } if r == request => Some(result),
        _ => None,
    })
    .await?
}

fn draft() -> CredentialDraft {
    CredentialDraft {
        label: "lab admin".into(),
        kind: Some(CredKind::Password),
        username: "admin".into(),
        domain: "CORP".into(),
        key_file: String::new(),
        hosts: "192.0.2.10".into(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_keychain_credentials_are_unavailable() -> R {
    let dir = tempfile::tempdir()?;
    let project = Project::open(&dir.path().join("acme"), OpenMode::OpenOrCreate)?;
    let paths = DataPaths::for_project(&dir.path().join("ca"), project.dir());
    let (tx, mut rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    let engine = Engine::start(options(paths, KeychainChoice::None, dir.path()), tx).await?;
    let h = engine.handle();
    let r = creds(&mut rx, h.creds().list()).await?;
    assert!(
        matches!(r.status, CredStatus::Unavailable(_)),
        "{:?}",
        r.status
    );
    let err = creds(&mut rx, h.creds().add(draft(), Secret::new(CANARY)))
        .await
        .err()
        .ok_or("added without a keychain")?;
    assert!(err.contains("keychain unavailable"), "{err}");
    assert!(!err.contains(CANARY));
    // Nothing written in plain text anywhere.
    assert!(!project.dir().credentials_file().exists());
    engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}

/// Every log line of the test's thread, at every level (the engine's
/// tasks run on it: a current-thread runtime).
#[derive(Clone, Default)]
pub(super) struct LogBuf(pub(super) Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for LogBuf {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Keeps a second tracing dispatcher registered for the whole process.
///
/// tracing-core caches each callsite's interest the first time it fires.
/// While only one dispatcher is registered (this test's subscriber: only
/// this and the Replay-as one install one), that registration asks just the *firing
/// thread's* default dispatcher; a callsite first hit on another test's
/// thread (`job queued` in a jobs test) is cached as "never" and this
/// test's subscriber never sees it. With two registered, every live
/// dispatcher is asked, and registering ours re-asks every callsite
/// already cached, so no ordering of tests loses an event.
pub(super) fn pin_a_second_dispatcher() {
    static PIN: std::sync::OnceLock<tracing::Dispatch> = std::sync::OnceLock::new();
    PIN.get_or_init(|| tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default()));
}

#[cfg(unix)]
#[tokio::test]
async fn a_stored_credential_runs_an_action_and_never_leaks() -> R {
    // No process-wide wipe of credential files (the panic hook another
    // test installs) while the job reads its own.
    let _creds = crate::testkit::CRED_FILES.lock().await;
    pin_a_second_dispatcher();
    let logs = LogBuf::default();
    let sink = logs.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || sink.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);
    let dir = tempfile::tempdir()?;
    let project = Project::open(&dir.path().join("acme"), OpenMode::OpenOrCreate)?;
    let paths = DataPaths::for_project(&dir.path().join("ca"), project.dir());
    let jobs_tmp = dir.path().join("jobs");
    std::fs::create_dir_all(&jobs_tmp)?;
    let mem = Arc::new(MemoryBackend::new());
    let backend: Arc<dyn SecretBackend> = mem.clone();
    let (tx, mut rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    let engine = Engine::start(
        options(paths, KeychainChoice::Custom(backend), &jobs_tmp),
        tx,
    )
    .await?;
    let h = engine.handle();
    h.actions().configure(ActionSetup {
        registry: Arc::new(ActionRegistry::load(Some(USER), &BTreeMap::new())?),
        wordlists: BTreeMap::new(),
    });

    // Add, list, test unlock.
    let r = creds(&mut rx, h.creds().add(draft(), Secret::new(CANARY))).await?;
    let CredsDone::Added(cred) = r.done else {
        return Err(format!("{:?}", r.done).into());
    };
    assert_eq!(r.status, CredStatus::Ready("memory (tests)"));
    assert_eq!(mem.accounts().len(), 1);
    let file = std::fs::read_to_string(project.dir().credentials_file())?;
    assert!(
        file.contains("lab admin") && !file.contains(CANARY),
        "{file}"
    );
    let r = creds(&mut rx, h.creds().test_unlock(cred.id)).await?;
    assert!(matches!(r.done, CredsDone::Unlocked { .. }));
    assert!(!format!("{r:?}").contains(CANARY));

    // Import a host, put it in scope, prepare with the credential.
    let scan = dir.path().join("scan.xml");
    std::fs::write(&scan, SCAN)?;
    let req = h.assets().import(scan.to_string_lossy().into_owned(), None);
    wait(&mut rx, |n| match n {
        EngineNotice::Assets { request, .. } if request == req => Some(()),
        _ => None,
    })
    .await?;
    let req = h.assets().hosts();
    let hosts = wait(&mut rx, |n| match n {
        EngineNotice::Assets {
            request,
            result: Ok(AssetsReply::Hosts(hs)),
        } if request == req => Some(hs),
        _ => None,
    })
    .await?;
    let host = hosts.into_iter().next().ok_or("no host")?;
    let req = h.assets().services(Some(host.id));
    let services = wait(&mut rx, |n| match n {
        EngineNotice::Assets {
            request,
            result: Ok(AssetsReply::Services(s)),
        } if request == req => Some(s),
        _ => None,
    })
    .await?;
    let service = services.into_iter().next().ok_or("no service")?;
    h.set_scope(Scope::new().include(ScopeRule::host("192.0.2.0/24")?));

    // The row offers the credential, hinted for this host.
    let req = h.actions().actions_for(host.clone(), service.clone());
    let entries = wait(&mut rx, |n| match n {
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::Entries { entries, .. }),
        } if request == req => Some(entries),
        _ => None,
    })
    .await?;
    let row = entries
        .iter()
        .find(|e| e.def.id == "u.creds")
        .ok_or("no row")?;
    assert_eq!(row.blocked_reason, None, "{:?}", row.blocked_reason);
    assert!(row.credentials.first().is_some_and(|c| c.for_host));

    let req = h
        .actions()
        .prepare("u.creds".into(), host, service, Some(cred.id));
    let prepared: PreparedAction = wait(&mut rx, |n| match n {
        EngineNotice::Actions {
            request,
            result: Ok(ActionsReply::Prepared { result, .. }),
        } if request == req => Some(*result),
        _ => None,
    })
    .await?
    .map_err(|b| b.to_string())?;
    assert!(!format!("{prepared:?}").contains(CANARY));
    let approved = prepared.approve(Approval {
        command_confirmed: true,
        scope_override: None,
    })?;
    let req = h.actions().submit(approved);
    let id = wait(&mut rx, |n| match n {
        EngineNotice::Jobs { request, result } if request == req => Some(result),
        _ => None,
    })
    .await??;
    let JobsReply::Submitted(id) = id else {
        return Err("not submitted".into());
    };
    wait(&mut rx, |n| match n {
        EngineNotice::JobChanged(s) if s.id == id && s.state.is_finished() => Some(()),
        _ => None,
    })
    .await?;
    let req = h.jobs().record(id);
    let rec = wait(&mut rx, |n| match n {
        EngineNotice::Jobs {
            request,
            result: Ok(JobsReply::Record(r)),
        } if request == req => Some(r),
        _ => None,
    })
    .await?;
    let lines: Vec<&str> = rec.transcript.iter().map(|l| l.text.as_str()).collect();
    assert!(lines.contains(&"u=admin"), "{lines:?}");
    assert!(lines.contains(&"f=«cred:lab admin»"), "{lines:?}");
    assert!(lines.contains(&"e=«cred:lab admin»"), "{lines:?}");
    let all = format!(
        "{} {:?} {lines:?} {}",
        rec.summary.display_command,
        rec.argv_redacted,
        String::from_utf8_lossy(&rec.output)
    );
    assert!(!all.contains(CANARY), "{all}");

    // Delete removes the keychain entry too.
    let r = creds(&mut rx, h.creds().delete(cred.id)).await?;
    assert!(matches!(r.done, CredsDone::Deleted { keychain: None, .. }));
    assert!(mem.accounts().is_empty());
    engine.shutdown(SHUTDOWN_BOUND).await;

    // The log never held it (and did log the run).
    let logged = String::from_utf8_lossy(
        &logs
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    )
    .into_owned();
    // (Blocking-pool threads, where the store logs ids only, are not
    // captured by this thread-local subscriber.)
    assert!(
        logged.contains("job queued") && logged.contains("job finished"),
        "{logged}"
    );
    assert!(!logged.contains(CANARY), "the log holds the secret");

    // No file the project or the jobs left holds the secret.
    let mut stack = vec![dir.path().to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d)?.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(bytes) = std::fs::read(&p) {
                assert!(
                    !bytes.windows(CANARY.len()).any(|w| w == CANARY.as_bytes()),
                    "{} holds the secret",
                    p.display()
                );
            }
        }
    }
    drop(project);
    Ok(())
}
