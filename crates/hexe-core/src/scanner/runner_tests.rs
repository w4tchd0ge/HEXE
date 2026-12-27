//! Runner tests that need the crate's insides (TX-REV #7): a payload's
//! recipe runs on a blocking thread, never on the async worker, and a
//! payload its recipe fails on is still skipped and counted.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::ThreadId;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use super::check::{Check, NoFileResolver};
use super::outcome::Verdict;
use super::runner::{InsertionTarget, ScanRunner};
use crate::http::HttpMessage;
use crate::net::{Client, ClientConfig, Scheme, Target};
use crate::ops::{Args, ArgsError, OpDef, OpError, OpGroup, OpMeta, OpRegistry, Operation};
use crate::recipe::{Profile, Recipe, RecipeOp};
use crate::send::SendEngine;

/// A test operation that notes the thread it ran on.
#[derive(Debug)]
struct Where(Arc<Mutex<Vec<ThreadId>>>);

impl Operation for Where {
    fn id(&self) -> &str {
        "where"
    }
    fn apply_within(&self, input: &[u8], _limit: usize) -> Result<Vec<u8>, OpError> {
        if let Ok(mut seen) = self.0.lock() {
            seen.push(std::thread::current().id());
        }
        Ok(input.to_vec())
    }
}

struct WhereDef(Arc<Mutex<Vec<ThreadId>>>);

impl OpDef for WhereDef {
    fn meta(&self) -> OpMeta<'_> {
        OpMeta {
            id: "where",
            title: "Where",
            group: OpGroup::Text,
            help: "Notes the thread it runs on",
            description: "Test only.",
            names: &[],
            keywords: &[],
            args: &[],
            flow: false,
            plugin: false,
            checks: &[],
        }
    }
    fn build(&self, _args: &Args) -> Result<Box<dyn Operation>, ArgsError> {
        Ok(Box::new(Where(self.0.clone())))
    }
}

/// A server that answers `ok` to every request and counts the requests
/// whose bytes hold `marker`.
async fn server(marker: &'static [u8]) -> (std::net::SocketAddr, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = hits.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let counted = counted.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                if buf
                    .get(..n)
                    .is_some_and(|b| b.windows(marker.len()).any(|w| w == marker))
                {
                    counted.fetch_add(1, Ordering::SeqCst);
                }
                let _ = stream
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                    )
                    .await;
            });
        }
    });
    (addr, hits)
}

fn check(payloads: &str, recipe: &str) -> Check {
    let text = format!(
        r#"
        [check]
        id = "t"
        kind = "single"
        payloads = {payloads}
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["never-there"]
        [check.run]
        calibrate = false
        {recipe}
        "#
    );
    Check::from_toml(text.as_bytes(), &NoFileResolver).expect("check loads")
}

fn runner() -> ScanRunner {
    ScanRunner::new(SendEngine::new(
        Client::new(ClientConfig::default()).expect("client"),
    ))
}

fn at(addr: std::net::SocketAddr) -> InsertionTarget {
    InsertionTarget::template(
        Target::new(Scheme::Http, addr.ip().to_string(), addr.port()),
        HttpMessage::request(
            b"GET /?q={{payload.transformed}} HTTP/1.1\r\nHost: h\r\n\r\n".to_vec(),
        ),
    )
}

/// On a one-thread runtime the recipe still runs on another thread: the
/// async worker is never the one doing a payload's recipe work.
#[tokio::test(flavor = "current_thread")]
async fn a_payload_recipe_runs_off_the_async_worker() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let ops = OpRegistry::with(vec![Arc::new(WhereDef(seen.clone()))]).expect("fresh id");
    let mut recipe = Recipe::new("where");
    recipe.operations.push(RecipeOp::new("where"));
    let built = recipe.build(&ops, Profile::Payload).expect("builds");
    let check = check(r#"["a", "b"]"#, "").with_built_recipe(built);
    let (addr, _) = server(b"q=").await;
    let report = runner()
        .run(&check, &at(addr), "scan-1", &CancellationToken::new())
        .await
        .expect("runs");
    assert_eq!(report.verdict, Verdict::NotMatched);
    let worker = std::thread::current().id();
    let seen = seen.lock().map(|s| s.clone()).unwrap_or_default();
    assert_eq!(seen.len(), 2, "once per payload");
    assert!(seen.iter().all(|t| *t != worker), "{seen:?} vs {worker:?}");
}

/// A payload the recipe fails on is not sent; the rest are; the verdict
/// counts it (unchanged by the move off the worker).
#[tokio::test(flavor = "current_thread")]
async fn a_payload_the_recipe_fails_on_is_skipped_and_counted() {
    let check = check(
        r#"["4142", "zz", "4344"]"#,
        "[[check.recipe.steps]]\nop = \"hex-decode\"",
    );
    let (addr, sent) = server(b"q=AB").await;
    let report = runner()
        .run(&check, &at(addr), "scan-1", &CancellationToken::new())
        .await
        .expect("runs");
    match &report.verdict {
        Verdict::Inconclusive { reason } => assert!(
            reason.starts_with("the recipe failed on 1 payload(s), which were not sent"),
            "{reason}"
        ),
        other => panic!("{other:?}"),
    }
    assert_eq!(sent.load(Ordering::SeqCst), 1, "the first payload went");
    assert_eq!(report.requests_sent, 2, "two of three payloads were sent");
}

/// FIRSTRUN: with active checks off the runner refuses a probe check
/// before anything is sent, and runs it again once they are on; the
/// switches are live (one shared policy).
#[tokio::test]
async fn the_class_policy_refuses_before_any_send() {
    use super::error::ScanError;
    use super::gate::ClassPolicy;

    let (addr, hits) = server(b"GET /").await;
    let policy = ClassPolicy::new(false, false);
    let runner = runner().with_policy(policy.clone());
    assert!(runner.has_policy());
    let active = check(r#"["a", "b"]"#, "");
    let cancel = CancellationToken::new();

    let refused = runner.run(&active, &at(addr), "s1", &cancel).await;
    assert!(
        matches!(&refused, Err(ScanError::ActiveOff { check }) if check == "t"),
        "{refused:?}"
    );
    assert_eq!(hits.load(Ordering::SeqCst), 0, "nothing may be sent");

    policy.set(true, false);
    let report = runner
        .run(&active, &at(addr), "s2", &cancel)
        .await
        .expect("runs with active checks on");
    assert!(!matches!(report.verdict, Verdict::Matched(_)));
    let sent = hits.load(Ordering::SeqCst);
    assert!(sent >= 2, "both payloads were sent: {sent}");

    // An intrusive check needs its own switch too, and active on.
    let intrusive = Check::from_toml(
        active
            .source_text()
            .replace(
                "kind = \"single\"",
                "kind = \"single\"\nclass = \"intrusive\"",
            )
            .as_bytes(),
        &NoFileResolver,
    )
    .expect("intrusive check loads");
    assert!(intrusive.is_intrusive());
    let refused = runner.run(&intrusive, &at(addr), "s3", &cancel).await;
    assert!(
        matches!(refused, Err(ScanError::IntrusiveOff { .. })),
        "{refused:?}"
    );
    policy.set(false, true);
    let refused = runner.run(&intrusive, &at(addr), "s4", &cancel).await;
    assert!(
        matches!(refused, Err(ScanError::ActiveOff { .. })),
        "intrusive needs active on: {refused:?}"
    );
    assert_eq!(
        hits.load(Ordering::SeqCst),
        sent,
        "the refusals sent nothing"
    );
    assert!(!policy.intrusive() && !policy.offers(&intrusive) && !policy.offers(&active));
}

/// FIRSTRUN (review point 4): the switch is asked before every request,
/// so turning active checks off stops a running check at its next send.
#[tokio::test]
async fn switching_active_off_stops_a_running_check() {
    use super::error::ScanError;
    use super::gate::ClassPolicy;

    let policy = ClassPolicy::new(true, false);
    // A target that turns the switch off as its first request arrives.
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let hits = Arc::new(AtomicUsize::new(0));
    let (counted, switch) = (hits.clone(), policy.clone());
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = vec![0u8; 8192];
            let _ = stream.read(&mut buf).await;
            counted.fetch_add(1, Ordering::SeqCst);
            switch.set(false, false);
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .await;
        }
    });
    let runner = runner().with_policy(policy.clone());
    let active = check(r#"["a", "b", "c", "d"]"#, "");
    let cancel = CancellationToken::new();
    let stopped = runner.run(&active, &at(addr), "s1", &cancel).await;
    assert!(
        matches!(&stopped, Err(ScanError::ActiveOff { check }) if check == "t"),
        "{stopped:?}"
    );
    assert_eq!(
        hits.load(Ordering::SeqCst),
        1,
        "nothing was sent after the switch went off"
    );
}
