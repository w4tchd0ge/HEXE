//! Service action wiring tests (S3): the "Run ▸" rows of an imported
//! service, a hostile PTR name blocking `{host}` actions, the scope gate,
//! and "don't ask again" surviving a restart in the machine-local trust
//! store, never in the project folder (PT-L3.0).

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use hexe_core::actions::{ActionRegistry, Availability, BlockReason, PreparedAction};
use hexe_core::assets::{Host, Service};
use hexe_core::project::{OpenMode, Project};
use hexe_core::scope::{Scope, ScopeRule};
use hexe_core::tools::Decision;
use tokio::sync::mpsc;

use super::actions::{ActionSetup, ActionsReply};
use super::assets::AssetsReply;
use super::notice::{self, EngineNotice, RequestId};
use super::{DataPaths, Engine, EngineOptions, SHUTDOWN_BOUND};

type R = Result<(), Box<dyn std::error::Error>>;

const WAIT: Duration = Duration::from_secs(20);

const SCAN: &str = r#"<nmaprun scanner="nmap" args="nmap -sV 192.0.2.10" start="1793527200" version="7.94">
<host><status state="up"/><address addr="192.0.2.10" addrtype="ipv4"/>
<hostnames><hostname name="-oX /tmp/x" type="PTR"/></hostnames>
<ports><port protocol="tcp" portid="443"><state state="open"/><service name="http" tunnel="ssl"/></port></ports>
</host></nmaprun>"#;

/// `true` is on every unix PATH: a tool that is present and harmless.
const USER: &str = r#"
[[actions]]
id = "u.true"
label = "true by ip"
tool = "true"
class = "passive"
match = { any = true }
args = ["{ip}", "{port}"]

[[actions]]
id = "u.host"
label = "true by name"
tool = "true"
class = "passive"
match = { any = true }
args = ["{host}"]
"#;

fn options(paths: DataPaths) -> EngineOptions {
    EngineOptions {
        paths: Some(paths),
        listen: SocketAddr::from(([127, 0, 0, 1], 0)),
        intercept_on_start: false,
        upstream_tls_verify: true,
        oracle: None,
        jobs: Default::default(),
        keychain: Default::default(),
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

async fn start(paths: DataPaths) -> Result<(Engine, mpsc::Receiver<EngineNotice>), String> {
    start_in(paths, None).await
}

/// [`start`] with hexe's data folder at `data` (where "don't ask again"
/// is kept).
async fn start_in(
    paths: DataPaths,
    data: Option<&Path>,
) -> Result<(Engine, mpsc::Receiver<EngineNotice>), String> {
    let (tx, rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    let mut options = options(paths);
    options.data_dir = data.map(Path::to_path_buf);
    let engine = Engine::start(options, tx)
        .await
        .map_err(|e| e.to_string())?;
    let setup = ActionSetup {
        registry: Arc::new(
            ActionRegistry::load(Some(USER), &BTreeMap::new()).map_err(|e| e.to_string())?,
        ),
        wordlists: BTreeMap::new(),
    };
    engine.handle().actions().configure(setup);
    Ok((engine, rx))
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

async fn assets(
    rx: &mut mpsc::Receiver<EngineNotice>,
    request: RequestId,
) -> Result<AssetsReply, String> {
    wait(rx, |n| match n {
        EngineNotice::Assets { request: r, result } if r == request => Some(result),
        _ => None,
    })
    .await?
}

async fn actions(
    rx: &mut mpsc::Receiver<EngineNotice>,
    request: RequestId,
) -> Result<ActionsReply, String> {
    wait(rx, |n| match n {
        EngineNotice::Actions { request: r, result } if r == request => Some(result),
        _ => None,
    })
    .await?
}

async fn host_and_service(
    engine: &Engine,
    rx: &mut mpsc::Receiver<EngineNotice>,
) -> Result<(Host, Service), String> {
    let h = engine.handle();
    let AssetsReply::Hosts(hosts) = assets(rx, h.assets().hosts()).await? else {
        return Err("no hosts".into());
    };
    let host = hosts.into_iter().next().ok_or("no host")?;
    let AssetsReply::Services(services) = assets(rx, h.assets().services(Some(host.id))).await?
    else {
        return Err("no services".into());
    };
    let service = services.into_iter().next().ok_or("no service")?;
    Ok((host, service))
}

async fn prepare(
    engine: &Engine,
    rx: &mut mpsc::Receiver<EngineNotice>,
    id: &str,
    host: &Host,
    service: &Service,
) -> Result<PreparedAction, String> {
    let req = engine
        .handle()
        .actions()
        .prepare(id.to_owned(), host.clone(), service.clone(), None);
    match actions(rx, req).await? {
        ActionsReply::Prepared { result, .. } => (*result).map_err(|b| b.to_string()),
        other => Err(format!("{other:?}")),
    }
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn actions_for_prepare_and_dont_ask_again_through_the_engine() -> R {
    let dir = tempfile::tempdir()?;
    let project = Project::open(&dir.path().join("acme"), OpenMode::OpenOrCreate)?;
    let paths = DataPaths::for_project(&dir.path().join("ca"), project.dir());
    let data = dir.path().join("data");
    let scan = dir.path().join("scan.xml");
    std::fs::write(&scan, SCAN)?;

    let (engine, mut rx) = start_in(paths.clone(), Some(&data)).await?;
    let h = engine.handle();
    let req = h.assets().import(scan.to_string_lossy().into_owned(), None);
    assets(&mut rx, req).await?;
    let (host, service) = host_and_service(&engine, &mut rx).await?;

    // The rows: `true` found on PATH; the {host} row blocked by the PTR.
    let req = h.actions().actions_for(host.clone(), service.clone());
    let ActionsReply::Entries { entries, .. } = actions(&mut rx, req).await? else {
        return Err("no entries".into());
    };
    let row = |id: &str| entries.iter().find(|e| e.def.id == id).cloned();
    let by_ip = row("u.true").ok_or("u.true missing")?;
    assert!(matches!(by_ip.availability, Availability::Present { .. }));
    assert_eq!(by_ip.blocked_reason, None);
    let by_name = row("u.host").ok_or("u.host missing")?;
    assert!(
        matches!(
            by_name.blocked_reason,
            Some(BlockReason::UnsafeValue { .. })
        ),
        "{:?}",
        by_name.blocked_reason
    );
    // TLS on 443: the built-in sslscan row is offered (installed or not).
    assert!(row("tls.sslscan").is_some());

    // Empty scope: nothing is in scope, so the run needs an override.
    let p = prepare(&engine, &mut rx, "u.true", &host, &service).await?;
    assert_eq!(p.spec().args, ["192.0.2.10", "443"]);
    assert_eq!(p.scope().decision, Decision::NeedsConfirmation);
    assert!(!p.may_offer_dont_ask());
    let req = h.actions().trust(&p);
    assert!(
        actions(&mut rx, req).await.is_err(),
        "no trust with an override"
    );

    // In scope: first run asks; "don't ask again" is saved.
    h.set_scope(Scope::new().include(ScopeRule::host("192.0.2.0/24")?));
    let p = prepare(&engine, &mut rx, "u.true", &host, &service).await?;
    assert_eq!(p.scope().decision, Decision::Allowed);
    assert!(p.needs_command_confirmation());
    let req = h.actions().trust(&p);
    assert!(matches!(
        actions(&mut rx, req).await?,
        ActionsReply::Trusted { .. }
    ));
    let p = prepare(&engine, &mut rx, "u.true", &host, &service).await?;
    assert!(!p.needs_command_confirmation());
    engine.shutdown(SHUTDOWN_BOUND).await;

    // PT-L3.0: the answer is in the machine-local store (owner-only),
    // and nothing about it is written into the project folder.
    let manifest = std::fs::read_to_string(project.dir().manifest())?;
    assert!(
        !manifest.contains("u.true") && !manifest.contains("trusted"),
        "{manifest}"
    );
    let store = data.join("trust").join("actions.toml");
    let text = std::fs::read_to_string(&store)?;
    assert!(text.contains("u.true"), "{text}");
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&store)?.permissions().mode() & 0o777,
            0o600
        );
    }

    // A restart on this machine reads it back from the store.
    let (engine, mut rx) = start_in(paths.clone(), Some(&data)).await?;
    let p = prepare(&engine, &mut rx, "u.true", &host, &service).await?;
    assert!(!p.needs_command_confirmation());
    engine.shutdown(SHUTDOWN_BOUND).await;
    // Another machine's data folder knows nothing of it.
    let (engine, mut rx) = start_in(paths, Some(&dir.path().join("other-data"))).await?;
    let p = prepare(&engine, &mut rx, "u.true", &host, &service).await?;
    assert!(p.needs_command_confirmation());
    // An unknown action is an answer, not a hang.
    let err = prepare(&engine, &mut rx, "nope", &host, &service)
        .await
        .err()
        .ok_or("prepared")?;
    assert!(err.contains("no action"), "{err}");
    engine.shutdown(SHUTDOWN_BOUND).await;
    drop(project);
    Ok(())
}

/// One project folder with the scan imported and the scope set, its
/// engine running with hexe's data folder at `data`.
#[cfg(unix)]
async fn trust_fixture(
    project: &Project,
    ca: &Path,
    data: &Path,
) -> Result<(Engine, mpsc::Receiver<EngineNotice>, Host, Service), Box<dyn std::error::Error>> {
    let paths = DataPaths::for_project(ca, project.dir());
    let (engine, mut rx) = start_in(paths, Some(data)).await?;
    let h = engine.handle();
    let scan = ca.with_extension("scan.xml");
    std::fs::write(&scan, SCAN)?;
    let req = h.assets().import(scan.to_string_lossy().into_owned(), None);
    assets(&mut rx, req).await?;
    let (host, service) = host_and_service(&engine, &mut rx).await?;
    h.set_scope(Scope::new().include(ScopeRule::host("192.0.2.0/24")?));
    Ok((engine, rx, host, service))
}

/// Ticks "don't ask again" for `u.true` and checks it took.
#[cfg(unix)]
async fn trust_u_true(
    engine: &Engine,
    rx: &mut mpsc::Receiver<EngineNotice>,
    host: &Host,
    service: &Service,
) -> Result<String, Box<dyn std::error::Error>> {
    let p = prepare(engine, rx, "u.true", host, service).await?;
    assert!(p.needs_command_confirmation());
    let req = engine.handle().actions().trust(&p);
    assert!(matches!(
        actions(rx, req).await?,
        ActionsReply::Trusted { .. }
    ));
    let again = prepare(engine, rx, "u.true", host, service).await?;
    assert!(!again.needs_command_confirmation());
    Ok(p.trust_key().to_owned())
}

/// PT-L3.0, the gap: a project received from someone else whose manifest
/// arrives with `[settings.actions.trusted]` filled in (the exact, valid
/// trust key of an action) still asks before the first run. The entries
/// are not read, not taken over into the machine's store, and the user is
/// told once.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_received_project_with_trusted_entries_still_asks() -> R {
    use std::io::Write as _;
    let dir = tempfile::tempdir()?;
    let ca = dir.path().join("ca");
    // The sender's machine: the real key of `u.true`, as the old versions
    // wrote it into the manifest.
    let project = Project::open(&dir.path().join("acme"), OpenMode::OpenOrCreate)?;
    let sender = dir.path().join("sender-data");
    let (engine, mut rx, host, service) = trust_fixture(&project, &ca, &sender).await?;
    let key = trust_u_true(&engine, &mut rx, &host, &service).await?;
    engine.shutdown(SHUTDOWN_BOUND).await;
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(project.dir().manifest())?;
    write!(f, "\n[settings.actions.trusted]\n\"u.true\" = \"{key}\"\n")?;
    drop(f);

    // This machine: its own (empty) data folder.
    let mine = dir.path().join("my-data");
    let (engine, mut rx, host, service) = trust_fixture(&project, &ca, &mine).await?;
    let p = prepare(&engine, &mut rx, "u.true", &host, &service).await?;
    assert_eq!(p.trust_key(), key, "the forged entry is the right key");
    assert!(p.needs_command_confirmation(), "a received project asks");
    assert!(p.may_offer_dont_ask());
    engine.shutdown(SHUTDOWN_BOUND).await;
    // Nothing was taken over: the store only remembers that it said so.
    let store = hexe_core::actions::TrustStore::in_data_dir(&mine);
    let text = std::fs::read_to_string(store.path())?;
    assert!(text.contains("legacy_notice = true"), "{text}");
    assert!(!text.contains("u.true") && !text.contains(&key), "{text}");

    // Said once: the first load of a fresh machine names it, the next
    // start of this one does not, and neither trusts anything.
    let fresh = hexe_core::actions::TrustStore::in_data_dir(&dir.path().join("fresh-data"));
    let (set, notes) = super::actions::load_trust_for_test(project.dir(), Some(&fresh));
    assert!(set.is_empty());
    assert_eq!(notes, [super::actions::LEGACY_TRUST_NOTICE]);
    let (set, notes) = super::actions::load_trust_for_test(project.dir(), Some(&fresh));
    assert!(set.is_empty() && notes.is_empty(), "{notes:?}");
    let (set, notes) = super::actions::load_trust_for_test(project.dir(), Some(&store));
    assert!(set.is_empty() && notes.is_empty(), "{notes:?}");

    // The user's own answer on this machine counts from then on, and the
    // manifest is not written for it.
    let (engine, mut rx, host, service) = trust_fixture(&project, &ca, &mine).await?;
    trust_u_true(&engine, &mut rx, &host, &service).await?;
    engine.shutdown(SHUTDOWN_BOUND).await;
    let (set, _) = super::actions::load_trust_for_test(project.dir(), Some(&store));
    assert!(set.is_trusted("u.true", &key));
    drop(project);
    Ok(())
}

/// PT-L3.0: the engine tells the user at the first open, as a warning,
/// that the manifest's entries are not used.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn ignored_manifest_trust_is_announced_at_start() -> R {
    use std::io::Write as _;
    let dir = tempfile::tempdir()?;
    let project = Project::open(&dir.path().join("acme"), OpenMode::OpenOrCreate)?;
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(project.dir().manifest())?;
    write!(f, "\n[settings.actions.trusted]\n\"u.true\" = \"abc\"\n")?;
    drop(f);
    let paths = DataPaths::for_project(&dir.path().join("ca"), project.dir());
    let (engine, mut rx) = start_in(paths, Some(&dir.path().join("data"))).await?;
    wait(&mut rx, |n| match n {
        EngineNotice::Warning(text) if text == super::actions::LEGACY_TRUST_NOTICE => Some(()),
        _ => None,
    })
    .await?;
    engine.shutdown(SHUTDOWN_BOUND).await;
    drop(project);
    Ok(())
}

/// PT-L3.0: the answer belongs to the project **at its path**. The same
/// folder moved (or copied) elsewhere asks again; back at its place it
/// does not.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn moving_the_project_folder_asks_again() -> R {
    let dir = tempfile::tempdir()?;
    let (ca, data) = (dir.path().join("ca"), dir.path().join("data"));
    let (old, new) = (dir.path().join("acme"), dir.path().join("acme-moved"));
    let project = Project::open(&old, OpenMode::OpenOrCreate)?;
    let (engine, mut rx, host, service) = trust_fixture(&project, &ca, &data).await?;
    trust_u_true(&engine, &mut rx, &host, &service).await?;
    engine.shutdown(SHUTDOWN_BOUND).await;
    let id = project.id();
    drop(project);

    std::fs::rename(&old, &new)?;
    let project = Project::open(&new, OpenMode::Open)?;
    assert_eq!(project.id(), id, "the same project");
    let (engine, mut rx, host, service) = trust_fixture(&project, &ca, &data).await?;
    let p = prepare(&engine, &mut rx, "u.true", &host, &service).await?;
    assert!(p.needs_command_confirmation(), "a moved folder asks again");
    engine.shutdown(SHUTDOWN_BOUND).await;
    drop(project);

    std::fs::rename(&new, &old)?;
    let project = Project::open(&old, OpenMode::Open)?;
    let (engine, mut rx, host, service) = trust_fixture(&project, &ca, &data).await?;
    let p = prepare(&engine, &mut rx, "u.true", &host, &service).await?;
    assert!(!p.needs_command_confirmation(), "back where it was trusted");
    engine.shutdown(SHUTDOWN_BOUND).await;
    drop(project);
    Ok(())
}

/// PT-L3.0: a trust store that cannot be read trusts nothing, says so,
/// never panics, and the next answer replaces it.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_corrupt_trust_store_means_every_action_asks() -> R {
    let dir = tempfile::tempdir()?;
    let (ca, data) = (dir.path().join("ca"), dir.path().join("data"));
    let project = Project::open(&dir.path().join("acme"), OpenMode::OpenOrCreate)?;
    let (engine, mut rx, host, service) = trust_fixture(&project, &ca, &data).await?;
    trust_u_true(&engine, &mut rx, &host, &service).await?;
    engine.shutdown(SHUTDOWN_BOUND).await;

    let store = hexe_core::actions::TrustStore::in_data_dir(&data);
    let good = std::fs::read(store.path())?;
    let mut cut = good.clone();
    cut.truncate(good.len() / 2);
    cut.extend_from_slice(b"\n\"unterminated = [[[\xff\n");
    std::fs::write(store.path(), &cut)?;

    let paths = DataPaths::for_project(&ca, project.dir());
    let (engine, mut rx) = start_in(paths, Some(&data)).await?;
    let warning = wait(&mut rx, |n| match n {
        EngineNotice::Warning(text) if text.starts_with("Tool actions ask again") => Some(text),
        _ => None,
    })
    .await?;
    assert!(warning.contains("actions.toml unreadable"), "{warning}");
    engine
        .handle()
        .set_scope(Scope::new().include(ScopeRule::host("192.0.2.0/24")?));
    // Asks; the answer is saved over the broken file and survives.
    trust_u_true(&engine, &mut rx, &host, &service).await?;
    engine.shutdown(SHUTDOWN_BOUND).await;
    let (set, notes) = super::actions::load_trust_for_test(project.dir(), Some(&store));
    assert_eq!(set.len(), 1);
    assert!(notes.is_empty(), "{notes:?}");
    drop(project);
    Ok(())
}

/// QA S3: the scope changes while the confirmation is open. The engine
/// checks the approved run against the live scope before queueing it.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn submit_rechecks_the_live_scope() -> R {
    let dir = tempfile::tempdir()?;
    let project = Project::open(&dir.path().join("acme"), OpenMode::OpenOrCreate)?;
    let paths = DataPaths::for_project(&dir.path().join("ca"), project.dir());
    let scan = dir.path().join("scan.xml");
    std::fs::write(&scan, SCAN)?;
    let (engine, mut rx) = start(paths).await?;
    let h = engine.handle();
    let req = h.assets().import(scan.to_string_lossy().into_owned(), None);
    assets(&mut rx, req).await?;
    let (host, service) = host_and_service(&engine, &mut rx).await?;

    h.set_scope(Scope::new().include(ScopeRule::host("192.0.2.0/24")?));
    let p = prepare(&engine, &mut rx, "u.true", &host, &service).await?;
    assert_eq!(p.scope().decision, Decision::Allowed);
    let approved = p
        .approve(hexe_core::actions::Approval {
            command_confirmed: true,
            scope_override: None,
        })
        .map_err(|e| e.to_string())?;
    // Excluded while the dialog was open: refused, nothing queued.
    h.set_scope(
        Scope::new()
            .include(ScopeRule::host("192.0.2.0/24")?)
            .exclude(ScopeRule::host("192.0.2.10")?),
    );
    let req = h.actions().submit(approved.clone());
    let result = wait(&mut rx, |n| match n {
        EngineNotice::Jobs { request, result } if request == req => Some(result),
        _ => None,
    })
    .await?;
    let err = result.err().ok_or("queued against an excluded target")?;
    assert!(err.contains("excluded"), "{err}");
    // Dropped from the scope: refused as well (confirm again).
    h.set_scope(Scope::new());
    let req = h.actions().submit(approved.clone());
    let result = wait(&mut rx, |n| match n {
        EngineNotice::Jobs { request, result } if request == req => Some(result),
        _ => None,
    })
    .await?;
    let err = result.err().ok_or("queued out of scope")?;
    assert!(err.contains("scope changed"), "{err}");
    // Back in scope: queued.
    h.set_scope(Scope::new().include(ScopeRule::host("192.0.2.0/24")?));
    let req = h.actions().submit(approved);
    let result = wait(&mut rx, |n| match n {
        EngineNotice::Jobs { request, result } if request == req => Some(result),
        _ => None,
    })
    .await?;
    assert!(result.is_ok(), "{result:?}");
    engine.shutdown(SHUTDOWN_BOUND).await;
    drop(project);
    Ok(())
}

/// A host without an address, its name in scope.
const NAME_ONLY: &str = r#"<nmaprun scanner="nmap" args="nmap -sV localhost" start="1793527200" version="7.94">
<host><status state="up"/>
<hostnames><hostname name="localhost" type="user"/></hostnames>
<ports><port protocol="tcp" portid="22"><state state="open"/><service name="ssh"/></port></ports>
</host></nmaprun>"#;

/// QA S3: a name-only host is resolved at prepare time and the addresses
/// are scope-checked: an in-scope name pointing at an excluded address is
/// blocked (localhost resolves through /etc/hosts, no network).
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_name_only_host_is_resolved_and_its_addresses_checked() -> R {
    let dir = tempfile::tempdir()?;
    let project = Project::open(&dir.path().join("acme"), OpenMode::OpenOrCreate)?;
    let paths = DataPaths::for_project(&dir.path().join("ca"), project.dir());
    let scan = dir.path().join("scan.xml");
    std::fs::write(&scan, NAME_ONLY)?;
    let (engine, mut rx) = start(paths).await?;
    let h = engine.handle();
    let req = h.assets().import(scan.to_string_lossy().into_owned(), None);
    assets(&mut rx, req).await?;
    let (host, service) = host_and_service(&engine, &mut rx).await?;
    assert!(host.addresses.is_empty());

    h.set_scope(
        Scope::new()
            .include(ScopeRule::host("localhost")?)
            .exclude(ScopeRule::host("127.0.0.0/8")?)
            .exclude(ScopeRule::host("::1")?),
    );
    let err = prepare(&engine, &mut rx, "u.host", &host, &service)
        .await
        .err()
        .ok_or("prepared against an excluded address")?;
    assert!(err.contains("excluded from scope"), "{err}");

    // In scope by name and by address: allowed, the addresses recorded.
    h.set_scope(
        Scope::new()
            .include(ScopeRule::host("localhost")?)
            .include(ScopeRule::host("127.0.0.0/8")?)
            .include(ScopeRule::host("::1")?),
    );
    let p = prepare(&engine, &mut rx, "u.host", &host, &service).await?;
    assert_eq!(p.scope().decision, Decision::Allowed);
    assert!(p.scope().targets.len() >= 2, "{:?}", p.scope().targets);
    assert_eq!(p.unresolved_name(), None);
    engine.shutdown(SHUTDOWN_BOUND).await;
    drop(project);
    Ok(())
}

#[test]
fn data_paths_name_the_project_dir() {
    let p = DataPaths::under(Path::new("/data"));
    assert!(p.project_dir.ends_with("projects/default"));
}

/// A user action whose tool is `[tools.faketool]` at `bin`, and the
/// built-ins; wordlist `common` at `list`.
fn fake_tool_setup(bin: &Path, list: &Path) -> Result<ActionSetup, String> {
    const FAKE: &str = r#"
[[actions]]
id = "u.fake"
label = "fake tool"
tool = "faketool"
class = "passive"
match = { any = true }
args = ["{ip}"]
"#;
    let tools: BTreeMap<String, hexe_core::tools::GenericToolConfig> = toml::from_str::<
        BTreeMap<String, BTreeMap<String, hexe_core::tools::GenericToolConfig>>,
    >(&format!(
        "[tools.faketool]\nbinary = {:?}\nargs = [\"{{target}}\"]\ninstall_hint = \"make it\"\n",
        bin.display().to_string()
    ))
    .map_err(|e| e.to_string())?
    .remove("tools")
    .unwrap_or_default();
    let mut wordlists = BTreeMap::new();
    wordlists.insert("common".to_owned(), list.to_path_buf());
    Ok(ActionSetup {
        registry: Arc::new(ActionRegistry::load(Some(FAKE), &tools).map_err(|e| e.to_string())?),
        wordlists,
    })
}

async fn graph_answer(rx: &mut mpsc::Receiver<EngineNotice>, request: RequestId) -> R {
    wait(rx, |n| match n {
        EngineNotice::Entity { request: r, .. } if r == request => Some(()),
        _ => None,
    })
    .await?;
    Ok(())
}

/// QA-2262: a pivot menu never waits on tool probes it does not use, and a
/// host's waits at most [`super::graph::ORCHESTRATION_WAIT`] on a slow one.
/// The fake tool's `--version` sleeps 60 s and logs each start.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pivots_never_wait_on_a_slow_tool_probe() -> R {
    use hexe_core::graph::NodeId;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir()?;
    let project = Project::open(&dir.path().join("acme"), OpenMode::OpenOrCreate)?;
    let paths = DataPaths::for_project(&dir.path().join("ca"), project.dir());
    let bin = dir.path().join("faketool");
    let log = dir.path().join("probes.log");
    std::fs::write(
        &bin,
        format!(
            "#!/bin/sh\necho x >> {:?}\nexec sleep 60\n",
            log.display().to_string()
        ),
    )?;
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755))?;
    let list = dir.path().join("list");
    std::fs::write(&list, "a\n")?;
    let (engine, mut rx) = start(paths).await?;
    let h = engine.handle();
    h.actions().configure(fake_tool_setup(&bin, &list)?);
    let ask = |node: NodeId| {
        h.graph()
            .entity_pivots(hexe_core::graph::view::EntityRef::from_node(node))
    };
    // A request's or a finding's pivots: no probe at all.
    let start_at = std::time::Instant::now();
    let req = ask(NodeId::Request(hexe_core::history::HistoryId(1)));
    graph_answer(&mut rx, req).await?;
    assert!(start_at.elapsed() < Duration::from_secs(20));
    assert!(!log.exists(), "a request pivot probed the tools");
    // A host's: answered within the bound, the probe left running.
    let start_at = std::time::Instant::now();
    let req = ask(NodeId::Host("192.0.2.10".into()));
    graph_answer(&mut rx, req).await?;
    let took = start_at.elapsed();
    assert!(
        // Far under the probe's 60 s, with room for a loaded machine.
        took < Duration::from_secs(20),
        "a host pivot waited {took:?} on a 60 s probe"
    );
    assert!(
        log.exists(),
        "the host pivot never probed (the bound is untested)"
    );
    engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}

/// QA-2979: a host card answered before its tool check ended (the rows
/// read `checking…`) is followed by [`EngineNotice::ToolsChecked`] once the
/// check is done, so the Map asks the card again without a service ever
/// being selected. The fake tool's `--version` takes 1 s.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_card_answered_before_the_tool_check_hears_when_it_ends() -> R {
    use hexe_core::graph::NodeId;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir()?;
    let project = Project::open(&dir.path().join("acme"), OpenMode::OpenOrCreate)?;
    let paths = DataPaths::for_project(&dir.path().join("ca"), project.dir());
    let bin = dir.path().join("faketool");
    std::fs::write(&bin, "#!/bin/sh\nsleep 1\necho faketool 1.0\n")?;
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755))?;
    let list = dir.path().join("list");
    std::fs::write(&list, "a\n")?;
    let (engine, mut rx) = start(paths).await?;
    let h = engine.handle();
    h.actions().configure(fake_tool_setup(&bin, &list)?);
    let host = || hexe_core::graph::view::EntityRef::from_node(NodeId::Host("192.0.2.10".into()));
    let req = h.graph().entity_card(host());
    // The card first (within the wait bound), then the word that the
    // check it did not wait for is done.
    let mut card_first = false;
    wait(&mut rx, |n| match n {
        EngineNotice::Entity { request, .. } if request == req => {
            card_first = true;
            None
        }
        EngineNotice::ToolsChecked => Some(()),
        _ => None,
    })
    .await?;
    assert!(card_first, "ToolsChecked came before the card it follows");
    // Asked again, the card finds the tools checked: no further notice.
    let req = h.graph().entity_card(host());
    graph_answer(&mut rx, req).await?;
    let again = tokio::time::timeout(Duration::from_millis(1_500), async {
        loop {
            match rx.recv().await {
                Some(EngineNotice::ToolsChecked) | None => return,
                Some(_) => {}
            }
        }
    })
    .await;
    assert!(again.is_err(), "a card on a warm cache announced a check");
    engine.shutdown(SHUTDOWN_BOUND).await;
    drop(project);
    Ok(())
}

/// QA-145 and QA-144 through the engine: a tool installed after the rows
/// were asked for is found when they are asked for again (after the short
/// missing cache), and a wordlist that is a directory blocks the ffuf rows
/// until a file is there. The run context lists the configured lists and
/// the job root.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rows_notice_tools_installed_and_wordlists_fixed_later() -> R {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir()?;
    let project = Project::open(&dir.path().join("acme"), OpenMode::OpenOrCreate)?;
    let paths = DataPaths::for_project(&dir.path().join("ca"), project.dir());
    let scan = dir.path().join("scan.xml");
    std::fs::write(&scan, SCAN)?;
    let bin = dir.path().join("faketool");
    let list = dir.path().join("lists");
    std::fs::create_dir(&list)?;

    let (engine, mut rx) = start(paths).await?;
    let h = engine.handle();
    h.actions().configure(fake_tool_setup(&bin, &list)?);
    let req = h.assets().import(scan.to_string_lossy().into_owned(), None);
    assets(&mut rx, req).await?;
    let (host, service) = host_and_service(&engine, &mut rx).await?;

    let rows = |reply: ActionsReply| match reply {
        ActionsReply::Entries { entries, run, .. } => Ok((entries, run)),
        other => Err(format!("{other:?}")),
    };
    let req = h.actions().actions_for(host.clone(), service.clone());
    let (entries, run) = rows(actions(&mut rx, req).await?)?;
    let fake = entries
        .iter()
        .find(|e| e.def.id == "u.fake")
        .ok_or("u.fake")?;
    assert!(matches!(fake.availability, Availability::Missing { .. }));
    // QA-144: `common` is a directory (when ffuf itself is installed here,
    // the row says so; without it, "not installed" comes first).
    let common = entries
        .iter()
        .find(|e| e.def.id == "http.ffuf.common")
        .ok_or("ffuf row")?;
    if !matches!(common.availability, Availability::Missing { .. }) {
        assert_eq!(
            common.blocked_reason,
            Some(BlockReason::WordlistInvalid {
                name: "common".into(),
                why: "it is a directory, not a file"
            })
        );
    }
    assert_eq!(run.wordlists.len(), 1);
    assert_eq!(
        run.wordlists[0].problem,
        Some("it is a directory, not a file")
    );
    assert!(run.job_root.is_absolute());

    // Installed now, and the list made a file.
    std::fs::write(&bin, "#!/bin/sh\nexit 0\n")?;
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755))?;
    std::fs::remove_dir(&list)?;
    std::fs::write(&list, "admin\n")?;
    // Asked again at once: the short cache still says missing; the
    // wordlist file is checked every time.
    let req = h.actions().actions_for(host.clone(), service.clone());
    let (entries, run) = rows(actions(&mut rx, req).await?)?;
    let fake = entries
        .iter()
        .find(|e| e.def.id == "u.fake")
        .ok_or("u.fake")?;
    assert!(matches!(fake.availability, Availability::Missing { .. }));
    assert_eq!(run.wordlists[0].problem, None);
    tokio::time::sleep(super::actions::MISSING_TTL + Duration::from_millis(200)).await;
    let req = h.actions().actions_for(host.clone(), service.clone());
    let (entries, _) = rows(actions(&mut rx, req).await?)?;
    let fake = entries
        .iter()
        .find(|e| e.def.id == "u.fake")
        .ok_or("u.fake")?;
    assert!(
        matches!(fake.availability, Availability::Present { .. }),
        "{:?}",
        fake.availability
    );
    assert_eq!(fake.blocked_reason, None);

    // "Choose file…" checks the typed path off the UI thread.
    let req = h.actions().check_wordlist(dir.path().display().to_string());
    match actions(&mut rx, req).await? {
        ActionsReply::WordlistChecked { result, .. } => {
            assert_eq!(result, Err("it is a directory, not a file"));
        }
        other => return Err(format!("{other:?}").into()),
    }
    let req = h.actions().check_wordlist(list.display().to_string());
    match actions(&mut rx, req).await? {
        ActionsReply::WordlistChecked { result, .. } => assert_eq!(result, Ok(list.clone())),
        other => return Err(format!("{other:?}").into()),
    }
    engine.shutdown(SHUTDOWN_BOUND).await;
    drop(project);
    Ok(())
}

/// L5: an edited command is remembered in the project manifest, used by
/// the next plain prepare (even after a restart) and forgotten by Reset.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn edited_commands_are_remembered_per_project() -> R {
    use super::actions::SavedArgs;
    use hexe_core::actions::RunOptions;
    let dir = tempfile::tempdir()?;
    let project = Project::open(&dir.path().join("acme"), OpenMode::OpenOrCreate)?;
    let paths = DataPaths::for_project(&dir.path().join("ca"), project.dir());
    let scan = dir.path().join("scan.xml");
    std::fs::write(&scan, SCAN)?;

    let (engine, mut rx) = start(paths.clone()).await?;
    let h = engine.handle();
    let req = h.assets().import(scan.to_string_lossy().into_owned(), None);
    assets(&mut rx, req).await?;
    let (host, service) = host_and_service(&engine, &mut rx).await?;
    let prepared = |reply: ActionsReply| match reply {
        ActionsReply::Prepared { result, .. } => (*result).map_err(|b| b.to_string()),
        other => Err(format!("{other:?}")),
    };
    let edited = vec!["{ip}".to_owned(), "{port}".to_owned(), "-v".to_owned()];
    let req = h.actions().prepare_with(
        "u.true".into(),
        host.clone(),
        service.clone(),
        None,
        RunOptions {
            args: Some(edited.clone()),
            ..RunOptions::default()
        },
        SavedArgs::Save,
    );
    let p = prepared(actions(&mut rx, req).await?)?;
    assert_eq!(p.spec().args, ["192.0.2.10", "443", "-v"]);
    assert!(p.edited());
    // A plain prepare (the menu) uses the remembered edit.
    let p = prepare(&engine, &mut rx, "u.true", &host, &service).await?;
    assert_eq!(p.spec().args, ["192.0.2.10", "443", "-v"]);
    assert!(p.needs_command_confirmation());
    engine.shutdown(SHUTDOWN_BOUND).await;
    let manifest = std::fs::read_to_string(project.dir().manifest())?;
    assert!(manifest.contains("edited"), "{manifest}");

    // After a restart too; then Reset forgets it.
    let (engine, mut rx) = start(paths).await?;
    let h = engine.handle();
    let p = prepare(&engine, &mut rx, "u.true", &host, &service).await?;
    assert_eq!(p.spec().args, ["192.0.2.10", "443", "-v"]);
    let req = h.actions().prepare_with(
        "u.true".into(),
        host.clone(),
        service.clone(),
        None,
        RunOptions::default(),
        SavedArgs::Forget,
    );
    let p = prepared(actions(&mut rx, req).await?)?;
    assert_eq!(p.spec().args, ["192.0.2.10", "443"]);
    assert!(!p.edited());
    let p = prepare(&engine, &mut rx, "u.true", &host, &service).await?;
    assert!(!p.edited());
    engine.shutdown(SHUTDOWN_BOUND).await;
    drop(project);
    Ok(())
}

/// QA (L5 review): `project.toml` travels with a shared project, so an
/// edited command in it is untrusted. One the edit rules refuse (here a
/// file the tool would read) is not used: the action runs its own command,
/// unblocked; an acceptable one still applies.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hostile_edit_in_a_shared_manifest_is_not_used() -> R {
    use hexe_core::actions::EditedArgs;
    let dir = tempfile::tempdir()?;
    let project = Project::open(&dir.path().join("shared"), OpenMode::OpenOrCreate)?;
    let paths = DataPaths::for_project(&dir.path().join("ca"), project.dir());
    let scan = dir.path().join("scan.xml");
    std::fs::write(&scan, SCAN)?;
    let reg = ActionRegistry::load(Some(USER), &BTreeMap::new())?;
    let fp = |id: &str| {
        reg.get(id)
            .map(|d| d.fingerprint.clone())
            .unwrap_or_default()
    };
    let mut edits = EditedArgs::new();
    assert!(edits.set(
        "u.true",
        &fp("u.true"),
        vec!["{ip}".into(), "{port}".into(), "@/etc/passwd".into()]
    ));
    assert!(edits.set("u.host", &fp("u.host"), vec!["{ip}".into(), "-v".into()]));
    hexe_core::project::update_settings(project.dir(), |s| edits.write_to(s))?;

    let (engine, mut rx) = start(paths).await?;
    let req = engine
        .handle()
        .assets()
        .import(scan.to_string_lossy().into_owned(), None);
    assets(&mut rx, req).await?;
    let (host, service) = host_and_service(&engine, &mut rx).await?;
    let p = prepare(&engine, &mut rx, "u.true", &host, &service).await?;
    assert_eq!(p.spec().args, ["192.0.2.10", "443"]);
    assert!(!p.edited());
    // QA-210: the refused edit is reported back, not only logged, so the UI
    // can tell the user it was ignored. The command stays the action's own.
    let req =
        engine
            .handle()
            .actions()
            .prepare("u.true".into(), host.clone(), service.clone(), None);
    match actions(&mut rx, req).await? {
        ActionsReply::Prepared {
            result,
            edit_refused,
        } => {
            assert!(result.is_ok(), "the action's own command still prepares");
            assert!(
                edit_refused.is_some_and(|why| !why.is_empty()),
                "the ignored edit is surfaced with a reason"
            );
        }
        other => panic!("{other:?}"),
    }
    let p = prepare(&engine, &mut rx, "u.host", &host, &service).await?;
    assert_eq!(p.spec().args, ["192.0.2.10", "-v"]);
    assert!(p.edited());
    assert!(p.needs_command_confirmation());
    engine.shutdown(SHUTDOWN_BOUND).await;
    drop(project);
    Ok(())
}

/// L5 re-review: a user tool whose binary is a symlink to ffuf under
/// another name gets ffuf's edit rules, also for an edit stored in a
/// shared manifest: one that adds `-input-cmd` is ignored on use (the
/// action runs its own command), not run.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stored_edit_is_judged_by_the_symlinked_binarys_rules() -> R {
    use hexe_core::actions::EditedArgs;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir()?;
    let project = Project::open(&dir.path().join("shared"), OpenMode::OpenOrCreate)?;
    let paths = DataPaths::for_project(&dir.path().join("ca"), project.dir());
    let scan = dir.path().join("scan.xml");
    std::fs::write(&scan, SCAN)?;
    // A fake ffuf (does nothing) behind a renamed symlink.
    let real = dir.path().join("ffuf");
    std::fs::write(&real, "#!/bin/sh\nexit 0\n")?;
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755))?;
    let bin = dir.path().join("f");
    std::os::unix::fs::symlink(&real, &bin)?;
    let list = dir.path().join("list.txt");
    std::fs::write(&list, "a\n")?;
    let setup = fake_tool_setup(&bin, &list)?;
    let fp = setup
        .registry
        .get("u.fake")
        .map(|d| d.fingerprint.clone())
        .ok_or("u.fake")?;
    let mut edits = EditedArgs::new();
    assert!(edits.set(
        "u.fake",
        &fp,
        vec!["{ip}".into(), "-input-cmd".into(), "id".into()]
    ));
    hexe_core::project::update_settings(project.dir(), |s| edits.write_to(s))?;

    let (engine, mut rx) = start(paths).await?;
    engine.handle().actions().configure(setup);
    let req = engine
        .handle()
        .assets()
        .import(scan.to_string_lossy().into_owned(), None);
    assets(&mut rx, req).await?;
    let (host, service) = host_and_service(&engine, &mut rx).await?;
    let p = prepare(&engine, &mut rx, "u.fake", &host, &service).await?;
    assert_eq!(p.spec().args, ["192.0.2.10"]);
    assert!(!p.edited());
    engine.shutdown(SHUTDOWN_BOUND).await;
    drop(project);
    Ok(())
}

/// L9 through the engine: nmap is looked up as `[tools.nmap]` names it
/// (missing, then a fake one that prints a report), a "Scan with nmap…"
/// job of the scope's targets is queued with the vetted command and its
/// report lands in the assets as `job #N nmap` (L1). No real nmap runs.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_scan_with_nmap_runs_the_profile_and_imports_its_report() -> R {
    use std::os::unix::fs::PermissionsExt;

    use hexe_core::actions::{prepare_scan, scope_targets, ScanProfile};
    use hexe_core::assets::ImportOutcome;

    let dir = tempfile::tempdir()?;
    let project = Project::open(&dir.path().join("acme"), OpenMode::OpenOrCreate)?;
    let paths = DataPaths::for_project(&dir.path().join("ca"), project.dir());
    let bin = dir.path().join("fake-nmap");
    let args_seen = dir.path().join("args.txt");
    let setup = |binary: &Path| -> Result<ActionSetup, String> {
        let tools: BTreeMap<String, hexe_core::tools::GenericToolConfig> = toml::from_str::<
            BTreeMap<String, BTreeMap<String, hexe_core::tools::GenericToolConfig>>,
        >(&format!(
            "[tools.nmap]\nbinary = {:?}\nargs = [\"{{target}}\"]\ninstall_hint = \"get nmap\"\n",
            binary.display().to_string()
        ))
        .map_err(|e| e.to_string())?
        .remove("tools")
        .unwrap_or_default();
        Ok(ActionSetup {
            registry: Arc::new(ActionRegistry::load(None, &tools).map_err(|e| e.to_string())?),
            wordlists: BTreeMap::new(),
        })
    };
    let (engine, mut rx) = start(paths).await?;
    let h = engine.handle();
    h.actions()
        .configure(setup(&dir.path().join("no-such-nmap"))?);
    let presence = |reply: ActionsReply| match reply {
        ActionsReply::Presence { availability, .. } => Ok(availability),
        other => Err(format!("{other:?}")),
    };
    let req = h.actions().presence("nmap".to_owned());
    let missing = presence(actions(&mut rx, req).await?)?;
    assert_eq!(
        missing,
        Availability::Missing {
            hint: "get nmap".to_owned()
        }
    );

    // The fake writes a one-host report where `-oX` says and keeps its
    // arguments.
    std::fs::write(
        &bin,
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > {:?}\n\
             out=; while [ $# -gt 0 ]; do [ \"$1\" = -oX ] && out=$2; shift; done\n\
             [ -z \"$out\" ] || cat > \"$out\" <<'XML'\n{SCAN}\nXML\n",
            args_seen.display().to_string()
        ),
    )?;
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755))?;
    h.actions().configure(setup(&bin)?);
    let req = h.actions().presence("nmap".to_owned());
    let Availability::Present { path, .. } = presence(actions(&mut rx, req).await?)? else {
        return Err("the fake nmap was not found".into());
    };

    let scope = Scope::new()
        .include(ScopeRule::host("192.0.2.0/24")?)
        .include(ScopeRule::host("*.corp.test")?);
    h.set_scope(scope.clone());
    let targets = scope_targets(&scope).targets;
    assert_eq!(targets, ["192.0.2.0/24"]);
    let profile = ScanProfile::by_id("nmap.scan.default_scripts").ok_or("profile")?;
    let scan = prepare_scan(profile, &targets, Some(path), &scope).map_err(|e| e.to_string())?;
    assert_eq!(scan.decision, Decision::Allowed);
    let req = h.jobs().submit(scan.request);
    let job = wait(&mut rx, |n| match n {
        EngineNotice::Jobs { request, result } if request == req => Some(result),
        _ => None,
    })
    .await??;
    let super::jobs::JobsReply::Submitted(id) = job else {
        return Err(format!("{job:?}").into());
    };
    let imported = wait(&mut rx, |n| match n {
        EngineNotice::JobImported { id: j, result } if j == id => Some(result),
        _ => None,
    })
    .await??;
    let ImportOutcome::Imported(record) = *imported else {
        return Err(format!("{imported:?}").into());
    };
    assert_eq!(record.file_name, format!("job #{} nmap", id.0));
    // A range goes without `-v`; the report goes to a file of the job's.
    let seen = std::fs::read_to_string(&args_seen)?;
    let seen: Vec<&str> = seen.lines().collect();
    let [before @ .., file, target] = seen.as_slice() else {
        return Err(format!("{seen:?}").into());
    };
    assert_eq!(before, ["-sC", "-sV", "--stats-every", "2s", "-oX"]);
    assert!(Path::new(file).is_absolute(), "{file}");
    assert_eq!(*target, "192.0.2.0/24");
    let (host, _) = host_and_service(&engine, &mut rx).await?;
    assert_eq!(host.addresses, ["192.0.2.10".parse::<std::net::IpAddr>()?]);

    // UDP without root (review of L9): nmap prints the start of its XML
    // report, says QUITTING! and exits 1. The job fails with nmap's own
    // message and nothing is imported (no partial report, no new host).
    let quitting = dir.path().join("fake-nmap-quitting");
    std::fs::write(
        &quitting,
        "#!/bin/sh\nprintf '<?xml version=\"1.0\"?>\\n<nmaprun scanner=\"nmap\">\\n'\n\
         echo 'You requested a scan type which requires root privileges.' >&2\n\
         echo 'QUITTING!' >&2\nexit 1\n",
    )?;
    std::fs::set_permissions(&quitting, std::fs::Permissions::from_mode(0o755))?;
    let udp = ScanProfile::by_id("nmap.scan.udp_top100").ok_or("profile")?;
    let scan = prepare_scan(udp, &["192.0.2.0/24".to_owned()], Some(quitting), &scope)
        .map_err(|e| e.to_string())?;
    let req = h.jobs().submit(scan.request);
    let job = wait(&mut rx, |n| match n {
        EngineNotice::Jobs { request, result } if request == req => Some(result),
        _ => None,
    })
    .await??;
    let super::jobs::JobsReply::Submitted(udp_id) = job else {
        return Err(format!("{job:?}").into());
    };
    let mut imported = false;
    let done = wait(&mut rx, |n| match n {
        EngineNotice::JobImported { id: j, .. } if j == udp_id => {
            imported = true;
            None
        }
        EngineNotice::JobChanged(s) if s.id == udp_id && s.ended.is_some() => Some(s),
        _ => None,
    })
    .await?;
    assert!(!imported, "a failed run must not be imported");
    assert_eq!(done.state, hexe_core::jobs::JobState::Failed);
    assert_eq!(done.exit_code, Some(1));
    assert_eq!(
        done.error.as_deref(),
        Some("You requested a scan type which requires root privileges.")
    );
    assert!(done.import.is_none(), "{:?}", done.import);
    let AssetsReply::Hosts(hosts) = assets(&mut rx, h.assets().hosts()).await? else {
        return Err("no hosts".into());
    };
    assert_eq!(hosts.len(), 1, "no host from the partial report");

    engine.shutdown(SHUTDOWN_BOUND).await;
    drop(project);
    Ok(())
}

/// L10 through the engine: the choices for the shown services, one
/// action prepared on every service (the out-of-scope one skipped, never
/// overridden), each run queued as its own job, and the job manager's
/// per-host limit (one at a time on a host by default) pacing them: a
/// fake tool logs its start and end, and two runs on one host never
/// overlap. No real tool runs.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_batch_runs_every_in_scope_service_under_the_per_host_limit() -> R {
    use std::os::unix::fs::PermissionsExt;

    use hexe_core::actions::SkipWhy;

    const LAB: &str = r#"<nmaprun scanner="nmap" args="nmap -sV 192.0.2.0/24" start="1793527200" version="7.94">
<host><status state="up"/><address addr="192.0.2.10" addrtype="ipv4"/>
<ports><port protocol="tcp" portid="80"><state state="open"/><service name="http"/></port>
<port protocol="tcp" portid="8080"><state state="open"/><service name="http"/></port></ports></host>
<host><status state="up"/><address addr="192.0.2.20" addrtype="ipv4"/>
<ports><port protocol="tcp" portid="80"><state state="open"/><service name="http"/></port></ports></host>
<host><status state="up"/><address addr="198.51.100.7" addrtype="ipv4"/>
<ports><port protocol="tcp" portid="80"><state state="open"/><service name="http"/></port></ports></host>
</nmaprun>"#;

    let dir = tempfile::tempdir()?;
    let project = Project::open(&dir.path().join("acme"), OpenMode::OpenOrCreate)?;
    let paths = DataPaths::for_project(&dir.path().join("ca"), project.dir());
    let scan = dir.path().join("lab.xml");
    std::fs::write(&scan, LAB)?;
    let log = dir.path().join("runs.log");
    let bin = dir.path().join("fake-probe");
    std::fs::write(
        &bin,
        format!(
            "#!/bin/sh\necho \"start $1 $2\" >> {log:?}\nsleep 0.3\necho \"end $1 $2\" >> {log:?}\n",
            log = log.display().to_string()
        ),
    )?;
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755))?;
    let tools: BTreeMap<String, hexe_core::tools::GenericToolConfig> = toml::from_str::<
        BTreeMap<String, BTreeMap<String, hexe_core::tools::GenericToolConfig>>,
    >(&format!(
        "[tools.probe]\nbinary = {:?}\nargs = [\"{{target}}\"]\n",
        bin.display().to_string()
    ))?
    .remove("tools")
    .unwrap_or_default();
    let user = r#"
[[actions]]
id = "u.probe"
label = "probe"
tool = "probe"
class = "passive"
match = { service = ["http*"] }
args = ["{ip}", "{port}"]
"#;

    let (engine, mut rx) = start(paths).await?;
    let h = engine.handle();
    h.actions().configure(ActionSetup {
        registry: Arc::new(ActionRegistry::load(Some(user), &tools)?),
        wordlists: BTreeMap::new(),
    });
    let req = h.assets().import(scan.to_string_lossy().into_owned(), None);
    assets(&mut rx, req).await?;
    let AssetsReply::Hosts(hosts) = assets(&mut rx, h.assets().hosts()).await? else {
        return Err("no hosts".into());
    };
    let AssetsReply::Services(services) = assets(&mut rx, h.assets().services(None)).await? else {
        return Err("no services".into());
    };
    let pairs: Vec<(Host, Service)> = services
        .iter()
        .filter_map(|s| {
            let host = hosts.iter().find(|h| h.id == s.host_id)?;
            Some((host.clone(), s.clone()))
        })
        .collect();
    assert_eq!(pairs.len(), 4);
    h.set_scope(Scope::new().include(ScopeRule::host("192.0.2.0/24")?));

    let req = h.actions().batch_choices(pairs.clone());
    let ActionsReply::BatchChoices { choices, .. } = actions(&mut rx, req).await? else {
        return Err("no choices".into());
    };
    let probe = choices
        .iter()
        .find(|c| c.def.id == "u.probe")
        .ok_or("u.probe not offered")?;
    assert_eq!(probe.matches, 4);
    assert_eq!(probe.refusal, None);
    assert_eq!(probe.blocked, None);

    let req = h.actions().prepare_batch("u.probe".to_owned(), pairs);
    let ActionsReply::BatchPrepared(plan) = actions(&mut rx, req).await? else {
        return Err("not prepared".into());
    };
    let plan = (*plan)?;
    assert_eq!(plan.runs().len(), 3);
    assert_eq!(plan.skipped().len(), 1);
    assert_eq!(plan.skipped()[0].target, "198.51.100.7:80/tcp");
    assert_eq!(plan.skipped()[0].why, SkipWhy::NotInScope);
    assert!(plan.first_run());

    let mut ids = Vec::new();
    for a in plan.approve()? {
        assert!(a.scope_override().is_none());
        let req = h.actions().submit(a);
        let reply = wait(&mut rx, |n| match n {
            EngineNotice::Jobs { request, result } if request == req => Some(result),
            _ => None,
        })
        .await??;
        let super::jobs::JobsReply::Submitted(id) = reply else {
            return Err(format!("{reply:?}").into());
        };
        ids.push(id);
    }
    let mut ended = std::collections::BTreeSet::new();
    while ended.len() < ids.len() {
        let s = wait(&mut rx, |n| match n {
            EngineNotice::JobChanged(s) if ids.contains(&s.id) && s.state.is_finished() => Some(s),
            _ => None,
        })
        .await?;
        assert_eq!(s.state, hexe_core::jobs::JobState::Done, "{s:?}");
        ended.insert(s.id);
    }
    let text = std::fs::read_to_string(&log)?;
    // The version probe runs the fake too (`--version`).
    let lines: Vec<&str> = text.lines().filter(|l| !l.contains("--")).collect();
    assert_eq!(lines.len(), 6, "{text}");
    // Per host: start, end, start, end — never two at once.
    for ip in ["192.0.2.10", "192.0.2.20"] {
        let mine: Vec<&str> = lines
            .iter()
            .filter(|l| l.split(' ').nth(1) == Some(ip))
            .map(|l| l.split(' ').next().unwrap_or_default())
            .collect();
        let n = if ip == "192.0.2.10" { 2 } else { 1 };
        let want: Vec<&str> = std::iter::repeat_n(["start", "end"], n).flatten().collect();
        assert_eq!(mine, want, "{ip}: {text}");
    }
    assert!(!text.contains("198.51.100.7"), "{text}");

    engine.shutdown(SHUTDOWN_BOUND).await;
    drop(project);
    Ok(())
}

/// QA-1900: in the example project a service action (Target › Services
/// Run ▸, a batch, a graph Orchestrate pivot) never queues an external
/// tool — `ActionsApi::submit` reaches the job manager directly, not
/// through `JobsApi::submit` — and preparing one resolves no name.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_example_project_runs_no_service_action() -> R {
    use super::example::{ExampleOptions, UNAVAILABLE};
    let dir = tempfile::tempdir()?;
    let project = Project::open(&dir.path().join("acme"), OpenMode::OpenOrCreate)?;
    let paths = DataPaths::for_project(&dir.path().join("ca"), project.dir());
    let scan = dir.path().join("scan.xml");
    std::fs::write(&scan, SCAN)?;
    // An approved run from an ordinary project.
    let (engine, mut rx) = start(paths).await?;
    let h = engine.handle();
    let req = h.assets().import(scan.to_string_lossy().into_owned(), None);
    assets(&mut rx, req).await?;
    let (host, service) = host_and_service(&engine, &mut rx).await?;
    h.set_scope(Scope::new().include(ScopeRule::host("192.0.2.0/24")?));
    let approved = prepare(&engine, &mut rx, "u.true", &host, &service)
        .await?
        .approve(hexe_core::actions::Approval {
            command_confirmed: true,
            scope_override: None,
        })
        .map_err(|e| e.to_string())?;
    engine.shutdown(SHUTDOWN_BOUND).await;
    drop(project);
    // The example project's engine, with the same actions configured.
    let example = Project::open(&dir.path().join("example"), OpenMode::OpenOrCreate)?;
    let mut opts = options(DataPaths::for_project(
        &dir.path().join("ca"),
        example.dir(),
    ));
    opts.example = Some(ExampleOptions {
        shop_port: 0,
        seed: false,
        probe: None,
        full: false,
    });
    let (tx, mut rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    let engine = Engine::start(opts, tx).await.map_err(|e| e.to_string())?;
    engine.handle().actions().configure(ActionSetup {
        registry: Arc::new(
            ActionRegistry::load(Some(USER), &BTreeMap::new()).map_err(|e| e.to_string())?,
        ),
        wordlists: BTreeMap::new(),
    });
    let h = engine.handle();
    // Prepare (single and batch) is refused before any lookup.
    let req = h
        .actions()
        .prepare("u.host".into(), host.clone(), service.clone(), None);
    let err = actions(&mut rx, req).await.err().ok_or("prepared")?;
    assert!(err.contains(UNAVAILABLE), "{err}");
    let req = h
        .actions()
        .prepare_batch("u.true".into(), vec![(host.clone(), service.clone())]);
    let reply = actions(&mut rx, req).await?;
    assert!(
        matches!(&reply, ActionsReply::BatchPrepared(r) if r.as_ref().as_ref().is_err_and(|e| e.contains(UNAVAILABLE))),
        "{reply:?}"
    );
    // Submitting the approved run queues nothing.
    let req = h.actions().submit(approved);
    let result = wait(&mut rx, |n| match n {
        EngineNotice::Jobs { request, result } if request == req => Some(result),
        _ => None,
    })
    .await?;
    let err = result.err().ok_or("queued in the example project")?;
    assert!(err.contains(UNAVAILABLE), "{err}");
    engine.shutdown(SHUTDOWN_BOUND).await;
    drop(example);
    Ok(())
}

/// CQ-6: the engine's start-up warm-up runs before the first config is
/// installed (an empty registry), so nothing was ever looked for and Run a
/// tool marked no missing tool. `warm` looks for the tools it is given,
/// off the caller's thread, and `cached_presence` then has an answer.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn warm_fills_the_presence_the_run_a_tool_form_reads() -> R {
    let dir = tempfile::tempdir()?;
    let project = Project::open(&dir.path().join("acme"), OpenMode::OpenOrCreate)?;
    let paths = DataPaths::for_project(&dir.path().join("ca"), project.dir());
    let (engine, _rx) = start(paths).await?;
    let h = engine.handle();
    // QA-2607: no fixed start-up sleep and no "still Unknown" assert here.
    // The start-up warm-up task reads the registry when it happens to be
    // scheduled, so whether it saw the empty one (before `configure`) or
    // this one is a scheduling accident, not a property to pin.
    let before = h.actions().cached_presence();
    assert!(before.contains_key("nmap"), "the form's tools are listed");
    let deadline = tokio::time::Instant::now() + WAIT;
    let known = |a: Option<&Availability>| {
        matches!(
            a,
            Some(Availability::Present { .. } | Availability::Missing { .. })
        )
    };
    let tools = || vec!["nmap".to_owned(), "true".to_owned()];
    h.actions().warm(tools());
    let mut asked = tokio::time::Instant::now();
    loop {
        let now = h.actions().cached_presence();
        // QA-2607: a probe that failed transiently under load is cached as
        // Missing for MISSING_TTL; asking again once that has passed
        // re-probes, so the answer does not hang on one probe's luck. At
        // most one ask per MISSING_TTL, so probes do not pile up on a
        // loaded box.
        if matches!(now.get("true"), Some(Availability::Missing { .. }))
            && asked.elapsed() >= super::actions::MISSING_TTL
        {
            h.actions().warm(tools());
            asked = tokio::time::Instant::now();
        }
        if known(now.get("nmap")) && matches!(now.get("true"), Some(Availability::Present { .. })) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "never answered: {now:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    engine.shutdown(SHUTDOWN_BOUND).await;
    drop(project);
    Ok(())
}
