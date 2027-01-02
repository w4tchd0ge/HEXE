//! P0.5 script hooks: a `[[hook]]` naming a Rhai script in `scripts/`
//! beside its `hooks.toml`. The "done when" (a user script registered as a
//! post-receive hook emits a finding, as a flag of the recorded row) through
//! the real history store, the script API, the sandbox and its budgets, the
//! worker that keeps scripts off the insert task, the path rules, the scope
//! guard and the variable rules. The app-level run against a loopback
//! origin is `hexe-tui`'s `hooks::tests::a_script_hook_flags_a_cast_*`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "../src/test_clock.rs"]
mod test_clock;

use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use hexe_core::history::{HistoryId, HistoryStore, NewEntry, StoreOptions, ToolSource};
use hexe_core::hooks::script::QUEUE_JOBS;
use hexe_core::hooks::{
    set_enabled_in_toml, HookError, HookFile, HookObserver, HookOrigin, HookReport, HookSet,
    ScriptDir, SharedHooks,
};
use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use hexe_core::scope::{Scope, ScopeRule, SharedScope};
use hexe_core::vars::{SharedVars, VarFile, VarStore};

/// A project folder with `hooks.toml` and `scripts/<name>` files.
fn project(hooks: &str, scripts: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.toml");
    std::fs::write(&path, hooks).unwrap();
    std::fs::create_dir(dir.path().join("scripts")).unwrap();
    for (name, text) in scripts {
        std::fs::write(dir.path().join("scripts").join(name), text).unwrap();
    }
    (dir, path)
}

fn load(path: &Path) -> Result<HookFile, HookError> {
    let text = std::fs::read_to_string(path).unwrap();
    HookFile::from_toml_in(&text, &ScriptDir::beside(path))
}

fn shared(file: HookFile) -> SharedHooks {
    SharedHooks::new(HookSet {
        global: HookFile::default(),
        project: file,
        ..HookSet::default()
    })
}

fn collect(hooks: &SharedHooks) -> Arc<Mutex<Vec<HookReport>>> {
    let got = Arc::new(Mutex::new(Vec::new()));
    let sink = got.clone();
    hooks.set_sink(Arc::new(move |r| sink.lock().unwrap().push(r)));
    got
}

/// [`collect`], with the script worker held inside its first report until
/// the returned sender is dropped. `ScriptsDropped` passes: the inserting
/// side sends that one.
fn collect_held(hooks: &SharedHooks) -> (Arc<Mutex<Vec<HookReport>>>, mpsc::Sender<()>) {
    let got = Arc::new(Mutex::new(Vec::new()));
    let sink = got.clone();
    let (release, held) = mpsc::channel::<()>();
    let held = Mutex::new(held);
    hooks.set_sink(Arc::new(move |r| {
        if !matches!(r, HookReport::ScriptsDropped { .. }) {
            // Returns once the sender is gone, then at once every time.
            let _ = held.lock().unwrap().recv();
        }
        sink.lock().unwrap().push(r);
    }));
    (got, release)
}

fn scope_of(host: &str) -> SharedScope {
    SharedScope::new(Scope::new().include(ScopeRule::host(host).unwrap()))
}

fn target(host: &str) -> Target {
    Target::new(Scheme::Http, host, 8080)
}

async fn store_with(observer: HookObserver) -> HistoryStore {
    let store = HistoryStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap();
    store.set_insert_observer(Arc::new(observer));
    store
}

const RESPONSE: &[u8] =
    b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 21\r\n\r\n<p>DEBUG=true here</p>";

async fn insert(store: &HistoryStore, host: &str) -> HistoryId {
    let req = format!("GET /admin?x=1 HTTP/1.1\r\nHost: {host}\r\nX-Probe: yes\r\n\r\n");
    let rows = store
        .insert(vec![NewEntry::new(
            ToolSource::Recast,
            target(host),
            HttpMessage::request(req.into_bytes()),
            Some(HttpMessage::response(RESPONSE.to_vec())),
        )])
        .await
        .unwrap();
    rows[0].id
}

/// Waits until `pred` holds over the reports (the worker is a thread).
async fn wait_for(
    reports: &Mutex<Vec<HookReport>>,
    pred: impl Fn(&[HookReport]) -> bool,
) -> Vec<HookReport> {
    // 60 s: ends a hang, measures nothing (a passing wait returns at once).
    for _ in 0..6000 {
        {
            let got = reports.lock().unwrap();
            if pred(&got) {
                return got.clone();
            }
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    reports.lock().unwrap().clone()
}

fn flags(reports: &[HookReport], hook: &str) -> Vec<(HistoryId, hexe_core::hooks::HookFlag)> {
    reports
        .iter()
        .filter_map(|r| match r {
            HookReport::Flagged { row, flag } if flag.hook == hook => Some((*row, flag.clone())),
            _ => None,
        })
        .collect()
}

fn faults(reports: &[HookReport], hook: &str) -> Vec<(String, bool)> {
    reports
        .iter()
        .filter_map(|r| match r {
            HookReport::ScriptFault {
                hook: h,
                reason,
                stopped,
                ..
            } if h == hook => Some((reason.clone(), *stopped)),
            _ => None,
        })
        .collect()
}

const FLAG_DEBUG: &str = r#"
// Flags a response that leaks a debug switch, at its byte range.
fn post_receive(ex) {
    if ex.response == () { return []; }
    if ex.response.status != 200 { return []; }
    let at = find_bytes(ex.response.raw, "DEBUG=true");
    if at < 0 { return []; }
    [finding("Debug mode on", "medium", "response", at, at + 10)]
}
"#;

const ONE_HOOK: &str =
    "[[hook]]\nid = \"flag-debug\"\non = \"post-receive\"\nscript = \"flag-debug.rhai\"\n";

/// The "done when": a user script registered as a post-receive hook emits
/// a finding, reported as a flag of the recorded row with its span; off,
/// it runs no more.
#[tokio::test]
async fn a_post_receive_script_emits_a_finding_as_a_flag_of_the_row() {
    let (_dir, path) = project(ONE_HOOK, &[("flag-debug.rhai", FLAG_DEBUG)]);
    let hooks = shared(load(&path).unwrap());
    let reports = collect(&hooks);
    let store = store_with(HookObserver::new(hooks.clone()).with_scope(scope_of("app.test"))).await;
    let row = insert(&store, "app.test").await;
    let got = wait_for(&reports, |r| !flags(r, "flag-debug").is_empty()).await;
    let f = flags(&got, "flag-debug");
    assert_eq!(f.len(), 1, "{got:?}");
    assert_eq!(f[0].0, row);
    assert_eq!(f[0].1.title, "Debug mode on");
    assert_eq!(f[0].1.severity, hexe_core::findings::Severity::Medium);
    assert_eq!(f[0].1.side, hexe_core::findings::Side::Response);
    let span = f[0].1.span.clone();
    assert_eq!(RESPONSE.get(span), Some(&b"DEBUG=true"[..]));

    // Off: nothing.
    hooks.update(|s| {
        s.set_enabled(HookOrigin::Project, "flag-debug", false);
    });
    insert(&store, "app.test").await;
    // On again: the one worker takes exchanges in order, so once this row's
    // flag is in, the row before it would have had its own.
    hooks.update(|s| {
        s.set_enabled(HookOrigin::Project, "flag-debug", true);
    });
    let last = insert(&store, "app.test").await;
    let got = wait_for(&reports, |r| {
        flags(r, "flag-debug").iter().any(|(id, _)| *id == last)
    })
    .await;
    let rows: Vec<HistoryId> = flags(&got, "flag-debug").iter().map(|(r, _)| *r).collect();
    assert_eq!(rows, [row, last], "the row while it was off has no flag");
}

/// Every key and helper of the script API (v1) a script reads.
#[tokio::test]
async fn the_script_api_reads_the_exchange() {
    let script = r#"
fn post_receive(ex) {
    let r = ex.request;
    let s = ex.response;
    let parts = [
        ex.api, ex.row > 0, ex.tool, ex.scheme, ex.host, ex.port, ex.url,
        r.method, r.path, r.target, header(r, "x-PROBE"), r.header("host"), header(r, "nope") == (),
        r.raw.len() == r.len, r.truncated,
        s.status, s.headers["content-type"], s.body.len(), type_of(s.raw), ex.vars.len(),
    ];
    print("never on the terminal");
    debug("nor this");
    let t = "";
    for (p, i) in parts {
        if i > 0 { t += "|"; }
        t += p.to_string();
    }
    finding(t, "low")
}
"#;
    let (_dir, path) = project(ONE_HOOK, &[("flag-debug.rhai", script)]);
    let hooks = shared(load(&path).unwrap());
    let reports = collect(&hooks);
    let store = store_with(HookObserver::new(hooks.clone()).with_scope(scope_of("app.test"))).await;
    insert(&store, "app.test").await;
    let got = wait_for(&reports, |r| !flags(r, "flag-debug").is_empty()).await;
    let f = flags(&got, "flag-debug");
    assert_eq!(
        f.first().map(|(_, f)| f.title.as_str()),
        Some(
            "1|true|recast|http|app.test|8080|http://app.test:8080/admin?x=1|GET|/admin|/admin?x=1|yes|\
             app.test|true|true|false|200|text/html|22|blob|0"
        ),
        "{got:?}"
    );
    assert!(faults(&got, "flag-debug").is_empty(), "{got:?}");
}

/// The scope guard, both ways: without `host` a script sees only in-scope
/// exchanges (strictly: an empty scope has none); with `host` it sees that
/// host's exchanges whatever the scope.
#[tokio::test]
async fn the_scope_guard_holds_both_ways() {
    let always = "fn post_receive(ex) { finding(\"seen \" + ex.host, \"info\") }";
    let file = "[[hook]]\nid = \"any\"\non = \"post-receive\"\nscript = \"a.rhai\"\n\
                [[hook]]\nid = \"named\"\non = \"post-receive\"\nhost = \"out.test\"\nscript = \"a.rhai\"\n";
    let (_dir, path) = project(file, &[("a.rhai", always)]);
    let hooks = shared(load(&path).unwrap());
    let reports = collect(&hooks);
    let store = store_with(HookObserver::new(hooks.clone()).with_scope(scope_of("in.test"))).await;
    let inside = insert(&store, "in.test").await;
    let outside = insert(&store, "out.test").await;
    let other = insert(&store, "other.test").await;
    // The one worker takes exchanges in order: with this row's flag in, the
    // rows before it are done.
    let last = insert(&store, "out.test").await;
    let got = wait_for(&reports, |r| flags(r, "named").len() == 2).await;
    let any: Vec<HistoryId> = flags(&got, "any").into_iter().map(|(r, _)| r).collect();
    let named: Vec<HistoryId> = flags(&got, "named").into_iter().map(|(r, _)| r).collect();
    assert_eq!(any, vec![inside], "in scope only: {got:?}");
    assert_eq!(named, vec![outside, last], "its own host, out of scope too");
    assert!(!any.contains(&other) && !named.contains(&other));

    // An empty scope (and no scope at all) puts nothing in scope.
    for observer in [
        HookObserver::new(hooks.clone()).with_scope(SharedScope::new(Scope::new())),
        HookObserver::new(hooks.clone()),
    ] {
        reports.lock().unwrap().clear();
        let store = store_with(observer).await;
        insert(&store, "in.test").await;
        insert(&store, "out.test").await;
        insert(&store, "out.test").await;
        // The second row's flag: everything before it is done.
        let got = wait_for(&reports, |r| flags(r, "named").len() == 2).await;
        assert!(flags(&got, "any").is_empty(), "{got:?}");
        assert_eq!(flags(&got, "named").len(), 2, "{got:?}");
    }
}

/// Variables, both ways: a `host`-filtered script hook reads the user's
/// variables for that host (a target-scoped one included); one without
/// `host` reads none.
#[tokio::test]
async fn variables_reach_only_a_host_filtered_script() {
    let script = r#"
fn post_receive(ex) {
    let keys = ex.vars.keys();
    keys.sort();
    let joined = "";
    for (k, i) in keys {
        if i > 0 { joined += ","; }
        joined += k;
    }
    finding(keys.len() + ":" + joined + ":" + (ex.vars.token ?? "-"), "info")
}
"#;
    let file = "[[hook]]\nid = \"open\"\non = \"post-receive\"\nscript = \"v.rhai\"\n\
                [[hook]]\nid = \"named\"\non = \"post-receive\"\nhost = \"app.test\"\nscript = \"v.rhai\"\n";
    let (_dir, path) = project(file, &[("v.rhai", script)]);
    let hooks = shared(load(&path).unwrap());
    let reports = collect(&hooks);
    let vars = VarFile::from_toml(
        "[vars]\ntoken = \"t0k3n\"\nuser = \"alice\"\n[target.\"http://app.test:8080\"]\ntoken = \"narrow\"\n",
    )
    .unwrap();
    let vars = SharedVars::new(VarStore {
        global: VarFile::default(),
        project: vars,
    });
    let store = store_with(
        HookObserver::new(hooks.clone())
            .with_scope(scope_of("app.test"))
            .with_vars(vars),
    )
    .await;
    insert(&store, "app.test").await;
    let got = wait_for(&reports, |r| {
        !flags(r, "open").is_empty() && !flags(r, "named").is_empty()
    })
    .await;
    assert_eq!(flags(&got, "open")[0].1.title, "0::-", "{got:?}");
    // The narrowest value wins; no engine-reserved `target.*` name.
    assert_eq!(
        flags(&got, "named")[0].1.title,
        "2:token,user:narrow",
        "{got:?}"
    );
}

/// The sandbox: each hostile script is bounded, reported with its hook id
/// and reason, and skipped; the hook after it in the file still runs; three
/// faults stop a hook for the session; 10,000 findings are cut to 32.
#[tokio::test]
async fn hostile_scripts_are_bounded_reported_and_do_not_stop_the_others() {
    let cases: &[(&str, &str, &str)] = &[
        ("spin", "fn post_receive(ex) { loop { } }", "operations"),
        (
            "grow",
            "fn post_receive(ex) { let s = \"xxxxxxxx\"; loop { s += s; } }",
            "string",
        ),
        (
            "big-blob",
            "fn post_receive(ex) { let b = blob(100000000); [] }",
            "",
        ),
        ("throw", "fn post_receive(ex) { throw \"boom\"; }", "boom"),
        ("divide", "fn post_receive(ex) { let x = 1 / 0; [] }", ""),
        ("file", "fn post_receive(ex) { open_file(\"/etc/passwd\") }", "open_file"),
        ("process", "fn post_receive(ex) { system(\"id\") }", "system"),
        ("net", "fn post_receive(ex) { http_get(\"http://x\") }", "http_get"),
        ("env", "fn post_receive(ex) { env(\"HOME\") }", "env"),
        ("sleep", "fn post_receive(ex) { sleep(10) }", "sleep is not available"),
        ("sleep-float", "fn post_receive(ex) { sleep(10.0) }", "sleep is not available"),
        (
            "import",
            "fn post_receive(ex) { import \"os\" as os; [] }",
            "",
        ),
        // Unbounded recursion: Rhai's call-depth limit (32) answers before
        // the worker thread's stack runs out (QA review, P0.5).
        (
            "recurse",
            "fn r(n) { r(n + 1) } fn post_receive(ex) { r(0) }",
            "Stack overflow",
        ),
        ("wrong-type", "fn post_receive(ex) { 42 }", "returned"),
        ("no-title", "fn post_receive(ex) { [#{ severity: \"low\" }] }", "title"),
        // 10,000 findings: the script's own size limits stop it first.
        (
            "flood",
            "fn post_receive(ex) { let out = []; for i in 0..10000 { out.push(finding(\"n\", \"info\")); } out }",
            "",
        ),
    ];
    let mut file = String::new();
    let mut scripts: Vec<(String, String)> = Vec::new();
    for (id, src, _) in cases {
        file.push_str(&format!(
            "[[hook]]\nid = \"{id}\"\non = \"post-receive\"\nscript = \"{id}.rhai\"\n"
        ));
        scripts.push((format!("{id}.rhai"), (*src).to_owned()));
    }
    file.push_str(
        "[[hook]]\nid = \"many\"\non = \"post-receive\"\nscript = \"many.rhai\"\n\
         [[hook]]\nid = \"good\"\non = \"post-receive\"\nscript = \"good.rhai\"\n",
    );
    scripts.push((
        "many.rhai".into(),
        "fn post_receive(ex) { let out = []; for i in 0..1000 { out.push(finding(\"n\", \"info\")); } out }"
            .into(),
    ));
    scripts.push((
        "good.rhai".into(),
        "fn post_receive(ex) { finding(\"fine\", \"info\") }".into(),
    ));
    let refs: Vec<(&str, &str)> = scripts
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let (_dir, path) = project(&file, &refs);
    let hooks = shared(load(&path).unwrap());
    let (reports, release) = collect_held(&hooks);
    let store = store_with(HookObserver::new(hooks.clone()).with_scope(scope_of("app.test"))).await;

    // Inserts never wait for scripts: these return while the worker is held
    // at its first report (else this hangs).
    for _ in 0..3 {
        insert(&store, "app.test").await;
    }
    assert!(reports.lock().unwrap().is_empty(), "the worker was held");
    drop(release);
    let got = wait_for(&reports, |r| flags(r, "good").len() == 3).await;
    assert_eq!(
        flags(&got, "good").len(),
        3,
        "the last hook still ran: {got:?}"
    );
    for (id, _, why) in cases {
        let f = faults(&got, id);
        assert_eq!(f.len(), 3, "{id}: {got:?}");
        assert!(f[0].0.contains(why), "{id}: {:?}", f[0].0);
        assert_eq!(
            f.iter().map(|(_, s)| *s).collect::<Vec<_>>(),
            [false, false, true],
            "{id}: the third fault stops it"
        );
        assert!(flags(&got, id).is_empty(), "{id}");
    }
    // 1,000 findings: 32 kept per exchange, the cut reported once per
    // session, not once per call (UX review, P0.5).
    assert_eq!(flags(&got, "many").len(), 3 * 32, "{got:?}");
    let capped = |r: &[HookReport]| {
        r.iter()
            .filter(|r| matches!(
                r,
                HookReport::ScriptCapped { hook, returned: 1000, kept: 32, .. } if hook == "many"
            ))
            .count()
    };
    assert_eq!(capped(&got), 1, "{got:?}");
    // Stopped for the session: a fourth exchange runs none of them.
    let set = hooks.get();
    let stopped = |id: &str| match &set.get(HookOrigin::Project, id).unwrap().action {
        hexe_core::hooks::HookAction::Script { script } => script.stopped(),
        _ => false,
    };
    assert!(stopped("spin") && stopped("throw") && !stopped("good"));
    let before = faults(&reports.lock().unwrap(), "spin").len();
    insert(&store, "app.test").await;
    wait_for(&reports, |r| flags(r, "good").len() == 4).await;
    assert_eq!(faults(&reports.lock().unwrap(), "spin").len(), before);
    assert_eq!(capped(&reports.lock().unwrap()), 1, "still once");
    // A Reload compiles the scripts anew: the cut is reported once more.
    hooks.set(HookSet {
        global: HookFile::default(),
        project: load(&path).unwrap(),
        ..HookSet::default()
    });
    insert(&store, "app.test").await;
    let got = wait_for(&reports, |r| capped(r) == 2).await;
    assert_eq!(capped(&got), 2, "reported again after a reload: {got:?}");
}

/// A slow script never delays inserts: the worker queue takes a capped copy
/// and a full queue drops (and counts) the exchange instead of waiting.
/// The worker is held for the whole burst, so an insert that waited for it
/// would never return.
#[tokio::test]
async fn a_slow_script_never_delays_inserts() {
    const BURST: usize = 150;
    let slow = "fn post_receive(ex) { finding(\"slow\", \"info\") }";
    let (_dir, path) = project(ONE_HOOK, &[("flag-debug.rhai", slow)]);
    let hooks = shared(load(&path).unwrap());
    let (reports, release) = collect_held(&hooks);
    let store = store_with(HookObserver::new(hooks.clone()).with_scope(scope_of("app.test"))).await;
    let burst = async {
        for _ in 0..BURST {
            insert(&store, "app.test").await;
        }
    };
    // Only ends a hang: nothing here is measured.
    tokio::time::timeout(Duration::from_secs(60), burst)
        .await
        .expect("an insert waited for the held script worker");
    // The queue is full, plus the one exchange the worker may have taken.
    let dropped = usize::try_from(hooks.scripts_dropped()).unwrap();
    let kept = BURST - dropped;
    assert!(
        (QUEUE_JOBS..=QUEUE_JOBS + 1).contains(&kept),
        "{kept} exchanges kept"
    );
    assert!(
        reports
            .lock()
            .unwrap()
            .iter()
            .any(|r| matches!(r, HookReport::ScriptsDropped { total: 1 })),
        "the first drop is reported"
    );
    // Let go, every exchange that was queued is still run.
    drop(release);
    let got = wait_for(&reports, |r| flags(r, "flag-debug").len() == kept).await;
    assert_eq!(flags(&got, "flag-debug").len(), kept);
}

/// The path rules and load errors: each names the hook and its line, and
/// one bad script hook refuses the whole file.
#[test]
fn bad_script_paths_and_scripts_are_load_errors() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("outside.rhai");
    std::fs::write(&outside, "fn post_receive(ex) { [] }").unwrap();
    let cases: Vec<(String, &str)> = vec![
        (outside.display().to_string(), "absolute path"),
        ("../outside.rhai".into(), "leaves scripts/"),
        ("sub/../../outside.rhai".into(), "leaves scripts/"),
        ("link.rhai".into(), "leads out of the scripts/ folder"),
        ("big.rhai".into(), "larger than 64 KiB"),
        ("missing.rhai".into(), "not found"),
        ("notes.txt".into(), "not a `.rhai` file"),
        ("broken.rhai".into(), "does not compile"),
        ("noentry.rhai".into(), "defines no `fn post_receive(ex)`"),
        ("evil.rhai".into(), "does not compile"),
    ];
    for (name, why) in cases {
        let text = format!(
            "[[hook]]\nid = \"fine\"\non = \"post-receive\"\nmatch = \"x\"\n\n\
             [[hook]]\nid = \"s\"\non = \"post-receive\"\nscript = '{name}'\n"
        );
        let (pdir, path) = project(
            &text,
            &[
                ("broken.rhai", "fn post_receive(ex) {\n  let x = ;\n}"),
                ("noentry.rhai", "fn other(ex) { [] }"),
                ("evil.rhai", "fn post_receive(ex) { eval(\"1\") }"),
            ],
        );
        std::fs::write(
            pdir.path().join("scripts/big.rhai"),
            "// x\n".repeat(20 * 1024),
        )
        .unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, pdir.path().join("scripts/link.rhai")).unwrap();
        let err = load(&path).expect_err(&name).to_string();
        assert!(err.contains("line 6, hook `s`"), "{name}: {err}");
        assert!(err.contains(why), "{name}: {err}");
        if name == "broken.rhai" {
            assert!(err.contains("line 2"), "the script's own line: {err}");
        }
    }
    // A symlinked scripts/ folder is refused.
    #[cfg(unix)]
    {
        let (pdir, path) = project(ONE_HOOK, &[]);
        let real = tempfile::tempdir().unwrap();
        std::fs::write(real.path().join("flag-debug.rhai"), FLAG_DEBUG).unwrap();
        std::fs::remove_dir(pdir.path().join("scripts")).unwrap();
        std::os::unix::fs::symlink(real.path(), pdir.path().join("scripts")).unwrap();
        let err = load(&path).unwrap_err().to_string();
        assert!(err.contains("folder is a symlink"), "{err}");
    }
    // No scripts/ folder at all; scripts from text alone; pre-send scripts.
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("hooks.toml");
    std::fs::write(&path, ONE_HOOK).unwrap();
    assert!(load(&path)
        .unwrap_err()
        .to_string()
        .contains("no scripts/ folder"));
    assert!(HookFile::from_toml(ONE_HOOK)
        .unwrap_err()
        .to_string()
        .contains("scripts load only from a hooks.toml file"));
    let pre = "[[hook]]\nid = \"p\"\non = \"pre-send\"\nscript = \"a.rhai\"\n";
    assert!(HookFile::from_toml(pre)
        .unwrap_err()
        .to_string()
        .contains("pre-send scripts are not built yet"));
    let both = "[[hook]]\nid = \"p\"\non = \"post-receive\"\nmatch = \"x\"\nscript = \"a.rhai\"\n";
    assert!(HookFile::from_toml(both)
        .unwrap_err()
        .to_string()
        .contains("`match` does not go with `script`"));
}

/// A toggle re-validates the file by name only: no script is read or run,
/// and only the `enabled` value changes.
#[test]
fn a_script_hook_toggles_like_any_other() {
    let out = set_enabled_in_toml(ONE_HOOK, "flag-debug", false).unwrap();
    assert_eq!(out, format!("{ONE_HOOK}enabled = false\n"));
    let bad = ONE_HOOK.replace("flag-debug.rhai", "../x.rhai");
    assert!(set_enabled_in_toml(&bad, "flag-debug", false).is_err());
}

/// A script hook's menu summary names the script.
#[test]
fn a_script_hook_says_it_is_a_script() {
    let (_dir, path) = project(ONE_HOOK, &[("flag-debug.rhai", FLAG_DEBUG)]);
    let file = load(&path).unwrap();
    let hook = &file.hooks[0];
    assert_eq!(hook.summary(), "script flag-debug.rhai");
    assert_eq!(hook.phase(), hexe_core::hooks::HookPhase::PostReceive);
}

/// The example in docs/CONFIG.md ("Script hooks") is copy-pasteable: it
/// loads and flags as the docs say.
#[tokio::test]
async fn the_documented_example_script_works() {
    let docs =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/CONFIG.md"))
            .unwrap();
    let after = docs
        .split("`scripts/flag-debug.rhai`, complete:")
        .nth(1)
        .expect("the example");
    let script = after
        .split("```rust\n")
        .nth(1)
        .and_then(|s| s.split("```").next())
        .expect("its code block");
    // The hooks.toml block of the same section, as written (QA-2458).
    let toml = docs
        .split("### Script hooks")
        .nth(1)
        .and_then(|s| s.split("```toml\n").nth(1))
        .and_then(|s| s.split("```").next())
        .expect("the hooks.toml block");
    let (_dir, path) = project(toml, &[("flag-debug.rhai", script)]);
    let hooks = shared(load(&path).unwrap());
    let reports = collect(&hooks);
    let store = store_with(HookObserver::new(hooks.clone()).with_scope(scope_of("app.test"))).await;
    let row = insert(&store, "app.test").await;
    let got = wait_for(&reports, |r| !flags(r, "debug-page").is_empty()).await;
    let f = flags(&got, "debug-page");
    assert_eq!(f.len(), 1, "{got:?}");
    assert_eq!(f[0].0, row);
    assert_eq!(
        f[0].1.title,
        "Debug mode on at http://app.test:8080/admin?x=1"
    );
    assert_eq!(RESPONSE.get(f[0].1.span.clone()), Some(&b"DEBUG=true"[..]));
}

/// QA-2454: `find_bytes` is linear. One native call is one operation and
/// the time budget is only checked between operations, so the old window
/// scan (a 540 KB blob of `a` searched for 270 KB of `a` then `b`, about
/// 7×10^10 byte compares) ran for 1.5 s or more past the 250 ms budget per call.
/// Now the loop below is stopped by the budget within a fraction of a
/// second, and the results are unchanged (`0` for an empty needle, `-1`
/// when absent, the offset otherwise).
#[test]
fn find_bytes_is_linear_so_one_call_cannot_outrun_the_budget() {
    struct Text(&'static str);
    impl hexe_core::hooks::ScriptSource for Text {
        fn read(&self, _name: &str) -> Result<Option<String>, String> {
            Ok(Some(self.0.to_owned()))
        }
    }
    let ex = hexe_core::hooks::script::ScriptExchange::capture(
        HistoryId(1),
        &ToolSource::Recast,
        &target("app.test"),
        b"GET / HTTP/1.1\r\nHost: app.test\r\n\r\n",
        Some(RESPONSE),
    );
    let hook = "[[hook]]\nid = \"s\"\non = \"post-receive\"\nscript = \"s.rhai\"\n";
    let run = |script: &'static str| {
        let file = HookFile::from_toml_in(hook, &Text(script)).unwrap();
        // Processor time, as the budget counts it.
        let work = test_clock::Work::start();
        let out = hexe_core::hooks::script::run(&file.hooks[0], &ex, None);
        (out.map(|o| o.flags), work.cpu())
    };
    let (out, took) = run(
        "fn post_receive(ex) { let b = blob(540000, 97); let n = \"\"; n.pad(270000, 'a'); \
         n += \"b\"; loop { find_bytes(b, n); } }",
    );
    assert!(out.is_err(), "the budget stops it: {out:?}");
    assert!(took < Duration::from_millis(1000), "took {took:?}");
    let (out, _) = run(
        "fn post_receive(ex) { let b = ex.response.raw; \
         [finding(`${find_bytes(b, \"\")} ${find_bytes(b, \"nope\")} ${find_bytes(b, \"DEBUG\")}`, \"info\")] }",
    );
    let at = RESPONSE.windows(5).position(|w| w == b"DEBUG").unwrap();
    assert_eq!(out.unwrap()[0].title, format!("0 -1 {at}"));
}
