//! `hexe docs-shots`: the documentation's screenshots, generated.
//!
//! A hidden dev command (not in `--help`). It reads a scene file
//! ([`scene`], format in `docs/site/shots/README.md`) and writes one SVG
//! per shot:
//!
//! - **TUI scenes** run the real app on a fresh example project
//!   ([`stage`]): default config, keymap and dark theme, a real engine
//!   with the demo shop on loopback, input through the app's own input
//!   path, frames drawn on a `TestBackend`.
//! - **Command scenes** run a command and draw its output as a terminal
//!   ([`command`]).
//!
//! Both are exported by [`svg`] in the theme's colours.
//!
//! Nothing of the user's is read or written: the process environment is
//! pinned first ([`pin_environment`]: `HOME` is a temporary directory, so
//! the config and data directories are fresh ones under it; the terminal
//! variables say "UTF-8, truecolor, no desktop"), and the temporary
//! directory is removed at the end. Command scenes run in the environment
//! the command was started with, not the pinned one.
//!
//! A scene that fails (a `wait_for` that times out, a text to click that
//! is not on screen, a command with the wrong exit code) is reported with
//! its name and step, the other scenes still run, and the exit code is 1.

pub mod command;
pub mod scene;
pub mod stage;
pub mod svg;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use ratatui::buffer::Buffer;

use crate::cli::DocsShotsOptions;
use scene::{Scene, SceneKind, Step, TuiScene};

/// Variables removed from the environment before the app starts: where
/// the user's files are, what their terminal and desktop are.
const UNSET: [&str; 22] = [
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
    "XDG_CACHE_HOME",
    "XDG_RUNTIME_DIR",
    "NO_COLOR",
    "COLORFGBG",
    "TERM_PROGRAM",
    "TERM_PROGRAM_VERSION",
    "TMUX",
    "EDITOR",
    "VISUAL",
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "SSH_CONNECTION",
    "SSH_TTY",
    "SSH_CLIENT",
    "KITTY_WINDOW_ID",
    "WEZTERM_PANE",
    "GHOSTTY_RESOURCES_DIR",
    "LC_CTYPE",
    "LANGUAGE",
];

/// Pins the process environment so the app sees the same machine
/// everywhere: `home` as the home directory, a UTF-8 truecolor terminal,
/// UTC, none of HEXE's own variables. Call before any thread exists.
fn pin_environment(home: &Path) {
    let hexe: Vec<OsString> = std::env::vars_os()
        .map(|(k, _)| k)
        .filter(|k| k.to_string_lossy().starts_with("HEXE_"))
        .collect();
    for name in hexe {
        std::env::remove_var(name);
    }
    for name in UNSET {
        std::env::remove_var(name);
    }
    std::env::set_var("HOME", home);
    std::env::set_var("TERM", "xterm-256color");
    std::env::set_var("COLORTERM", "truecolor");
    std::env::set_var("LANG", "C.UTF-8");
    std::env::set_var("LC_ALL", "C.UTF-8");
    std::env::set_var("TZ", "UTC");
}

/// Runs the command: every scene of the file (or the `--only` ones), then
/// a summary. Exit code 0 only when every scene's shots were written.
/// Must be called while the process has one thread (it edits the
/// environment).
pub fn run(opts: &DocsShotsOptions) -> ExitCode {
    match run_all(opts) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hexe docs-shots: {e}");
            ExitCode::from(1)
        }
    }
}

fn run_all(opts: &DocsShotsOptions) -> Result<(), String> {
    let text = std::fs::read_to_string(&opts.scenes)
        .map_err(|e| format!("cannot read {}: {e}", opts.scenes.display()))?;
    let file = scene::parse(&text).map_err(|e| format!("{}: {e}", opts.scenes.display()))?;
    for name in &opts.only {
        if !file.scenes.iter().any(|s| &s.name == name) {
            let known: Vec<&str> = file.scenes.iter().map(|s| s.name.as_str()).collect();
            return Err(format!(
                "--only {name}: no such scene; the file has {}",
                known.join(", ")
            ));
        }
    }
    let scenes: Vec<&Scene> = file
        .scenes
        .iter()
        .filter(|s| opts.only.is_empty() || opts.only.contains(&s.name))
        .collect();
    // Relative `cwd`s are relative to the scene file.
    let base = std::path::absolute(&opts.scenes)
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    std::fs::create_dir_all(&opts.out)
        .map_err(|e| format!("cannot create {}: {e}", opts.out.display()))?;
    let exe = std::env::current_exe().map_err(|e| format!("cannot find this binary: {e}"))?;
    // Command scenes run in the caller's environment.
    let caller_env: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let temp = tempfile::tempdir().map_err(|e| format!("no temporary directory: {e}"))?;
    let home = temp.path().join("home");
    std::fs::create_dir_all(&home).map_err(|e| format!("cannot create {}: {e}", home.display()))?;
    pin_environment(&home);
    let config_dir = crate::config::default_dir()
        .filter(|d| d.starts_with(&home))
        .ok_or("no config directory under the temporary home")?;
    let data_dir = crate::logging::default_base_dir()
        .filter(|d| d.starts_with(&home))
        .ok_or("no data directory under the temporary home")?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("no async runtime: {e}"))?;

    let mut failures = Vec::new();
    let mut written = 0usize;
    for s in &scenes {
        let out = Output {
            dir: &opts.out,
            text: opts.text,
        };
        let result = match &s.kind {
            SceneKind::Tui(t) => runtime.block_on(tui_scene(t, &config_dir, &data_dir, &out)),
            SceneKind::Command(c) => command_scene(&s.name, c, &base, &caller_env, &exe, &out),
        };
        match result {
            Ok(shots) => {
                written += shots.len();
                println!("ok    {} ({})", s.name, shots.join(", "));
            }
            Err(e) => {
                println!("FAIL  {}", s.name);
                failures.push(format!("scene `{}`: {e}", s.name));
            }
        }
    }
    runtime.shutdown_timeout(std::time::Duration::from_millis(500));
    println!(
        "{written} shots written to {} · {} of {} scenes failed",
        opts.out.display(),
        failures.len(),
        scenes.len()
    );
    if failures.is_empty() {
        Ok(())
    } else {
        Err(failures.join("\n\nhexe docs-shots: "))
    }
}

/// Where shots are written.
struct Output<'a> {
    dir: &'a Path,
    /// Also write the plain text of each shot.
    text: bool,
}

impl Output<'_> {
    /// Writes `<name>.svg` (and `<name>.txt` with `--text`); returns the
    /// file name.
    fn write(
        &self,
        name: &str,
        buf: &Buffer,
        cursor: Option<(u16, u16)>,
        defaults: svg::Defaults,
    ) -> Result<String, String> {
        let file = format!("{name}.svg");
        let path: PathBuf = self.dir.join(&file);
        std::fs::write(&path, svg::render(buf, cursor, defaults, name))
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        if self.text {
            let path = self.dir.join(format!("{name}.txt"));
            let text: String = svg::plain_text(buf)
                .lines()
                .map(|l| format!("{}\n", l.trim_end()))
                .collect();
            std::fs::write(&path, text)
                .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        }
        Ok(file)
    }
}

/// Runs a TUI scene; returns the files written.
async fn tui_scene(
    scene: &TuiScene,
    config_dir: &Path,
    data_dir: &Path,
    out: &Output<'_>,
) -> Result<Vec<String>, String> {
    let mut stage = stage::Stage::start(config_dir, data_dir, scene)
        .await
        .map_err(|e| format!("start: {e}"))?;
    let mut written = Vec::new();
    let mut result = Ok(());
    for (i, step) in scene.steps.iter().enumerate() {
        let done = match step {
            Step::Shot(name) => match stage.shot().await {
                Ok((buf, cursor)) => out
                    .write(name, &buf, cursor, stage.defaults())
                    .map(|file| written.push(file)),
                Err(e) => Err(e),
            },
            other => stage.step(other).await,
        };
        if let Err(e) = done {
            result = Err(format!("step {} ({}): {e}", i + 1, step.verb()));
            break;
        }
    }
    // Always: the engine is stopped and the project deleted before the
    // next scene starts on the same ports.
    stage.finish().await;
    result.map(|()| written)
}

/// Runs a command scene; returns the file written.
fn command_scene(
    name: &str,
    scene: &scene::CommandScene,
    base: &Path,
    env: &[(OsString, OsString)],
    exe: &Path,
    out: &Output<'_>,
) -> Result<Vec<String>, String> {
    let theme = crate::theme::Theme::dark();
    let bytes = command::run(scene, base, env, exe)?;
    let lines = command::parse_ansi(&bytes, &theme);
    let buf = command::layout(
        &scene.prompt,
        &command::display_text(scene),
        &lines,
        scene.cols,
        scene.max_rows,
        &theme,
    );
    let file = out.write(name, &buf, None, svg::Defaults::of(&theme))?;
    Ok(vec![file])
}
