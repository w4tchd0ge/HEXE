//! `hexe` binary entry point.

mod a11y;
mod action;
mod app;
mod apprentice;
mod cli;
mod clipboard;
mod config;
mod consent;
mod dialog;
mod dispatch;
mod docs_shots;
mod editor;
mod engine;
mod entity_edit;
mod external_editor;
mod eyecandy;
mod field_editor;
mod glass;
mod help;
mod hit;
mod input;
mod jump;
mod keymap;
mod keyscript;
mod launch;
mod line_input;
mod logging;
mod menu;
mod messages;
mod onboarding;
mod palette;
mod port_prompt;
mod project;
mod project_picker;
mod render_view;
mod scan_params;
mod scope_gate;
mod scry;
mod setup;
mod shell;
mod startup;
mod tags;
mod terminal;
mod theme;
mod toast;
mod tools;
mod tree;
mod tutorial;
mod ui;
mod verbs;
mod watch;

#[cfg(test)]
mod testkit;

use std::io::IsTerminal;
use std::path::Path;
use std::process::ExitCode;

use anyhow::bail;

use crate::cli::Invocation;
use crate::config::StartupMode;

/// How long exit waits for blocking tasks still running after the engine
/// shut down (or was abandoned) before leaving them behind.
const RUNTIME_DRAIN: std::time::Duration = std::time::Duration::from_millis(500);

fn main() -> anyhow::Result<ExitCode> {
    // Before any thread exists (it edits the environment).
    let switched = project::take_switched_marker();
    // Q7: the restart of `Open example project`.
    let example_marker = project::take_example_marker();
    // AP6 §7: HEXE_APPRENTICE_API_KEY is read once and removed from the
    // environment here, while no other thread exists, so nothing HEXE
    // spawns inherits it.
    engine::apprentice::take_env_api_key();
    // The stats bar's clock: the local UTC offset can only be read while
    // this is the only thread (unix), so now; on failure it shows UTC.
    shell::stats_bar::set_local_offset(
        time::UtcOffset::current_local_offset()
            .ok()
            .map(time::UtcOffset::whole_seconds),
    );
    // Answer --help/--version before touching the terminal or the log dir.
    let (opts, launch) = match cli::parse(std::env::args_os().skip(1)) {
        Ok(Invocation::Help) => {
            print!("{}", cli::usage());
            return Ok(ExitCode::SUCCESS);
        }
        Ok(Invocation::Version) => {
            println!("hexe {}", hexe_core::VERSION);
            return Ok(ExitCode::SUCCESS);
        }
        Ok(Invocation::PrintDefaultConfig) => {
            print!("{}", config::DEFAULT_CONFIG_TOML);
            return Ok(ExitCode::SUCCESS);
        }
        // Hidden sandboxed render worker (R7). Does its one job over
        // stdin/stdout and exits before any terminal or log setup; the
        // parent process runs it in a namespace with a kill timeout.
        Ok(Invocation::RenderWorker(kind)) => {
            return Ok(run_render_worker(&kind));
        }
        // Hidden dev command: the documentation's screenshots. Before any
        // thread exists (it pins the environment), on its own runtime.
        Ok(Invocation::DocsShots(shots)) => {
            return Ok(docs_shots::run(&shots));
        }
        // `hexe konsole …`: files only, no terminal setup, no logging.
        Ok(Invocation::Konsole(k)) => return Ok(launch::konsole_install::run(&k)),
        // `hexe ui …`: a client of another HEXE's tree watch; no terminal
        // setup, no logging.
        #[cfg(target_os = "linux")]
        Ok(Invocation::Ui(ui)) => return Ok(watch::client::run(&ui)),
        #[cfg(not(target_os = "linux"))]
        Ok(Invocation::Ui(_)) => {
            eprintln!("hexe ui: the tree watch needs Linux");
            return Ok(ExitCode::FAILURE);
        }
        Ok(Invocation::Run(opts)) => (opts, None),
        // Read the config first (`[launch] terminal`), then open the window.
        Ok(Invocation::Launch(l)) => (l.run.clone(), Some(l)),
        Err(e) => {
            eprintln!(
                "hexe: {}\n\n{}",
                cli::safe_text(&e.to_string()),
                cli::usage()
            );
            return Ok(ExitCode::from(2));
        }
    };
    if opts.list_projects {
        let data_dir = opts.data_dir.clone().or_else(logging::default_base_dir);
        let mut out = std::io::stdout().lock();
        if let Err(e) = project::print_list(data_dir.as_deref(), &mut out) {
            eprintln!(
                "hexe: cannot list projects: {}",
                cli::safe_text(&e.to_string())
            );
            return Ok(ExitCode::from(1));
        }
        return Ok(ExitCode::SUCCESS);
    }

    // Playtest #6 (QA-2320): a config file that does not load never stops
    // HEXE. It runs on that file's built-in defaults, the file is left as
    // it is, and the app says so (a dialog and Settings › Problems). Only
    // broken *built-in* defaults (a build bug: nothing safe to fall back
    // to) still refuse to start. Reported here too, before the alternate
    // screen, so a scripted or non-TTY run sees it.
    let config_dir = opts.config_dir.clone().or_else(config::default_dir);
    let loaded = match &config_dir {
        Some(dir) => config::load_lenient(dir),
        None => config::from_sources(Path::new(""), &config::Sources::default()),
    };
    let config = match loaded {
        Ok(c) => c,
        Err(e) => {
            eprintln!(
                "hexe: config error: {}\nhexe: this build's built-in defaults do not load; please report it",
                cli::safe_lines(&e.to_string())
            );
            return Ok(ExitCode::from(1));
        }
    };
    for e in &config.broken {
        eprintln!(
            "hexe: config: {}\nhexe: using the built-in defaults for this file; it is left as it is",
            cli::safe_lines(&e.to_string())
        );
    }
    // `config.toml` on its defaults: whether the walkthrough was seen is
    // unknown and nothing can be remembered, so the first-start flow waits.
    let config_toml_broken = config.broken.iter().any(|e| {
        e.path()
            .and_then(Path::file_name)
            .is_some_and(|n| n == config::CONFIG_FILE)
    });

    // `hexe launch`: before the TTY check (a desktop entry has no
    // terminal) and before anything touches the terminal. Inside a window
    // it opened (HEXE_LAUNCHED=1) it never opens another: HEXE runs here.
    if let Some(l) = launch.filter(|_| !launch::launched()) {
        match launch::run(
            l.term,
            config.settings.launch.terminal(),
            !l.no_user_style,
            &l.args,
            config_dir.as_deref(),
        ) {
            Ok(launch::Outcome::Spawned) => return Ok(ExitCode::SUCCESS),
            Ok(launch::Outcome::RunHere) => eprintln!("{}", launch::NOT_FOUND_HINT),
            Err(e) => {
                eprintln!("hexe: launch: {e}");
                return Ok(ExitCode::from(1));
            }
        }
    }

    // Refuse to draw a full-screen UI into a pipe or file: escape sequences
    // would corrupt the output and raw mode cannot be enabled anyway.
    if !std::io::stdout().is_terminal() || !std::io::stdin().is_terminal() {
        bail!(
            "hexe {} needs an interactive terminal (stdin and stdout must be a TTY)",
            hexe_core::VERSION
        );
    }

    // The guard lives until `main` returns, so every log line is flushed.
    // Failures are reported now, before the alternate screen hides them;
    // hexe keeps running without a log file.
    let logging_guard =
        match logging::resolve_paths(opts.log_dir.as_deref(), logging::default_base_dir()) {
            Some(paths) => match logging::init(
                &paths,
                opts.debug,
                Some(config.settings.logging.level.directive()),
            ) {
                Ok(guard) => {
                    logging::log_startup(&paths, opts.debug);
                    Some(guard)
                }
                Err(e) => {
                    eprintln!(
                        "hexe: warning: {}; continuing without a log file",
                        cli::safe_text(&e.to_string())
                    );
                    None
                }
            },
            None => {
                eprintln!("hexe: warning: no home directory; continuing without a log file");
                None
            }
        };

    log_config(config_dir.as_deref(), &config);

    tracing::debug!(
        debug = opts.debug,
        temp = opts.temp,
        has_project = opts.project.is_some(),
        "command line parsed"
    );
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    tracing::debug!("tokio runtime started");
    // CA and history live under the same platform base as the logs unless
    // `--data-dir` says otherwise.
    let data_dir = opts.data_dir.clone().or_else(logging::default_base_dir);
    match &data_dir {
        Some(d) => tracing::info!(dir = %d.display(), "data directory"),
        None => tracing::warn!("no data directory; CA disabled, history in memory"),
    }
    // The project is opened and locked before the app starts, so a
    // refusal (open in another hexe, not a project) prints on a sane
    // screen. The lock is held until `session` drops. Without a flag the
    // startup prompt asks first (`[startup] mode`); it hands its terminal
    // guard on to the app.
    // Q7: the example project is a fresh temporary project with the demo
    // shop; the project it was entered from is the way back.
    let example = opts.example || example_marker.is_some();
    let example_back = switched
        .as_ref()
        .and_then(|s| s.previous.clone())
        .filter(|_| example);
    let mode = if opts.temp {
        StartupMode::Temporary
    } else if opts.project.is_some() || switched.is_some() {
        StartupMode::Last
    } else {
        config.settings.startup.mode
    };
    let mut prompt_guard = None;
    // The startup screen's last frame, for the app to fade out of.
    let mut outro = None;
    let opened = match (&data_dir, mode) {
        (Some(data), _) if example => project::open_example(data),
        (None, _) if example => {
            Err("the example project needs a data directory (--data-dir)".to_owned())
        }
        (Some(data), StartupMode::Temporary) => project::open_temporary(data),
        (Some(data), StartupMode::Prompt) => match runtime.block_on(startup::run(&config, data)) {
            Ok(Some(started)) => {
                prompt_guard = Some(started.guard);
                outro = started.outro;
                Ok(started.session)
            }
            Ok(None) => {
                tracing::info!("hexe exiting from the startup prompt");
                return Ok(ExitCode::SUCCESS);
            }
            Err(e) => Err(format!("{e:#}")),
        },
        // No data directory: nothing to choose from or keep (history in
        // memory, as a temporary project would be).
        _ => project::open_session(
            data_dir.as_deref(),
            opts.project.as_deref().map(Path::as_os_str),
        ),
    };
    let session = match opened {
        Ok(s) => s,
        Err(e) => {
            drop(prompt_guard);
            tracing::error!("project not opened: {e}");
            eprintln!("hexe: {}", cli::safe_text(&e));
            // The restart of an in-app switch lost a race for the lock
            // (QA-67): say how to get back to where the user was.
            if let Some(prev) = switched.as_ref().and_then(|s| s.previous.as_deref()) {
                eprintln!(
                    "hexe: go back with: hexe --project {}",
                    cli::safe_path(prev)
                );
            }
            return Ok(ExitCode::from(1));
        }
    };
    if let Some(p) = &session.project {
        tracing::info!(project = %p.name(), id = %p.id(), dir = %p.dir().path().display(), temporary = session.info.temporary, "project opened");
    }
    // Temporary projects a crash left behind (never the open one).
    if let Some(data) = &data_dir {
        let _rt = runtime.enter();
        // In the example project the project it was entered from is the
        // way back, kept even when it is temporary (QA-1903).
        let keep = session
            .info
            .dir
            .iter()
            .chain(example_back.iter())
            .cloned()
            .collect();
        project::spawn_sweep(data.clone(), keep);
    }
    let switch_notice = switched.as_ref().and_then(|s| s.notice.clone());
    let start = app::SessionStart {
        // QA-2563: the tutorial's progress follows `--data-dir`.
        state_dir: data_dir.clone(),
        outro,
        paths: session.paths.clone(),
        info: session.info.clone(),
        // R10: the project's `[render]` override, layered over global config.
        project_render: project::render_override(session.project.as_ref()),
        // PC2 (D11): what the project sets for plugins, read only.
        project_plugins: project::plugins_override(session.project.as_ref()),
        switched: switched.is_some() && switch_notice.is_none(),
        notice: switch_notice.map(|n| {
            let level = if n.error {
                toast::ToastLevel::Error
            } else {
                toast::ToastLevel::Info
            };
            (n.text, level)
        }),
        // J3: `--temp` is a throwaway (often scripted) run, and without a
        // config directory "seen" could not be remembered.
        walkthrough: !opts.temp && !example && config_dir.is_some() && !config_toml_broken,
        fully_controlled: opts.fully_controlled,
        example: example.then(|| app::ExampleStart {
            previous: example_back.clone(),
            tutorial: example_marker.is_some_and(|m| m.tutorial),
            full: !example_marker.is_some_and(|m| m.tutorial),
        }),
    };
    // The way back if a restart into another project fails (none for a
    // temporary project: it is deleted on the way out).
    let previous = session.info.dir.clone().filter(|_| !session.info.temporary);
    let result = runtime.block_on(app::run(config, start, prompt_guard));
    // Stop whatever is left (an engine start abandoned at the shutdown
    // bound, its blocking SQLite/CA work) before the final log line, so
    // nothing logs after it and a stuck blocking task cannot hold up exit.
    runtime.shutdown_timeout(RUNTIME_DRAIN);
    let mut notice = None;
    // Q7: into the example project, keeping this project (even a temporary
    // one: it is the way back), or out of it.
    match &result {
        Ok(app::RunExit::EnterExample { tutorial }) => {
            // From one example project into the other: the way back stays,
            // the example project left goes.
            let back = if example {
                project::discard_if_temporary(session, data_dir.as_deref());
                example_back
            } else {
                let dir = session.info.dir.clone();
                drop(session);
                dir
            };
            tracing::info!("hexe restarting into the example project");
            drop(logging_guard);
            let e = project::exec_example(back.as_deref(), *tutorial);
            eprintln!(
                "hexe: could not restart ({}); start the example project with: hexe --example",
                cli::safe_text(&e.to_string())
            );
            if let Some(b) = back {
                eprintln!(
                    "hexe: or go back with: hexe --project {}",
                    cli::safe_path(&b)
                );
            }
            return Ok(ExitCode::from(1));
        }
        Ok(app::RunExit::LeaveExample) => {
            tracing::info!("hexe leaving the example project");
            project::discard_if_temporary(session, data_dir.as_deref());
            let Some(back) = example_back else {
                return Ok(ExitCode::SUCCESS);
            };
            drop(logging_guard);
            let e = project::exec_into(&back, None, None);
            eprintln!(
                "hexe: could not restart ({}); go back with: hexe --project {}",
                cli::safe_text(&e.to_string()),
                cli::safe_path(&back)
            );
            return Ok(ExitCode::from(1));
        }
        _ => {}
    }
    let switch = match &result {
        Ok(app::RunExit::Quit) => {
            tracing::info!("hexe exiting");
            project::discard_if_temporary(session, data_dir.as_deref());
            None
        }
        Ok(app::RunExit::SwitchProject(dir)) => {
            tracing::info!(dir = %dir.display(), "hexe restarting into another project");
            project::discard_if_temporary(session, data_dir.as_deref());
            Some(dir.clone())
        }
        Ok(app::RunExit::SaveAs { dir, name }) => {
            let (to, n) = save_as(session, data_dir.as_deref(), dir, name);
            notice = Some(n);
            Some(to)
        }
        // Handled above.
        Ok(app::RunExit::EnterExample { .. } | app::RunExit::LeaveExample) => None,
        Err(e) => {
            tracing::error!("hexe exiting with error: {e:#}");
            // Releases the project lock; a temporary project stays for
            // the sweep (or `--project` to recover it). The example
            // project is never recovered: it goes now (QA-1902).
            if example {
                project::discard_if_temporary(session, data_dir.as_deref());
            } else {
                drop(session);
            }
            None
        }
    };
    let Some(dir) = switch else {
        return Ok(match result {
            Ok(_) => ExitCode::SUCCESS,
            // A background task panicked: the panic hook already restored the
            // terminal, printed the panic message and wrote the crash report,
            // and its "crash report written to …" line is the last thing on
            // stderr. Printing the generic error here would land *after* that
            // line, so the task-panic path would differ from the main-thread
            // one (QA-11); suppress it and exit non-zero (the error is logged).
            Err(_) if terminal::panicked() => ExitCode::from(1),
            Err(e) => {
                // Printed here, escaped: the message may quote a config
                // or keymap file (QA-65). Not `eprintln!`: after a hangup
                // (QA-151) stderr is a dead terminal, and a failed write
                // must not turn a clean shutdown into a panic.
                use std::io::Write as _;
                let _ = writeln!(
                    std::io::stderr(),
                    "hexe: {}",
                    cli::safe_lines(&format!("{e:#}"))
                );
                ExitCode::from(1)
            }
        });
    };
    // Flush the log before this process image is replaced.
    drop(logging_guard);
    let e = project::exec_into(&dir, previous.as_deref(), notice.as_ref());
    eprintln!(
        "hexe: could not restart ({}); start it with: hexe --project {}",
        cli::safe_text(&e.to_string()),
        cli::safe_path(&dir)
    );
    if let Some(prev) = previous {
        eprintln!(
            "hexe: or go back with: hexe --project {}",
            cli::safe_path(&prev)
        );
    }
    Ok(ExitCode::from(1))
}

/// Runs a hidden render worker (`hexe --render-worker <kind>`). Each kind
/// is compiled in only with its cargo feature; an unknown or
/// not-compiled-in kind exits with a clear message and a non-zero code so
/// the parent falls back. The worker speaks a small binary protocol over
/// stdin/stdout, so nothing else is printed there.
fn run_render_worker(kind: &str) -> ExitCode {
    match kind {
        #[cfg(feature = "render-pdf-hayro")]
        "pdf" => {
            let code = hexe_core::render::pdf::worker::run();
            ExitCode::from(u8::try_from(code).unwrap_or(1))
        }
        _ => {
            eprintln!(
                "hexe: render worker '{}' is not available in this build",
                cli::safe_text(kind)
            );
            ExitCode::from(2)
        }
    }
}

/// Save project as…, after the app and the engine shut down (nothing
/// writes in the project any more) and the terminal was restored: moves
/// the temporary project to `dir` under its lock, then releases it.
/// Returns where to restart and what to say there: the saved project, or,
/// on failure, the temporary project again (left as it was) and why.
fn save_as(
    session: project::Session,
    data_dir: Option<&Path>,
    dir: &Path,
    name: &str,
) -> (std::path::PathBuf, project::SwitchNotice) {
    let back = session.info.dir.clone();
    // The terminal is restored by now: a copy across file systems may take
    // a while, so say what is happening.
    eprintln!("hexe: saving the project to {}", cli::safe_path(dir));
    let result = match (&session.project, data_dir) {
        (Some(p), Some(data)) => {
            hexe_core::project::temporary::save_as(p, data, dir, name).map_err(|e| e.to_string())
        }
        _ => Err("no temporary project open".to_owned()),
    };
    drop(session);
    match (result, back) {
        (Ok(to), _) => {
            tracing::info!(dir = %to.display(), "temporary project saved");
            let shown = crate::ui::ellipsize(&cli::safe_text(name), 30);
            (
                to,
                project::SwitchNotice {
                    text: format!("Saved project {shown}"),
                    error: false,
                },
            )
        }
        (Err(e), back) => {
            tracing::error!(error = %e, "temporary project not saved");
            eprintln!("hexe: project not saved: {}", cli::safe_text(&e));
            (
                back.unwrap_or_else(|| dir.to_path_buf()),
                project::SwitchNotice {
                    text: "Project not saved · see the log".to_owned(),
                    error: true,
                },
            )
        }
    }
}

/// Records where the config came from and every warning (the UI also shows
/// them as a toast).
fn log_config(dir: Option<&Path>, config: &config::Config) {
    match dir {
        Some(d) => tracing::info!(
            dir = %d.display(),
            files = ?config.present,
            "config loaded"
        ),
        None => tracing::warn!("no config directory (no home directory?); using defaults"),
    }
    for w in &config.warnings {
        tracing::warn!("config: {w}");
    }
    // QA-CQ2-T1: a file that did not load is in the log too (it is the
    // start dialog on screen), not only as `files=[]`.
    for e in &config.broken {
        tracing::warn!("config: not loaded, built-in defaults in use: {e}");
    }
}
