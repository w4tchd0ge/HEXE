//! The startup prompt and temporary projects in a real pty: the prompt
//! opens a temporary project that quitting deletes, `Esc` leaves without
//! opening anything, `--temp` skips the prompt, and Save project as…
//! moves the temporary project to a named one and restarts hexe in it.
//! Unix only (ptys, exec).

#![cfg(unix)]
#![allow(clippy::expect_used, clippy::unwrap_used)] // test code

mod support;

use std::path::{Path, PathBuf};
use std::time::Duration;

use support::pty::{assert_restored, Spawn};

/// Generous: a debug build on a loaded CI box.
const EXIT: Duration = Duration::from_secs(30);

/// The temporary project directories under `root`'s data directory.
fn temporaries(root: &Path) -> Vec<PathBuf> {
    match std::fs::read_dir(root.join("data/temporary")) {
        Ok(rd) => rd.filter_map(Result::ok).map(|e| e.path()).collect(),
        Err(_) => Vec::new(),
    }
}

#[test]
fn the_prompt_opens_a_temporary_project_that_quitting_deletes() {
    let mut run = Spawn::hexe().startup("prompt").spawn();
    run.wait_for_text("Open a project");
    run.wait_for_text("Temporary project");
    // Enter picks the first row: a temporary project.
    run.write(b"\r");
    run.wait_for_log("project opened");
    run.wait_for_text("Intercept off");
    assert!(run.log().contains("temporary=true"), "{}", run.diagnose());
    let temps = temporaries(run.root());
    assert_eq!(temps.len(), 1, "{}", run.diagnose());
    assert!(temps[0].join("project.toml").is_file());
    // The quit dialog says what quitting costs.
    run.write(b"\x11");
    run.wait_for_text("temporary project will be deleted");
    run.write(b"y");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_restored(&run);
    assert!(temporaries(run.root()).is_empty(), "{}", run.diagnose());
}

/// START-SIGN: with motion the prompt opens with the moving sign. Enter
/// during the start only skips it (no project opens); the next Enter
/// picks, and the shell takes over.
#[test]
fn the_moving_sign_is_skipped_by_enter_and_then_enter_opens() {
    let mut run = Spawn::hexe()
        .startup("prompt")
        .env_remove("NO_MOTION")
        .env_remove("NO_COLOR")
        .env("COLORTERM", "truecolor")
        .spawn();
    // The storm: something is on the screen, the picker is not.
    run.wait_for_text("Only test systems you own");
    assert!(
        !run.screen_text().contains("Open a project"),
        "{}",
        run.diagnose()
    );
    run.write(b"\r");
    run.wait_for_text("Open a project");
    run.wait_for_text("Temporary project");
    // The letters stand at rest over the picker. A piece of the E without a
    // gap: the effect behind the letters may draw in every gap.
    run.wait_for_text("\u{2592}\u{2588}\u{2588}\u{2588}\u{2588}\u{2592}");
    assert!(
        !run.log().contains("project opened"),
        "the skip opened nothing"
    );
    assert!(temporaries(run.root()).is_empty(), "{}", run.diagnose());
    std::thread::sleep(Duration::from_millis(600));
    run.write(b"\r");
    run.wait_for_log("project opened");
    run.wait_for_text("Intercept off");
    // The sign has faded out of the shell.
    let limit = Duration::from_secs(5);
    let began = std::time::Instant::now();
    while run.screen_text().contains("Open a project") {
        assert!(began.elapsed() < limit, "{}", run.diagnose());
        std::thread::sleep(Duration::from_millis(50));
    }
    run.write(b"\x11");
    run.wait_for_text("temporary project will be deleted");
    run.write(b"y");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_restored(&run);
}

#[test]
fn esc_at_the_prompt_quits_without_opening_a_project() {
    let mut run = Spawn::hexe().startup("prompt").spawn();
    run.wait_for_text("Open a project");
    run.write(b"\x1b");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_restored(&run);
    assert!(temporaries(run.root()).is_empty());
    assert!(!run.root().join("data/projects/default").exists());
    assert!(run.log().contains("startup prompt"), "{}", run.diagnose());
}

#[test]
fn temp_skips_the_prompt_and_save_as_keeps_the_project() {
    let mut run = Spawn::hexe().startup("prompt").arg("--temp").spawn();
    run.wait_for_text("Intercept off");
    assert!(!run.screen_text().contains("Open a project"));
    let temp = temporaries(run.root());
    assert_eq!(temp.len(), 1, "{}", run.diagnose());
    // Palette › Save project as… › a name › confirm.
    run.write(b"\x10");
    run.wait_for_text("Command palette");
    run.write(b"save project");
    run.wait_for_text("Save project as");
    run.write(b"\r");
    run.wait_for_text("Type a name");
    run.write(b"kept");
    run.wait_for_text("Save as kept");
    run.write(b"\r");
    run.wait_for_text("Save project as?");
    run.write(b"\r");
    // hexe restarts in the saved project and says so.
    run.wait_for_text("Saved project kept");
    let kept = run.root().join("data/projects/kept");
    let manifest = std::fs::read_to_string(kept.join("project.toml")).unwrap_or_default();
    assert!(manifest.contains("name = \"kept\""), "{manifest}");
    assert!(!temp[0].exists(), "{}", run.diagnose());
    run.write(b"\x11");
    run.wait_for_text("Quit hexe?");
    run.write(b"y");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    // A saved project is never deleted on quit.
    assert!(kept.join("project.toml").is_file());
    assert_restored(&run);
}

/// J3: on a first run the walkthrough opens after the startup prompt (the
/// project is chosen first); acknowledging it writes `[startup]
/// walkthrough_seen = true` into config.toml, so the next start skips it.
/// FIRSTRUN: the "Your setup" card sits between the statement and step 2.
#[test]
fn the_walkthrough_follows_the_prompt_and_is_remembered() {
    let mut run = Spawn::hexe().startup("prompt").first_run().spawn();
    run.wait_for_text("Open a project");
    assert!(!run.screen_text().contains("First-run walkthrough"));
    run.write(b"\r");
    run.wait_for_text("First-run walkthrough");
    run.wait_for_text("[ I understand ]");
    run.write(b"\r");
    // FIRSTRUN: "Your setup" comes next (it replaced the Your terminal
    // and Your colours steps); Enter takes it as shown.
    run.wait_for_text("Your setup");
    run.wait_for_text("[ Use these ]");
    // The card ignores `Enter` for its first 400 ms (a held key from the
    // statement must not answer it).
    std::thread::sleep(std::time::Duration::from_millis(600));
    run.write(b"\r");
    // The lens first start then asks how much help is wanted.
    run.wait_for_text("Welcome to HEXE");
    let config = run.root().join("cfg/config.toml");
    let deadline = std::time::Instant::now() + EXIT;
    while !std::fs::read_to_string(&config)
        .unwrap_or_default()
        .contains("walkthrough_seen = true")
        || !std::fs::read_to_string(&config)
            .unwrap_or_default()
            .contains("terminal_seen = true")
    {
        assert!(
            std::time::Instant::now() < deadline,
            "not written\n{}",
            run.diagnose()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    // Ctrl+Q passes through the walkthrough (a bare Esc right before it
    // would read as Alt+Ctrl+Q).
    run.write(b"\x11");
    run.wait_for_text("temporary project will be deleted");
    run.write(b"y");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
    assert_restored(&run);

    // The next start goes straight to the app.
    let config = std::fs::read_to_string(&config).unwrap_or_default();
    assert!(config.contains("mode = \"prompt\""), "{config}");
}

/// J3: `--temp` runs skip the walkthrough even when it was never seen.
#[test]
fn temp_runs_skip_the_walkthrough() {
    let mut run = Spawn::hexe().first_run().arg("--temp").spawn();
    run.wait_for_text("Intercept off");
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        !run.screen_text().contains("First-run walkthrough"),
        "{}",
        run.diagnose()
    );
    run.write(b"\x11");
    run.wait_for_text("temporary project will be deleted");
    run.write(b"y");
    let exit = run.wait_exit(EXIT);
    assert_eq!(exit.code, 0, "{exit:?}\n{}", run.diagnose());
}

/// CQ-9: with `NO_COLOR` the startup prompt stayed painted over the app
/// (`┏ Open a project ━…`, `▸ Checking…`, the title line) until the window
/// was resized: the app's own `Terminal` assumed a blank screen, and a
/// frame without colours leaves most cells at the default style, so they
/// were never sent. The screen is clean after the prompt at every depth.
#[test]
fn the_prompt_is_gone_from_the_screen_after_it_cq9() {
    let cases: [&[(&str, &str)]; 3] = [
        &[("NO_COLOR", "1")],
        &[("NO_COLOR", "1"), ("TERM", "xterm")],
        &[("COLORTERM", "truecolor")],
    ];
    for envs in cases {
        let mut spawn = Spawn::hexe().startup("prompt").env_remove("NO_COLOR");
        for (k, v) in envs {
            spawn = spawn.env(k, v);
        }
        let mut run = spawn.spawn();
        run.wait_for_text("Open a project");
        run.wait_for_text("Temporary project");
        run.write(b"\r");
        run.wait_for_log("project opened");
        run.wait_for_text("Intercept off");
        // Let the first frames settle, then look at what is on the screen.
        std::thread::sleep(Duration::from_millis(500));
        let screen = run.screen_text();
        for left in [
            "Open a project",
            "Checking",
            "HTTP EXploitation Engine",
            "Enter open",
            "Type to filter",
        ] {
            assert!(
                !screen.contains(left),
                "{envs:?}: `{left}` is still on the screen\n{screen}"
            );
        }
        assert!(screen.contains("Intercept off"), "{envs:?}\n{screen}");
        run.write(b"\x11");
        run.wait_for_text("temporary project will be deleted");
        run.write(b"y");
        let exit = run.wait_exit(EXIT);
        assert_eq!(exit.code, 0, "{envs:?}: {exit:?}\n{}", run.diagnose());
        assert_restored(&run);
    }
}
