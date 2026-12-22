//! SMB actions (S7) end to end: built-in nxc action → job → nxc text
//! parsed into SMB results under the service → folded summary, finding
//! draft and a reloaded project; and a stored credential delivered as a
//! 0600 file, never in argv, scrubbed from everything kept.
//!
//! Safety: `nxc` is a fake `/bin/sh` script in a `bin/` directory built
//! from scratch for each test, found through a PATH that holds only that
//! directory (checked with `command -v` before anything runs). No real
//! nxc is ever looked up or started and nothing connects anywhere: the
//! scan's documentation address (192.0.2.0/24) is only printed. No
//! keychain is touched: the secret is handed to the job directly.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use hexe_core::actions::{
    ActionRegistry, Approval, Availability, CredEnv, PrepareEnv, TrustedActions,
};
use hexe_core::assets::{
    AssetOptions, AssetStore, Host, ImportOutcome, Service, SmbIssueKind, SmbSummary,
};
use hexe_core::creds::{CredKind, CredentialId, CredentialRef, Secret};
use hexe_core::findings::{Reference, Severity};
use hexe_core::jobs::{JobError, JobId, JobManager, JobRequest, JobState, JobsConfig};
use hexe_core::tools::AlwaysAllow;

const LIMIT: Duration = Duration::from_secs(30);
const CANARY: &str = "CANARY-pw-7f3e9";

/// Serialises the credentialed runs: each asserts the process-wide count
/// of live secret files is back to zero, which another test's running
/// job would break.
static CRED_RUNS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const SCAN: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<nmaprun scanner="nmap" args="nmap -sV 192.0.2.40" start="1793527200" version="7.94" xmloutputversion="1.05">
<host starttime="1793527201" endtime="1793527300"><status state="up" reason="echo-reply"/>
<address addr="192.0.2.40" addrtype="ipv4"/>
<ports>
<port protocol="tcp" portid="445"><state state="open" reason="syn-ack"/><service name="microsoft-ds" method="probed" conf="10"/></port>
</ports>
</host>
</nmaprun>
"#;

/// Fake nxc: prints the banner for `smb <ip> --port <port>`, a login line
/// for `-u`, a share table for `--shares`. With `-p <file>` it checks the
/// file holds exactly the canary and echoes it the way nxc does on success
/// (raw and percent-encoded), so the scrubbing is exercised. A secret in
/// argv is reported as a leak.
const FAKE_NXC: &str = r#"#!/bin/sh
case "$*" in *CANARY*|*8846f7eaee8fb117*) echo "LEAKED-IN-ARGV" ;; esac
ip="$2"; port=445; user=""; pfile=""; hfile=""; shares=0; haveu=0
shift 2
while [ $# -gt 0 ]; do
  case "$1" in
    --port) port="$2"; shift 2 ;;
    -u) user="$2"; haveu=1; shift 2 ;;
    -p) pfile="$2"; shift 2 ;;
    -H) hfile="$2"; shift 2 ;;
    -d) shift 2 ;;
    --shares) shares=1; shift ;;
    *) shift ;;
  esac
done
P="SMB         $ip      $port    FS01             "
# As nxc: its workspace and logs go under $NXC_PATH (default ~/.nxc).
mkdir -p "$NXC_PATH/logs" && echo run > "$NXC_PATH/logs/fake.log"
echo "env: HOME=$HOME NXC_PATH=$NXC_PATH PYTHONUSERBASE=$PYTHONUSERBASE"
printf '%s\033[1;34m[*]\033[0m Windows Server 2016 Standard 14393 x64 (name:FS01) (domain:corp.example) (signing:False) (SMBv1:True)\n' "$P"
if [ "$haveu" = 1 ]; then
  if [ -n "$pfile" ] && [ -f "$pfile" ]; then
    secret=$(cat "$pfile")
    mode=$(stat -c %a "$pfile" 2>/dev/null || echo 600)
    [ "$mode" = 600 ] || echo "BAD-MODE $mode"
    [ "$secret" = "CANARY-pw-7f3e9" ] || echo "WRONG-SECRET"
    printf '%s[+] corp.example\\%s:%s (Pwn3d!)\n' "$P" "$user" "$secret"
    echo "debug: %43%41%4E%41%52%59%2D%70%77%2D%37%66%33%65%39"
  elif [ -n "$hfile" ] && [ -f "$hfile" ]; then
    h=$(cat "$hfile")
    mode=$(stat -c %a "$hfile" 2>/dev/null || echo 600)
    [ "$mode" = 600 ] || echo "BAD-MODE $mode"
    # As nxc: an LM:NT hash is printed as its NT half only.
    nt=${h#*:}
    printf '%s[+] corp.example\\%s:%s (Pwn3d!)\n' "$P" "$user" "$nt"
  elif [ "$user" = "" ]; then
    printf '%s[+] corp.example\\: \n' "$P"
  else
    printf '%s[-] corp.example\\%s: STATUS_ACCOUNT_DISABLED\n' "$P" "$user"
  fi
fi
if [ "$shares" = 1 ]; then
  printf '%s[*] Enumerated shares\n' "$P"
  printf '%sShare           Permissions     Remark\n' "$P"
  printf '%s-----           -----------     ------\n' "$P"
  printf '%sIPC$            READ            Remote IPC\n' "$P"
  printf '%sPublic          READ,WRITE      \033]52;c;aGk=\007Team\n' "$P"
fi
"#;

fn scratch(name: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "hexe-s7-{name}-{}-{}-{}",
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
    path
}

/// `command -v name` with PATH = `bin` only: the fake, never a real tool.
fn resolve(bin: &Path, name: &str) -> PathBuf {
    let out = Command::new("/bin/sh")
        .arg("-c")
        .arg(format!("command -v {name}"))
        .env_clear()
        .env("PATH", bin)
        .output()
        .unwrap();
    let found = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    assert_eq!(found, bin.join(name), "{name} must resolve to the fake");
    found
}

struct Fixture {
    dir: PathBuf,
    store: AssetStore,
    host: Host,
    smb: Service,
    tools: BTreeMap<String, Availability>,
}

async fn fixture(name: &str) -> Fixture {
    let dir = scratch(name);
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    install(&bin, "nxc", FAKE_NXC);
    let mut tools = BTreeMap::new();
    tools.insert(
        "nxc".to_owned(),
        Availability::Present {
            path: resolve(&bin, "nxc"),
            version: Some("fake".to_owned()),
        },
    );
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let out = store
        .import_bytes("smb.xml", SCAN.as_bytes().to_vec())
        .await
        .unwrap();
    assert!(matches!(out, ImportOutcome::Imported(_)));
    let host = store.hosts().await.unwrap().remove(0);
    let smb = store
        .services(Some(host.id))
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.port == 445)
        .unwrap();
    Fixture {
        dir,
        store,
        host,
        smb,
        tools,
    }
}

fn credential(kind: CredKind) -> CredentialRef {
    CredentialRef {
        id: CredentialId::from_bytes([7; 16]),
        label: "alice-pw".into(),
        kind,
        username: "alice".into(),
        domain: "CORP".into(),
        key_file: None,
        hosts: Vec::new(),
        has_secret: true,
        created: String::new(),
        updated: String::new(),
    }
}

impl Fixture {
    /// The job request of action `id` (with `cred` picked, if any).
    fn request(&self, id: &str, cred: Option<(&CredentialRef, &str)>) -> JobRequest {
        let reg = ActionRegistry::builtin().unwrap();
        let trusted = TrustedActions::new();
        let wordlists = BTreeMap::new();
        let refs: Vec<CredentialRef> = cred.iter().map(|(c, _)| (*c).clone()).collect();
        let env = PrepareEnv {
            session: None,
            policy: &AlwaysAllow,
            tools: &self.tools,
            wordlists: &wordlists,
            wordlist_problems: &std::collections::BTreeMap::new(),
            trusted: &trusted,
            creds: CredEnv {
                unavailable: None,
                refs: &refs,
                picked: refs.first().map(|r| r.id),
            },
        };
        let prepared = reg.prepare(id, &self.host, &self.smb, &env).unwrap();
        let approved = prepared
            .approve(Approval {
                command_confirmed: true,
                scope_override: None,
            })
            .unwrap();
        match cred {
            Some((_, secret)) => approved.job_request_with_secret(Secret::new(secret)),
            None => approved.job_request(),
        }
    }

    async fn run(&self, jobs: &JobManager, req: JobRequest) -> JobId {
        let job = jobs.submit(req).await.unwrap();
        let start = Instant::now();
        loop {
            let rows = jobs.list(100).await.unwrap();
            if let Some(s) = rows.iter().find(|s| s.id == job) {
                if s.state.is_finished() {
                    assert_eq!(s.state, JobState::Done, "{s:?}");
                    return job;
                }
            }
            assert!(start.elapsed() < LIMIT, "job did not finish");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nxc_runs_are_parsed_folded_and_survive_a_reload() {
    let fx = fixture("runs").await;
    let jobs = JobManager::open(JobsConfig::default(), Some(fx.store.clone())).await;
    let info = fx.run(&jobs, fx.request("smb.nxc.info", None)).await;
    let rec = jobs.record(info).await.unwrap();
    assert!(
        rec.summary
            .display_command
            .contains("smb 192.0.2.40 --port 445"),
        "{}",
        rec.summary.display_command
    );
    // Raw output is kept as the tool printed it.
    assert!(String::from_utf8_lossy(&rec.output).contains("(signing:False)"));

    fx.run(&jobs, fx.request("smb.nxc.signing", None)).await;
    fx.run(&jobs, fx.request("smb.nxc.guest-session", None))
        .await;
    let shares = fx.run(&jobs, fx.request("smb.nxc.shares", None)).await;

    let records = fx.store.smb_results(fx.smb.id).await.unwrap();
    assert_eq!(records.len(), 4);
    assert_eq!(records[0].job_id, shares, "newest first");
    let sum = SmbSummary::from_records(&records);
    assert!(!sum.signing_required.as_ref().unwrap().value);
    assert!(sum.smbv1.as_ref().unwrap().value);
    assert_eq!(sum.domain.as_ref().unwrap().value, "corp.example");
    assert!(sum.null_session.as_ref().unwrap().value);
    assert!(!sum.guest_session.as_ref().unwrap().value);
    let list = &sum.shares.first().unwrap().value;
    let names: Vec<&str> = list.shares.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["IPC$", "Public"]);
    assert!(list.shares[1].write);
    // The OSC 52 in the remark is gone; nothing raw reaches the model.
    assert_eq!(list.shares[1].remark.as_deref(), Some("Team"));

    let kinds: Vec<SmbIssueKind> = sum.issues().iter().map(|i| i.kind).collect();
    assert_eq!(
        kinds,
        [
            SmbIssueKind::WritableShare,
            SmbIssueKind::SigningNotRequired,
            SmbIssueKind::Smbv1,
            SmbIssueKind::NullSession,
        ]
    );
    let d = sum
        .finding_draft(fx.smb.id, "192.0.2.40", 445, "tester")
        .unwrap();
    assert_eq!(d.title, "Weak SMB configuration on 192.0.2.40:445");
    assert_eq!(d.severity, Severity::High);
    assert!(d.references.contains(&Reference::Cwe(924)));
    assert!(d.clone().normalise().is_ok());

    drop(jobs);
    drop(fx.store);
    let again = AssetStore::open(fx.dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    assert_eq!(again.smb_results(fx.smb.id).await.unwrap(), records);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stored_password_goes_through_a_file_and_is_scrubbed() {
    let _serial = CRED_RUNS.lock().await;
    let fx = fixture("cred").await;
    let jobs = JobManager::open(JobsConfig::default(), Some(fx.store.clone())).await;
    let cred = credential(CredKind::Password);
    let req = fx.request("smb.nxc.shares.password", Some((&cred, CANARY)));
    assert!(!req.spec.args.iter().any(|a| a.contains("CANARY")));
    let job = fx.run(&jobs, req).await;
    let rec = jobs.record(job).await.unwrap();
    let raw = String::from_utf8_lossy(&rec.output).into_owned();
    assert!(!raw.contains("LEAKED-IN-ARGV"), "{raw}");
    assert!(
        !raw.contains("WRONG-SECRET") && !raw.contains("BAD-MODE"),
        "{raw}"
    );
    assert!(!raw.contains("CANARY"), "raw output is scrubbed: {raw}");
    assert!(
        !raw.contains("%43%41%4E"),
        "percent form scrubbed (QA-180): {raw}"
    );
    assert!(raw.contains("«cred:alice-pw»"), "{raw}");
    let shown = &rec.summary.display_command;
    assert!(
        shown.contains("-p '«cred-file:alice-pw»'") || shown.contains("«cred-file:alice-pw»"),
        "{shown}"
    );
    assert!(!shown.contains("CANARY"));
    let rows = fx.store.smb_results(fx.smb.id).await.unwrap();
    let sum = SmbSummary::from_records(&rows);
    let listed = sum.shares.first().unwrap().value.listed_as.clone().unwrap();
    assert_eq!(listed.who(), "corp.example\\alice");
    assert!(listed.admin);
    // A credentialed writable share is low, not high.
    let w = sum_issue(&rows, SmbIssueKind::WritableShare);
    assert_eq!(w, Some(Severity::Low));
    assert_eq!(hexe_core::creds::live_files(), 0, "the secret file is gone");
}

/// QA S7: nxc prints a `LM:NT` hash as `user:<NT>`; the NT half alone
/// must be scrubbed too (it was not: only the whole pair was).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stored_lm_nt_hash_goes_through_a_file_and_its_nt_half_is_scrubbed() {
    let _serial = CRED_RUNS.lock().await;
    let fx = fixture("hash").await;
    let jobs = JobManager::open(JobsConfig::default(), Some(fx.store.clone())).await;
    let cred = credential(CredKind::NtlmHash);
    let hash = "aad3b435b51404eeaad3b435b51404ee:8846f7eaee8fb117ad06bdd830b7586c";
    let req = fx.request("smb.nxc.shares.hash", Some((&cred, hash)));
    let at = req.spec.args.iter().position(|a| a == "-H").unwrap();
    assert_eq!(req.spec.args[at + 1], hexe_core::creds::FILE_MARKER);
    let job = fx.run(&jobs, req).await;
    let rec = jobs.record(job).await.unwrap();
    let raw = String::from_utf8_lossy(&rec.output).into_owned();
    assert!(
        !raw.contains("LEAKED-IN-ARGV") && !raw.contains("BAD-MODE"),
        "{raw}"
    );
    assert!(!raw.contains("8846f7eaee8fb117"), "NT half scrubbed: {raw}");
    assert!(
        raw.contains("corp.example\\alice:«cred:alice-pw» (Pwn3d!)"),
        "{raw}"
    );
    // The NT prefix, not a 4-char substring: a random temp-dir path in the
    // display command can itself contain "8846" (QA-1645).
    assert!(
        !rec.summary.display_command.contains("8846f7eaee8fb117"),
        "NT half scrubbed from the display command: {}",
        rec.summary.display_command
    );
    let rows = fx.store.smb_results(fx.smb.id).await.unwrap();
    let listed = SmbSummary::from_records(&rows)
        .shares
        .first()
        .and_then(|l| l.value.listed_as.clone())
        .unwrap();
    assert_eq!(listed.who(), "corp.example\\alice");
    assert_eq!(hexe_core::creds::live_files(), 0, "the secret file is gone");
}

fn sum_issue(rows: &[hexe_core::assets::SmbRecord], kind: SmbIssueKind) -> Option<Severity> {
    SmbSummary::from_records(rows)
        .issues()
        .into_iter()
        .find(|i| i.kind == kind)
        .map(|i| i.severity)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_multi_line_secret_is_refused_for_file_delivery() {
    let fx = fixture("lines").await;
    let jobs = JobManager::open(JobsConfig::default(), Some(fx.store.clone())).await;
    let cred = credential(CredKind::Password);
    let req = fx.request(
        "smb.nxc.shares.password",
        Some((&cred, "first-pass\nsecond-pass")),
    );
    match jobs.submit(req).await {
        Err(JobError::InvalidCommand(why)) => {
            assert!(why.contains("line break"), "{why}");
            assert!(!why.contains("first-pass"), "{why}");
        }
        other => panic!("expected a refusal, got {other:?}"),
    }
}

/// User decision (S7): nxc runs with `HOME` and `NXC_PATH` in the job's
/// private directory, so what it writes (workspace, logs, database) never
/// reaches the user's `~/.nxc`, and goes with the directory. A
/// `pip --user` install still imports (`PYTHONUSERBASE` = real
/// `~/.local`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nxc_runs_with_a_private_home_removed_after_the_job() {
    let fx = fixture("home").await;
    let root = fx.dir.join("jobs");
    std::fs::create_dir_all(&root).unwrap();
    let config = JobsConfig {
        temp_dir: Some(root.clone()),
        ..JobsConfig::default()
    };
    let jobs = JobManager::open(config, Some(fx.store.clone())).await;
    let req = fx.request("smb.nxc.info", None);
    assert!(req.meta.private_home, "an nxc action asks for it");
    let job = fx.run(&jobs, req).await;
    let out = String::from_utf8_lossy(&jobs.record(job).await.unwrap().output).into_owned();
    let line = out
        .lines()
        .find(|l| l.starts_with("env: "))
        .unwrap_or_else(|| panic!("{out}"));
    let field = |k: &str| {
        line.split(' ')
            .find_map(|w| w.strip_prefix(k))
            .unwrap_or_default()
            .to_owned()
    };
    let home = PathBuf::from(field("HOME="));
    let nxc = PathBuf::from(field("NXC_PATH="));
    assert!(home.starts_with(&root), "{line}");
    assert!(home.ends_with("home"), "{line}");
    assert_eq!(nxc, home.join(".nxc"), "{line}");
    if std::env::var_os("PYTHONUSERBASE").is_none() {
        if let Some(real) = std::env::var_os("HOME") {
            assert_eq!(
                field("PYTHONUSERBASE="),
                PathBuf::from(real).join(".local").to_string_lossy(),
                "{line}"
            );
        }
    }
    // The job directory (and the log nxc wrote in it) is gone.
    assert!(!nxc.exists(), "{line}");
    let left: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .filter_map(Result::ok)
        .collect();
    assert!(left.is_empty(), "{left:?}");
}
