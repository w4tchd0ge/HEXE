//! The scene file: what `hexe docs-shots` renders, as data (TOML).
//!
//! The format is documented for scene authors in
//! `docs/site/shots/README.md`; keep the two in step. A file is a list of
//! `[[scene]]` tables. A scene with `command` or `sh` is a **command
//! scene** (captured output drawn as a terminal); any other is a **TUI
//! scene** (the real app on the example project, driven by `steps`).
//!
//! Parsing is strict: unknown keys, a step with no verb or with two, a
//! modifier on a step that does not take it, a bad key chord and a shot
//! name used twice are all errors that name the scene and the step.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use serde::Deserialize;

use crate::keymap::KeyChord;

/// Default terminal size of a TUI scene (columns, rows).
pub const DEFAULT_SIZE: (u16, u16) = (120, 36);

/// Default width of a command scene, in columns.
pub const DEFAULT_COLS: u16 = 100;

/// Default `wait_for` / `wait_gone` timeout, in milliseconds.
pub const DEFAULT_TIMEOUT_MS: u64 = 10_000;

/// Default time a command scene's command may run, in milliseconds.
pub const DEFAULT_COMMAND_TIMEOUT_MS: u64 = 60_000;

/// The largest terminal a scene may ask for (either side).
const MAX_SIDE: u16 = 400;

/// A parsed scene file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneFile {
    /// The scenes, in file order.
    pub scenes: Vec<Scene>,
}

/// One scene.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scene {
    /// Its name: the file name (without `.svg`) of its final shot.
    pub name: String,
    /// What it renders.
    pub kind: SceneKind,
}

/// The two scene kinds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SceneKind {
    /// The real app on the example project.
    Tui(TuiScene),
    /// A command's captured output.
    Command(CommandScene),
}

/// A TUI scene.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TuiScene {
    /// Terminal size (columns, rows).
    pub size: (u16, u16),
    /// Start the tutorial once the example session is recorded.
    pub tutorial: bool,
    /// Keep the live tips and first-visit tours (`[tutorial] mode` at its
    /// default). Off, the scene's config says `mode = "off"`, so none
    /// covers a shot.
    pub tips: bool,
    /// The steps, in order. Never without a shot: a scene that has no
    /// `shot` step gets one named after the scene at the end.
    pub steps: Vec<Step>,
}

/// A command scene.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandScene {
    /// What runs.
    pub run: CommandRun,
    /// The working directory, relative to the scene file's directory.
    pub cwd: Option<PathBuf>,
    /// The command text shown after the prompt (`None`: what runs).
    pub display: Option<String>,
    /// The prompt drawn before the command text.
    pub prompt: String,
    /// Environment variables set (or, when empty, removed) for the command.
    pub env: BTreeMap<String, String>,
    /// Width in columns; longer lines wrap.
    pub cols: u16,
    /// Most rows drawn (prompt included); the rest is cut with a marker.
    pub max_rows: Option<u16>,
    /// The exit code the command must end with.
    pub exit: i32,
    /// How long the command may run, in milliseconds.
    pub timeout_ms: u64,
}

/// What a command scene executes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandRun {
    /// A program and its arguments, run directly.
    Argv(Vec<String>),
    /// A line for `sh -c`.
    Shell(String),
}

/// Where a pointer step goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// A cell: column, row (0-based, from the top-left corner).
    Cell(u16, u16),
    /// The first cell of the `nth` (1-based) occurrence of a visible text,
    /// moved by (`dx`, `dy`) cells.
    Text {
        /// The text, as it appears on one screen row.
        text: String,
        /// Which occurrence, in reading order (1 is the first).
        nth: usize,
        /// Columns to the right of the text's first cell.
        dx: i32,
        /// Rows below it.
        dy: i32,
    },
}

/// One step of a TUI scene.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Press these chords (key-script syntax).
    Keys(Vec<KeyChord>),
    /// Type this text character by character.
    Type(String),
    /// A bracketed paste.
    Paste(String),
    /// A left click (`count` 2: a double click, 3: a triple click).
    Click {
        /// Where.
        at: Target,
        /// How many presses.
        count: u8,
    },
    /// A right click.
    RightClick(Target),
    /// Pointer motion, no button.
    Hover(Target),
    /// `by` wheel notches (positive: down).
    Wheel {
        /// Where the pointer is.
        at: Target,
        /// Notches; negative scrolls up.
        by: i32,
    },
    /// A left-button drag.
    Drag {
        /// Where the button goes down.
        from: Target,
        /// Where it comes up.
        to: Target,
    },
    /// Resize the terminal (columns, rows).
    Resize(u16, u16),
    /// Let this much real time pass (milliseconds), applying what the
    /// engine reports meanwhile.
    Wait(u64),
    /// Wait until the screen contains the text.
    WaitFor {
        /// The text.
        text: String,
        /// Give up (and fail the scene) after this many milliseconds.
        timeout_ms: u64,
    },
    /// Wait until the screen no longer contains the text.
    WaitGone {
        /// The text.
        text: String,
        /// Give up (and fail the scene) after this many milliseconds.
        timeout_ms: u64,
    },
    /// Move the app's clock this many milliseconds forward without
    /// waiting (toasts expire, timers fire).
    Tick(u64),
    /// Write the screen as `<name>.svg`.
    Shot(String),
}

impl Step {
    /// The step's verb, as the scene file spells it (for error messages).
    pub fn verb(&self) -> &'static str {
        match self {
            Self::Keys(_) => "keys",
            Self::Type(_) => "type",
            Self::Paste(_) => "paste",
            Self::Click { .. } => "click",
            Self::RightClick(_) => "right_click",
            Self::Hover(_) => "hover",
            Self::Wheel { .. } => "wheel",
            Self::Drag { .. } => "drag",
            Self::Resize(..) => "resize",
            Self::Wait(_) => "wait",
            Self::WaitFor { .. } => "wait_for",
            Self::WaitGone { .. } => "wait_gone",
            Self::Tick(_) => "tick",
            Self::Shot(_) => "shot",
        }
    }
}

/// Why a scene file was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneError(pub String);

impl fmt::Display for SceneError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for SceneError {}

// ---- the file as written ------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    /// Default size of every TUI scene.
    size: Option<[u16; 2]>,
    #[serde(default)]
    scene: Vec<RawScene>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawScene {
    name: String,
    // TUI scenes.
    size: Option<[u16; 2]>,
    tutorial: Option<bool>,
    tips: Option<bool>,
    steps: Option<Vec<RawStep>>,
    // Command scenes.
    command: Option<Vec<String>>,
    sh: Option<String>,
    cwd: Option<PathBuf>,
    display: Option<String>,
    prompt: Option<String>,
    env: Option<BTreeMap<String, String>>,
    cols: Option<u16>,
    max_rows: Option<u16>,
    exit: Option<i32>,
    timeout: Option<u64>,
}

/// A cell (`[column, row]`) or a visible text.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
enum RawTarget {
    Cell([u16; 2]),
    Text(String),
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStep {
    // Verbs: exactly one per step.
    keys: Option<String>,
    #[serde(rename = "type")]
    type_text: Option<String>,
    paste: Option<String>,
    click: Option<RawTarget>,
    right_click: Option<RawTarget>,
    hover: Option<RawTarget>,
    wheel: Option<RawTarget>,
    drag: Option<RawTarget>,
    resize: Option<[u16; 2]>,
    wait: Option<u64>,
    wait_for: Option<String>,
    wait_gone: Option<String>,
    tick: Option<u64>,
    shot: Option<String>,
    // Modifiers.
    nth: Option<usize>,
    dx: Option<i32>,
    dy: Option<i32>,
    count: Option<u8>,
    by: Option<i32>,
    to: Option<RawTarget>,
    to_nth: Option<usize>,
    to_dx: Option<i32>,
    to_dy: Option<i32>,
    timeout: Option<u64>,
}

/// Which modifiers a step carries (for "does not take" errors).
struct Mods<'a> {
    step: &'a RawStep,
}

impl Mods<'_> {
    /// The modifiers present that are not in `allowed`.
    fn extra(&self, allowed: &[&str]) -> Vec<&'static str> {
        let s = self.step;
        [
            ("nth", s.nth.is_some()),
            ("dx", s.dx.is_some()),
            ("dy", s.dy.is_some()),
            ("count", s.count.is_some()),
            ("by", s.by.is_some()),
            ("to", s.to.is_some()),
            ("to_nth", s.to_nth.is_some()),
            ("to_dx", s.to_dx.is_some()),
            ("to_dy", s.to_dy.is_some()),
            ("timeout", s.timeout.is_some()),
        ]
        .into_iter()
        .filter(|(name, set)| *set && !allowed.contains(name))
        .map(|(name, _)| name)
        .collect()
    }
}

/// Modifiers of a step whose target may be a text.
const AT: [&str; 3] = ["nth", "dx", "dy"];

// ---- parsing -------------------------------------------------------------

/// Parses a scene file.
pub fn parse(text: &str) -> Result<SceneFile, SceneError> {
    let raw: RawFile = toml::from_str(text).map_err(|e| SceneError(e.to_string()))?;
    let default_size = match raw.size {
        Some(s) => size(s).map_err(|e| SceneError(format!("size: {e}")))?,
        None => DEFAULT_SIZE,
    };
    if raw.scene.is_empty() {
        return Err(SceneError("the file has no [[scene]]".to_owned()));
    }
    let mut scenes = Vec::with_capacity(raw.scene.len());
    for (i, s) in raw.scene.into_iter().enumerate() {
        let name = s.name.clone();
        let scene = scene(s, default_size)
            .map_err(|e| SceneError(format!("scene {} `{}`: {e}", i + 1, name.escape_default())))?;
        scenes.push(scene);
    }
    // Every output file is written once.
    let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
    for s in &scenes {
        for shot in shots(s) {
            if let Some(other) = seen.insert(shot, &s.name) {
                return Err(SceneError(format!(
                    "shot `{shot}` is written twice (scenes `{other}` and `{}`)",
                    s.name
                )));
            }
        }
    }
    Ok(SceneFile { scenes })
}

/// The names of the shots `scene` writes.
pub fn shots(scene: &Scene) -> Vec<&str> {
    match &scene.kind {
        SceneKind::Command(_) => vec![scene.name.as_str()],
        SceneKind::Tui(t) => t
            .steps
            .iter()
            .filter_map(|s| match s {
                Step::Shot(n) => Some(n.as_str()),
                _ => None,
            })
            .collect(),
    }
}

fn scene(s: RawScene, default_size: (u16, u16)) -> Result<Scene, String> {
    check_name(&s.name)?;
    let is_command = s.command.is_some() || s.sh.is_some();
    let kind = if is_command {
        let tui_keys = [
            ("size", s.size.is_some()),
            ("tutorial", s.tutorial.is_some()),
            ("tips", s.tips.is_some()),
            ("steps", s.steps.is_some()),
        ];
        if let Some((key, _)) = tui_keys.iter().find(|(_, set)| *set) {
            return Err(format!(
                "`{key}` belongs to a TUI scene; this one runs a command"
            ));
        }
        let run = match (s.command, s.sh) {
            (Some(_), Some(_)) => return Err("give `command` or `sh`, not both".to_owned()),
            (Some(argv), None) => {
                if argv.first().is_none_or(String::is_empty) {
                    return Err("`command` needs a program".to_owned());
                }
                CommandRun::Argv(argv)
            }
            (None, Some(line)) => {
                if line.trim().is_empty() {
                    return Err("`sh` is empty".to_owned());
                }
                CommandRun::Shell(line)
            }
            (None, None) => return Err("no command".to_owned()),
        };
        let cols = s.cols.unwrap_or(DEFAULT_COLS);
        if !(20..=MAX_SIDE).contains(&cols) {
            return Err(format!("`cols` must be 20 to {MAX_SIDE}"));
        }
        if s.max_rows.is_some_and(|r| !(3..=MAX_SIDE).contains(&r)) {
            return Err(format!("`max_rows` must be 3 to {MAX_SIDE}"));
        }
        SceneKind::Command(CommandScene {
            run,
            cwd: s.cwd,
            display: s.display,
            prompt: s.prompt.unwrap_or_else(|| "$ ".to_owned()),
            env: s.env.unwrap_or_default(),
            cols,
            max_rows: s.max_rows,
            exit: s.exit.unwrap_or(0),
            timeout_ms: s.timeout.unwrap_or(DEFAULT_COMMAND_TIMEOUT_MS),
        })
    } else {
        let command_keys = [
            ("cwd", s.cwd.is_some()),
            ("display", s.display.is_some()),
            ("prompt", s.prompt.is_some()),
            ("env", s.env.is_some()),
            ("cols", s.cols.is_some()),
            ("max_rows", s.max_rows.is_some()),
            ("exit", s.exit.is_some()),
            ("timeout", s.timeout.is_some()),
        ];
        if let Some((key, _)) = command_keys.iter().find(|(_, set)| *set) {
            return Err(format!(
                "`{key}` belongs to a command scene; this one has no `command` or `sh`"
            ));
        }
        let size = match s.size {
            Some(v) => size(v).map_err(|e| format!("size: {e}"))?,
            None => default_size,
        };
        let mut steps = Vec::new();
        for (i, raw) in s.steps.unwrap_or_default().into_iter().enumerate() {
            steps.push(step(raw).map_err(|e| format!("step {}: {e}", i + 1))?);
        }
        if !steps.iter().any(|s| matches!(s, Step::Shot(_))) {
            steps.push(Step::Shot(s.name.clone()));
        }
        let tutorial = s.tutorial.unwrap_or(false);
        SceneKind::Tui(TuiScene {
            size,
            tutorial,
            // The tutorial runs on the default config.
            tips: s.tips.unwrap_or(tutorial),
            steps,
        })
    };
    Ok(Scene { name: s.name, kind })
}

/// A scene or shot name is a file name stem: letters, digits, `.`, `_`
/// and `-`, not starting with a dot.
fn check_name(name: &str) -> Result<(), String> {
    let ok = !name.is_empty()
        && name.len() <= 100
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if ok {
        Ok(())
    } else {
        Err(format!(
            "the name `{}` is not a file name of letters, digits, `.`, `_` and `-`",
            name.escape_default()
        ))
    }
}

fn size(v: [u16; 2]) -> Result<(u16, u16), String> {
    let [w, h] = v;
    if (20..=MAX_SIDE).contains(&w) && (5..=MAX_SIDE).contains(&h) {
        Ok((w, h))
    } else {
        Err(format!(
            "[{w}, {h}] is not [columns 20 to {MAX_SIDE}, rows 5 to {MAX_SIDE}]"
        ))
    }
}

fn target(
    raw: RawTarget,
    nth: Option<usize>,
    dx: Option<i32>,
    dy: Option<i32>,
) -> Result<Target, String> {
    match raw {
        RawTarget::Cell([x, y]) => {
            if nth.is_some() || dx.is_some() || dy.is_some() {
                return Err("`nth`, `dx` and `dy` go with a text, not with a cell".to_owned());
            }
            Ok(Target::Cell(x, y))
        }
        RawTarget::Text(text) => {
            if text.is_empty() {
                return Err("the text to find is empty".to_owned());
            }
            if text.contains('\n') {
                return Err("the text to find must be on one screen row".to_owned());
            }
            let nth = nth.unwrap_or(1);
            if nth == 0 {
                return Err("`nth` counts from 1".to_owned());
            }
            Ok(Target::Text {
                text,
                nth,
                dx: dx.unwrap_or(0),
                dy: dy.unwrap_or(0),
            })
        }
    }
}

fn step(mut s: RawStep) -> Result<Step, String> {
    let verbs = [
        ("keys", s.keys.is_some()),
        ("type", s.type_text.is_some()),
        ("paste", s.paste.is_some()),
        ("click", s.click.is_some()),
        ("right_click", s.right_click.is_some()),
        ("hover", s.hover.is_some()),
        ("wheel", s.wheel.is_some()),
        ("drag", s.drag.is_some()),
        ("resize", s.resize.is_some()),
        ("wait", s.wait.is_some()),
        ("wait_for", s.wait_for.is_some()),
        ("wait_gone", s.wait_gone.is_some()),
        ("tick", s.tick.is_some()),
        ("shot", s.shot.is_some()),
    ];
    let present: Vec<&str> = verbs
        .iter()
        .filter(|(_, set)| *set)
        .map(|(n, _)| *n)
        .collect();
    let verb = match present.as_slice() {
        [one] => *one,
        [] => {
            return Err(format!(
                "no verb; a step is one of {}",
                verbs.map(|(n, _)| n).join(", ")
            ))
        }
        many => return Err(format!("one verb per step, found {}", many.join(" and "))),
    };
    let allowed: &[&str] = match verb {
        "click" => &["nth", "dx", "dy", "count"],
        "right_click" | "hover" => &AT,
        "wheel" => &["nth", "dx", "dy", "by"],
        "drag" => &["nth", "dx", "dy", "to", "to_nth", "to_dx", "to_dy"],
        "wait_for" | "wait_gone" => &["timeout"],
        _ => &[],
    };
    let extra = Mods { step: &s }.extra(allowed);
    if !extra.is_empty() {
        return Err(format!("`{verb}` does not take `{}`", extra.join("`, `")));
    }
    let at = |raw: RawTarget, s: &RawStep| target(raw, s.nth, s.dx, s.dy);
    if let Some(script) = s.keys.take() {
        let chords = crate::keyscript::parse(&script)?;
        if chords.is_empty() {
            return Err("`keys` is empty".to_owned());
        }
        return Ok(Step::Keys(chords));
    }
    if let Some(text) = s.type_text.take() {
        return Ok(Step::Type(text));
    }
    if let Some(text) = s.paste.take() {
        return Ok(Step::Paste(text));
    }
    if let Some(raw) = s.click.take() {
        let count = s.count.unwrap_or(1);
        if !(1..=3).contains(&count) {
            return Err("`count` is 1, 2 or 3".to_owned());
        }
        return Ok(Step::Click {
            at: at(raw, &s)?,
            count,
        });
    }
    if let Some(raw) = s.right_click.take() {
        return Ok(Step::RightClick(at(raw, &s)?));
    }
    if let Some(raw) = s.hover.take() {
        return Ok(Step::Hover(at(raw, &s)?));
    }
    if let Some(raw) = s.wheel.take() {
        let by = s.by.unwrap_or(3);
        if by == 0 || by.unsigned_abs() > 1_000 {
            return Err("`by` is a number of notches, -1000 to 1000 and not 0".to_owned());
        }
        return Ok(Step::Wheel {
            at: at(raw, &s)?,
            by,
        });
    }
    if let Some(raw) = s.drag.take() {
        let Some(to) = s.to.take() else {
            return Err("`drag` needs `to`".to_owned());
        };
        return Ok(Step::Drag {
            from: at(raw, &s)?,
            to: target(to, s.to_nth, s.to_dx, s.to_dy).map_err(|e| format!("to: {e}"))?,
        });
    }
    if let Some(v) = s.resize {
        let (w, h) = size(v).map_err(|e| format!("resize: {e}"))?;
        return Ok(Step::Resize(w, h));
    }
    if let Some(ms) = s.wait {
        if ms > 120_000 {
            return Err("`wait` is at most 120000 ms".to_owned());
        }
        return Ok(Step::Wait(ms));
    }
    let timeout_ms = s.timeout.unwrap_or(DEFAULT_TIMEOUT_MS);
    if let Some(text) = s.wait_for.take() {
        if text.is_empty() {
            return Err("`wait_for` is empty".to_owned());
        }
        return Ok(Step::WaitFor { text, timeout_ms });
    }
    if let Some(text) = s.wait_gone.take() {
        if text.is_empty() {
            return Err("`wait_gone` is empty".to_owned());
        }
        return Ok(Step::WaitGone { text, timeout_ms });
    }
    if let Some(ms) = s.tick {
        return Ok(Step::Tick(ms));
    }
    match s.shot.take() {
        Some(name) => {
            check_name(&name)?;
            Ok(Step::Shot(name))
        }
        // `verb` named one of the fields above.
        None => Err("no verb".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tui(file: &SceneFile, i: usize) -> &TuiScene {
        match file.scenes.get(i).map(|s| &s.kind) {
            Some(SceneKind::Tui(t)) => t,
            other => panic!("scene {i} is not a TUI scene: {other:?}"),
        }
    }

    fn err(text: &str) -> String {
        match parse(text) {
            Err(e) => e.0,
            Ok(f) => panic!("parsed: {f:?}"),
        }
    }

    #[test]
    fn a_scene_without_a_shot_takes_one_at_the_end() {
        let f = parse("[[scene]]\nname = \"main\"\n").unwrap();
        let t = tui(&f, 0);
        assert_eq!(t.size, DEFAULT_SIZE);
        assert!(!t.tutorial && !t.tips);
        assert_eq!(t.steps, [Step::Shot("main".to_owned())]);
        let f = parse(
            "[[scene]]\nname = \"a\"\ntips = true\n[[scene]]\nname = \"b\"\ntutorial = true\n",
        )
        .unwrap();
        assert!(tui(&f, 0).tips && !tui(&f, 0).tutorial);
        assert!(tui(&f, 1).tips && tui(&f, 1).tutorial);
    }

    #[test]
    fn every_step_type_parses() {
        let f = parse(
            r#"
size = [100, 30]

[[scene]]
name = "all"
size = [90, 28]
tutorial = true
steps = [
  { keys = "ctrl+g t j enter" },
  { type = "GET /" },
  { paste = "a\nb" },
  { click = [3, 4] },
  { click = "Send", nth = 2, dx = 1, dy = -1, count = 2 },
  { right_click = "row" },
  { hover = [0, 0] },
  { wheel = "Traffic", by = -2 },
  { drag = [1, 2], to = "end", to_nth = 3, to_dx = 4 },
  { resize = [80, 24] },
  { wait = 250 },
  { wait_for = "200", timeout = 500 },
  { wait_gone = "Recording" },
  { tick = 5000 },
  { shot = "all-1" },
  { keys = "esc" },
  { shot = "all-2" },
]

[[scene]]
name = "second"
"#,
        )
        .unwrap();
        let t = tui(&f, 0);
        assert_eq!(t.size, (90, 28));
        assert!(t.tutorial);
        let verbs: Vec<&str> = t.steps.iter().map(Step::verb).collect();
        assert_eq!(
            verbs,
            [
                "keys",
                "type",
                "paste",
                "click",
                "click",
                "right_click",
                "hover",
                "wheel",
                "drag",
                "resize",
                "wait",
                "wait_for",
                "wait_gone",
                "tick",
                "shot",
                "keys",
                "shot"
            ]
        );
        assert!(matches!(t.steps.first(), Some(Step::Keys(c)) if c.len() == 4));
        assert_eq!(
            t.steps.get(4),
            Some(&Step::Click {
                at: Target::Text {
                    text: "Send".to_owned(),
                    nth: 2,
                    dx: 1,
                    dy: -1
                },
                count: 2
            })
        );
        assert_eq!(
            t.steps.get(7),
            Some(&Step::Wheel {
                at: Target::Text {
                    text: "Traffic".to_owned(),
                    nth: 1,
                    dx: 0,
                    dy: 0
                },
                by: -2
            })
        );
        assert_eq!(
            t.steps.get(8),
            Some(&Step::Drag {
                from: Target::Cell(1, 2),
                to: Target::Text {
                    text: "end".to_owned(),
                    nth: 3,
                    dx: 4,
                    dy: 0
                }
            })
        );
        assert_eq!(
            t.steps.get(11),
            Some(&Step::WaitFor {
                text: "200".to_owned(),
                timeout_ms: 500
            })
        );
        assert_eq!(
            t.steps.get(12),
            Some(&Step::WaitGone {
                text: "Recording".to_owned(),
                timeout_ms: DEFAULT_TIMEOUT_MS
            })
        );
        // No implicit shot is added to a scene that takes its own.
        assert_eq!(shots(&f.scenes[0]), ["all-1", "all-2"]);
        // The file's default size reaches a scene without its own.
        assert_eq!(tui(&f, 1).size, (100, 30));
    }

    #[test]
    fn command_scenes_parse_both_forms() {
        let f = parse(
            r##"
[[scene]]
name = "help"
command = ["{hexe}", "--help"]
display = "hexe --help"
cwd = "../.."
cols = 90
max_rows = 40
exit = 0
timeout = 5000
env = { HOME = "/home/you", NO_COLOR = "" }

[[scene]]
name = "pipe"
sh = "printf 'a\n' | wc -l"
prompt = "# "
"##,
        )
        .unwrap();
        let SceneKind::Command(c) = &f.scenes[0].kind else {
            panic!("not a command scene");
        };
        assert_eq!(
            c.run,
            CommandRun::Argv(vec!["{hexe}".to_owned(), "--help".to_owned()])
        );
        assert_eq!(c.display.as_deref(), Some("hexe --help"));
        assert_eq!(c.cwd.as_deref(), Some(std::path::Path::new("../..")));
        assert_eq!(
            (c.cols, c.max_rows, c.exit, c.timeout_ms),
            (90, Some(40), 0, 5000)
        );
        assert_eq!(c.env.get("HOME").map(String::as_str), Some("/home/you"));
        assert_eq!(c.prompt, "$ ");
        let SceneKind::Command(c) = &f.scenes[1].kind else {
            panic!("not a command scene");
        };
        assert_eq!(c.run, CommandRun::Shell("printf 'a\n' | wc -l".to_owned()));
        assert_eq!(
            (c.cols, c.max_rows, c.prompt.as_str()),
            (DEFAULT_COLS, None, "# ")
        );
        assert_eq!(shots(&f.scenes[1]), ["pipe"]);
    }

    #[test]
    fn errors_name_the_scene_and_the_step() {
        let e =
            err("[[scene]]\nname = \"a\"\nsteps = [{ keys = \"j\" }, { keys = \"ctrl+nope\" }]\n");
        assert!(
            e.starts_with("scene 1 `a`: step 2: key script token `ctrl+nope`"),
            "{e}"
        );
        let e = err("[[scene]]\nname = \"a\"\nsteps = [{ wait = 1, keys = \"j\" }]\n");
        assert_eq!(
            e,
            "scene 1 `a`: step 1: one verb per step, found keys and wait"
        );
        let e = err("[[scene]]\nname = \"a\"\nsteps = [{ nth = 2 }]\n");
        assert!(
            e.starts_with("scene 1 `a`: step 1: no verb; a step is one of keys, type"),
            "{e}"
        );
        let e = err("[[scene]]\nname = \"a\"\nsteps = [{ keys = \"j\", timeout = 3 }]\n");
        assert_eq!(e, "scene 1 `a`: step 1: `keys` does not take `timeout`");
        let e = err("[[scene]]\nname = \"a\"\nsteps = [{ click = [1, 2], nth = 2 }]\n");
        assert!(e.contains("go with a text, not with a cell"), "{e}");
        let e = err("[[scene]]\nname = \"a\"\nsteps = [{ drag = \"x\" }]\n");
        assert_eq!(e, "scene 1 `a`: step 1: `drag` needs `to`");
        let e = err("[[scene]]\nname = \"a\"\nsteps = [{ clack = \"x\" }]\n");
        assert!(e.contains("unknown field `clack`"), "{e}");
    }

    #[test]
    fn bad_files_are_refused() {
        assert_eq!(err(""), "the file has no [[scene]]");
        assert!(err("[[scene]]\nname = \"../x\"\n").contains("is not a file name"));
        assert!(err("[[scene]]\nname = \"a\"\nsize = [5, 5]\n").contains("size: [5, 5] is not"));
        assert!(err("[[scene]]\nname = \"a\"\nbogus = 1\n").contains("unknown field `bogus`"));
        // A shot is written once, across scenes too.
        let e =
            err("[[scene]]\nname = \"a\"\n[[scene]]\nname = \"b\"\nsteps = [{ shot = \"a\" }]\n");
        assert_eq!(e, "shot `a` is written twice (scenes `a` and `b`)");
        // The two kinds do not mix.
        let e = err("[[scene]]\nname = \"a\"\nsh = \"ls\"\nsteps = []\n");
        assert!(e.contains("`steps` belongs to a TUI scene"), "{e}");
        let e = err("[[scene]]\nname = \"a\"\ncols = 80\n");
        assert!(e.contains("`cols` belongs to a command scene"), "{e}");
        let e = err("[[scene]]\nname = \"a\"\nsh = \"ls\"\ncommand = [\"ls\"]\n");
        assert!(e.contains("not both"), "{e}");
    }
}
