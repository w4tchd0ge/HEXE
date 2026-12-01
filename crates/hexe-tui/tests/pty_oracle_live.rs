//! Live Oracle check against a real interactsh server (K5 manual
//! check, scripted). Ignored and gated: it registers with a third-party
//! server and makes DNS and HTTP requests to it, so it only runs with
//! `HEXE_LIVE_OAST=<server url>` set (e.g. `https://oast.fun`) and
//! `--ignored`. It accepts the privacy notice, copies a payload, resolves
//! it (`getent hosts`) and fetches it (`curl`), polls, checks the hits in
//! the tab and the detail pane, then starts a new client (deregistering
//! the one used) and quits. Screens are printed (`--nocapture`).

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used)] // test code

mod support;

use std::process::Command;
use std::time::{Duration, Instant};

use support::pty::Spawn;

const F5: &[u8] = b"\x1b[15~";

fn show(run: &support::pty::PtyRun, what: &str) {
    println!("==== {what} ====\n{}", run.screen_text());
}

/// Waits up to `limit` for `text`, pressing F5 every few seconds.
fn poll_until(run: &mut support::pty::PtyRun, text: &str, limit: Duration) -> bool {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        if run.screen_text().contains(text) {
            return true;
        }
        run.write(F5);
        std::thread::sleep(Duration::from_secs(3));
    }
    run.screen_text().contains(text)
}

#[test]
#[ignore = "talks to a real interactsh server; set HEXE_LIVE_OAST"]
fn live_interactsh_round_trip() {
    let Ok(server) = std::env::var("HEXE_LIVE_OAST") else {
        eprintln!("HEXE_LIVE_OAST not set; skipped");
        return;
    };
    let mut run = Spawn::hexe()
        .size(40, 130)
        .config(&format!(
            "[oracle]\nbackend = \"interactsh\"\nserver_url = \"{server}\"\n"
        ))
        .spawn();
    run.wait_for_text("Turn on Oracle?");
    show(&run, "privacy notice");
    run.write(b"\r");
    run.write(b"\x1bC"); // Alt+Shift+C: go to Oracle
    run.wait_for_text("✓");
    show(&run, "registered");
    run.write(b"\x1bc"); // Alt+C: copy a new payload
    run.wait_for_text("Copied new payload");
    let screen = run.screen_text();
    let payload = screen
        .lines()
        .find_map(|l| l.trim_start().strip_prefix("Payload  "))
        .and_then(|rest| rest.split_whitespace().next())
        .expect("payload bar")
        .to_owned();
    println!("payload: {payload}");
    let dns = Command::new("getent").args(["hosts", &payload]).output();
    println!("getent: {dns:?}");
    let http = Command::new("curl")
        .args(["-s", "-m", "15", "-o", "/dev/null", "-w", "%{http_code}"])
        .arg(format!("http://{payload}/x"))
        .output();
    println!("curl: {http:?}");
    let dns_seen = poll_until(&mut run, "DNS ", Duration::from_secs(45));
    let http_seen = poll_until(&mut run, "GET /x", Duration::from_secs(45));
    show(&run, "after the hits");
    run.write(b"G"); // newest
    std::thread::sleep(Duration::from_secs(2));
    show(&run, "newest selected");
    run.write(b"\r"); // focus the detail
    std::thread::sleep(Duration::from_secs(1));
    show(&run, "detail");
    // Reset: deregisters the client used here (asks first; y confirms).
    run.write(b"\x10"); // Ctrl+P
    std::thread::sleep(Duration::from_millis(500));
    run.write(b"new oracle client");
    std::thread::sleep(Duration::from_millis(500));
    run.write(b"\r");
    std::thread::sleep(Duration::from_millis(500));
    show(&run, "new client dialog");
    run.write(b"y");
    std::thread::sleep(Duration::from_secs(5));
    show(&run, "after reset");
    run.write(b"\x11"); // Ctrl+Q
    std::thread::sleep(Duration::from_millis(500));
    run.write(b"\r");
    let exit = run.wait_exit(Duration::from_secs(30));
    println!("exit: {exit:?}\nlog:\n{}", run.log());
    assert!(dns_seen, "no DNS hit appeared");
    assert!(http_seen, "no HTTP hit appeared");
}
