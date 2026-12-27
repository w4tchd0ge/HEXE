//! The example engagement's network: hosts, services, shares and the jobs
//! that found them (`docs/design/tour-demo.md` §15).
//!
//! Nothing here runs a tool. Each job's output is made up ([`scans`],
//! [`nxc`]) and then takes the road a real one takes: the browse gate
//! builds the request, the tool's own parser reads the output, and the
//! assets store files it. [`browse`] answers a listing or a download the
//! user asks for in the example project the same way.

pub mod nxc;
mod scans;
mod when;

use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crate::assets::{
    AssetStore, AssetsError, FinishedJob, Host, ImportOutcome, Service, StoredBlob,
};
use crate::jobs::{
    to_micros, JobId, JobImport, JobMeta, JobRequest, JobScope, JobState, JobSummary, OutputLine,
    StoredSpec, Stream,
};
use crate::rtree::browse::{self, Account, Confirmed, Env, Grants, Prepared, Request, What};
use crate::rtree::evidence::{self, EVIDENCE_DIR};
use crate::rtree::source::SourceRegistry;
use crate::rtree::RootKind;
use crate::tools::{
    AlwaysAllow, CommandSpec, Discovery, Ffuf, Nmap, Nxc, Sslscan, Subfinder, Tool,
};

pub use scans::NETWORKS;

use nxc::{Answer, Pass, Proto};
use when::Stamp;

/// The network scan's name among the imports.
pub const NETWORK_REPORT: &str = "example-nmap.xml";

/// The largest download the example keeps.
const MAX_DOWNLOAD: u64 = 1024 * 1024;

/// Why the example's network could not be filed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LabError {
    /// The store refused.
    #[error(transparent)]
    Assets(#[from] AssetsError),
    /// The browse gate refused.
    #[error("the browse was refused: {0}")]
    Refused(#[from] browse::Refusal),
    /// A made-up host or service is missing from the import.
    #[error("the example has no {0}")]
    Missing(String),
    /// The example's data does not say what the run asks for.
    #[error("the example project has no made-up answer for this")]
    NoAnswer,
    /// A made-up download could not be kept.
    #[error("the example file could not be kept: {0}")]
    Evidence(String),
}

/// What a made-up run came to.
struct Run {
    /// When it was submitted.
    at: SystemTime,
    /// How long it took.
    took: Duration,
    /// The parser's input.
    output: Vec<u8>,
    /// A file it downloaded.
    file: Option<Vec<u8>>,
    /// Ended with this error instead of `done`.
    failed: Option<(JobState, &'static str)>,
}

/// Files the whole made-up network into `assets` (no-op when it is there:
/// a reopened example project keeps what it has). Downloads go to the
/// evidence folder of `project_dir`.
pub async fn seed(
    assets: &AssetStore,
    shop: SocketAddr,
    project_dir: Option<&Path>,
) -> Result<(), LabError> {
    let day = |time: &str, date: &str| {
        Stamp::parse(date, time).ok_or_else(|| LabError::Missing(format!("date {date} {time}")))
    };
    let first = day("09:05", "2026-11-16")?;
    let imported = assets
        .import_bytes(NETWORK_REPORT, scans::network(first.unix()))
        .await?;
    if matches!(imported, ImportOutcome::Duplicate(_)) {
        return Ok(());
    }
    let mut lab = Lab {
        assets,
        clock: day("10:02", "2026-11-16")?.time(),
        evidence: project_dir.map(|d| d.join(EVIDENCE_DIR)),
        hosts: Vec::new(),
        services: Vec::new(),
    };
    lab.tools(shop).await?;
    lab.reload().await?;
    lab.trees(Pass::First).await?;
    lab.clock = day("08:31", "2026-11-18")?.time();
    lab.trees(Pass::Second).await?;
    lab.downloads().await?;
    lab.unfinished().await
}

/// Answers a browse run the gate has cleared (`request`) from the made-up
/// trees: recorded as a job, parsed, filed, a download kept as evidence.
/// Nothing is started and no connection is made.
pub async fn browse(assets: &AssetStore, request: JobRequest) -> Result<JobSummary, LabError> {
    let answer = nxc::answer(&request.spec.args, Pass::Second).ok_or(LabError::NoAnswer)?;
    let run = Run::of(answer, SystemTime::now(), Duration::from_millis(40));
    record(assets, request, run).await
}

impl Run {
    fn of(answer: Answer, at: SystemTime, took: Duration) -> Self {
        Self {
            at,
            took,
            output: answer.stdout.into_bytes(),
            file: answer.file,
            failed: None,
        }
    }
}

struct Lab<'a> {
    assets: &'a AssetStore,
    /// The time of the next job.
    clock: SystemTime,
    evidence: Option<PathBuf>,
    hosts: Vec<Host>,
    services: Vec<Service>,
}

impl Lab<'_> {
    async fn reload(&mut self) -> Result<(), LabError> {
        self.hosts = self.assets.hosts().await?;
        self.services = self.assets.services(None).await?;
        Ok(())
    }

    fn find(&self, ip: IpAddr, port: u16) -> Result<(&Host, &Service), LabError> {
        self.hosts
            .iter()
            .find(|h| h.addresses.contains(&ip))
            .and_then(|h| {
                let s = self
                    .services
                    .iter()
                    .find(|s| s.host_id == h.id && s.port == port)?;
                Some((h, s))
            })
            .ok_or_else(|| LabError::Missing(format!("service {ip}:{port}")))
    }

    /// The next job's time.
    fn tick(&mut self, took: u64) -> (SystemTime, Duration) {
        let at = self.clock;
        self.clock += Duration::from_secs(took + 20);
        (at, Duration::from_secs(took))
    }

    /// One job of a tool of the Jobs form, on `target`.
    async fn tool(
        &mut self,
        parser: Arc<dyn Tool>,
        args: Vec<String>,
        label: &str,
        target: (String, String),
        service: Option<(IpAddr, u16)>,
        output: Vec<u8>,
    ) -> Result<(), LabError> {
        let (target, host) = target;
        let mut meta = JobMeta::new(parser.id(), label, target, vec![host], JobScope::allowed());
        if let Some((ip, port)) = service {
            let (h, s) = self.find(ip, port)?;
            meta.host_id = Some(h.id);
            meta.service_id = Some(s.id);
        }
        let spec = CommandSpec::new(parser.binary()).args(args);
        meta.parser = Some(parser);
        let (at, took) = self.tick(38);
        let run = Run {
            at,
            took,
            output,
            file: None,
            failed: None,
        };
        record(self.assets, JobRequest::new(spec, meta), run).await?;
        Ok(())
    }

    async fn tools(&mut self, shop: SocketAddr) -> Result<(), LabError> {
        let ip = shop.ip().to_string();
        let port = shop.port().to_string();
        let own = |a: &[&str]| a.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let started = to_micros(self.clock) / 1_000_000;
        self.tool(
            Arc::new(Nmap),
            own(&["-sV", "-p", &port, "-oX", "-", &ip]),
            "nmap: the demo shop (example)",
            (ip.clone(), ip.clone()),
            None,
            scans::shop(shop, started),
        )
        .await?;
        self.tool(
            Arc::new(Subfinder),
            own(&["-d", "acme.example", "-oJ", "-silent"]),
            "subfinder: names (example)",
            ("acme.example".into(), "acme.example".into()),
            None,
            scans::names().into_bytes(),
        )
        .await?;
        self.reload().await?;
        let web: IpAddr = scans::WEB
            .parse()
            .map_err(|_| LabError::Missing("web front".into()))?;
        self.tool(
            Arc::new(Sslscan),
            own(&["--xml=-", "www.acme.example:443"]),
            "sslscan: TLS (example)",
            ("www.acme.example:443".into(), scans::WEB.into()),
            Some((web, 443)),
            scans::tls().into_bytes(),
        )
        .await?;
        let origin = format!("http://{shop}/FUZZ");
        self.tool(
            Arc::new(Ffuf),
            own(&["-u", &origin, "-w", "common.txt", "-of", "json"]),
            "ffuf: common paths (example)",
            (origin.clone(), ip),
            Some((shop.ip(), shop.port())),
            scans::paths(shop).into_bytes(),
        )
        .await?;
        let shares = |p: Proto| match p {
            Proto::Smb => own(&["-u", "guest", "-p", "", "--shares"]),
            Proto::Nfs => own(&["--shares"]),
            Proto::Ftp => own(&["-u", "anonymous", "-p", ""]),
        };
        for (proto, word, label) in [
            (Proto::Smb, "smb", "nxc: shares as guest (example)"),
            (Proto::Nfs, "nfs", "nxc: exports (example)"),
            (Proto::Ftp, "ftp", "nxc: anonymous login (example)"),
        ] {
            let ip = proto.address().to_string();
            let mut args = own(&[word, &ip]);
            args.extend(shares(proto));
            let answer = nxc::answer(&args, Pass::First).ok_or(LabError::NoAnswer)?;
            self.tool(
                Arc::new(Nxc),
                args,
                label,
                (ip.clone(), ip),
                Some((proto.address().into(), proto.port())),
                answer.stdout.into_bytes(),
            )
            .await?;
        }
        Ok(())
    }

    /// The gate's answer for `what` on a root, as its default account.
    fn prepare(&self, proto: Proto, root: &str, what: What) -> Result<Prepared, LabError> {
        let (host, service) = self.find(proto.address().into(), proto.port())?;
        let (kind, account) = match proto {
            Proto::Smb => (RootKind::SmbShare, Account::Guest),
            Proto::Nfs => (RootKind::NfsExport, Account::Null),
            Proto::Ftp => (RootKind::Ftp, Account::Anonymous),
        };
        let request = Request {
            host,
            service,
            kind,
            share: root,
            account,
            what,
        };
        // The example's own data on its own reserved addresses; the user's
        // scope is asked for every run the user starts.
        let env = Env {
            policy: &AlwaysAllow,
            program: Path::new("nxc"),
            grants: &Grants::default(),
            sources: &SourceRegistry::default(),
        };
        Ok(browse::prepare(&request, &env)?)
    }

    async fn run(
        &mut self,
        proto: Proto,
        root: &str,
        what: What,
        pass: Pass,
    ) -> Result<(), LabError> {
        let request = self.prepare(proto, root, what)?.job_request(
            Confirmed::Yes,
            None,
            &mut Grants::default(),
        )?;
        let answer = nxc::answer(&request.spec.args, pass).ok_or(LabError::NoAnswer)?;
        let (at, took) = self.tick(2);
        record(self.assets, request, Run::of(answer, at, took)).await?;
        Ok(())
    }

    async fn trees(&mut self, pass: Pass) -> Result<(), LabError> {
        let least = if pass == Pass::First { 1 } else { 2 };
        for root in nxc::roots() {
            for folder in root.folders.iter().filter(|f| f.listed >= least) {
                let dir = folder.path.iter().map(|s| (*s).to_owned()).collect();
                self.run(root.proto, root.name, What::List { dir }, pass)
                    .await?;
            }
        }
        Ok(())
    }

    /// Two files already fetched, with their evidence.
    async fn downloads(&mut self) -> Result<(), LabError> {
        let Some(evidence_root) = self.evidence.clone() else {
            return Ok(());
        };
        for (proto, root, path) in [
            (Proto::Smb, "Backups", &["Config", "web", "web.config"][..]),
            (
                Proto::Smb,
                "Projects",
                &["Webshop", "deploy", "inventory.ini"][..],
            ),
        ] {
            let what = What::Get {
                path: path.iter().map(|s| (*s).to_owned()).collect(),
                evidence_root: evidence_root.clone(),
                max_bytes: MAX_DOWNLOAD,
                size: None,
            };
            self.run(proto, root, what, Pass::Second).await?;
        }
        Ok(())
    }

    /// A job that failed and one that was cancelled.
    async fn unfinished(&mut self) -> Result<(), LabError> {
        for (target, ports, label, state, why) in [
            (
                "192.0.2.40",
                "-p-",
                "nmap: all ports (example)",
                JobState::Failed,
                "timed out after 600 s",
            ),
            (
                "192.0.2.61",
                "-sU",
                "nmap: UDP (example)",
                JobState::Cancelled,
                "cancelled",
            ),
        ] {
            let spec = CommandSpec::new("nmap").args([ports, "-oX", "-", target]);
            let mut meta = JobMeta::new(
                "nmap",
                label,
                target,
                vec![target.to_owned()],
                JobScope::allowed(),
            );
            meta.parser = Some(Arc::new(Nmap));
            let (at, took) = self.tick(600);
            let run = Run {
                at,
                took,
                output: Vec::new(),
                file: None,
                failed: Some((state, why)),
            };
            record(self.assets, JobRequest::new(spec, meta), run).await?;
        }
        Ok(())
    }
}

/// Files one made-up run as the job manager files a finished one: the row,
/// the output, the parsed results, then the results into the Map.
async fn record(
    assets: &AssetStore,
    request: JobRequest,
    run: Run,
) -> Result<JobSummary, LabError> {
    let mut summary = summary_of(&request, run.at);
    let id = assets
        .insert_job(
            summary.clone(),
            request.argv_redacted(),
            Some(StoredSpec::of(&request.spec)),
        )
        .await?;
    summary.id = id;
    let ended = run.at + run.took;
    assets.job_started(id, to_micros(run.at)).await?;
    let mut parsed = Vec::new();
    let mut error = run.failed.map(|(_, why)| why.to_owned());
    if let (Some(parser), None) = (&request.meta.parser, &run.failed) {
        match parser.parse(&run.output) {
            Ok(r) if request.meta.collect.is_none() => parsed = parser.into_discoveries(&r),
            Ok(_) => {}
            Err(e) => error = Some(e.to_string()),
        }
    }
    let mut lines = transcript(&run.output);
    if let (Some(collect), Some(bytes)) = (request.meta.collect.clone(), run.file) {
        let kept = keep(collect, bytes, id).await?;
        lines.push(line(
            lines.len(),
            Stream::Info,
            format!("Kept as evidence · {} · sha256 {}", kept.file, kept.sha256),
        ));
        parsed.push(Discovery::Download(Box::new(kept)));
    } else if request.meta.collect.is_some() && error.is_none() {
        error = Some("not downloaded: STATUS_OBJECT_NAME_NOT_FOUND".to_owned());
    }
    let state = run.failed.map_or(JobState::Done, |(s, _)| s);
    let note = "example project · made-up output, nothing was started".to_owned();
    lines.push(line(lines.len(), Stream::Info, note));
    let mut shown = Vec::new();
    for l in &lines {
        crate::jobs::blob::push_line(&mut shown, l);
    }
    let done = FinishedJob {
        state,
        ended_us: to_micros(ended),
        exit_code: (state == JobState::Done).then_some(0),
        signal: None,
        timed_out: state == JobState::Failed,
        cancelled: state == JobState::Cancelled,
        error,
        output: StoredBlob::pack(&run.output),
        transcript: StoredBlob::pack(&shown),
        parsed,
        truncated: false,
    };
    assets.finish_job(id, done).await?;
    if state == JobState::Done {
        if request
            .meta
            .parser
            .as_ref()
            .is_some_and(|p| p.id() == "nmap")
        {
            let result = assets
                .import_job_output(id, request.import_command(), run.output)
                .await
                .map_err(|e| e.to_string());
            assets.set_job_import(id, &JobImport::of(&result)).await?;
        } else {
            assets.file_job_results(id).await?;
        }
    }
    let stored = assets.job(id, 0).await?;
    Ok(stored.map_or(summary, |r| r.summary))
}

fn summary_of(request: &JobRequest, at: SystemTime) -> JobSummary {
    let meta = &request.meta;
    JobSummary {
        id: JobId(0),
        action_id: meta.action_id.clone(),
        action_version: meta.action_version,
        label: meta.label.clone(),
        tool: request.tool_id(),
        target: meta.target.clone(),
        hosts: meta.hosts.clone(),
        state: JobState::Queued,
        queued: at,
        started: None,
        ended: None,
        exit_code: None,
        signal: None,
        timed_out: false,
        display_command: request.display_command(),
        scope_decision: meta.scope.decision,
        scope_override: meta.scope.overridden.clone(),
        results: 0,
        truncated: false,
        error: None,
        lines: 0,
        host_id: meta.host_id,
        service_id: meta.service_id,
        rerunnable: true,
        import: None,
        urls: None,
    }
}

fn line(n: usize, stream: Stream, text: String) -> OutputLine {
    OutputLine {
        seq: u64::try_from(n).unwrap_or(u64::MAX),
        stream,
        text,
    }
}

fn transcript(output: &[u8]) -> Vec<OutputLine> {
    String::from_utf8_lossy(output)
        .lines()
        .enumerate()
        .map(|(i, l)| line(i, Stream::Stdout, l.to_owned()))
        .collect()
}

/// Keeps a made-up download the way the job manager keeps a real one: from
/// a private folder, through [`evidence::collect`].
async fn keep(
    collect: crate::jobs::JobCollect,
    bytes: Vec<u8>,
    id: JobId,
) -> Result<crate::rtree::Downloaded, LabError> {
    let job = move || -> Result<crate::rtree::Downloaded, String> {
        let base = collect.evidence_root.parent().ok_or("no project folder")?;
        let dir = base.join(format!(".example-download-{}", id.0));
        crate::project::fsutil::create_private_dir_all(&dir).map_err(|e| e.to_string())?;
        let src = dir.join("download.bin");
        let kept = std::fs::write(&src, bytes)
            .map_err(|e| e.to_string())
            .and_then(|()| {
                evidence::collect(
                    &src,
                    &collect.evidence_root,
                    &collect.rel,
                    collect.max_bytes,
                )
                .map_err(|e| e.to_string())
            });
        // Left behind only if the disk is in trouble; the project goes soon.
        let _ = std::fs::remove_dir_all(&dir);
        let kept = kept?;
        let mut what = collect.what;
        what.sha256 = kept.sha256;
        what.len = kept.len;
        what.file = kept.file;
        Ok(what)
    };
    tokio::task::spawn_blocking(job)
        .await
        .map_err(|e| LabError::Evidence(e.to_string()))?
        .map_err(LabError::Evidence)
}
