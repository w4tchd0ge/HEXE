//! Runner integration tests: real child processes, but only `sh`/`printf`/
//! `sleep` — never a real security tool, never the network.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used)] // test code: failures should be loud

#[path = "../src/test_clock.rs"]
mod test_clock;

use std::sync::Arc;
use std::time::Duration;

use hexe_core::tools::{
    AlwaysAllow, AlwaysConfirm, CommandSpec, Confirmation, Decision, Discovery, DiscoveryKind,
    ExitInfo, GenericTool, GenericToolConfig, OutputFormat, Presence, RunHandle, TargetPolicy,
    Tool, ToolError, ToolEvent, ToolOptions, ToolRunner, ToolTarget,
};

const LIMIT: Duration = Duration::from_secs(10);

fn sh(script: &str) -> CommandSpec {
    CommandSpec::new("sh").arg("-c").arg(script)
}

/// Collects every event until the channel closes (bounded by `LIMIT`).
async fn drain(handle: &mut RunHandle) -> Vec<ToolEvent> {
    let mut events = Vec::new();
    let collect = async {
        while let Some(ev) = handle.next_event().await {
            events.push(ev);
        }
    };
    tokio::time::timeout(LIMIT, collect)
        .await
        .expect("run did not finish in time");
    events
}

fn stdout(events: &[ToolEvent]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|e| match e {
            ToolEvent::Stdout(l) => Some(l.as_str()),
            _ => None,
        })
        .collect()
}

fn stderr(events: &[ToolEvent]) -> Vec<&str> {
    events
        .iter()
        .filter_map(|e| match e {
            ToolEvent::Stderr(l) => Some(l.as_str()),
            _ => None,
        })
        .collect()
}

fn exit(events: &[ToolEvent]) -> ExitInfo {
    match events.last() {
        Some(ToolEvent::Exited(info)) => *info,
        other => panic!("last event is not Exited: {other:?}"),
    }
}

#[tokio::test]
async fn streams_lines_and_reports_nonzero_exit() {
    let runner = ToolRunner::default();
    let mut h = runner
        .spawn(&sh(
            "echo one; echo two >&2; printf 'cr\\r\\n'; printf three; exit 3",
        ))
        .unwrap();
    let events = drain(&mut h).await;
    assert_eq!(stdout(&events), ["one", "cr", "three"]);
    assert_eq!(stderr(&events), ["two"]);
    let info = exit(&events);
    assert_eq!(info.code, Some(3));
    assert!(!info.success && !info.cancelled);

    let out = h.wait().await.unwrap();
    assert_eq!(out.stdout.bytes, b"one\ncr\r\nthree");
    assert!(!out.stdout.truncated);
    assert_eq!(out.exit, info);
}

/// QA-1746: a tool never sees HEXE's API key — not even when a spec names
/// it (the jobs and Run ▸ paths both spawn through here).
#[tokio::test]
async fn a_tool_never_sees_the_apprentice_api_key() {
    let runner = ToolRunner::default();
    let mut spec = sh("printf '%s\\n' \"${HEXE_APPRENTICE_API_KEY:-unset}\"");
    spec.env
        .push(("HEXE_APPRENTICE_API_KEY".into(), "sk-QA1746-CANARY".into()));
    let mut h = runner.spawn(&spec).unwrap();
    let events = drain(&mut h).await;
    assert_eq!(stdout(&events), ["unset"]);
}

#[tokio::test]
async fn non_utf8_output_is_lossy_not_fatal() {
    let runner = ToolRunner::default();
    let mut h = runner.spawn(&sh("printf '\\377abc\\n'")).unwrap();
    let events = drain(&mut h).await;
    assert_eq!(stdout(&events), ["\u{FFFD}abc"]);
    assert!(exit(&events).success);
}

#[tokio::test]
async fn long_lines_are_split() {
    let runner = ToolRunner {
        max_line: 4,
        ..ToolRunner::default()
    };
    let mut h = runner.spawn(&sh("printf abcdefghij")).unwrap();
    let events = drain(&mut h).await;
    assert_eq!(stdout(&events), ["abcd", "efgh", "ij"]);
}

#[tokio::test]
async fn capture_truncates_at_limit() {
    let runner = ToolRunner {
        capture_limit: 10,
        ..ToolRunner::default()
    };
    let h = runner.spawn(&sh("printf 0123456789abcdef")).unwrap();
    let out = tokio::time::timeout(LIMIT, h.wait())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(out.stdout.bytes, b"0123456789");
    assert!(out.stdout.truncated);
    assert!(out.exit.success);
}

#[tokio::test]
async fn cancel_kills_the_child() {
    let runner = ToolRunner::default();
    let mut h = runner.spawn(&sh("echo started; exec sleep 30")).unwrap();
    let first = tokio::time::timeout(LIMIT, h.next_event()).await.unwrap();
    assert_eq!(first, Some(ToolEvent::Stdout("started".into())));
    h.cancel();
    let events = drain(&mut h).await;
    let info = exit(&events);
    assert!(info.cancelled);
    assert!(!info.success);
    assert_eq!(info.signal, Some(9));
}

#[tokio::test]
async fn canceller_works_while_waiting() {
    let runner = ToolRunner::default();
    let h = runner.spawn(&sh("exec sleep 30")).unwrap();
    let canceller = h.canceller();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        canceller.cancel();
    });
    let out = tokio::time::timeout(LIMIT, h.wait())
        .await
        .unwrap()
        .unwrap();
    assert!(out.exit.cancelled);
}

#[tokio::test]
async fn background_grandchild_does_not_hang_the_run() {
    let runner = ToolRunner {
        drain_grace: Duration::from_millis(200),
        ..ToolRunner::default()
    };
    // `sleep` inherits stdout and keeps the pipe open after `sh` exits.
    let mut h = runner.spawn(&sh("echo hi; sleep 3 &")).unwrap();
    let events = drain(&mut h).await;
    assert_eq!(stdout(&events), ["hi"]);
    assert!(events.iter().any(|e| matches!(e, ToolEvent::Error(_))));
    assert!(exit(&events).success);
}

#[tokio::test]
async fn dropping_the_handle_kills_the_child() {
    let runner = ToolRunner::default();
    // It sleeps longer than the loop below waits: only a kill ends it in time.
    let h = runner.spawn(&sh("exec sleep 120")).unwrap();
    let pid = h.pid().unwrap().to_string();
    drop(h);
    let alive = || {
        std::process::Command::new("kill")
            .args(["-0", &pid])
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    };
    for _ in 0..test_clock::polls(50) {
        if !alive() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("child {pid} still alive after handle drop");
}

#[tokio::test]
async fn missing_binary_is_a_spawn_error() {
    let runner = ToolRunner::default();
    let err = runner
        .spawn(&CommandSpec::new("hexe-definitely-not-a-real-binary-7f3a"))
        .unwrap_err();
    assert!(matches!(err, ToolError::Spawn { .. }), "{err:?}");
}

fn echo_tool(finding: DiscoveryKind) -> GenericTool {
    GenericTool::new(
        "echo",
        GenericToolConfig {
            name: None,
            binary: "sh".into(),
            // `$0` is the substituted target: one argv entry, never shell-parsed.
            args: vec![
                "-c".into(),
                "printf '%s\\n' \"$0\" 10.0.0.7".into(),
                "{target}".into(),
            ],
            output: OutputFormat::Lines,
            finding,
            field: None,
            install_hint: Some("comes with your OS".into()),
            version_args: None,
        },
    )
    .unwrap()
}

#[derive(Debug)]
struct Fixed(Decision);

impl TargetPolicy for Fixed {
    fn check(&self, _host: &str) -> Decision {
        self.0
    }
}

#[tokio::test]
async fn policy_gates_launch() {
    let runner = ToolRunner::default();
    let tool = echo_tool(DiscoveryKind::Host);
    let target = ToolTarget::many(["a.example", "b.example"]).unwrap();
    let opts = ToolOptions::default();

    let p = runner
        .prepare(&tool, &target, &opts, &AlwaysConfirm)
        .unwrap();
    assert_eq!(p.decision(), Decision::NeedsConfirmation);
    assert_eq!(p.host_decisions().len(), 2);
    assert!(matches!(
        runner.launch(&p, Confirmation::NotConfirmed),
        Err(ToolError::NotPermitted(Decision::NeedsConfirmation))
    ));
    let h = runner.launch(&p, Confirmation::Confirmed).unwrap();
    assert!(h.wait().await.unwrap().exit.success);

    let p = runner
        .prepare(&tool, &target, &opts, &Fixed(Decision::Denied))
        .unwrap();
    assert!(matches!(
        runner.launch(&p, Confirmation::Confirmed),
        Err(ToolError::NotPermitted(Decision::Denied))
    ));

    let p = runner.prepare(&tool, &target, &opts, &AlwaysAllow).unwrap();
    assert_eq!(p.decision(), Decision::Allowed);
    assert!(runner.launch(&p, Confirmation::NotConfirmed).is_ok());
}

#[tokio::test]
async fn generic_tool_end_to_end() {
    let runner = ToolRunner::default();
    let tool: Arc<dyn Tool> = Arc::new(echo_tool(DiscoveryKind::Host));
    let target = ToolTarget::parse("http://a.example/it's here").unwrap();
    let p = runner
        .prepare(
            tool.as_ref(),
            &target,
            &ToolOptions::default(),
            &AlwaysAllow,
        )
        .unwrap();
    assert_eq!(
        p.command_line(),
        "sh -c 'printf '\\''%s\\n'\\'' \"$0\" 10.0.0.7' 'http://a.example/it'\\''s here'"
    );
    let h = runner.launch(&p, Confirmation::NotConfirmed).unwrap();
    let out = h.wait().await.unwrap();
    let bytes = runner.results(p.spec(), out).await.unwrap();
    let result = tool.parse(&bytes.bytes).unwrap();
    assert_eq!(
        tool.into_discoveries(&result),
        [
            Discovery::host_from("http://a.example/it's here"),
            Discovery::host_from("10.0.0.7")
        ]
    );
}

#[tokio::test]
async fn detect_reports_missing_with_hint() {
    let mut cfg = echo_tool(DiscoveryKind::Note).config().clone();
    cfg.binary = "hexe-definitely-not-a-real-binary-7f3a".into();
    let tool = GenericTool::new("missing", cfg).unwrap();
    let presence = hexe_core::tools::detect(&tool, Duration::from_secs(1)).await;
    assert_eq!(
        presence,
        Presence::Missing {
            hint: "comes with your OS".into()
        }
    );

    let sh_tool = echo_tool(DiscoveryKind::Note);
    let presence = hexe_core::tools::detect(&sh_tool, Duration::from_secs(2)).await;
    assert!(matches!(presence, Presence::Present { .. }), "{presence:?}");
}

/// L2 (QA-187): a `\r` starts the line over. Redraws are announced live
/// (CSI still in: the jobs pipeline strips it), only the last redraw
/// becomes a line, and the capture keeps every byte.
#[tokio::test]
async fn carriage_returns_redraw_the_line_and_capture_stays_raw() {
    let runner = ToolRunner::default();
    let mut h = runner
        .spawn(&sh("printf '\\r\\033[2Kone'; sleep 0.3; \
             printf '\\r\\033[2Ktwo'; sleep 0.3; printf '\\nnext\\r\\n'"))
        .unwrap();
    let events = drain(&mut h).await;
    let live: Vec<&str> = events
        .iter()
        .filter_map(|e| match e {
            ToolEvent::StdoutLive(l) => Some(l.as_str()),
            _ => None,
        })
        .collect();
    assert!(live.contains(&"\u{1b}[2Kone"), "{events:?}");
    assert!(live.contains(&"\u{1b}[2Ktwo"), "{events:?}");
    assert_eq!(stdout(&events), ["\u{1b}[2Ktwo", "next"]);
    let out = h.wait().await.unwrap();
    assert_eq!(
        out.stdout.bytes,
        b"\r\x1b[2Kone\r\x1b[2Ktwo\nnext\r\n".as_slice()
    );
}

/// L2 review: a line redrawn 100 000 times without a newline produces no
/// lines, only live redraws, and nothing (line or live) is ever longer
/// than `max_line`, even when a redraw is; a CSI split across reads is
/// joined before the line ends, so the jobs pipeline can strip it whole.
#[tokio::test]
async fn endless_redraws_stay_bounded_and_split_escapes_rejoin() {
    let runner = ToolRunner {
        max_line: 16,
        ..ToolRunner::default()
    };
    let script = "i=0; while [ $i -lt 100000 ]; do printf '\\r%d' $i; i=$((i+1)); done; \
        printf '\\r%040d' 7; printf '\\r\\033['; sleep 0.2; printf '1mred\\n'";
    let mut h = runner.spawn(&sh(script)).unwrap();
    let events = drain(&mut h).await;
    for e in &events {
        if let ToolEvent::Stdout(l) | ToolEvent::StdoutLive(l) = e {
            assert!(l.len() <= 16, "{l:?}");
        }
    }
    let lines = stdout(&events);
    // The 40-digit redraw is over the cap: it is split into lines (16 +
    // 16), the rest (8 bytes) is overwritten; no counter redraw is a line.
    assert_eq!(
        lines,
        ["0000000000000000", "0000000000000000", "\u{1b}[1mred"],
        "{lines:?}"
    );
    assert!(events
        .iter()
        .any(|e| matches!(e, ToolEvent::StdoutLive(l) if l == "\u{1b}[")));
    assert!(h.wait().await.unwrap().exit.success);
}

/// L2 QA: a redrawn line announces a bounded preview, cut on a character
/// boundary, however long the line grows; the line itself stays whole.
#[tokio::test]
async fn live_previews_of_long_lines_are_capped() {
    let runner = ToolRunner::default();
    let mut h = runner
        .spawn(&sh("printf '\\r'; i=0; while [ $i -lt 600 ]; do \
             printf 'ééééééééé'; i=$((i+1)); done; sleep 0.3; echo"))
        .unwrap();
    let events = drain(&mut h).await;
    let live: Vec<&String> = events
        .iter()
        .filter_map(|e| match e {
            ToolEvent::StdoutLive(l) => Some(l),
            _ => None,
        })
        .collect();
    assert!(!live.is_empty(), "{events:?}");
    for l in &live {
        assert!(l.len() <= hexe_core::tools::MAX_LIVE, "{}", l.len());
        assert!(!l.contains('\u{fffd}'), "cut inside a character");
    }
    assert_eq!(stdout(&events).concat().chars().count(), 5400);
}
