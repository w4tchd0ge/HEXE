//! Map sources (MAP-SRC) end to end: the browse gate → a job → nxc's
//! output parsed → the remote tree in the engagement DB; and one file
//! downloaded into the project's evidence folder with its SHA-256.
//!
//! Safety: `nxc` is a fake `/bin/sh` script in a `bin/` directory built
//! from scratch for each test and resolved through a PATH that holds only
//! that directory. No real nxc is looked up or started and nothing
//! connects anywhere: the address (127.0.0.3) is only printed.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use hexe_core::assets::{AssetOptions, AssetStore, Host, Service};
use hexe_core::creds::{CredKind, CredentialId, CredentialRef, Secret};
use hexe_core::jobs::{JobId, JobManager, JobRequest, JobState, JobSummary, JobsConfig};
use hexe_core::rtree::browse::{self, Account, Confirmed, Env, Grants, Request, What};
use hexe_core::rtree::evidence::EVIDENCE_DIR;
use hexe_core::rtree::{Change, Node, Outcome, Root};
use hexe_core::tools::AlwaysAllow;

const LIMIT: Duration = Duration::from_secs(30);
const CANARY: &str = "CANARY-pw-7f3e9";

/// Fake nxc for `smb <ip> --port <p> … --share=<S> (--dir=<path> |
/// --get-file <remote> <local>)`. It prints what nxc's `dir()` prints and
/// writes a download where it is told to. `GEN` (a file beside it) picks
/// the second version of `Backups`, so a re-list has something to mark.
const FAKE_NXC: &str = r#"#!/bin/sh
case "$*" in *CANARY*) echo "LEAKED-IN-ARGV" ;; esac
here=$(dirname "$0")
if [ "$1" = ftp ]; then
  # `nxc ftp <ip> --port <p> -u U -p FILE --get=<path>`: like nxc, the
  # file is written under its own basename into the working directory.
  P="FTP         $2       21     $2        "
  for a in "$@"; do
    case "$a" in --get=*) remote="${a#--get=}" ;; esac
  done
  base="${remote##*/}"
  printf 'ftp: cwd=%s entries=%s remote=%s\n' "$(basename "$PWD")" "$(ls -A | wc -l)" "$remote"
  printf 'ftp-bytes' > "$base"
  printf '%s[+] Downloaded: %s\n' "$P" "$base"
  exit 0
fi
ip="$2"; port=445; share=""; dir="<none>"; remote=""; dest=""; pfile=""
shift 2
while [ $# -gt 0 ]; do
  case "$1" in
    --port) port="$2"; shift 2 ;;
    -p) pfile="$2"; shift 2 ;;
    -u|-d|-H) shift 2 ;;
    --share=*) share="${1#--share=}"; shift ;;
    --dir=*) dir="${1#--dir=}"; shift ;;
    --get-file) remote="$2"; dest="$3"; shift 3 ;;
    *) echo "UNEXPECTED-ARG $1"; shift ;;
  esac
done
P="SMB         $ip       $port    FS01             "
printf 'env: TZ=%s share=%s dir=%s remote=%s local=%s\n' "$TZ" "$share" "$dir" "$remote" "$dest"
if [ -n "$pfile" ]; then
  [ "$(cat "$pfile")" = "CANARY-pw-7f3e9" ] || echo "WRONG-SECRET"
  printf '%s[+] corp.localhost\\svc_backup:%s\n' "$P" "$(cat "$pfile")"
fi
row() { printf '%s%s%-8s%-15s%-30s%-45s\n' "$P" "$1" "r--" "$2" "$3" "$4"; }
thead() {
  printf '%s%-9s%-15s%-30s%-45s\n' "$P" "Perms" "File Size" "Date" "File Path"
  printf '%s%-9s%-15s%-30s%-45s\n' "$P" "-----" "---------" "----" "---------"
}
if [ -n "$remote" ]; then
  case "$remote" in
    '\Backups\vault.kdbx')
      printf 'kdbx-bytes' > "$dest"
      printf '%s[+] File "%s" was downloaded to "%s"\n' "$P" "$remote" "$dest" ;;
    '\Backups\link.txt')
      ln -s /etc/hostname "$dest"
      printf '%s[+] File "%s" was downloaded to "%s"\n' "$P" "$remote" "$dest" ;;
    '\Backups\cut.kdbx')
      printf 'half' > "$dest"
      printf '%s[-] Error writing file "%s" from share "%s": STATUS_CONNECTION_RESET\n' "$P" "$remote" "$share" ;;
    '\Backups\quiet.kdbx')
      printf 'half' > "$dest"
      printf '%s[+] File "%s" was downloaded to "%s"\n' "$P" "$remote" "$dest" ;;
    '\Backups\endless.bin')
      i=0
      while [ $i -lt 300 ]; do head -c 4096 /dev/zero >> "$dest"; i=$((i+1)); sleep 0.1; done ;;
    '\Backups\big.bak')
      head -c 4096 /dev/zero > "$dest"
      printf '%s[+] File "%s" was downloaded to "%s"\n' "$P" "$remote" "$dest" ;;
    *)
      printf '%s[-] Error writing file "%s" from share "%s": STATUS_OBJECT_NAME_NOT_FOUND\n' "$P" "$remote" "$share" ;;
  esac
  exit 0
fi
case "$dir" in
  '')
    thead
    row d 0 "Fri Dec 18 16:02:05 2026" "."
    row d 0 "Fri Dec 18 16:02:05 2026" ".."
    row d 0 "Mon Dec 14 02:00:11 2026" "Backups"
    row d 0 "Tue Dec  1 07:30:02 2026" "Payroll"
    row d 0 "Tue Dec  1 07:30:02 2026" "--put-file x"
    row f 282 "Sun Mar  2 08:00:00 2025" "desktop.ini" ;;
  'Backups')
    thead
    row d 0 "Fri Dec 18 16:02:31 2026" 'Backups\.'
    row d 0 "Fri Dec 18 16:02:31 2026" 'Backups\..'
    if [ -f "$here/GEN" ]; then
      row f 2048 "Mon Dec 21 02:00:09 2026" 'Backups\new.bak'
      row f 10 "Sat Dec 19 17:48:20 2026" 'Backups\vault.kdbx'
    else
      row f 1024 "Mon Dec  7 02:00:09 2026" 'Backups\old.bak'
      row f 10 "Fri Oct  2 13:21:55 2026" 'Backups\vault.kdbx'
      row f 5 "Fri Oct  2 13:21:55 2026" '\Windows\evil'
    fi ;;
  '--put-file x')
    thead
    row d 0 "Fri Dec 18 16:02:31 2026" '--put-file x\.'
    row f 1 "Fri Oct  2 13:21:55 2026" '--put-file x\inner.txt' ;;
  *)
    printf "%s[-] Error enumerating '%s\\*': SMB SessionError: STATUS_ACCESS_DENIED\n" "$P" "$dir" ;;
esac
"#;

const SCAN: &[u8] = b"# Nmap 7.94 scan initiated as: nmap -oG - 127.0.0.3\n\
Host: 127.0.0.3 (fs01.corp.localhost)\tStatus: Up\n\
Host: 127.0.0.3 (fs01.corp.localhost)\tPorts: 21/open/tcp//ftp///, 445/open/tcp//microsoft-ds///\n";

fn scratch(name: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "hexe-mapsrc-{name}-{}-{}-{}",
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
    nxc: PathBuf,
    store: AssetStore,
    jobs: JobManager,
    host: Host,
    smb: Service,
    cred: CredentialRef,
    grants: std::sync::Mutex<Grants>,
}

async fn fixture(name: &str) -> Fixture {
    let dir = scratch(name);
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    install(&bin, "nxc", FAKE_NXC);
    let nxc = resolve(&bin, "nxc");
    let store = AssetStore::open(dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    store
        .import_bytes("fs01.gnmap", SCAN.to_vec())
        .await
        .unwrap();
    let host = store.hosts().await.unwrap().remove(0);
    let smb = store
        .services(Some(host.id))
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.port == 445)
        .unwrap();
    let root = dir.join("jobs");
    std::fs::create_dir_all(&root).unwrap();
    let config = JobsConfig {
        temp_dir: Some(root),
        ..JobsConfig::default()
    };
    let jobs = JobManager::open(config, Some(store.clone())).await;
    Fixture {
        dir,
        nxc,
        store,
        jobs,
        host,
        smb,
        cred: CredentialRef {
            id: CredentialId::from_bytes([7; 16]),
            label: "backup".into(),
            kind: CredKind::Password,
            username: "svc_backup".into(),
            domain: "CORP".into(),
            key_file: None,
            hosts: Vec::new(),
            has_secret: true,
            created: String::new(),
            updated: String::new(),
        },
        grants: std::sync::Mutex::new(Grants::default()),
    }
}

impl Fixture {
    fn evidence(&self) -> PathBuf {
        self.dir.join("project").join(EVIDENCE_DIR)
    }

    /// The job for `what` on `Finance$`, confirmed.
    fn request(&self, what: What) -> JobRequest {
        let mut grants = self.grants.lock().unwrap();
        let sources = hexe_core::rtree::source::SourceRegistry::default();
        let prepared = browse::prepare(
            &Request {
                host: &self.host,
                service: &self.smb,
                kind: hexe_core::rtree::RootKind::SmbShare,
                share: "Finance$",
                account: Account::Credential(&self.cred),
                what,
            },
            &Env {
                policy: &AlwaysAllow,
                program: &self.nxc,
                grants: &grants,
                sources: &sources,
            },
        )
        .unwrap();
        prepared
            .job_request(Confirmed::Yes, Some(Secret::new(CANARY)), &mut grants)
            .unwrap()
    }

    fn list(&self, dir: &[&str]) -> JobRequest {
        self.request(What::List {
            dir: dir.iter().map(|d| (*d).to_owned()).collect(),
        })
    }

    fn get(&self, path: &[&str], max_bytes: u64) -> JobRequest {
        self.get_sized(path, max_bytes, None)
    }

    /// A download of a file the listing gave a size for.
    fn get_sized(&self, path: &[&str], max_bytes: u64, size: Option<u64>) -> JobRequest {
        let evidence_root = self.evidence();
        self.request(What::Get {
            path: path.iter().map(|d| (*d).to_owned()).collect(),
            evidence_root,
            max_bytes,
            size,
        })
    }

    async fn run(&self, req: JobRequest) -> JobSummary {
        let job = self.jobs.submit_vetted(req, &AlwaysAllow).await.unwrap();
        let start = Instant::now();
        loop {
            let rows = self.jobs.list(100).await.unwrap();
            if let Some(s) = rows.into_iter().find(|s| s.id == job) {
                if s.state.is_finished() {
                    return s;
                }
            }
            assert!(start.elapsed() < LIMIT, "job did not finish");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn output(&self, job: JobId) -> String {
        String::from_utf8_lossy(&self.jobs.record(job).await.unwrap().output).into_owned()
    }

    async fn root(&self) -> Root {
        self.store
            .rtree_roots(Some(self.smb.id))
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.name == "Finance$")
            .unwrap()
    }

    async fn children(&self, dir: &[&str]) -> Vec<Node> {
        let root = self.root().await;
        let dir: Vec<String> = dir.iter().map(|d| (*d).to_owned()).collect();
        let id = self
            .store
            .rtree_resolve(root.id, dir)
            .await
            .unwrap()
            .unwrap();
        self.store.rtree_children(id, 0, 100).await.unwrap()
    }
}

fn names(nodes: &[Node]) -> Vec<&str> {
    nodes.iter().map(|n| n.name.as_str()).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn folders_are_listed_one_per_job_into_the_store_and_a_relist_marks_changes() {
    let fx = fixture("list").await;
    let req = fx.list(&[]);
    assert!(req.meta.private_home);
    let top = fx.run(req).await;
    assert_eq!(top.state, JobState::Done, "{top:?}");
    let out = fx.output(top.id).await;
    // The run's clock is UTC, the names arrived as single arguments, and
    // the secret went by file and was scrubbed from what is kept.
    assert!(
        out.contains("env: TZ=UTC share=Finance$ dir= remote="),
        "{out}"
    );
    assert!(
        !out.contains("UNEXPECTED-ARG") && !out.contains("LEAKED-IN-ARGV"),
        "{out}"
    );
    assert!(
        !out.contains("WRONG-SECRET") && !out.contains(CANARY),
        "{out}"
    );
    assert!(
        top.display_command.contains("--share=Finance$"),
        "{}",
        top.display_command
    );
    assert!(!top.display_command.contains(CANARY));

    let kids = fx.children(&[]).await;
    assert_eq!(
        names(&kids),
        ["--put-file x", "Backups", "Payroll", "desktop.ini"]
    );
    // 2026-12-14 02:00:11 UTC.
    assert_eq!(kids[1].mtime, Some(1_797_213_611));
    assert!(kids
        .iter()
        .all(|n| n.listed.is_none() && n.change.is_none()));
    let listed = fx
        .store
        .rtree_node(fx.root().await.top)
        .await
        .unwrap()
        .unwrap();
    let info = listed.listed.unwrap();
    assert_eq!(info.job, Some(top.id));
    assert_eq!(info.identity.as_deref(), Some("corp\\svc_backup"));
    assert_eq!(info.outcome, Outcome::Complete);

    // A folder whose name reads like an option is listed as a folder.
    let odd = fx.run(fx.list(&["--put-file x"])).await;
    let out = fx.output(odd.id).await;
    assert!(out.contains("dir=--put-file x remote="), "{out}");
    assert!(!out.contains("UNEXPECTED-ARG"), "{out}");
    assert_eq!(names(&fx.children(&["--put-file x"]).await), ["inner.txt"]);

    // A row outside the asked folder is refused; the listing is partial.
    fx.run(fx.list(&["Backups"])).await;
    let kids = fx.children(&["Backups"]).await;
    assert_eq!(names(&kids), ["old.bak", "vault.kdbx"]);
    let root = fx.root().await;
    let backups = fx
        .store
        .rtree_resolve(root.id, vec!["Backups".into()])
        .await
        .unwrap()
        .unwrap();
    let node = fx.store.rtree_node(backups).await.unwrap().unwrap();
    assert_eq!(node.listed.unwrap().outcome, Outcome::Partial);

    // The first whole listing has no baseline, so nothing is `+`; but what
    // this account saw in the cut listing and is not there now is `−`.
    std::fs::write(fx.nxc.parent().unwrap().join("GEN"), b"2").unwrap();
    fx.run(fx.list(&["Backups"])).await;
    let kids = fx.children(&["Backups"]).await;
    let marks: Vec<(&str, Option<Change>)> =
        kids.iter().map(|n| (n.name.as_str(), n.change)).collect();
    assert_eq!(
        marks,
        [
            ("new.bak", None),
            ("old.bak", Some(Change::Gone)),
            ("vault.kdbx", None),
        ]
    );
    assert_eq!(fx.root().await.changed, 1);
    // The re-list after that compares with it: the same folder, no marks,
    // and the gone file is no longer drawn.
    fx.run(fx.list(&["Backups"])).await;
    let kids = fx.children(&["Backups"]).await;
    assert_eq!(names(&kids), ["new.bak", "vault.kdbx"]);
    assert!(kids.iter().all(|n| n.change.is_none()));

    // A refused folder: the job is done, the folder says why, no children.
    let denied = fx.run(fx.list(&["Payroll"])).await;
    assert_eq!(denied.state, JobState::Done);
    let payroll = fx
        .store
        .rtree_resolve(root.id, vec!["Payroll".into()])
        .await
        .unwrap()
        .unwrap();
    let node = fx.store.rtree_node(payroll).await.unwrap().unwrap();
    assert_eq!(node.denied.as_deref(), Some("STATUS_ACCESS_DENIED"));
    assert!(node.listed.is_none());

    // The tree survives a reload of the project file.
    drop(fx.jobs);
    let again = AssetStore::open(fx.dir.join("assets.sqlite"), AssetOptions::default())
        .await
        .unwrap();
    let roots = again.rtree_roots(None).await.unwrap();
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].changed, 0);
    assert_eq!(roots[0].name, "Finance$");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_download_lands_in_the_evidence_folder_with_its_hash_and_nowhere_else() {
    let fx = fixture("get").await;
    fx.run(fx.list(&["Backups"])).await;
    let req = fx.get(&["Backups", "vault.kdbx"], 1024);
    let job = fx.run(req).await;
    assert_eq!(job.state, JobState::Done, "{job:?}");
    assert_eq!(job.error, None);
    let out = fx.output(job.id).await;
    assert!(
        out.contains("remote=\\Backups\\vault.kdbx local=download.bin"),
        "{out}"
    );
    let file = fx.evidence().join("127.0.0.3/Finance$/Backups/vault.kdbx");
    assert_eq!(std::fs::read(&file).unwrap(), b"kdbx-bytes");
    let vault = fx
        .children(&["Backups"])
        .await
        .into_iter()
        .find(|n| n.name == "vault.kdbx")
        .unwrap();
    let d = vault.download.unwrap();
    // sha256("kdbx-bytes")
    use sha2::Digest as _;
    let want: String = sha2::Sha256::digest(b"kdbx-bytes")
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(d.sha256, want);
    assert_eq!(d.len, 10);
    assert_eq!(d.file, "127.0.0.3/Finance$/Backups/vault.kdbx");
    assert_eq!(d.identity.as_deref(), Some("corp\\svc_backup"));

    // A second download never overwrites the first.
    fx.run(fx.get(&["Backups", "vault.kdbx"], 1024)).await;
    assert!(fx
        .evidence()
        .join("127.0.0.3/Finance$/Backups/vault.1.kdbx")
        .is_file());
    assert_eq!(std::fs::read(&file).unwrap(), b"kdbx-bytes");

    // nxc says the file is not there: the job names the status, no file.
    let missing = fx.run(fx.get(&["Backups", "nope.txt"], 1024)).await;
    assert_eq!(
        missing.error.as_deref(),
        Some("not downloaded: STATUS_OBJECT_NAME_NOT_FOUND")
    );
    assert!(!fx
        .evidence()
        .join("127.0.0.3/Finance$/Backups/nope.txt")
        .exists());

    // The tool left a link where the download should be: not followed.
    let link = fx.run(fx.get(&["Backups", "link.txt"], 1024)).await;
    assert!(
        link.error
            .as_deref()
            .unwrap()
            .contains("not a regular file"),
        "{link:?}"
    );
    assert!(!fx
        .evidence()
        .join("127.0.0.3/Finance$/Backups/link.txt")
        .exists());

    // Over the cap: nothing is kept.
    let big = fx.run(fx.get(&["Backups", "big.bak"], 1024)).await;
    assert!(
        big.error.as_deref().unwrap().contains("download cap"),
        "{big:?}"
    );
    assert!(!fx
        .evidence()
        .join("127.0.0.3/Finance$/Backups/big.bak")
        .exists());

    // Exactly the two kept files exist under the evidence folder, and the
    // job directories are gone.
    let mut kept = Vec::new();
    let mut stack = vec![fx.evidence()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let e = e.unwrap();
            if e.file_type().unwrap().is_dir() {
                stack.push(e.path());
            } else {
                kept.push(e.file_name().to_string_lossy().into_owned());
            }
        }
    }
    kept.sort();
    assert_eq!(kept, ["vault.1.kdbx", "vault.kdbx"]);
    assert_eq!(std::fs::read_dir(fx.dir.join("jobs")).unwrap().count(), 0);
}

/// RT1: the server decides how much it sends, so the cap holds while the
/// tool runs, not only once it has exited.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_download_over_the_cap_is_stopped_while_it_runs() {
    let fx = fixture("endless").await;
    let start = Instant::now();
    let job = fx.run(fx.get(&["Backups", "endless.bin"], 1024)).await;
    // The fake writes for 30 s; its first write passes the cap.
    assert!(start.elapsed() < Duration::from_secs(10), "ran to the end");
    assert_eq!(job.state, JobState::Failed, "{job:?}");
    assert!(
        job.error.as_deref().unwrap().contains("download cap"),
        "{job:?}"
    );
    assert!(!fx
        .evidence()
        .join("127.0.0.3/Finance$/Backups/endless.bin")
        .exists());
    assert_eq!(std::fs::read_dir(fx.dir.join("jobs")).unwrap().count(), 0);
}

/// RT3: a transfer the tool reports as broken, or one shorter than the
/// listing said, is kept under a name that says so and never recorded as
/// the file's download.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_short_transfer_is_marked_incomplete_and_is_no_evidence() {
    let fx = fixture("cut").await;
    let (cut, quiet) = (["Backups", "cut.kdbx"], ["Backups", "quiet.kdbx"]);
    for (req, name, why) in [
        (fx.get(&cut, 1024), "cut.kdbx", "STATUS_CONNECTION_RESET"),
        (
            fx.get_sized(&quiet, 1024, Some(10)),
            "quiet.kdbx",
            "4 of 10 bytes",
        ),
    ] {
        let job = fx.run(req).await;
        let error = job.error.clone().unwrap_or_default();
        assert!(
            error.starts_with("incomplete") && error.contains(why),
            "{job:?}"
        );
        let dir = fx.evidence().join("127.0.0.3/Finance$/Backups");
        assert!(!dir.join(name).exists());
        assert_eq!(
            std::fs::read(dir.join(format!("{name}.incomplete"))).unwrap(),
            b"half"
        );
        let parsed = fx.jobs.record(job.id).await.unwrap().parsed;
        assert!(parsed.is_empty(), "{parsed:?}");
    }
    // The size the listing gave, all of it: good evidence.
    let job = fx.run(fx.get_sized(&quiet, 1024, Some(4))).await;
    assert_eq!(job.error, None);
}

/// RT8: listing a folder whose name is the password works, and the secret
/// is still in nothing that is stored.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_folder_named_like_the_password_can_be_listed() {
    let fx = fixture("named").await;
    let mut req = fx.list(&["Backups"]);
    // The fake prints `Backups\…` in every row.
    let secret = Secret::new("Backups");
    req.meta.redactions = hexe_core::creds::scrub_list(&secret, "pw", "svc", "");
    let job = fx.run(req).await;
    assert_eq!(job.state, JobState::Done, "{job:?}");
    assert!(names(&fx.children(&["Backups"]).await).contains(&"vault.kdbx"));
    assert!(!fx.output(job.id).await.contains("Backups\\vault"));
}

/// RT9: after a restart only the command would be left of a download, and
/// running it again would fetch the file and drop it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stored_download_is_not_run_again_without_its_evidence_step() {
    let fx = fixture("rerun").await;
    let mut grants = Grants::default();
    let sources = hexe_core::rtree::source::SourceRegistry::default();
    let req = browse::prepare(
        &Request {
            host: &fx.host,
            service: &fx.smb,
            kind: hexe_core::rtree::RootKind::SmbShare,
            share: "Finance$",
            account: Account::Guest,
            what: What::Get {
                path: vec!["Backups".into(), "vault.kdbx".into()],
                evidence_root: fx.evidence(),
                max_bytes: 1024,
                size: None,
            },
        },
        &Env {
            policy: &AlwaysAllow,
            program: &fx.nxc,
            grants: &grants,
            sources: &sources,
        },
    )
    .unwrap()
    .job_request(Confirmed::Yes, None, &mut grants)
    .unwrap();
    let job = fx.run(req).await;
    assert_eq!(job.error, None);
    // This session still has all of it.
    let again = fx.jobs.rerun_request(job.id).await.unwrap();
    assert!(again.meta.collect.is_some());
    // A second manager on the same store: what a restart sees.
    let later = JobManager::open(JobsConfig::default(), Some(fx.store.clone())).await;
    assert!(later.rerun_request(job.id).await.is_err());
}

/// MAP-SRC2: `nxc ftp --get` names the file it writes after the remote
/// one. A remote file named like one of the job's own files (`output`)
/// must neither overwrite it nor be mistaken for it: the run gets a new,
/// empty working directory and the download is taken from there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_ftp_download_cannot_collide_with_the_jobs_own_files() {
    let fx = fixture("ftp-get").await;
    let ftp = fx
        .store
        .services(Some(fx.host.id))
        .await
        .unwrap()
        .into_iter()
        .find(|s| s.port == 21)
        .unwrap();
    let sources = hexe_core::rtree::source::SourceRegistry::default();
    for name in ["output", "home", "report.pdf"] {
        let mut grants = Grants::default();
        let job = browse::prepare(
            &Request {
                host: &fx.host,
                service: &ftp,
                kind: hexe_core::rtree::RootKind::Ftp,
                share: "/",
                account: Account::Credential(&fx.cred),
                what: What::Get {
                    path: vec!["pub".into(), name.into()],
                    evidence_root: fx.evidence(),
                    max_bytes: 1024,
                    size: None,
                },
            },
            &Env {
                policy: &AlwaysAllow,
                program: &fx.nxc,
                grants: &grants,
                sources: &sources,
            },
        )
        .unwrap()
        .job_request(Confirmed::Yes, Some(Secret::new(CANARY)), &mut grants)
        .unwrap();
        let done = fx.run(job).await;
        assert_eq!(done.state, JobState::Done, "{done:?}");
        assert_eq!(done.error, None, "{name}");
        // The job's own output survived and shows where the tool ran.
        let out = fx.output(done.id).await;
        assert!(
            out.contains(&format!(
                "ftp: cwd=ftp-download entries=0 remote=pub/{name}"
            )),
            "{out}"
        );
        assert!(
            !out.contains("LEAKED-IN-ARGV") && !out.contains(CANARY),
            "{out}"
        );
        // The evidence is the remote file, not one of the job's.
        let mut found = Vec::new();
        let mut stack = vec![fx.evidence()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                if e.path().is_dir() {
                    stack.push(e.path());
                } else if e.file_name().to_str() == Some(name) {
                    found.push(e.path());
                }
            }
        }
        assert_eq!(found.len(), 1, "{name}: {found:?}");
        assert_eq!(std::fs::read(&found[0]).unwrap(), b"ftp-bytes");
    }
}
