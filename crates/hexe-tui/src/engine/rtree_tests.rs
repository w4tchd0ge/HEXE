//! MAP-SRC: the remote tree through the engine handle. `nxc` is a fake
//! `/bin/sh` script named by `[tools.nxc] binary`; nothing connects
//! anywhere (the address, 127.0.0.3, is only printed).
#![cfg(unix)]

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::time::Duration;

use hexe_core::actions::ActionRegistry;
use hexe_core::assets::{Host, Service};
use hexe_core::jobs::JobId;
use hexe_core::project::{OpenMode, Project};
use hexe_core::rtree::browse::{Login, Needs, Place};
use hexe_core::rtree::store::Filter;
use hexe_core::scope::{Scope, ScopeRule};
use tokio::sync::mpsc;

use super::actions::ActionSetup;
use super::assets::AssetsReply;
use super::notice::{self, EngineNotice, RequestId};
use super::rtree::{Ask, BrowseAs, RtreeReply, Want};
use super::{DataPaths, Engine, EngineHandle, EngineOptions, SHUTDOWN_BOUND};

type R = Result<(), Box<dyn std::error::Error>>;

const WAIT: Duration = Duration::from_secs(20);

const SCAN: &str = "# Nmap 7.94 scan initiated as: nmap -oG - 127.0.0.3\n\
Host: 127.0.0.3 (fs01.corp.localhost)\tStatus: Up\n\
Host: 127.0.0.3 (fs01.corp.localhost)\tPorts: 445/open/tcp//microsoft-ds///\n";

/// Prints nxc's `--dir` table for the share's top and `Backups`, writes a
/// download, and logs every start that is not the version probe.
const FAKE_NXC: &str = r#"#!/bin/sh
here=$(dirname "$0")
[ "$1" = "--version" ] && { echo "1.4.0 - fake"; exit 0; }
echo "$*" >> "$here/runs.log"
dir="<none>"; remote=""; dest=""
for a in "$@"; do
  case "$a" in --dir=*) dir="${a#--dir=}" ;; esac
done
while [ $# -gt 0 ]; do
  case "$1" in --get-file) remote="$2"; dest="$3"; shift 3 ;; *) shift ;; esac
done
P="SMB         127.0.0.3       445    FS01             "
row() { printf '%s%s%-8s%-15s%-30s%-45s\n' "$P" "$1" "r--" "$2" "Mon Dec 14 02:00:11 2026" "$3"; }
if [ -n "$remote" ]; then
  printf 'secret-bytes' > "$dest"
  printf '%s[+] File "%s" was downloaded to "%s"\n' "$P" "$remote" "$dest"
  exit 0
fi
printf '%s%-9s%-15s%-30s%-45s\n' "$P" "Perms" "File Size" "Date" "File Path"
case "$dir" in
  '') row d 0 "."; row d 0 "Backups"; row f 282 "desktop.ini" ;;
  'Backups') row d 0 'Backups\.'; row f 12 'Backups\passwords.kdbx' ;;
esac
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

async fn rtree(
    rx: &mut mpsc::Receiver<EngineNotice>,
    request: RequestId,
) -> Result<RtreeReply, String> {
    wait(rx, |n| match n {
        EngineNotice::Rtree { request: r, result } if r == request => Some(result),
        _ => None,
    })
    .await?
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

/// Waits until job `id` is finished (its result is in the store by then).
async fn finished(rx: &mut mpsc::Receiver<EngineNotice>, id: JobId) -> Result<(), String> {
    wait(rx, |n| match n {
        EngineNotice::JobChanged(s) if s.id == id && s.state.is_finished() => Some(()),
        _ => None,
    })
    .await
}

struct Rig {
    engine: Engine,
    rx: mpsc::Receiver<EngineNotice>,
    dir: tempfile::TempDir,
    paths: DataPaths,
    host: Host,
    smb: Service,
}

impl Rig {
    fn h(&self) -> EngineHandle {
        self.engine.handle()
    }

    fn place(&self, share: &str) -> Place {
        Place {
            host: self.host.id,
            address: std::net::Ipv4Addr::new(127, 0, 0, 3).into(),
            port: 445,
            kind: hexe_core::rtree::RootKind::SmbShare,
            root: share.to_owned(),
        }
    }

    fn ask(&self, share: &str, want: Want) -> Ask {
        Ask {
            host: self.host.clone(),
            service: self.smb.clone(),
            kind: hexe_core::rtree::RootKind::SmbShare,
            share: share.to_owned(),
            account: BrowseAs::Guest,
            want,
        }
    }

    async fn prepare(&mut self, ask: Ask) -> Result<hexe_core::rtree::browse::Prepared, String> {
        let r = self.h().rtree().prepare(ask);
        match rtree(&mut self.rx, r).await? {
            RtreeReply::Prepared(p) => Ok(*p),
            other => Err(format!("{other:?}")),
        }
    }

    /// Submits and waits for the job to end.
    async fn run(
        &mut self,
        p: hexe_core::rtree::browse::Prepared,
        confirmed: bool,
    ) -> Result<JobId, String> {
        let r = self.h().rtree().submit(p, confirmed);
        match rtree(&mut self.rx, r).await? {
            RtreeReply::Submitted { job, .. } => {
                finished(&mut self.rx, job).await?;
                Ok(job)
            }
            other => Err(format!("{other:?}")),
        }
    }

    /// How often the fake was started for something other than its version.
    fn runs(&self) -> usize {
        std::fs::read_to_string(self.dir.path().join("runs.log"))
            .map(|s| s.lines().count())
            .unwrap_or(0)
    }
}

async fn rig() -> Result<Rig, Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let project = Project::open(&dir.path().join("acme"), OpenMode::OpenOrCreate)?;
    let paths = DataPaths::for_project(&dir.path().join("ca"), project.dir());
    let bin = dir.path().join("nxc");
    std::fs::write(&bin, FAKE_NXC)?;
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755))?;
    let scan = dir.path().join("fs01.gnmap");
    std::fs::write(&scan, SCAN)?;
    let (tx, mut rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    let engine = Engine::start(options(paths.clone()), tx).await?;
    let h = engine.handle();
    let tools: BTreeMap<String, hexe_core::tools::GenericToolConfig> = toml::from_str::<
        BTreeMap<String, BTreeMap<String, hexe_core::tools::GenericToolConfig>>,
    >(&format!(
        "[tools.nxc]\nbinary = {:?}\nargs = [\"{{target}}\"]\ninstall_hint = \"get nxc\"\n",
        bin.display().to_string()
    ))?
    .remove("tools")
    .unwrap_or_default();
    h.actions().configure(ActionSetup {
        registry: Arc::new(ActionRegistry::load(None, &tools)?),
        wordlists: BTreeMap::new(),
    });
    let r = h.assets().import(scan.display().to_string(), None);
    assets(&mut rx, r).await?;
    let r = h.assets().hosts();
    let AssetsReply::Hosts(mut hosts) = assets(&mut rx, r).await? else {
        return Err("hosts".into());
    };
    let host = hosts.pop().ok_or("no host")?;
    let r = h.assets().services(Some(host.id));
    let AssetsReply::Services(services) = assets(&mut rx, r).await? else {
        return Err("services".into());
    };
    let smb = services
        .into_iter()
        .find(|s| s.port == 445)
        .ok_or("no 445")?;
    Ok(Rig {
        engine,
        rx,
        dir,
        paths,
        host,
        smb,
    })
}

fn in_scope() -> Result<Scope, Box<dyn std::error::Error>> {
    Ok(Scope::new().include(ScopeRule::host("127.0.0.0/8")?))
}

/// Confirm once per share, then folders are free; reads never run the
/// tool; leaving the host drops the grant; a download asks every time and
/// lands in the project's evidence folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_share_is_confirmed_once_listed_by_folder_and_read_from_the_store() -> R {
    let mut t = rig().await?;
    let h = t.h();
    h.set_scope(in_scope()?);

    // Preparing sends nothing, and an unconfirmed first listing is refused.
    let p = t.prepare(t.ask("Finance$", Want::List(Vec::new()))).await?;
    assert_eq!(p.needs(), Needs::Confirm);
    assert!(
        p.display_command().contains("--share=Finance$"),
        "{}",
        p.display_command()
    );
    let r = h.rtree().submit(p.clone(), false);
    let refused = rtree(&mut t.rx, r).await.unwrap_err();
    assert!(refused.contains("not confirmed"), "{refused}");
    assert_eq!(t.runs(), 0);
    assert_eq!(h.rtree().granted(&t.place("Finance$")), None);

    // Confirmed: one job, and the folder is in the store.
    t.run(p, true).await?;
    assert_eq!(t.runs(), 1);
    assert_eq!(h.rtree().granted(&t.place("finance$")), Some(Login::Guest));
    let r = h.rtree().roots(Some(t.smb.id));
    let RtreeReply::Roots { roots, .. } = rtree(&mut t.rx, r).await? else {
        return Err("roots".into());
    };
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].name, "Finance$");
    let top = roots[0].top;
    let r = h.rtree().children(top, 0, 100);
    let RtreeReply::Children { rows, node, .. } = rtree(&mut t.rx, r).await? else {
        return Err("children".into());
    };
    assert!(node.is_some_and(|n| n.listed.is_some()));
    let names: Vec<&str> = rows.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(names, ["Backups", "desktop.ini"]);
    let backups = rows[0].id;

    // The next folder of the share does not ask.
    let p = t
        .prepare(t.ask("Finance$", Want::List(vec!["Backups".into()])))
        .await?;
    assert_eq!(p.needs(), Needs::Nothing);
    t.run(p, false).await?;
    assert_eq!(t.runs(), 2);

    // Reads and finds come from the store: the tool is not started.
    let r = h.rtree().node(backups);
    let RtreeReply::Node { found, .. } = rtree(&mut t.rx, r).await? else {
        return Err("node".into());
    };
    let (node, path) = *found.ok_or("gone")?;
    assert_eq!(path, ["Backups"]);
    assert!(node.listed.is_some());
    let r = h.rtree().flat(Filter::Find("passwords".into()), 50);
    let RtreeReply::Flat { hits, .. } = rtree(&mut t.rx, r).await? else {
        return Err("flat".into());
    };
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].node.name, "passwords.kdbx");
    let r = h.rtree().flat(Filter::Interesting(roots[0].id), 50);
    let RtreeReply::Flat { hits, .. } = rtree(&mut t.rx, r).await? else {
        return Err("flat".into());
    };
    assert_eq!(hits.len(), 1);
    assert_eq!(t.runs(), 2);

    // A run prepared under the grant is refused once the Map left the
    // host; the share asks again.
    let stale = t
        .prepare(t.ask("Finance$", Want::List(vec!["Backups".into()])))
        .await?;
    assert_eq!(stale.needs(), Needs::Nothing);
    h.rtree().leave(None);
    let r = h.rtree().submit(stale, false);
    assert!(rtree(&mut t.rx, r).await.is_err());
    let p = t.prepare(t.ask("Finance$", Want::List(Vec::new()))).await?;
    assert_eq!(p.needs(), Needs::Confirm);
    assert_eq!(t.runs(), 2);

    // A download asks although the share was confirmed, and is kept under
    // the project's evidence folder with its hash.
    t.run(p, true).await?;
    let get = Want::Get {
        path: vec!["Backups".into(), "passwords.kdbx".into()],
        size: Some(12),
    };
    let p = t.prepare(t.ask("Finance$", get)).await?;
    assert_eq!(p.needs(), Needs::Confirm);
    let r = h.rtree().submit(p.clone(), false);
    assert!(rtree(&mut t.rx, r).await.is_err());
    t.run(p, true).await?;
    let kept = t
        .paths
        .project_dir
        .join("evidence/127.0.0.3/Finance$/Backups/passwords.kdbx");
    assert_eq!(std::fs::read(&kept)?, b"secret-bytes");
    let r = h.rtree().flat(Filter::Find("passwords".into()), 50);
    let RtreeReply::Flat { hits, .. } = rtree(&mut t.rx, r).await? else {
        return Err("flat".into());
    };
    let d = hits[0].node.download.clone().ok_or("no download")?;
    assert_eq!(d.len, 12);
    assert_eq!(d.sha256.len(), 64);

    t.engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}

/// TOOLS-1: the Map is left right after a confirm, before the submit's task
/// has run at all (one thread, so the order is fixed): the run still goes,
/// but its grant does not outlive the leave.
#[tokio::test]
async fn a_leave_before_the_submit_task_runs_drops_its_grant() -> R {
    let mut t = rig().await?;
    let h = t.h();
    h.set_scope(in_scope()?);
    let p = t.prepare(t.ask("Finance$", Want::List(Vec::new()))).await?;
    assert_eq!(p.needs(), Needs::Confirm);
    let r = h.rtree().submit(p, true);
    h.rtree().leave(None);
    let RtreeReply::Submitted { job, .. } = rtree(&mut t.rx, r).await? else {
        return Err("not submitted".into());
    };
    assert_eq!(h.rtree().granted(&t.place("Finance$")), None);
    finished(&mut t.rx, job).await?;
    t.engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}

/// Scope comes first: out of scope asks for this run only and grants
/// nothing; a host the scope excludes never runs, confirmed or not, also
/// when the exclusion came after the confirm was shown.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scope_is_checked_before_the_grant_and_again_at_submit() -> R {
    let mut t = rig().await?;
    let h = t.h();
    // The host is not in scope: every listing asks, none is remembered.
    h.set_scope(Scope::new().include(ScopeRule::host("192.0.2.0/24")?));
    let p = t.prepare(t.ask("Finance$", Want::List(Vec::new()))).await?;
    assert_eq!(p.needs(), Needs::ScopeOverride);
    t.run(p, true).await?;
    assert_eq!(h.rtree().granted(&t.place("Finance$")), None);
    let p = t.prepare(t.ask("Finance$", Want::List(Vec::new()))).await?;
    assert_eq!(p.needs(), Needs::ScopeOverride);
    assert_eq!(t.runs(), 1);

    // In scope and confirmed, then excluded before the submit: no run,
    // no grant.
    h.set_scope(in_scope()?);
    let p = t.prepare(t.ask("Finance$", Want::List(Vec::new()))).await?;
    assert_eq!(p.needs(), Needs::Confirm);
    h.set_scope(in_scope()?.exclude(ScopeRule::host("127.0.0.3")?));
    let r = h.rtree().submit(p, true);
    assert!(rtree(&mut t.rx, r).await.is_err());
    assert_eq!(h.rtree().granted(&t.place("Finance$")), None);
    // Excluded: refused at prepare.
    let r = h.rtree().prepare(t.ask("Finance$", Want::List(Vec::new())));
    let why = rtree(&mut t.rx, r).await.unwrap_err();
    assert!(why.contains("excluded by the scope"), "{why}");
    assert_eq!(t.runs(), 1);

    t.engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}

/// RT1: job directories are made under the data directory, not in a system
/// temp dir that may be RAM; `[jobs] temp_dir` still wins.
#[test]
fn job_directories_are_made_under_the_data_directory() -> R {
    let dir = tempfile::tempdir()?;
    let none = hexe_core::jobs::JobsConfig::default();
    let own = super::jobs_config(&none, Some(dir.path()));
    assert_eq!(own.temp_dir, Some(dir.path().join("jobs")));
    assert_eq!(
        std::fs::metadata(dir.path().join("jobs"))?
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    let set = hexe_core::jobs::JobsConfig {
        temp_dir: Some("/elsewhere".into()),
        ..none
    };
    let kept = super::jobs_config(&set, Some(dir.path()));
    assert_eq!(kept.temp_dir, Some("/elsewhere".into()));
    Ok(())
}

/// Without nxc nothing is prepared, and the reason names the tool.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_missing_nxc_is_said_and_nothing_runs() -> R {
    let mut t = rig().await?;
    let h = t.h();
    h.set_scope(in_scope()?);
    let gone = t.dir.path().join("no-such-nxc");
    let tools: BTreeMap<String, hexe_core::tools::GenericToolConfig> = toml::from_str::<
        BTreeMap<String, BTreeMap<String, hexe_core::tools::GenericToolConfig>>,
    >(&format!(
        "[tools.nxc]\nbinary = {:?}\nargs = [\"{{target}}\"]\ninstall_hint = \"get nxc\"\n",
        gone.display().to_string()
    ))?
    .remove("tools")
    .unwrap_or_default();
    h.actions().configure(ActionSetup {
        registry: Arc::new(ActionRegistry::load(None, &tools)?),
        wordlists: BTreeMap::new(),
    });
    let r = h.rtree().prepare(t.ask("Finance$", Want::List(Vec::new())));
    let why = rtree(&mut t.rx, r).await.unwrap_err();
    assert!(why.starts_with("nxc is not installed"), "{why}");
    assert_eq!(t.runs(), 0);
    t.engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}
