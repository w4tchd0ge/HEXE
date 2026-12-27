//! Project wiring tests (V0): Recast tabs saved and restored through the
//! engine, a corrupt or oversized `recast.json`, and the switch check.

use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use hexe_core::http::HttpMessage;
use hexe_core::net::{Scheme, Target};
use hexe_core::project::recast_file::{self, MAX_RECAST_FILE};
use hexe_core::project::OpenMode;
use hexe_core::recast::RecastSet;
use tokio::sync::mpsc;

use super::notice::{self, EngineNotice};
use super::{DataPaths, Engine, EngineOptions, ProjectCheck, SHUTDOWN_BOUND};
use crate::action::Action;
use crate::tools::recast::Recast;
use crate::tools::{Lifecycle, ToolCx, ToolView};

type R = Result<(), Box<dyn std::error::Error>>;

use crate::testkit::engine::WAIT;

fn options(dir: &Path) -> EngineOptions {
    EngineOptions {
        paths: Some(DataPaths::under(dir)),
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

async fn start(dir: &Path) -> Result<(Engine, mpsc::Receiver<EngineNotice>), String> {
    let (tx, rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    let engine = Engine::start(options(dir), tx)
        .await
        .map_err(|e| e.to_string())?;
    Ok((engine, rx))
}

/// Reads notices until one satisfies `want`.
async fn wait_for(
    rx: &mut mpsc::Receiver<EngineNotice>,
    want: impl Fn(&EngineNotice) -> bool,
) -> Result<EngineNotice, String> {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(n)) if want(&n) => return Ok(n),
            Ok(Some(_)) => {}
            Ok(None) => return Err("channel closed".into()),
            Err(_) => return Err("timed out".into()),
        }
    }
}

fn two_tabs() -> RecastSet {
    let mut set = RecastSet::new();
    set.open_message(
        HttpMessage::request(b"GET /one HTTP/1.1\r\nHost: a.test\r\n\r\n".to_vec()),
        Target::new(Scheme::Https, "a.test", 443),
    );
    let b = set.open_blank();
    set.rename(b, Some("second".into()));
    set
}

fn recast_file(dir: &Path) -> std::path::PathBuf {
    DataPaths::under(dir).recast_file
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn recast_tabs_survive_a_restart() -> R {
    let dir = tempfile::tempdir()?;
    let (engine, _rx) = start(dir.path()).await?;
    let h = engine.handle();
    assert!(h.persists_recast());
    assert!(h.take_restored_recast().is_none());
    h.save_recast(RecastSet::new());
    h.save_recast(two_tabs());
    engine.shutdown(SHUTDOWN_BOUND).await;
    let file = recast_file(dir.path());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&file)?.permissions().mode() & 0o777,
            0o600
        );
    }
    let (engine, _rx) = start(dir.path()).await?;
    let h = engine.handle();
    let back = h.take_restored_recast().ok_or("nothing restored")?;
    assert_eq!(back.len(), 2);
    assert_eq!(back.tabs()[1].title(), "second");
    assert!(h.take_restored_recast().is_none(), "taken once");
    engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_renamed_project_folder_is_never_rebuilt_and_the_save_says_so() -> R {
    // CQ-1: `mv projects/CON projects/CON-moved` while open; the next scope
    // save re-created `projects/CON/` holding only `scope.toml` (later
    // `recast.json` and `apprentice/`) and the UI said "saved".
    let dir = tempfile::tempdir()?;
    let (engine, mut rx) = start(dir.path()).await?;
    let h = engine.handle();
    let project = DataPaths::under(dir.path()).project_dir;
    assert!(project.is_dir(), "the open project folder exists");
    let moved = project.with_file_name("moved");
    std::fs::rename(&project, &moved)?;

    h.set_scope(hexe_core::scope::Scope::default());
    let gone = "project folder is gone: reopen the project";
    let is_error = |n: &EngineNotice| matches!(n, EngineNotice::Error(_));
    // The folder's own notice (so no surface claims "saved" afterwards)
    // and the save's.
    let said =
        |n: &EngineNotice| matches!(n, EngineNotice::Error(_) | EngineNotice::ProjectGone(_));
    let mut seen = Vec::new();
    for _ in 0..2 {
        if let EngineNotice::Error(text) | EngineNotice::ProjectGone(text) =
            wait_for(&mut rx, said).await?
        {
            seen.push(text);
        }
    }
    assert!(
        seen.iter()
            .any(|t| *t == format!("Scope not saved · {gone}")),
        "{seen:?}"
    );
    // Advice first, the path last and cut in the middle: 80 columns, and
    // the end of the folder name survives.
    let said = seen
        .iter()
        .find(|t| t.starts_with("Project folder gone (moved?) · scope and tabs are not saved · "))
        .ok_or_else(|| format!("{seen:?}"))?;
    assert!(said.chars().count() <= 80, "{said}");
    assert!(said.ends_with("/default"), "{said}");
    assert!(!said.contains("Changes are not saved"), "{said}");
    h.save_recast(two_tabs());
    let text = match wait_for(&mut rx, is_error).await? {
        EngineNotice::Error(text) => text,
        _ => String::new(),
    };
    assert_eq!(text, format!("Recast tabs not saved · {gone}"));
    engine.shutdown(SHUTDOWN_BOUND).await;
    assert!(!project.exists(), "no second, manifest-less folder");
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_corrupt_recast_file_is_set_aside_with_a_warning() -> R {
    let dir = tempfile::tempdir()?;
    let file = recast_file(dir.path());
    std::fs::create_dir_all(file.parent().ok_or("no parent")?)?;
    std::fs::write(&file, b"{\"format\": \"hexe.recast\", garbage")?;
    let (engine, mut rx) = start(dir.path()).await?;
    let n = wait_for(
        &mut rx,
        |n| matches!(n, EngineNotice::Warning(t) if t.contains("recast.json")),
    )
    .await?;
    assert!(matches!(n, EngineNotice::Warning(t) if t.contains("kept as recast.json.bad")));
    let bad = file.with_file_name("recast.json.bad");
    assert!(bad.exists());
    let h = engine.handle();
    assert!(h.take_restored_recast().is_none());
    // Saving still works and never touches the set-aside copy.
    assert!(h.persists_recast());
    h.save_recast(two_tabs());
    engine.shutdown(SHUTDOWN_BOUND).await;
    assert!(matches!(
        recast_file::load(&file)?,
        recast_file::Loaded::Tabs(s) if s.len() == 2
    ));
    assert_eq!(
        std::fs::read(&bad)?,
        b"{\"format\": \"hexe.recast\", garbage"
    );
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_oversized_recast_file_is_kept_and_never_overwritten() -> R {
    let dir = tempfile::tempdir()?;
    let file = recast_file(dir.path());
    std::fs::create_dir_all(file.parent().ok_or("no parent")?)?;
    std::fs::File::create(&file)?.set_len(MAX_RECAST_FILE + 1)?;
    let (engine, mut rx) = start(dir.path()).await?;
    wait_for(
        &mut rx,
        |n| matches!(n, EngineNotice::Warning(t) if t.contains("Recast tabs not loaded")),
    )
    .await?;
    let h = engine.handle();
    assert!(!h.persists_recast());
    h.save_recast(two_tabs());
    engine.shutdown(SHUTDOWN_BOUND).await;
    assert_eq!(std::fs::metadata(&file)?.len(), MAX_RECAST_FILE + 1);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_recast_tool_restores_on_attach_and_saves_on_quit() -> R {
    let dir = tempfile::tempdir()?;
    let file = recast_file(dir.path());
    std::fs::create_dir_all(file.parent().ok_or("no parent")?)?;
    recast_file::save(&file, &two_tabs())?;
    let (engine, _rx) = start(dir.path()).await?;
    let mut tool = Recast::default();
    let mut cx = ToolCx::new(Some(engine.handle()));
    tool.on_attach(&mut cx);
    assert_eq!(tool.set().len(), 2);
    tool.handle(&Action::RecastNewTab, &mut cx);
    tool.on_quit(&mut cx);
    engine.shutdown(SHUTDOWN_BOUND).await;
    let recast_file::Loaded::Tabs(saved) = recast_file::load(&file)? else {
        return Err("no tabs saved".into());
    };
    assert_eq!(saved.len(), 3);
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_debounced_save_fires_from_the_timer() -> R {
    let dir = tempfile::tempdir()?;
    let (engine, _rx) = start(dir.path()).await?;
    let mut tool = Recast::default();
    let mut cx = ToolCx::new(Some(engine.handle()));
    tool.on_attach(&mut cx);
    tool.handle(&Action::RecastNewTab, &mut cx);
    assert!(tool.deadline().is_some(), "a change arms the save");
    // Past the debounce: the timer hands the snapshot over.
    let later = std::time::Instant::now() + Duration::from_secs(2);
    let mut cx = ToolCx::at(Some(engine.handle()), later);
    tool.on_tick(later, &mut cx);
    assert!(tool.deadline().is_none_or(|d| d > later));
    let file = recast_file(dir.path());
    let deadline = tokio::time::Instant::now() + WAIT;
    while !file.exists() {
        if tokio::time::Instant::now() > deadline {
            return Err("not saved".into());
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn check_project_answers_without_creating_anything() -> R {
    let dir = tempfile::tempdir()?;
    let (engine, mut rx) = start(dir.path()).await?;
    let h = engine.handle();
    let new = dir.path().join("projects").join("fresh");
    let id = h.check_project(ProjectCheck {
        path: new.clone(),
        mode: OpenMode::Create,
        parent_made_on_open: true,
    });
    let n = wait_for(
        &mut rx,
        |n| matches!(n, EngineNotice::ProjectChecked { request, .. } if *request == id),
    )
    .await?;
    assert!(matches!(n, EngineNotice::ProjectChecked { result: Ok(ref p), .. } if *p == new));
    assert!(!new.exists());
    let id = h.check_project(ProjectCheck {
        path: new,
        mode: OpenMode::Open,
        parent_made_on_open: false,
    });
    let n = wait_for(
        &mut rx,
        |n| matches!(n, EngineNotice::ProjectChecked { request, .. } if *request == id),
    )
    .await?;
    assert!(matches!(
        n,
        EngineNotice::ProjectChecked {
            result: Err(super::ProjectRefusal::NotFound(_)),
            ..
        }
    ));
    engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}

/// QA-67: a project opened by another hexe between the switch dialog and
/// Enter is caught by a second check before anything shuts down: hexe
/// stays, says why in a toast, and does not restart. Free, Enter switches.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lock_taken_after_the_dialog_keeps_hexe_running() -> R {
    let dir = tempfile::tempdir()?;
    let (engine, mut rx) = start(dir.path()).await?;
    let beta = dir.path().join("elsewhere").join("beta");
    std::fs::create_dir_all(dir.path().join("elsewhere"))?;
    drop(hexe_core::project::Project::open(&beta, OpenMode::Create)?);
    let mut state = crate::app::AppState::new(crate::keymap::Keymap::defaults()?);
    state.attach_engine(engine.handle());

    // Pick `beta` by path in Open project…; the check opens the dialog.
    let pick = |state: &mut crate::app::AppState| {
        state.apply(Action::ProjectOpen);
        state.apply(Action::Paste(beta.display().to_string()));
        state.apply(Action::Confirm);
    };
    let checked = |n: &EngineNotice| matches!(n, EngineNotice::ProjectChecked { .. });
    pick(&mut state);
    state.handle_notice(wait_for(&mut rx, checked).await?);
    assert!(matches!(
        state.overlay,
        Some(crate::app::Overlay::Dialog(_))
    ));

    // Another hexe takes it now; Enter checks again and stays.
    let other = hexe_core::project::Project::open(&beta, OpenMode::Open)?;
    state.clock = Some(std::time::Instant::now() + Duration::from_secs(5));
    state.apply(Action::Confirm);
    assert!(state.overlay.is_none());
    assert!(!state.should_quit, "nothing shuts down before the answer");
    state.handle_notice(wait_for(&mut rx, checked).await?);
    assert!(!state.should_quit, "a refused switch keeps hexe running");
    assert_eq!(state.switch_to, None);
    let toast = state
        .toast
        .as_ref()
        .map(|t| t.text.clone())
        .unwrap_or_default();
    assert!(toast.contains("is open in another hexe · pid"), "{toast}");

    // Released again: the same steps switch.
    drop(other);
    state.clock = None;
    pick(&mut state);
    state.handle_notice(wait_for(&mut rx, checked).await?);
    state.clock = Some(std::time::Instant::now() + Duration::from_secs(5));
    state.apply(Action::Confirm);
    state.handle_notice(wait_for(&mut rx, checked).await?);
    assert!(state.should_quit);
    assert_eq!(state.switch_to.as_deref(), Some(beta.as_path()));
    engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}
