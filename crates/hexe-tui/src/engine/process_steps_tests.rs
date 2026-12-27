//! Engine tests of project trust, approvals and bakes with process steps
//! (PT-L3.1, PT-L3.3).

use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use hexe_core::ops::process::ProcessError;
use hexe_core::ops::{OpError, OpRegistry};
use hexe_core::project::trust::{TrustState, Untrusted};
use hexe_core::project::{OpenMode, Project};
use hexe_core::recipe::{shell_hash, Profile, Recipe, RecipeOp, RunLimits, RunOutput, RunStatus};
use tokio::sync::mpsc;

use super::super::notice::{self, EngineNotice};
use super::super::recipe_run::RecipeJob;
use super::super::{DataPaths, Engine, EngineOptions, RequestId, SHUTDOWN_BOUND};
use super::Remember;

type R = Result<(), Box<dyn std::error::Error>>;

const WAIT: Duration = Duration::from_secs(20);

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
        data_dir: Some(dir.to_owned()),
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
    let project_dir = DataPaths::under(dir).project_dir;
    if let Some(parent) = project_dir.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    drop(
        Project::open(&DataPaths::under(dir).project_dir, OpenMode::Create)
            .map_err(|e| e.to_string())?,
    );
    let (tx, rx) = notice::channel(notice::UI_CHANNEL_CAPACITY);
    let engine = Engine::start(options(dir), tx)
        .await
        .map_err(|e| e.to_string())?;
    Ok((engine, rx))
}

async fn baked(rx: &mut mpsc::Receiver<EngineNotice>, id: RequestId) -> Result<RunOutput, String> {
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        match tokio::time::timeout_at(deadline, rx.recv()).await {
            Ok(Some(EngineNotice::RecipeBaked { request, result })) if request == id => {
                return result.map(|b| *b);
            }
            Ok(Some(_)) => {}
            Ok(None) => return Err("channel closed".into()),
            Err(_) => return Err("timed out".into()),
        }
    }
}

#[allow(clippy::expect_used)] // a test helper: a recipe that does not build is a test bug
fn job(command: &str, limits: RunLimits) -> RecipeJob {
    let mut r = Recipe::new("t");
    r.operations
        .push(RecipeOp::new("shell").with_args(serde_json::json!({ "command": command })));
    RecipeJob {
        recipe: Arc::new(
            r.build(OpRegistry::builtin(), Profile::Workbench)
                .expect("builds"),
        ),
        input: Arc::new(b"abc".to_vec()),
        limits,
    }
}

fn process_error(out: &RunOutput) -> Option<ProcessError> {
    match &out.status {
        RunStatus::Failed {
            error: OpError::Process(e),
            ..
        } => Some(e.clone()),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn trust_and_approvals_go_through_the_machine_local_store() -> R {
    let dir = tempfile::tempdir()?;
    let (engine, _rx) = start(dir.path()).await?;
    let h = engine.handle();
    // Created by hexe's own startup path it would be trusted; created
    // here directly, it is not.
    let report = h.project_trust().await.ok_or("no report")?;
    assert_eq!(report.state, TrustState::Untrusted(Untrusted::NotSeen));
    let hash = shell_hash("tr a-z A-Z", false);
    assert!(h
        .approve_process(hash.clone(), Remember::Project)
        .await
        .is_err());
    h.project_trust_set(report.snapshot.ok_or("no snapshot")?, true)
        .await?;
    assert!(h
        .project_trust()
        .await
        .ok_or("no report")?
        .state
        .commands_trusted());
    // A recipe hexe itself saves into the project is recorded, not a change.
    let recipes = DataPaths::under(dir.path()).project_dir.join("recipes");
    std::fs::create_dir_all(&recipes)?;
    std::fs::write(recipes.join("mine.toml"), "steps = []\n")?;
    assert!(matches!(
        h.project_trust().await.ok_or("no report")?.state,
        TrustState::Changed { .. }
    ));
    assert!(h.project_trust_own_change().await?);
    assert!(h
        .project_trust()
        .await
        .ok_or("no report")?
        .state
        .commands_trusted());
    h.approve_process(hash.clone(), Remember::Project).await?;
    let other = shell_hash("rev", false);
    h.approve_process(other.clone(), Remember::Global).await?;
    let once = shell_hash("cat", false);
    h.approve_process(once.clone(), Remember::Once).await?;
    assert!(h
        .approve_process("nope".into(), Remember::Once)
        .await
        .is_err());
    let permit = h.process_permit().await;
    assert!(permit.enabled);
    for x in [&hash, &other, &once] {
        assert!(permit.approved.contains(x));
    }
    // Untrusted: the project's approvals stop counting.
    h.project_untrust().await?;
    let permit = h.process_permit().await;
    assert!(!permit.approved.contains(&hash));
    assert!(permit.approved.contains(&other) && permit.approved.contains(&once));
    engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_a_bake_runs_a_process_step() -> R {
    let dir = tempfile::tempdir()?;
    let (engine, mut rx) = start(dir.path()).await?;
    let h = engine.handle();
    let command = "tr a-z A-Z";
    h.approve_process(shell_hash(command, false), Remember::Once)
        .await?;
    // A caller that hands its own permit to `recipe_run` gets nothing.
    let forged = RunLimits {
        process: Some(h.process_permit().await),
        ..RunLimits::default()
    };
    let id = h.recipe_run(job(command, forged));
    let out = baked(&mut rx, id).await?;
    assert_eq!(process_error(&out), Some(ProcessError::NotPermitted));
    // A bake runs it.
    let id = h.recipe_bake(job(command, RunLimits::default()));
    let out = baked(&mut rx, id).await?;
    assert_eq!(out.status, RunStatus::Ran, "{:?}", out.status);
    assert_eq!(out.output, b"ABC");
    // Not approved: the hash to confirm.
    let id = h.recipe_bake(job("rev", RunLimits::default()));
    let out = baked(&mut rx, id).await?;
    assert!(matches!(
        process_error(&out),
        Some(ProcessError::NotApproved { ref hash, .. }) if *hash == shell_hash("rev", false)
    ));
    // The master switch.
    h.set_process_steps(false, "");
    let id = h.recipe_bake(job(command, RunLimits::default()));
    let out = baked(&mut rx, id).await?;
    assert_eq!(process_error(&out), Some(ProcessError::Off));
    engine.shutdown(SHUTDOWN_BOUND).await;
    Ok(())
}
