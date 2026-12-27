//! **The tutorial is a test** (Q6, `docs/design/tutorial.md` §12,
//! `docs/ux/tour.md` §18).
//!
//! Loads the compiled-in tutorial and plays **every step** with the test
//! driver over a real **example-project engine** (Q7): the demo shop on
//! loopback, its origin the only scope, the twenty-request session recorded
//! through HEXE's own proxy (`#11 POST /api/v1/cart`, `#12 GET
//! /api/v1/export` → 500 with a stack trace, `GET /search?q=hexe…`, one
//! 3xx), every client loopback-only. For each
//! step it asserts that the anchor resolves to a region the frame recorded,
//! that every `{action.id}` in its words names an action that exists and
//! resolves to a chord the terminal can deliver (or, for an action with no
//! default key, its palette route), that every action the step names
//! exists, and that the step completes: a Look by its key, a Press or Do by
//! `[ Show me ]` — whose scripted actions must make the step's own action or
//! check hold (never a forced completion).
//!
//! Steps whose feature is not built yet are on [`PENDING`], **the one
//! allow-list**: the test fails when a step not on it breaks, and also when a
//! step on it starts to play green (its dependency landed: take it off).

use std::time::Duration;

use hexe_core::net::DialProbe;

use crate::action::Action;
use crate::app::tutorial_app::{ANCHOR_SLOT, TUTORIAL_NOTE};
use crate::engine::example::ExampleOptions;
use crate::hit::HitTarget;
use crate::testkit::{App, RealEngine};
use crate::tutorial::model::{self, Completes, Kind};
use crate::tutorial::{words, TutorialCmd};

/// Steps that cannot play green yet: `(chapter, step, reason, item)`, both
/// numbers from 1 as in `docs/ux/tour.md` §7.
pub const PENDING: &[(usize, usize, &str, &str)] = &[];

/// Payload actions a step may name by id (not bindable, so not in
/// `Action::from_id`).
const PAYLOAD_IDS: &[&str] = &[
    "recast.history_select",
    "mouse.insertion_point",
    "mouse.settings_menu_pick",
    "insertion.scan",
    "bench.open",
    // U9: the Map tree's arrow (a click; the chapter's mouse path).
    "mouse.target_toggle",
];

/// How long the engine may stay quiet before a step is judged.
const QUIET: Duration = Duration::from_millis(60);

/// How long the example project may take to record its session.
const SEED_WAIT: Duration = crate::testkit::engine::WAIT;

/// The example engine (Q7): the demo shop on an ephemeral loopback port, its
/// origin the only scope, the twenty-request session seeded through the
/// proxy, every client loopback-only and recorded by `probe`.
pub async fn example_rig(probe: Option<DialProbe>, shop_port: u16) -> RealEngine {
    example_rig_planted(probe, shop_port, None).await
}

/// The user's plugins folder and state folder as the app would hand them
/// to the engine (PC6 acceptance 17: a plugin planted there).
#[derive(Debug, Clone)]
pub struct Planted {
    /// `<config>/plugins`.
    pub plugins: std::path::PathBuf,
    /// The state folder (`plugins/grants.toml` lives under it).
    pub state: std::path::PathBuf,
}

/// [`example_rig`] started with the user's `planted` folders in its
/// options, as the app starts it: the example project must not use them.
async fn example_rig_planted(
    probe: Option<DialProbe>,
    shop_port: u16,
    planted: Option<Planted>,
) -> RealEngine {
    RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, |o| {
        if let Some(p) = planted {
            o.plugins_dir = Some(p.plugins);
            o.data_dir = Some(p.state);
        }
        o.example = Some(ExampleOptions {
            shop_port,
            seed: true,
            probe,
            full: false,
        });
    })
    .await
}

/// The lens app at `w`×`h` in the example project (the demo shop running,
/// the session recorded), every dial recorded by `probe`.
pub async fn fixture_with(w: u16, h: u16, probe: Option<DialProbe>) -> (App, RealEngine) {
    fixture_at(w, h, probe, 0).await
}

/// [`fixture_with`] with the shop's preferred port (`0`: any).
pub async fn fixture_at(
    w: u16,
    h: u16,
    probe: Option<DialProbe>,
    shop_port: u16,
) -> (App, RealEngine) {
    fixture_planted(w, h, probe, shop_port, None).await
}

/// [`fixture_at`] over [`example_rig_planted`].
async fn fixture_planted(
    w: u16,
    h: u16,
    probe: Option<DialProbe>,
    shop_port: u16,
    planted: Option<Planted>,
) -> (App, RealEngine) {
    let mut rig = example_rig_planted(probe, shop_port, planted).await;
    let mut app = App::sized(w, h);
    // A real config directory (inside the rig's), so Settings has a file
    // to show and chapter 7 a config to preview over (Q8).
    let config = user_config(rig.dir.path());
    let _ = app.state.config_loaded(&std::sync::Arc::new(config), true);
    app.lens();
    app.state.start_example(None, false);
    app.attach(&rig);
    let deadline = tokio::time::Instant::now() + SEED_WAIT;
    while app
        .state
        .example
        .as_ref()
        .and_then(|e| e.info.as_ref())
        .and_then(|i| i.seeded)
        .is_none()
    {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the example session was never recorded; saw {:#?}",
            rig.seen
        );
        app.pump(&mut rig, QUIET).await;
    }
    settle(&mut app, &mut rig).await;
    // A row recorded while the list was first read joins it a count and a
    // page later. The Scan chapter's start state selects this one, at once.
    wait_drawn(&mut app, &mut rig, |a| {
        list_paths(a)
            .iter()
            .any(|p| p.starts_with("/search?q=hexe"))
    })
    .await;
    (app, rig)
}

/// The user's `config.toml` the tutorial must never touch (Q8): a comment,
/// a theme and a key of its own.
pub const USER_CONFIG: &str =
    "# my settings: hands off\n[ui]\ntheme = \"dark\" # mine\n\n[mouse]\nscroll_lines = 4\n";

/// A config directory under `root` holding [`USER_CONFIG`], loaded.
pub fn user_config(root: &std::path::Path) -> crate::config::Config {
    let dir = root.join("user-config");
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(dir.join(crate::config::CONFIG_FILE), USER_CONFIG)
        .unwrap_or_else(|e| panic!("{e}"));
    crate::config::load(&dir).unwrap_or_else(|e| panic!("{e}"))
}

/// Lets the engine's answers arrive and the frames settle.
pub async fn settle(app: &mut App, rig: &mut RealEngine) {
    for _ in 0..3 {
        app.pump(rig, QUIET).await;
        app.tick(400);
        app.settle();
    }
    // Moves after a `wait` are about a row or its record, which a busy machine
    // may answer later than that: the app's clock stands still for it.
    let deadline = std::time::Instant::now() + LOADED_WAIT;
    while app.state.tutorial_due() && std::time::Instant::now() < deadline {
        app.pump(rig, Duration::from_millis(25)).await;
        app.settle();
    }
    // `[ Show me ]` left something on screen to be seen: its time passes.
    if app.state.tutorial_holding() {
        app.tick(crate::tutorial::SHOW_HOLD.as_millis() as u64);
        app.settle();
        app.pump(rig, QUIET).await;
    }
}

/// True while Traffic (the one tool with a message view) still reads the
/// selected row's record.
fn record_due(app: &App) -> bool {
    app.state.active_tool().is_some_and(|t| {
        let facts = crate::tools::tutorial_facts_of(t);
        facts.msg_view.is_some() && facts.selection.is_some() && facts.request.is_none()
    })
}

/// How long a test waits for something a surface loads off the UI thread
/// (a tree build, the Map card's world answer, a history page) under a
/// loaded full test run.
pub(crate) const LOADED_WAIT: Duration = Duration::from_secs(30);

/// Redraws and lets the engine's answers arrive until `done` holds on the
/// drawn frame, at most [`LOADED_WAIT`] of wall time: whether it held. A
/// wait on the condition itself, never a fixed sleep.
pub(crate) async fn wait_drawn(
    app: &mut App,
    rig: &mut RealEngine,
    done: impl Fn(&App) -> bool,
) -> bool {
    let deadline = std::time::Instant::now() + LOADED_WAIT;
    loop {
        app.state.dirty = true;
        app.settle();
        if done(app) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        app.pump(rig, Duration::from_millis(25)).await;
        app.tick(25);
    }
}

/// The step's lit anchor on the drawn frame.
pub fn lit_anchor(app: &App) -> Option<ratatui::layout::Rect> {
    app.hits()
        .notes_for(TUTORIAL_NOTE)
        .find_map(|(slot, n)| match n {
            crate::hit::LayoutNote::Area(r) if slot == ANCHOR_SLOT => Some(r),
            _ => None,
        })
}

/// Where the drawn frame recorded `region`.
fn region_at(app: &App, region: crate::tutorial::anchor::Region) -> Option<ratatui::layout::Rect> {
    app.hits()
        .named()
        .iter()
        .find_map(|(r, n)| (*n == region).then_some(*r))
}

/// The active list's rows (paths), as the tutorial reads them.
fn list_paths(app: &App) -> Vec<String> {
    app.state
        .active_tool()
        .and_then(|t| crate::tools::tutorial_facts_of(t).list.and_then(|l| l.rows))
        .unwrap_or_default()
        .into_iter()
        .map(|r| r.path)
        .collect()
}

/// The pending entry of step `(ci, si)` (0-based) at width `w`: [`PENDING`]
/// at every width; from 100 cells (the exchange column replaces the peek,
/// U5) also the entries of [`PENDING`] whose item names the width level.
fn pending(
    ci: usize,
    si: usize,
    w: u16,
) -> Option<&'static (usize, usize, &'static str, &'static str)> {
    PENDING.iter().find(|p| {
        p.0 == ci + 1
            && p.1 == si + 1
            && (!p.3.ends_with(WIDE) || w >= crate::shell::levels::TWO_COLUMNS)
    })
}

/// The item suffix of a [`PENDING`] entry that is pending only from 100
/// cells.
const WIDE: &str = "(from 100 cells)";

/// An action id a step names exists.
fn action_exists(id: &str) -> bool {
    let base = id.strip_suffix(".*").unwrap_or(id);
    Action::from_id(base).is_some()
        || PAYLOAD_IDS.contains(&base)
        || Action::all()
            .iter()
            .any(|a| a.id().starts_with(&format!("{base}.")))
}

/// Checks the words of the step on screen: placeholders resolve, and to a
/// deliverable chord unless the action has no default key at all.
fn lint_words(app: &App, texts: &[&str], at: &str) -> Vec<String> {
    let mut bad = Vec::new();
    let chain = app.state.chain_inner();
    let labels = app.state.labeler();
    for text in texts {
        let (_, unresolved) = words::fill(text, &chain, &labels, words::Values { n: Some(20) });
        for u in unresolved {
            bad.push(format!("{at}: unknown placeholder {{{}}}", u.0));
        }
        for id in words::placeholders(text) {
            let bare = id.split_once('@').map_or(id.as_str(), |(a, _)| a);
            let Some(action) = Action::from_id(bare) else {
                continue;
            };
            let has_default = crate::keymap::Context::ALL
                .iter()
                .any(|c| !app.state.keymap.declared(*c, &action).is_empty());
            let id = if id == "tutorial.next" {
                "tutorial.next@tutorial".to_owned()
            } else {
                id
            };
            let key = words::key(&id, &chain, &labels).unwrap_or_default();
            if has_default && key.starts_with("palette › ") {
                bad.push(format!("{at}: {{{id}}} has no deliverable chord here"));
            }
        }
    }
    bad
}

/// QA-2300: the callout on screen covers nothing the step lights or keeps
/// in sight (its anchors, `keep`, the selected row, an open overlay): the
/// rects the layer noted, against the callout's.
/// QA-2405 (third playtest): the card said `Alt+Shift+R` while the
/// tutorial's status line said `M-Sh-R`. Every tutorial surface (its
/// status line, the callout) spells a chord in the full style the prose
/// uses: no compact `^R`, `M-…` or `Sh-` form.
pub fn one_notation(app: &App, at: &str) -> Vec<String> {
    use crate::app::tutorial_app::CALLOUT_SLOT;
    use crate::hit::LayoutNote;
    let screen = app.screen();
    let lines: Vec<&str> = screen.lines().collect();
    let mut rows: Vec<String> = lines.last().map(|l| (*l).to_owned()).into_iter().collect();
    let callout = app
        .hits()
        .notes_for(TUTORIAL_NOTE)
        .find_map(|(slot, n)| match n {
            LayoutNote::Area(r) if slot == CALLOUT_SLOT => Some(r),
            _ => None,
        });
    if let Some(c) = callout {
        for y in c.y..c.bottom() {
            if let Some(l) = lines.get(usize::from(y)) {
                rows.push(
                    l.chars()
                        .skip(usize::from(c.x))
                        .take(usize::from(c.width))
                        .collect(),
                );
            }
        }
    }
    let compact = |t: &str| {
        let t = t.trim_matches(|c: char| !c.is_alphanumeric() && !"^-+".contains(c));
        (t.starts_with("M-") && t.len() > 2)
            || t.contains("Sh-")
            || t.starts_with('^') && t.chars().nth(1).is_some_and(|c| c.is_ascii_uppercase())
    };
    rows.iter()
        .filter(|r| r.split_whitespace().any(compact))
        .map(|r| format!("{at}: a compact key label on a tutorial surface: {r:?}"))
        .collect()
}

/// QA-2406 (third playtest): a step's *click target* — the control its
/// words name after `click` — stays in sight, not only its anchors. Every
/// on-screen occurrence of the named word that a hit region records must
/// not all be under the callout: when the word is drawn somewhere, at
/// least one drawn copy outside the callout is clickable. A word not on
/// screen yet (the step comes before it appears) is not judged here.
pub fn click_targets_clear(app: &App, texts: &[&str], at: &str) -> Vec<String> {
    use crate::app::tutorial_app::CALLOUT_SLOT;
    use crate::hit::LayoutNote;
    let Some(callout) = app
        .hits()
        .notes_for(TUTORIAL_NOTE)
        .find_map(|(slot, n)| match n {
            LayoutNote::Area(r) if slot == CALLOUT_SLOT => Some(r),
            _ => None,
        })
    else {
        return Vec::new();
    };
    let mut targets: Vec<String> = Vec::new();
    for t in texts {
        let words: Vec<&str> = t.split_whitespace().collect();
        for (i, w) in words.iter().enumerate() {
            if w.trim_matches(|c: char| !c.is_alphabetic())
                .eq_ignore_ascii_case("click")
            {
                if let Some(next) = words.get(i + 1) {
                    let n = next.trim_matches(|c: char| !c.is_alphanumeric());
                    if !n.is_empty() && !["it", "a", "the", "one", "any"].contains(&n) {
                        targets.push(n.to_owned());
                    }
                }
            }
        }
    }
    let screen = app.screen();
    let mut bad = Vec::new();
    for target in targets {
        let mut drawn_outside = false;
        let mut drawn_under = false;
        for (y, line) in screen.lines().enumerate() {
            let chars: Vec<char> = line.chars().collect();
            let tw: Vec<char> = target.chars().collect();
            for x in 0..chars.len().saturating_sub(tw.len().saturating_sub(1)) {
                if chars.get(x..x + tw.len()) != Some(tw.as_slice()) {
                    continue;
                }
                let (cx, cy) = (u16::try_from(x).unwrap_or(0), u16::try_from(y).unwrap_or(0));
                let under = callout.contains(ratatui::layout::Position::new(cx, cy));
                let hit = app.hits().hit(cx, cy).is_some();
                if under {
                    drawn_under = true;
                } else if hit {
                    drawn_outside = true;
                }
            }
        }
        // Drawn only inside the card's own words: either the target is not
        // on screen yet, or the card covers it; the hit map tells which.
        if !drawn_outside && drawn_under {
            let covered = app.hits().regions().iter().any(|(r, t)| {
                r.intersects(callout)
                    && !matches!(t, crate::hit::HitTarget::Overlay)
                    && format!("{t:?}")
                        .to_ascii_lowercase()
                        .contains(&target.to_ascii_lowercase())
            });
            if covered {
                bad.push(format!(
                    "{at}: the callout {callout:?} covers `{target}`, the control its words say to click\n{screen}"
                ));
            }
        }
    }
    bad
}

pub fn callout_clear(app: &App, at: &str) -> Vec<String> {
    use crate::app::tutorial_app::CALLOUT_SLOT;
    use crate::hit::LayoutNote;
    use crate::ui::tutorial::KEEP_SLOT;
    let notes: Vec<(usize, ratatui::layout::Rect)> = app
        .hits()
        .notes_for(TUTORIAL_NOTE)
        .filter_map(|(slot, n)| match n {
            LayoutNote::Area(r) => Some((slot, r)),
            LayoutNote::Editor(_) => None,
        })
        .collect();
    let Some(callout) = notes
        .iter()
        .find(|(s, _)| *s == CALLOUT_SLOT)
        .map(|(_, r)| *r)
    else {
        return vec![format!("{at}: no callout\n{}", app.screen())];
    };
    notes
        .iter()
        .filter(|(s, r)| *s >= KEEP_SLOT && r.intersects(callout))
        .map(|(_, r)| {
            format!(
                "{at}: the callout {callout:?} covers {r:?}, which the step lights or keeps\n{}",
                app.screen()
            )
        })
        .collect()
}

/// What one played step showed.
#[derive(Debug, Default)]
pub(super) struct Played {
    pub(super) anchored: bool,
    pub(super) completed: bool,
    pub(super) forced: bool,
}

/// Puts step `(ci, si)` on screen and draws: whether its anchor resolves.
fn anchored_at(app: &mut App, ci: usize, si: usize) -> bool {
    let now = app.now();
    let probe = app.state.tutorial_probe();
    if let Some(r) = app.state.tutorial.runner.as_mut() {
        r.go(
            crate::tutorial::Position {
                chapter: ci,
                step: si,
            },
            now,
            &probe,
        );
    }
    app.state.dirty = true;
    app.settle();
    app.hits()
        .notes_for(TUTORIAL_NOTE)
        .any(|(slot, _)| slot == ANCHOR_SLOT)
}

/// True once the step's set-up ran and the active tool has loaded what its
/// moves work on. They do nothing before: a leading `select <path>` needs its
/// row listed, `target.expand` the row the set-up closed, and in Traffic every
/// move needs the selected row's record (it is not sent and has no insertion
/// points before).
fn grounded(app: &App) -> bool {
    let first = app.state.tutorial_step().and_then(|s| s.show_me.first());
    let opens = matches!(first, Some(model::Script::Act(id)) if id == "target.expand");
    let ready = app.state.active_tool().is_none_or(|t| {
        let facts = crate::tools::tutorial_facts_of(t);
        let rows = facts.list.and_then(|l| l.rows).unwrap_or_default();
        let listed = match first {
            Some(model::Script::Select(path)) => {
                rows.iter().any(|r| r.path.starts_with(path.as_str()))
            }
            _ => true,
        };
        // The rows of a path's methods come after it, under the same path.
        let on = facts.selection.map(|s| s.label);
        let row = rows.iter().find(|r| Some(&r.path) == on.as_ref());
        listed && !(opens && row.is_some_and(|r| r.expanded))
    });
    ready && !record_due(app) && !app.state.tutorial_waiting()
}

pub(super) async fn play_step(app: &mut App, rig: &mut RealEngine, ci: usize, si: usize) -> Played {
    // An anchor on content loaded off the UI thread (a Map tree row, the
    // card, a history row) may land a few frames after its step came on:
    // the real tutorial keeps the step and lights it when it is drawn, so
    // the run waits for that frame (bounded) before judging it.
    let here = crate::tutorial::Position {
        chapter: ci,
        step: si,
    };
    // The same goes for what its moves work on ([`grounded`]).
    wait_drawn(app, rig, |a| {
        (lit_anchor(a).is_some() && grounded(a))
            || a.state.tutorial.runner.as_ref().and_then(|r| r.at) != Some(here)
    })
    .await;
    let anchored = lit_anchor(app).is_some();
    Played {
        anchored,
        ..press_step(app, rig, ci, si).await
    }
}

/// The step's own button (`Enter` for a Look, `[ Show me ]` for the others)
/// from wherever the app is, and the engine's answers to it.
pub(super) async fn press_step(
    app: &mut App,
    rig: &mut RealEngine,
    ci: usize,
    si: usize,
) -> Played {
    let here = crate::tutorial::Position {
        chapter: ci,
        step: si,
    };
    let step = app.state.tutorial_step();
    let kind = step.map(|s| s.kind);
    let forced_before = app
        .state
        .tutorial
        .runner
        .as_ref()
        .map_or(0, |r| r.forced.len());
    match kind {
        Some(Kind::Look) => {
            app.keys("enter");
        }
        _ => {
            app.act(Action::Tutorial(TutorialCmd::ShowMe));
        }
    }
    settle(app, rig).await;
    // What a step asked the engine for (a finding is written, then counted)
    // may be answered after more than a quiet moment: wait for the step, not
    // for quiet. The app's clock stands still meanwhile, so only an answer
    // completes the step, never `[ Show me ]`'s grace.
    let waits = |a: &App| a.state.tutorial.runner.as_ref().and_then(|r| r.at) == Some(here);
    if waits(app) {
        let deadline = std::time::Instant::now() + LOADED_WAIT;
        while waits(app) && std::time::Instant::now() < deadline {
            app.pump(rig, QUIET).await;
        }
        settle(app, rig).await;
    }
    let r = app.state.tutorial.runner.as_ref();
    let completed = r.is_some_and(|r| r.completed.contains(&(ci, si)));
    let forced = r.is_some_and(|r| r.forced.len() > forced_before);
    Played {
        anchored: false,
        completed,
        forced,
    }
}

async fn play_all(w: u16, h: u16) -> (usize, Vec<String>) {
    play_all_with(w, h, None).await
}

async fn play_all_with(w: u16, h: u16, probe: Option<DialProbe>) -> (usize, Vec<String>) {
    play_all_loaded(w, h, probe, None).await
}

/// [`play_all_with`] with `plugin` loaded first (PC3: a plugin with a
/// command must not change a step).
async fn play_all_loaded(
    w: u16,
    h: u16,
    probe: Option<DialProbe>,
    plugin: Option<std::sync::Arc<dyn hexe_core::plugin::Plugin>>,
) -> (usize, Vec<String>) {
    play_all_planted(w, h, probe, plugin, None).await
}

/// [`play_all_loaded`] with the user's `planted` plugin and state folders
/// handed to the engine (PC6 acceptance 17).
async fn play_all_planted(
    w: u16,
    h: u16,
    probe: Option<DialProbe>,
    plugin: Option<std::sync::Arc<dyn hexe_core::plugin::Plugin>>,
    planted: Option<Planted>,
) -> (usize, Vec<String>) {
    let data = model::builtin().unwrap_or_else(|| panic!("the tutorial data does not load"));
    let (mut app, mut rig) = fixture_planted(w, h, probe, 0, planted.clone()).await;
    if let Some(plugin) = plugin {
        rig.engine.handle().plugins().load_plugin(plugin);
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while app.state.plugin_cmds.update.commands.is_empty() {
            assert!(
                std::time::Instant::now() < deadline,
                "the plugin's command never came"
            );
            app.pump(&mut rig, Duration::from_millis(30)).await;
        }
    }
    let mut green = 0;
    let mut failures = Vec::new();
    for (ci, ch) in data.chapters.iter().enumerate() {
        // Every chapter from its own start state (a replay from the map).
        app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
        settle(&mut app, &mut rig).await;
        for (si, step) in ch.steps.iter().enumerate() {
            let at = format!("{w}x{h} chapter {} step {}", ci + 1, si + 1);
            // The variant on screen at this width (QA-1864).
            let step = match &step.wide {
                Some(wide) if w >= crate::shell::levels::TWO_COLUMNS => wide.as_ref(),
                _ => step,
            };
            let on = app.state.tutorial.runner.as_ref().and_then(|r| r.at);
            if on.map(|a| (a.chapter, a.step)) != Some((ci, si)) {
                // Completed by the state it found (a Do whose check already
                // held): its anchor is judged on its own start state.
                let r = app.state.tutorial.runner.as_ref();
                let done = r.is_some_and(|r| {
                    r.completed.contains(&(ci, si)) && !r.forced.contains(&(ci, si))
                });
                if done && pending(ci, si, w).is_none() {
                    if let Some(resume) = on {
                        let anchored = anchored_at(&mut app, ci, si);
                        let now = app.now();
                        let probe = app.state.tutorial_probe();
                        if let Some(r) = app.state.tutorial.runner.as_mut() {
                            r.go(resume, now, &probe);
                        }
                        app.state.dirty = true;
                        app.settle();
                        if anchored {
                            green += 1;
                            continue;
                        }
                        failures.push(format!("{at}: completed on arrival, anchor not on screen"));
                        break;
                    }
                }
                failures.push(format!("{at}: not on this step (on {on:?})"));
                break;
            }
            // Every action the step names exists.
            let mut names: Vec<String> = step
                .allowed
                .iter()
                .map(|m| m.id.clone())
                .chain(
                    step.anchors
                        .iter()
                        .chain(step.also.iter())
                        .filter_map(|a| a.action().map(|m| m.id.clone())),
                )
                .collect();
            if let Completes::Action { actions, .. } = &step.completes {
                names.extend(actions.iter().map(|m| m.id.clone()));
            }
            for n in names {
                if !action_exists(&n) {
                    failures.push(format!("{at}: no action `{n}`"));
                }
            }
            let mut texts = vec![
                step.words.as_str(),
                step.plain.as_str(),
                step.nudge.as_str(),
                step.show_me_says.as_str(),
            ];
            texts.extend(step.short.as_deref());
            texts.extend(step.nudge_lost.as_deref());
            let labels: Vec<&str> = step.parts.iter().map(|p| p.label.as_str()).collect();
            texts.extend(labels);
            if pending(ci, si, w).is_none() {
                failures.extend(lint_words(&app, &texts, &at));
                failures.extend(callout_clear(&app, &at));
                failures.extend(one_notation(&app, &at));
                failures.extend(click_targets_clear(&app, &texts, &at));
            }
            let played = play_step(&mut app, &mut rig, ci, si).await;
            // PC6 §13.14: no step ever has the plugin consent dialog up.
            if matches!(app.state.overlay, Some(crate::app::Overlay::Consent(_))) {
                failures.push(format!("{at}: the plugin consent dialog is open"));
            }
            let ok = played.anchored && played.completed && !played.forced;
            match (pending(ci, si, w), ok) {
                (None, true) => green += 1,
                (None, false) => {
                    failures.push(format!(
                        "{at}: {played:?} (anchors {:?})\n{}",
                        step.anchors,
                        app.screen()
                    ));
                    break;
                }
                (Some(p), true) => failures.push(format!(
                    "{at}: plays green now: take it off PENDING ({})",
                    p.2
                )),
                (Some(_), false) => {
                    // Its dependency is still missing: on to the next step
                    // (`[ Show me ]` stops waiting after its grace), the
                    // rest of the chapter judged as it stands.
                    app.tick(2_000);
                    settle(&mut app, &mut rig).await;
                    let still = app.state.tutorial.runner.as_ref().and_then(|r| r.at)
                        == Some(crate::tutorial::Position {
                            chapter: ci,
                            step: si,
                        });
                    if still {
                        app.act(Action::Tutorial(TutorialCmd::Next));
                        app.act(Action::Tutorial(TutorialCmd::ShowMe));
                        app.tick(2_000);
                        settle(&mut app, &mut rig).await;
                    }
                }
            }
        }
        let closing = app
            .state
            .tutorial
            .runner
            .as_ref()
            .is_some_and(|r| r.closing() && r.at.is_some_and(|a| a.chapter == ci));
        let some_pending = (0..ch.steps.len()).any(|si| pending(ci, si, w).is_some());
        if closing && !some_pending {
            failures.extend(lint_words(
                &app,
                &[ch.learned.as_str()],
                &format!("chapter {} closing", ci + 1),
            ));
        }
    }
    // The last card's numbers are real (Q7): three leads found, two
    // findings written down (chapters 4 and 6).
    if let Some(r) = app.state.tutorial.runner.as_ref() {
        if r.leads.len() != 3 || r.findings_made != 2 {
            failures.push(format!(
                "{w}x{h}: leads {:?}, findings written {}",
                r.leads, r.findings_made
            ));
        }
    }
    // Q8: chapter 7 changed the theme on its preview layer only. While its
    // closing line is on the preview holds; `[ Next ]` ends the chapter
    // (and the tutorial): the user's file is byte for byte what it was,
    // and the theme is back.
    let previewed = app
        .state
        .config
        .as_ref()
        .map(|c| c.settings.ui.theme.clone());
    if previewed.as_deref() == Some("dark") {
        failures.push(format!("{w}x{h}: chapter 7 previewed nothing"));
    }
    app.act(Action::Tutorial(TutorialCmd::Next));
    settle(&mut app, &mut rig).await;
    let file = rig
        .dir
        .path()
        .join("user-config")
        .join(crate::config::CONFIG_FILE);
    let now = std::fs::read_to_string(&file).unwrap_or_default();
    if now != USER_CONFIG {
        failures.push(format!("{w}x{h}: config.toml changed:\n{now}"));
    }
    let theme = app
        .state
        .config
        .as_ref()
        .map(|c| c.settings.ui.theme.clone());
    if theme.as_deref() != Some("dark") {
        failures.push(format!("{w}x{h}: the theme was not put back: {theme:?}"));
    }
    // PC6 acceptance 17: the user's planted plugin is not even listed
    // (the example project scans no plugin folder).
    if let Some(p) = &planted {
        app.act(Action::SelectTab(crate::tools::ToolId::Extensions.tab()));
        settle(&mut app, &mut rig).await;
        let folder = std::fs::read_dir(&p.plugins)
            .ok()
            .and_then(|mut d| d.next())
            .and_then(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .unwrap_or_default();
        let screen = app.screen();
        if folder.is_empty() || screen.contains(&folder) || screen.contains("UNLOADED") {
            failures.push(format!(
                "{w}x{h}: the planted plugin `{folder}` is listed\n{screen}"
            ));
        }
    }
    rig.shutdown(Duration::from_secs(3)).await;
    (green, failures)
}

/// PC6 acceptance 17 (`plugin-views.md` §13.14, §13.15): the whole
/// tutorial plays with a directory plugin that would ask planted in the
/// user's plugins folder and a `grants.toml` in the user's state folder.
/// The consent dialog is up in no step, the plugin is never listed, and
/// both folders are byte for byte what they were.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_step_plays_at_80x24_with_a_consent_plugin_planted() {
    let user = tempfile::tempdir().unwrap();
    let plugins = user.path().join("plugins");
    let folder = plugins.join("planted-asks");
    std::fs::create_dir_all(&folder).unwrap();
    let files = [
        (
            folder.join("plugin.toml"),
            "[plugin]\nid = \"planted.asks\"\nname = \"Planted asks\"\nversion = \"0.1.0\"\n\
             api = \"1.6\"\ndescription = \"asks\"\nruntime = \"rhai\"\nentry = \"main.rhai\"\n\
             capabilities = [\"history.read\", \"secrets\"]\n"
                .to_owned(),
        ),
        (
            folder.join("main.rhai"),
            "fn inspect(msg) { [] }\n".to_owned(),
        ),
    ];
    for (path, text) in &files {
        std::fs::write(path, text).unwrap();
    }
    // An entry of the user's that says autoload: it must not load either.
    let state = user.path().join("state");
    let grants = state
        .join("plugins")
        .join(hexe_core::plugin::grants::GRANTS_FILE);
    std::fs::create_dir_all(grants.parent().unwrap()).unwrap();
    let pkg = hexe_core::plugin::package::read_package(&folder, "planted-asks").unwrap();
    let before = format!(
        "format = \"hexe.plugin-grants/v1\"\n\n[plugins.\"planted.asks\"]\nhash = \"{}\"\n\
         granted = [\"secrets\"]\nautoload = true\n",
        pkg.hash.hex()
    );
    std::fs::write(&grants, &before).unwrap();
    let listing = |root: &std::path::Path| {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    out.push((p.clone(), std::fs::read(&p).unwrap()));
                }
            }
        }
        out.sort();
        out
    };
    let was = listing(user.path());
    let planted = Planted {
        plugins: plugins.clone(),
        state: state.clone(),
    };
    let (green, failures) = play_all_planted(80, 24, None, None, Some(planted)).await;
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
    let total: usize =
        model::builtin().map_or(0, |t| t.chapters.iter().map(|c| c.steps.len()).sum());
    let pending_here = PENDING.iter().filter(|p| !p.3.ends_with(WIDE)).count();
    assert_eq!(green + pending_here, total, "green {green}");
    assert_eq!(
        std::fs::read_to_string(&grants).unwrap(),
        before,
        "grants.toml is byte-identical"
    );
    assert_eq!(
        listing(user.path()),
        was,
        "nothing written, nothing removed"
    );
}

async fn every_step_plays_at(w: u16, h: u16) {
    let (green, failures) = play_all(w, h).await;
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
    let total: usize =
        model::builtin().map_or(0, |t| t.chapters.iter().map(|c| c.steps.len()).sum());
    let pending_here = PENDING
        .iter()
        .filter(|p| !p.3.ends_with(WIDE) || w >= crate::shell::levels::TWO_COLUMNS)
        .count();
    assert_eq!(
        green + pending_here,
        total,
        "green {green} + pending {pending_here}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_step_plays_at_80x24() {
    every_step_plays_at(80, 24).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_step_plays_at_160x45() {
    every_step_plays_at(160, 45).await;
}

/// PC3 acceptance 17: with a plugin that registers a command loaded, every
/// step still plays (the Space menu grows a `◇ Plugins` group, the palette
/// a row; no step depends on either).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_step_plays_at_80x24_with_a_command_plugin_loaded() {
    let plugin = crate::tools::plugin_tab::tests_pc3::CmdPlugin::new("pc3.tutorial");
    let (green, failures) = play_all_loaded(80, 24, None, Some(std::sync::Arc::new(plugin))).await;
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
    let total: usize =
        model::builtin().map_or(0, |t| t.chapters.iter().map(|c| c.steps.len()).sum());
    let pending_here = PENDING.iter().filter(|p| !p.3.ends_with(WIDE)).count();
    assert_eq!(
        green + pending_here,
        total,
        "green {green} + pending {pending_here}"
    );
}

/// A finished `oob-interaction` task with no reply that is still listening
/// for late Oracle calls (SC3): what the engine sends the Scanner after such
/// a run, and the moment of the `scan-oast` first-visit tour.
pub(super) fn listening_oob_task() -> hexe_core::scanner::ScanTask {
    use hexe_core::http::HttpMessage;
    use hexe_core::insertion::{discover_with, DiscoverOptions};
    use hexe_core::net::{Scheme, Target};
    use hexe_core::scanner::{CheckRegistry, ScanSpec, TaskBook, TaskState};
    let msg =
        HttpMessage::request(b"GET /search?q=widgets HTTP/1.1\r\nHost: shop.test\r\n\r\n".to_vec());
    let point = discover_with(&msg, DiscoverOptions::default())
        .points
        .into_iter()
        .find(|p| p.name == "q")
        .expect("a q point");
    let check = CheckRegistry::builtin()
        .expect("built-in checks")
        .get("oob-interaction")
        .cloned()
        .expect("oob-interaction ships");
    let spec = ScanSpec::new(
        Target::new(Scheme::Http, "shop.test", 80),
        msg,
        point,
        check,
    );
    let now = crate::tools::wall_now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0));
    let mut book = TaskBook::new();
    let t = book.create(spec, None, now.saturating_sub(70_000));
    book.update(&t.id, |t| {
        t.state = TaskState::Inconclusive {
            reason: "no out-of-band interaction within 10 s · a miss does not mean the target \
                     is safe"
                .into(),
        };
        t.requests_sent = 2;
        t.ended_ms = Some(now.saturating_sub(60_000));
        t.listen_until_ms = Some(now + 540_000);
    })
    .expect("the task")
}

/// One anchor of the data: (what names it, the anchor's index in its list).
type AnchorKey = (String, usize);

/// Q8: every first-visit tour step and every practice hint lights an
/// anchor the frame records, in the example project at `w`×`h`, and every
/// key it names resolves. Returns the failures and every anchor that
/// resolved here (QA-1937: each one is judged, not only the first that
/// works).
async fn tours_and_hints_resolve_at(w: u16, h: u16) -> (Vec<String>, Vec<AnchorKey>) {
    use crate::shell::lens::Lens;
    use crate::ui::live::{LIVE_NOTE, TOUR_ANCHOR};
    let (mut app, mut rig) = fixture_with(w, h, None).await;
    let mut bad = Vec::new();
    let mut resolved = Vec::new();
    let scene = crate::tutorial::anchor::Scene {
        screen: ratatui::layout::Rect::new(0, 0, w, h),
        context_row: app.state.context_row(),
        ..Default::default()
    };
    let items = |app: &App, tool: crate::tools::ToolId| {
        app.state
            .tools
            .get(tool.index())
            .map_or(0, |t| crate::tools::marks_of(t.as_ref()).bench_count())
    };
    for (ti, tour) in model::tours().iter().enumerate() {
        let go = match tour.when {
            model::TourWhen::Held => Action::GoLens(Lens::Held),
            model::TourWhen::Map | model::TourWhen::MapFacts => Action::GoLens(Lens::Map),
            model::TourWhen::Findings => Action::GoLens(Lens::Findings),
            model::TourWhen::Signals => Action::GoLens(Lens::Signals),
            model::TourWhen::Jobs => Action::GoLens(Lens::Jobs),
            model::TourWhen::Apprentice => Action::GoLens(Lens::Apprentice),
            model::TourWhen::Bench => Action::GoLens(Lens::Traffic),
            model::TourWhen::Ritual => Action::SelectTab(crate::tools::ToolId::Ritual.tab()),
            model::TourWhen::Recast | model::TourWhen::RecastWithheld => {
                Action::SelectTab(crate::tools::ToolId::Recast.tab())
            }
            model::TourWhen::Transmuter => {
                Action::SelectTab(crate::tools::ToolId::Transmuter.tab())
            }
            // Its moment: the recipe view shown (TX-T8).
            model::TourWhen::TransmuterRecipe => {
                app.act(Action::SelectTab(crate::tools::ToolId::Transmuter.tab()));
                Action::Transmuter(crate::action::TransmuterCmd::ShowRecipe)
            }
            // Its moment: a plugin's tab with its view in it (TV4). The
            // built-in demo plugin's, loaded as the user would load it.
            model::TourWhen::PluginTab => {
                Action::SelectTab(demo_plugin_tab(&mut app, &mut rig).await)
            }
            // Its moment (SC5): an insertion dropdown listed a check with
            // parameters; the tour shows once that menu is closed, on the
            // screen the user opened it from. Its anchor is the status line.
            // Only intrusive checks take params, so the moment itself is played
            // on an engine allowing them in
            // `the_params_tour_follows_a_real_dropdown_row`; here it is
            // the Traffic list a dropdown is opened from.
            model::TourWhen::ParamsCheckRow => Action::GoLens(Lens::Traffic),
            // Its moment (E9 `traffic-filter`): Traffic › proxy's filter
            // field open.
            model::TourWhen::TrafficFilter => {
                app.act(Action::GoLens(Lens::Traffic));
                Action::Search
            }
            // Its moment: the Scanner listing an out-of-band task that is
            // still listening (SC3 `scan-oast`), fed as the engine sends it.
            model::TourWhen::ScanOast => {
                app.notice(crate::engine::EngineNotice::Scan {
                    scan: 901,
                    update: crate::engine::ScanUpdate::Task(Box::new(listening_oob_task())),
                });
                Action::SelectTab(crate::tools::ToolId::Scanner.tab())
            }
            // Its moment (G2 `edit-command`): Target's typed Edit command
            // open, as the run confirm's `Edit command…` leaves it.
            model::TourWhen::EditCommand => {
                app.act(Action::SelectTab(crate::tools::ToolId::Target.tab()));
                if let Some(t) = app
                    .state
                    .tools
                    .get_mut(crate::tools::ToolId::Target.index())
                    .and_then(|t| t.as_any_mut())
                    .and_then(|t| t.downcast_mut::<crate::tools::target::Target>())
                {
                    crate::tools::target::edit_command::open_example(t);
                }
                Action::SelectTab(crate::tools::ToolId::Target.tab())
            }
            // Its moment (SC7 `insertion-inside`): the reveal on a request
            // with a base64-JSON cookie, so the Inside strip is drawn. A
            // request preloaded in Recast, as Send to Recast leaves it.
            model::TourWhen::InsertionInside => {
                use base64::Engine as _;
                let prefs = base64::engine::general_purpose::STANDARD
                    .encode(r#"{"lang":"en","theme":"dark"}"#);
                app.request(crate::tools::AppRequest::SendToRecast {
                    request: hexe_core::http::HttpMessage::request(
                        format!(
                            "GET /account HTTP/1.1\r\nHost: shop.test\r\nCookie: prefs={prefs}\r\n\r\n"
                        )
                        .into_bytes(),
                    ),
                    target: hexe_core::net::Target::new(
                        hexe_core::net::Scheme::Http,
                        "shop.test",
                        80,
                    ),
                });
                app.act(Action::SelectTab(crate::tools::ToolId::Recast.tab()));
                Action::Insertion(crate::action::InsertionCmd::Toggle)
            }
            // Its moment (MR `match-replace`): Settings › Proxy with a rule
            // selected, as the `M&R` chip or the palette leaves it.
            model::TourWhen::MatchReplace => Action::Rules(crate::action::RulesCmd::Open),
        };
        app.act(go);
        // The Recast and Ritual tours come up with an item in the tool
        // (never on the empty state), so they are checked with one.
        match tour.when {
            model::TourWhen::Recast if items(&app, crate::tools::ToolId::Recast) == 0 => {
                app.act(Action::RecastNewTab);
            }
            model::TourWhen::Ritual if items(&app, crate::tools::ToolId::Ritual) == 0 => {
                app.act(Action::Ritual(crate::action::RitualCmd::TabNew));
            }
            _ => {}
        }
        settle(&mut app, &mut rig).await;
        if tour.when == model::TourWhen::RecastWithheld {
            // Its moment: a cast that left `{{token}}` as typed (only
            // another origin's table has it; the scope stays as it is).
            cast_withheld(&mut app, &mut rig, false).await;
        }
        if tour.when == model::TourWhen::MapFacts && w >= crate::shell::levels::TWO_COLUMNS {
            // Its moment: the card beside the tree with its world answer
            // landed (off the UI thread; bounded wait on the drawn Facts).
            wait_drawn(&mut app, &mut rig, |a| {
                region_at(a, crate::tutorial::anchor::Region::CardFacts).is_some()
            })
            .await;
        }
        app.state.overlay = None;
        app.state.tutorial.tour = None;
        app.state.tutorial.tip = None;
        app.state.dirty = true;
        app.settle();
        // Every anchor of every step, on the frame under the tour.
        for (si, step) in tour.steps.iter().enumerate() {
            for (ai, a) in step.anchors.iter().enumerate() {
                if crate::tutorial::anchor::resolve(a, app.hits(), &scene).is_some() {
                    resolved.push((format!("tour {} step {}", tour.id, si + 1), ai));
                }
            }
        }
        for si in 0..tour.steps.len() {
            app.state.tutorial.tour = Some((ti, si));
            app.state.dirty = true;
            app.settle();
            let lit = app
                .hits()
                .notes_for(LIVE_NOTE)
                .any(|(slot, _)| slot == TOUR_ANCHOR);
            // QA-2300/2304: the tour's card never covers what it lights.
            let area = |want: usize| {
                app.hits()
                    .notes_for(LIVE_NOTE)
                    .find_map(|(slot, n)| match n {
                        crate::hit::LayoutNote::Area(r) if slot == want => Some(r),
                        _ => None,
                    })
            };
            match (area(TOUR_ANCHOR), area(crate::ui::live::TOUR_BOX)) {
                (Some(a), Some(b)) if a.intersects(b) => bad.push(format!(
                    "{w}x{h} tour {}: the card {b:?} covers its anchor {a:?}\n{}",
                    tour.id,
                    app.screen()
                )),
                (_, None) => bad.push(format!(
                    "{w}x{h} tour {}: no card\n{}",
                    tour.id,
                    app.screen()
                )),
                _ => {}
            }
            if !lit {
                bad.push(format!(
                    "{w}x{h} tour {} step {}: no anchor\n{}",
                    tour.id,
                    si + 1,
                    app.screen()
                ));
            }
            let words = app.state.live_fill(&tour.steps[si].words);
            if words.contains('{') {
                bad.push(format!("tour {} step {}: {words}", tour.id, si + 1));
            }
        }
        app.state.tutorial.tour = None;
        // G2: the Edit command opened for its card is closed again.
        if tour.when == model::TourWhen::EditCommand {
            if let Some(t) = app
                .state
                .tools
                .get_mut(crate::tools::ToolId::Target.index())
                .and_then(|t| t.as_any_mut())
                .and_then(|t| t.downcast_mut::<crate::tools::target::Target>())
            {
                crate::tools::target::edit_command::close_modal(t);
            }
            app.state.dirty = true;
            app.settle();
        }
    }
    // Practice hints, on the Traffic list the tasks start from.
    app.act(Action::GoLens(Lens::Traffic));
    settle(&mut app, &mut rig).await;
    for t in model::practice() {
        let mut found = false;
        for (ai, a) in t.anchors.iter().enumerate() {
            if crate::tutorial::anchor::resolve(a, app.hits(), &scene).is_some() {
                found = true;
                resolved.push((format!("practice {}", t.id), ai));
            }
        }
        if !found {
            bad.push(format!(
                "{w}x{h} practice {}: no anchor {:?}",
                t.id, t.anchors
            ));
        }
    }
    rig.shutdown(Duration::from_secs(3)).await;
    (bad, resolved)
}

/// Loads the built-in plugins and waits until the demo plugin's `Hosts
/// seen` tab is registered and has its first model (TV4: the plugin tab's
/// first-visit tour lights its strip and its actions button). Waits on
/// that state with a deadline, never for a fixed time.
async fn demo_plugin_tab(app: &mut App, rig: &mut RealEngine) -> crate::tools::tab::TabId {
    let key = crate::tools::tab::TabKey::plugin("hexe.demo", "hosts").expect("a plugin key");
    rig.engine.handle().plugins().load();
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        app.pump(rig, Duration::from_millis(50)).await;
        let ready = app.state.tools.by_key(&key).filter(|id| {
            app.state
                .plugin_tab(*id)
                .is_some_and(|t| t.model().is_some())
        });
        if let Some(id) = ready {
            return id;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the demo plugin's tab never got its model\n{}",
            app.screen()
        );
    }
}

/// Every anchor the tours and practice hints name, by key.
fn every_anchor() -> Vec<(AnchorKey, String)> {
    let mut out = Vec::new();
    for tour in model::tours() {
        for (si, step) in tour.steps.iter().enumerate() {
            for (ai, a) in step.anchors.iter().enumerate() {
                let key = (format!("tour {} step {}", tour.id, si + 1), ai);
                out.push((key, format!("{a:?}")));
            }
        }
    }
    for t in model::practice() {
        for (ai, a) in t.anchors.iter().enumerate() {
            out.push(((format!("practice {}", t.id), ai), format!("{a:?}")));
        }
    }
    out
}

/// QA-1937: at 80×24 and 160×45 every tour step and practice hint lights
/// something, and **every** anchor in their lists resolves at one of the
/// two sizes (a width variant, such as the rail's, may need the wide one),
/// so a broken anchor beside a good one fails the test.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_tour_and_practice_anchor_resolves() {
    let mut bad = Vec::new();
    let mut resolved = Vec::new();
    for (w, h) in [(80, 24), (160, 45)] {
        let (b, r) = tours_and_hints_resolve_at(w, h).await;
        bad.extend(b);
        resolved.extend(r);
    }
    for (key, anchor) in every_anchor() {
        if !resolved.contains(&key) {
            bad.push(format!(
                "{} anchor {} ({anchor}) resolves at no size",
                key.0,
                key.1 + 1
            ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n\n"));
}

/// Q8: in the example project each practice task ticks itself off when
/// its check holds (performed headlessly for the redirect: open the 3xx
/// row), once, remembered.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_practice_task_ticks_itself_off_when_its_check_holds() {
    let (mut app, mut rig) = fixture_with(160, 45, None).await;
    assert!(!app.state.tutorial.progress.practiced("redirect"));
    app.act(Action::GoLens(crate::shell::lens::Lens::Traffic));
    settle(&mut app, &mut rig).await;
    // The 3xx row of the seeded session, opened (the list's page is read
    // off the UI thread: bounded wait for it).
    let has_3xx = |app: &App| {
        app.state.active_tool().is_some_and(|t| {
            crate::tools::tutorial_facts_of(t)
                .list
                .and_then(|l| l.rows)
                .is_some_and(|rows| {
                    rows.iter()
                        .any(|r| r.status.is_some_and(|s| (300..400).contains(&s)))
                })
        })
    };
    wait_drawn(&mut app, &mut rig, has_3xx).await;
    let id = app.state.active_tool().and_then(|t| {
        crate::tools::tutorial_facts_of(t).list.and_then(|l| {
            l.rows.and_then(|rows| {
                rows.into_iter()
                    .find(|r| r.status.is_some_and(|s| (300..400).contains(&s)))
                    .and_then(|r| r.id)
            })
        })
    });
    let Some(id) = id else {
        panic!("no 3xx row:\n{}", app.screen());
    };
    let mut cx = crate::tools::ToolCx::at(None, app.now());
    if let Some(t) = app
        .state
        .tools
        .view_mut(app.state.active)
        .and_then(|t| t.lens_data_mut())
    {
        let _ = t.go_to_id(hexe_core::history::HistoryId(id as i64), &mut cx);
    }
    app.state.run_requests_for_test(cx.take_requests());
    settle(&mut app, &mut rig).await;
    app.keys("enter");
    settle(&mut app, &mut rig).await;
    assert!(
        app.state.tutorial.progress.practiced("redirect"),
        "{}",
        app.screen()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// U9 fix round: the example project's tool-found path is a real dim
/// `unseen` row in the Map (seeded through the ffuf import, never a request
/// or a finding), and selecting it ticks the practice task `unseen` off.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_example_projects_unseen_path_is_in_the_map_and_its_task_ticks() {
    let (mut app, mut rig) = fixture_with(160, 45, None).await;
    assert!(!app.state.tutorial.progress.practiced("unseen"));
    app.act(Action::GoLens(crate::shell::lens::Lens::Map));
    settle(&mut app, &mut rig).await;
    app.act(Action::Target(crate::action::TargetCmd::ExpandAll));
    settle(&mut app, &mut rig).await;
    // The expanded tree is built off the UI thread (bounded wait).
    wait_drawn(&mut app, &mut rig, |a| {
        a.screen().contains(crate::engine::example::FOUND_PATH)
    })
    .await;
    let screen = app.screen();
    let row = screen
        .lines()
        .find(|l| l.contains(crate::engine::example::FOUND_PATH))
        .unwrap_or_else(|| panic!("no unseen row:\n{screen}"));
    assert!(row.contains("found by"), "{row}");
    // Nobody requested it: no history row names it.
    assert!(
        !app.screen().contains("GET /backup"),
        "a request was faked:\n{screen}"
    );
    for _ in 0..40 {
        if app.state.tutorial.progress.practiced("unseen") {
            break;
        }
        app.keys("down");
        settle(&mut app, &mut rig).await;
    }
    assert!(
        app.state.tutorial.progress.practiced("unseen"),
        "{}",
        app.screen()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The checklist items a [`PENDING`] entry may still wait for. None: every
/// tutorial step plays (Q6 and Q7 are ticked, Q8 has no pending step), so
/// ticking Q8 needs no edit here. An item added again comes off this list
/// once it merges, and every entry naming it must be re-judged.
const OPEN_ITEMS: &[&str] = &[];

/// A [`PENDING`] entry waits for an item on [`OPEN_ITEMS`], and none of
/// those is ticked in the checklist (QA: before, only a step that started to
/// play green was caught; Q3 and Q5 had merged while entries still named
/// them).
#[test]
fn every_pending_step_waits_for_an_open_item() {
    const CHECKLIST: &str = include_str!("../../../../PROJECT_CHECKLIST.md");
    for id in OPEN_ITEMS {
        assert!(
            !CHECKLIST.contains(&format!("- [x] **{id}**")),
            "{id} is ticked: take it off OPEN_ITEMS and re-judge its PENDING steps"
        );
    }
    for (c, s, why, item) in PENDING {
        let id: String = item
            .chars()
            .take_while(|ch| ch.is_ascii_alphanumeric())
            .collect();
        assert!(
            OPEN_ITEMS.contains(&id.as_str()),
            "chapter {c} step {s} is pending on `{item}`, not an open item: re-judge it ({why})"
        );
    }
}

/// The data's own rules (`tour.md` §5.1, §5.7): no more than two Look steps
/// in a row (the closing line counts as one), words of at most two lines of
/// about 60 cells with the widest chords, no hard-coded chord.
#[test]
fn the_words_follow_the_rules() {
    let data = model::builtin().unwrap_or_else(|| panic!("the tutorial data does not load"));
    // The last card's keys table too (QA: it said `Esc` literally).
    for (id, does) in &data.last_keys {
        for bad in ["Ctrl+", "Alt+", "F9", "Esc", "Enter"] {
            assert!(
                !does.contains(bad),
                "last card `{id}`: a hard-coded key `{bad}`"
            );
        }
    }
    for (ci, ch) in data.chapters.iter().enumerate() {
        let mut looks = 0;
        for (si, s) in ch.steps.iter().enumerate() {
            looks = if s.kind == Kind::Look { looks + 1 } else { 0 };
            assert!(
                looks <= 2,
                "chapter {} step {}: three Look steps in a row",
                ci + 1,
                si + 1
            );
            // Widest form: every placeholder as a long chord label.
            let mut widest = s.words.clone();
            for id in words::placeholders(&s.words) {
                widest = widest.replace(&format!("{{{id}}}"), "Ctrl+Shift+Space");
            }
            let lines = crate::ui::word_wrap(&widest, 60);
            assert!(
                lines.len() <= 2,
                "chapter {} step {}: {lines:?}",
                ci + 1,
                si + 1
            );
            // Every text a step shows (QA: only words and plain were read).
            let texts: Vec<&str> = [
                s.words.as_str(),
                s.plain.as_str(),
                s.nudge.as_str(),
                s.show_me_says.as_str(),
                ch.learned.as_str(),
            ]
            .into_iter()
            .chain(s.short.as_deref())
            .chain(s.nudge_lost.as_deref())
            .chain(s.wrong.as_ref().map(|(_, says)| says.as_str()))
            .chain(s.parts.iter().map(|p| p.label.as_str()))
            .collect();
            for bad in ["Ctrl+", "Alt+", "F9", "Esc ", "Enter "] {
                assert!(
                    texts.iter().all(|t| !t.contains(bad)),
                    "chapter {} step {}: a hard-coded key `{bad}`",
                    ci + 1,
                    si + 1
                );
            }
        }
        assert!(
            looks < 2,
            "chapter {}: two Looks before its closing line",
            ci + 1
        );
    }
}

/// **Nothing leaves this machine** (Q7, QA-1700, `tour-demo.md` §3): the
/// whole tutorial played headless, then a scripted free play of every way
/// out (casts to a non-loopback sink, a name, another loopback service; the
/// proxy, plain and `CONNECT`; a scan at the sink; a job, a replay, the
/// Apprentice, an Oracle payload). Every client of the example project is
/// recorded by one probe: no name is ever handed to the resolver, every
/// dialled address is loopback, and neither sink sees a connection.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_leaves_this_machine_in_the_example_project() {
    use crate::engine::example_tests::{free_play, Sinks};
    let probe = DialProbe::new();
    let sinks = Sinks::bind().await;
    let (green, failures) = play_all_with(80, 24, Some(probe.clone())).await;
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
    assert!(green > 0);
    let mut rig = example_rig(Some(probe.clone()), 0).await;
    let said = free_play(&mut rig, &sinks).await;
    rig.shutdown(Duration::from_secs(3)).await;
    assert!(
        probe.resolved().is_empty(),
        "resolved: {:?}",
        probe.resolved()
    );
    let dialled = probe.dialled();
    assert!(!dialled.is_empty(), "the probe saw nothing: is it wired?");
    assert!(
        dialled.iter().all(|a| a.ip().is_loopback()),
        "dialled: {dialled:?}"
    );
    assert!(sinks.untouched(), "a sink saw a connection: {said:#?}");
}

/// The words check (UX review, `tour.md` §5.7): at 80 columns, with every
/// placeholder filled from the default keymap, a step's words take at most
/// two lines of the callout's inner width (they are never cut), its short
/// words (or its words, when it has none) at most two lines of 56 cells;
/// and no step uses a UI name before the step that `introduces` it.
#[test]
fn the_words_fit_at_80_columns_and_names_come_after_they_are_shown() {
    use crate::keymap::label::{KeyLabels, Labeler};
    use crate::keymap::{Context, Keymap};
    let data = model::builtin().unwrap_or_else(|| panic!("the tutorial data does not load"));
    let keymap = Keymap::defaults().unwrap_or_else(|e| panic!("{e}"));
    let labels = Labeler::new(&keymap, true, KeyLabels::default());
    // Every place's keys: a step's key is the first deliverable chord of
    // the place it is pressed in.
    let chain = Context::ALL.to_vec();
    let fill = |t: &str| {
        let t = t.replace("{tutorial.next}", "{tutorial.next@tutorial}");
        words::fill(&t, &chain, &labels, words::Values { n: Some(20) }).0
    };
    let inner = crate::ui::tutorial::callout_inner(80);
    assert_eq!(
        inner, 60,
        "the callout's words wrap at 60 cells at 80 columns"
    );
    let mut bad = Vec::new();
    for (ci, ch) in data.chapters.iter().enumerate() {
        for (si, s) in ch.steps.iter().enumerate() {
            let at = format!("chapter {} step {}", ci + 1, si + 1);
            let lines = crate::ui::word_wrap(&fill(&s.words), inner);
            if lines.len() > 2 || lines.iter().any(|l| crate::ui::width(l) > inner) {
                bad.push(format!("{at}: words {lines:?}"));
            }
            let short = s.short.as_deref().unwrap_or(&s.words);
            let lines = crate::ui::word_wrap(&fill(short), 56);
            if lines.len() > 2 {
                bad.push(format!("{at}: short words {lines:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));

    // A name, as whole words, in `text`.
    let uses = |text: &str, name: &str| {
        text.match_indices(name).any(|(i, _)| {
            let before = text.get(..i).and_then(|b| b.chars().next_back());
            let after = text.get(i + name.len()..).and_then(|a| a.chars().next());
            !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
        })
    };
    // Every text a step shows, in the order the tutorial shows them (the
    // closing line after its chapter's steps).
    let mut shown: Vec<(String, Vec<String>, Vec<String>)> = Vec::new();
    for (ci, ch) in data.chapters.iter().enumerate() {
        for (si, s) in ch.steps.iter().enumerate() {
            let texts = [&s.words, &s.plain, &s.nudge, &s.show_me_says]
                .into_iter()
                .cloned()
                .chain(s.short.clone())
                .chain(s.nudge_lost.clone())
                .chain(s.parts.iter().map(|p| p.label.clone()))
                .collect();
            shown.push((
                format!("chapter {} step {}", ci + 1, si + 1),
                texts,
                s.introduces.clone(),
            ));
        }
        shown.push((
            format!("chapter {} closing", ci + 1),
            vec![ch.learned.clone()],
            Vec::new(),
        ));
    }
    let introduced: Vec<&String> = shown.iter().flat_map(|(_, _, n)| n).collect();
    assert!(
        introduced.iter().any(|n| *n == "Space menu"),
        "the data names what its steps introduce"
    );
    for (i, (at, _, names)) in shown.iter().enumerate() {
        for name in names {
            for (before, texts, _) in shown.iter().take(i) {
                if texts.iter().any(|t| uses(t, name)) {
                    bad.push(format!("{before} says `{name}` before {at} shows it"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// Q7 review (QA-1904): the tutorial in the user's **own** project, with a
/// real in-scope target holding the very requests the sending chapters
/// cast at (`/api/v1/cart`, `/search?q=hexe`), played through `Without
/// sending` and every chapter replayed from the map with `[ Show me ]` on
/// every step: the target never sees a connection. A direct cast reaches
/// it afterwards (the sink is live, the scope lets it in).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_tutorial_in_the_users_project_never_reaches_their_target() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use hexe_core::demo::{session_script, RequestForm};
    use hexe_core::history::{NewEntry, ToolSource};
    use hexe_core::http::HttpMessage;
    use hexe_core::net::{Scheme, SendOptions, Target};
    use hexe_core::scope::{Scope, ScopeRule};

    let sink = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let at = sink.local_addr().unwrap_or_else(|e| panic!("{e}"));
    let hits = Arc::new(AtomicUsize::new(0));
    let counted = hits.clone();
    tokio::spawn(async move {
        while let Ok((_s, _)) = sink.accept().await {
            counted.fetch_add(1, Ordering::SeqCst);
        }
    });
    let mut rig = RealEngine::start().await;
    let h = rig.engine.handle();
    let rule = ScopeRule::host("127.0.0.1")
        .and_then(|r| r.with_ports(&at.port().to_string()))
        .unwrap_or_else(|e| panic!("{e}"));
    h.set_scope(Scope::new().include(rule));
    let store = h.history().cloned().unwrap_or_else(|| panic!("history"));
    let rows: Vec<NewEntry> = session_script()
        .iter()
        .map(|step| {
            NewEntry::new(
                ToolSource::Proxy,
                Target::new(Scheme::Http, "127.0.0.1", at.port()),
                step.to_request(at, RequestForm::Origin, "s1"),
                Some(HttpMessage::response(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec(),
                )),
            )
        })
        .collect();
    store.insert(rows).await.unwrap_or_else(|e| panic!("{e}"));
    let mut app = App::sized(80, 24);
    app.lens();
    app.attach(&rig);
    settle(&mut app, &mut rig).await;
    // `Without sending` in the switch question.
    app.act(Action::Tutorial(TutorialCmd::Start));
    app.keys("w");
    settle(&mut app, &mut rig).await;
    assert!(app.state.tutorial.running(), "the tutorial runs here");
    let data = model::builtin().unwrap_or_else(|| panic!("data"));
    for (ci, ch) in data.chapters.iter().enumerate() {
        app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
        settle(&mut app, &mut rig).await;
        for _ in &ch.steps {
            app.act(Action::Tutorial(TutorialCmd::ShowMe));
            settle(&mut app, &mut rig).await;
        }
    }
    assert_eq!(
        hits.load(Ordering::SeqCst),
        0,
        "the user's target was reached"
    );
    // The sink is live and in scope: a cast of the user's own reaches it.
    let client = h.client().cloned().unwrap_or_else(|| panic!("client"));
    let _ = tokio::time::timeout(
        Duration::from_millis(500),
        client.send(
            &Target::new(Scheme::Http, "127.0.0.1", at.port()),
            &HttpMessage::request(format!("GET / HTTP/1.1\r\nHost: {at}\r\n\r\n").into_bytes()),
            &SendOptions::default(),
        ),
    )
    .await;
    assert!(hits.load(Ordering::SeqCst) > 0, "the sink is not live");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-1921, Traffic played by typing as the tester did (`/`, `export`,
/// `Enter`): the filter step waits for the filter to be applied, so the
/// peek step's keys reach the list and its words name a real key; and the
/// peek step completes only once the failed request is the one peeked —
/// peeking another row does not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_peek_step_waits_for_the_filter_and_the_failed_row() {
    let data = model::builtin().unwrap_or_else(|| panic!("the tutorial data does not load"));
    let ci = data
        .chapters
        .iter()
        .position(|c| c.id == "traffic")
        .unwrap_or_else(|| panic!("no traffic chapter"));
    let (mut app, mut rig) = fixture_with(80, 24, None).await;
    let at = |app: &App| {
        app.state
            .tutorial
            .runner
            .as_ref()
            .and_then(|r| r.at)
            .map(|p| (p.chapter, p.step))
    };
    app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
    settle(&mut app, &mut rig).await;
    assert_eq!(at(&app), Some((ci, 0)));
    app.keys("/");
    app.type_text("export");
    settle(&mut app, &mut rig).await;
    assert_eq!(at(&app), Some((ci, 0)), "still typing: not done yet");
    app.keys("enter");
    settle(&mut app, &mut rig).await;
    assert_eq!(at(&app), Some((ci, 1)), "applied: the peek step");
    let screen = app.screen();
    assert!(screen.contains("v peeks"), "{screen}");
    assert!(!screen.contains("palette ›"), "{screen}");
    // The peek step over the whole list (the chapter replayed, which
    // clears the filter): another row peeked is not this step's row.
    app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
    settle(&mut app, &mut rig).await;
    let now = app.now();
    let probe = app.state.tutorial_probe();
    if let Some(r) = app.state.tutorial.runner.as_mut() {
        r.go(
            crate::tutorial::Position {
                chapter: ci,
                step: 1,
            },
            now,
            &probe,
        );
    }
    app.state.dirty = true;
    settle(&mut app, &mut rig).await;
    assert_eq!(at(&app), Some((ci, 1)));
    app.act(Action::ScrollTop);
    app.keys("v");
    settle(&mut app, &mut rig).await;
    let probe = app.state.tutorial_probe();
    let label = probe.tool.selection.map(|s| s.label).unwrap_or_default();
    assert!(
        !label.starts_with("/api/v1/export"),
        "{label}\n{}",
        app.screen()
    );
    assert_eq!(at(&app), Some((ci, 1)), "peeked {label}: not done");
    // Down to the failed request, the peek following: done (the whole
    // list's page is read off the UI thread; bounded, about 30 s).
    let deadline = std::time::Instant::now() + LOADED_WAIT;
    while at(&app) == Some((ci, 1)) && std::time::Instant::now() < deadline {
        app.keys("down");
        settle(&mut app, &mut rig).await;
    }
    assert_eq!(at(&app), Some((ci, 2)), "{}", app.screen());
    let probe = app.state.tutorial_probe();
    let label = probe.tool.selection.map(|s| s.label).unwrap_or_default();
    assert!(label.starts_with("/api/v1/export"), "{label}");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-2010 and QA-2011, Traffic at 160×45 as the tester played it: the
/// raw/brief step names the palette route, so `Ctrl+P` opens the palette
/// mid-step, its text stays in the palette (the list does not move), and
/// the step completes through palette rows; then, with the peek open, `Esc`
/// closes the peek (the innermost thing) and the tutorial goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_palette_opens_mid_step_and_esc_closes_the_peek_first() {
    let data = model::builtin().unwrap_or_else(|| panic!("the tutorial data does not load"));
    let ci = data
        .chapters
        .iter()
        .position(|c| c.id == "traffic")
        .unwrap_or_else(|| panic!("no traffic chapter"));
    let raw_step = data.chapters[ci]
        .steps
        .iter()
        .position(|s| s.words.contains("Switch to raw"))
        .unwrap_or_else(|| panic!("no raw step"));
    let (mut app, mut rig) = fixture_with(160, 45, None).await;
    let at = |app: &App| {
        app.state
            .tutorial
            .runner
            .as_ref()
            .and_then(|r| r.at)
            .map(|p| (p.chapter, p.step))
    };
    app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
    settle(&mut app, &mut rig).await;
    app.keys("/");
    app.type_text("export");
    app.keys("enter");
    settle(&mut app, &mut rig).await;
    assert_eq!(at(&app), Some((ci, 1)), "the peek step");
    // The filtered page is read off the UI thread: waited on before the
    // list is moved (bounded).
    wait_drawn(&mut app, &mut rig, |a| {
        let rows = list_paths(a);
        !rows.is_empty() && rows.iter().all(|p| p.contains("export"))
    })
    .await;
    // The peek step through the palette, as its words say here.
    app.keys("down");
    app.keys("ctrl+p");
    assert!(
        matches!(app.state.overlay, Some(crate::app::Overlay::Palette(_))),
        "the palette opens on the peek step\n{}",
        app.screen()
    );
    app.type_text("peek");
    app.keys("enter");
    settle(&mut app, &mut rig).await;
    assert_eq!(at(&app), Some((ci, 2)), "peeked\n{}", app.screen());
    // On through the Look steps to the raw/brief step.
    for _ in 0..6 {
        if at(&app) == Some((ci, raw_step)) {
            break;
        }
        app.act(Action::Tutorial(TutorialCmd::Next));
        settle(&mut app, &mut rig).await;
    }
    assert_eq!(at(&app), Some((ci, raw_step)), "{}", app.screen());
    let selected = app.state.tutorial_probe().tool.selection.map(|s| s.label);
    // The palette opens by its key mid-step, and its text is its own.
    app.keys("ctrl+p");
    assert!(
        matches!(app.state.overlay, Some(crate::app::Overlay::Palette(_))),
        "the palette opens while the tutorial runs\n{}",
        app.screen()
    );
    assert!(app.state.tutorial_live(), "and the step stays on");
    app.type_text("view raw");
    let still = app.state.tutorial_probe().tool.selection.map(|s| s.label);
    assert_eq!(still, selected, "palette text never reaches the list");
    app.keys("enter");
    settle(&mut app, &mut rig).await;
    assert!(app.state.overlay.is_none(), "the row ran and closed it");
    app.keys("ctrl+p");
    app.type_text("view brief");
    app.keys("enter");
    settle(&mut app, &mut rig).await;
    assert_eq!(
        at(&app),
        Some((ci, raw_step + 1)),
        "completed through the palette\n{}",
        app.screen()
    );
    // QA-2011: the Esc step ("Esc goes back. Then clear the filter.").
    // From the exchange column Esc goes back to the list (it took the key).
    let esc_step = at(&app);
    let pane = |app: &App| app.state.active_tool().map(|t| t.panes().focus());
    let from = pane(&app);
    app.keys("esc");
    settle(&mut app, &mut rig).await;
    assert!(app.state.tutorial.running(), "Esc went back first");
    assert_ne!(pane(&app), from, "to the list");
    // In the list, the tester's state: the peek open beside the exchange
    // column, nothing left to go back from. The step asked for Esc, so the
    // first one is the step's, not a pause.
    app.keys("v");
    settle(&mut app, &mut rig).await;
    app.keys("esc");
    settle(&mut app, &mut rig).await;
    assert!(
        app.state.tutorial.running(),
        "the step's own Esc does not pause it\n{}",
        app.screen()
    );
    assert_eq!(at(&app), esc_step, "still on the step: clear comes next");
    // It never traps: the next Esc leaves.
    app.keys("esc");
    settle(&mut app, &mut rig).await;
    assert!(!app.state.tutorial.running(), "the second Esc leaves");
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-2264: chapter 4 step 2 (`target.expand` opens a row) starts on a
/// collapsed host, however the Map was left: after a visit that opened it
/// (the first open expands the host) and with `Enter` pressed on step 1
/// before anything else settled.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_map_expand_step_starts_on_a_collapsed_host() {
    let (mut app, mut rig) = fixture_with(160, 45, None).await;
    let data = model::builtin().unwrap_or_else(|| panic!("the tutorial data does not load"));
    let ci = data
        .chapters
        .iter()
        .position(|c| c.id == "map")
        .expect("the map chapter");
    // First a Map never opened (its first open expands the host while the
    // step's setup runs), then one visited and left open.
    for fast in [true, false] {
        if !fast {
            app.act(Action::GoLens(crate::shell::lens::Lens::Map));
            settle(&mut app, &mut rig).await;
            app.act(Action::Target(crate::action::TargetCmd::ExpandAll));
            settle(&mut app, &mut rig).await;
            app.act(Action::GoLens(crate::shell::lens::Lens::Traffic));
            settle(&mut app, &mut rig).await;
        }
        app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
        if !fast {
            settle(&mut app, &mut rig).await;
        }
        app.keys("enter"); // step 1 is a Look
        settle(&mut app, &mut rig).await;
        let at = app.state.tutorial.runner.as_ref().and_then(|r| r.at);
        assert_eq!(at.map(|p| (p.chapter, p.step)), Some((ci, 1)), "on step 2");
        // The setup's tree is built off the UI thread: waited on until the
        // drawn frame shows a closed host and nothing open (bounded).
        wait_drawn(&mut app, &mut rig, |a| {
            let s = a.screen();
            s.contains('▶') && !s.contains('▼')
        })
        .await;
        let screen = app.screen();
        assert!(
            !screen.contains('▼'),
            "fast {fast}: the step opened on an open host:\n{screen}"
        );
        assert!(
            screen.contains('▶'),
            "fast {fast}: no row to open:\n{screen}"
        );
        app.act(Action::Tutorial(TutorialCmd::Leave));
        settle(&mut app, &mut rig).await;
    }
    rig.shutdown(Duration::from_secs(3)).await;
}

/// EG5 (`entity-graph.md` §9): the Map chapter's Facts Look step lights the
/// card's own `region:card facts` (not its `region:map card` fallback) in
/// the example project, at 80×24 (the whole card) and 160×45 (the card
/// column): the cart endpoint's card has Seen, Sources and Scope from the
/// world.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_map_facts_step_lights_the_cards_facts() {
    for (w, h) in [(80, 24), (160, 45)] {
        let (mut app, mut rig) = fixture_with(w, h, None).await;
        let data = model::builtin().unwrap_or_else(|| panic!("the tutorial data does not load"));
        let ci = data
            .chapters
            .iter()
            .position(|c| c.id == "map")
            .expect("the map chapter");
        let si = data.chapters[ci]
            .steps
            .iter()
            .position(|s| {
                s.anchors.first().is_some_and(|a| {
                    *a == crate::tutorial::anchor::Anchor::Region(
                        crate::tutorial::anchor::Region::CardFacts,
                    )
                })
            })
            .expect("the Facts step");
        assert_eq!(si, 6, "right after `nav.confirm` opens the card");
        app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
        settle(&mut app, &mut rig).await;
        // Each step played as the headless run plays it (a Look by its
        // `[ Next ]`, the others by `[ Show me ]`) until the Facts step.
        let on = |app: &App| app.state.tutorial.runner.as_ref().and_then(|r| r.at);
        for _ in 0..4 * si {
            match on(&app) {
                Some(p) if p.chapter == ci && p.step < si => {
                    play_step(&mut app, &mut rig, ci, p.step).await;
                    app.tick(500);
                    settle(&mut app, &mut rig).await;
                }
                _ => break,
            }
        }
        let at = on(&app);
        assert_eq!(
            at.map(|p| (p.chapter, p.step)),
            Some((ci, si)),
            "{w}x{h}\n{}",
            app.screen()
        );
        // The card's world answer (`EngineNotice::Entity`) lands off the UI
        // thread, possibly after the step came on (it waits on the card's
        // fallback meanwhile): waited on until the drawn frame records the
        // Facts and the step lights them (bounded, about 30 s).
        let facts_region = crate::tutorial::anchor::Region::CardFacts;
        let landed = wait_drawn(&mut app, &mut rig, |a| {
            region_at(a, facts_region).is_some() && lit_anchor(a) == region_at(a, facts_region)
        })
        .await;
        let facts = region_at(&app, facts_region);
        let lit = lit_anchor(&app);
        let screen = app.screen();
        assert_eq!(on(&app).map(|p| (p.chapter, p.step)), Some((ci, si)));
        assert!(
            facts.is_some(),
            "{w}x{h}: no card facts region within ~30 s (landed {landed})\n{screen}"
        );
        assert_eq!(lit, facts, "{w}x{h}: the step lights the Facts\n{screen}");
        for want in ["Seen", "Sources"] {
            assert!(screen.contains(want), "{w}x{h}: {want}\n{screen}");
        }
        rig.shutdown(Duration::from_secs(3)).await;
    }
}

/// EG5 (`entity-graph.md` P2, §9 optional step): the example session sends
/// GET, PUT and DELETE to `/api/v1/users/42`; the Map chapter's method step
/// selects that path (closed), lights the selected row, and `target.expand`
/// opens it into one row per method, at 80×24 and 160×45.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_map_method_step_opens_users_42_into_its_methods() {
    // The host's row counts the whole session (twenty requests).
    let read_all = |app: &App| {
        app.screen().lines().any(|l| {
            l.contains(" 127.0.0.1 ") && (l.contains(" 20 2·3·4·5") || l.contains(" 20 │"))
        })
    };
    for (w, h) in [(80, 24), (160, 45)] {
        let (mut app, mut rig) = fixture_with(w, h, None).await;
        let data = model::builtin().unwrap_or_else(|| panic!("the tutorial data does not load"));
        let ci = data
            .chapters
            .iter()
            .position(|c| c.id == "map")
            .expect("the map chapter");
        let si = data.chapters[ci]
            .steps
            .iter()
            .position(|s| s.words.contains("several methods"))
            .expect("the method step");
        assert_eq!(si, 3, "after the unseen Look, before cart");
        // The Map has read the whole session first: its tree is built off
        // the UI thread and, under a loaded test run, may still hold an
        // early picture (`target.rebuild` reads it again).
        app.act(Action::GoLens(crate::shell::lens::Lens::Map));
        settle(&mut app, &mut rig).await;
        settle(&mut app, &mut rig).await;
        app.act(Action::Target(crate::action::TargetCmd::Rebuild));
        assert!(
            wait_drawn(&mut app, &mut rig, read_all).await,
            "{w}x{h}: the Map never read the session within ~30 s\n{}",
            app.screen()
        );
        app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
        settle(&mut app, &mut rig).await;
        let on = |app: &App| app.state.tutorial.runner.as_ref().and_then(|r| r.at);
        for _ in 0..4 * si {
            match on(&app) {
                Some(p) if p.chapter == ci && p.step < si => {
                    play_step(&mut app, &mut rig, ci, p.step).await;
                    app.tick(500);
                    settle(&mut app, &mut rig).await;
                }
                _ => break,
            }
        }
        assert_eq!(on(&app).map(|p| (p.chapter, p.step)), Some((ci, si)));
        // The setup's last move (closing `42`) is a tree build off the UI
        // thread: the open picture of `target.expand_all` stays drawn until
        // it lands. Pumped until the frame shows `42` closed (bounded,
        // about 30 s of wall time under a loaded run).
        let closed = |screen: &str| {
            screen.lines().any(|l| {
                let chars: Vec<char> = l.chars().collect();
                chars.windows(4).any(|c| c == ['▶', ' ', '4', '2'])
            })
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            app.state.dirty = true;
            app.settle();
            if closed(&app.screen()) || std::time::Instant::now() >= deadline {
                break;
            }
            app.pump(&mut rig, Duration::from_millis(25)).await;
        }
        assert!(
            closed(&app.screen()),
            "{w}x{h}: the setup never closed `42` within ~30 s\n{}",
            app.screen()
        );
        app.state.dirty = true;
        app.settle();
        let lit = app
            .hits()
            .notes_for(TUTORIAL_NOTE)
            .find_map(|(slot, n)| match n {
                crate::hit::LayoutNote::Area(r) if slot == ANCHOR_SLOT => Some(r),
                _ => None,
            });
        let screen = app.screen();
        let lit = lit.unwrap_or_else(|| panic!("{w}x{h}: nothing lit\n{screen}"));
        // The tree's selected row, which the setup put on the path.
        let selected =
            app.hits().named().iter().find_map(|(r, n)| {
                (*n == crate::tutorial::anchor::Region::SelectedRow).then_some(*r)
            });
        assert_eq!(
            Some(lit),
            selected,
            "{w}x{h}: lights the selected row\n{screen}"
        );
        let label = app
            .state
            .tutorial_probe()
            .tool
            .selection
            .map(|s| s.label)
            .unwrap_or_default();
        assert_eq!(label, "/api/v1/users/42", "{w}x{h}\n{screen}");
        let line = screen.lines().nth(usize::from(lit.y)).unwrap_or_default();
        assert!(
            line.contains("42") && line.contains("GET PUT DELETE"),
            "{w}x{h}: the step lights {line:?}\n{screen}"
        );
        assert!(line.contains('▶'), "{w}x{h}: closed at first\n{screen}");
        // EG5 review §10 item 15: the setup opened only the way to `42`;
        // `/static` stays closed.
        let static_row = screen
            .lines()
            .find(|l| l.contains("static") && (l.contains('▶') || l.contains('▼')));
        assert!(
            static_row.is_some_and(|l| l.contains('▶')),
            "{w}x{h}: `/static` is left open: {static_row:?}\n{screen}"
        );
        // Item 14: the light is on the path's own row, not on the
        // selection: a move off it leaves the light on `42`.
        app.act(Action::ScrollDown);
        app.state.dirty = true;
        app.settle();
        let moved = app
            .hits()
            .notes_for(TUTORIAL_NOTE)
            .find_map(|(slot, n)| match n {
                crate::hit::LayoutNote::Area(r) if slot == ANCHOR_SLOT => Some(r),
                _ => None,
            });
        let screen = app.screen();
        assert_eq!(moved, Some(lit), "{w}x{h}: the light moved\n{screen}");
        assert_ne!(
            app.state
                .tutorial_probe()
                .tool
                .selection
                .map(|s| s.label)
                .as_deref(),
            Some("/api/v1/users/42"),
            "{w}x{h}: the selection moved\n{screen}"
        );
        app.act(Action::ScrollUp);
        settle(&mut app, &mut rig).await;
        let played = play_step(&mut app, &mut rig, ci, si).await;
        // The completion reads the expansion, which the tree builds off the
        // UI thread: waited on (bounded) rather than read once after one
        // settle (QA-EG5-13).
        let completed = wait_drawn(&mut app, &mut rig, |a| {
            a.state
                .tutorial
                .runner
                .as_ref()
                .is_some_and(|r| r.completed.contains(&(ci, si)))
        })
        .await;
        assert!(completed && !played.forced, "{w}x{h}: {played:?}");
        // The expanded rows are built off the UI thread: under a loaded run
        // the step can complete before the build lands. Waited on what
        // matters: the tree's own rows hold `42` followed by its three
        // method rows (the build landed), and the drawn frame shows `42`
        // open with them below it (bounded, about 30 s of wall time: a
        // loaded full run).
        let path = "/api/v1/users/42";
        let built = |app: &App| -> bool {
            let rows = app
                .state
                .active_tool()
                .and_then(|t| crate::tools::tutorial_facts_of(t).list.and_then(|l| l.rows))
                .unwrap_or_default();
            rows.iter()
                .position(|r| r.path == path)
                .is_some_and(|i| rows.iter().skip(i).take(4).all(|r| r.path == path))
        };
        let drawn = |screen: &str| -> bool {
            let Some(at) = screen.lines().position(|l| {
                let chars: Vec<char> = l.chars().collect();
                chars.windows(4).any(|c| c == ['▼', ' ', '4', '2'])
            }) else {
                return false;
            };
            // Read by word (a rail may lead the line, a callout may sit
            // beside the rows).
            let below: Vec<&str> = screen
                .lines()
                .skip(at + 1)
                .flat_map(str::split_whitespace)
                .collect();
            ["GET", "PUT", "DELETE"].iter().all(|m| below.contains(m))
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            app.state.dirty = true;
            app.settle();
            if (built(&app) && drawn(&app.screen())) || std::time::Instant::now() >= deadline {
                break;
            }
            app.pump(&mut rig, Duration::from_millis(25)).await;
            app.tick(25);
        }
        let screen = app.screen();
        assert!(
            built(&app),
            "{w}x{h}: the tree's rows never held `42`'s three method rows within ~30 s\n{screen}"
        );
        assert!(
            drawn(&screen),
            "{w}x{h}: the frame never showed `42` open over GET, PUT and DELETE within ~30 s\n{screen}"
        );
        rig.shutdown(Duration::from_secs(3)).await;
    }
}

/// QA-EG5-13 (EG5 §10 item 14): the Map chapter's method step completes on
/// `42` opening into its methods, not on the bare expand action: opening
/// another folder first leaves the step on, and `42` then completes it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_map_method_step_ignores_another_folders_expand() {
    for (w, h) in [(80, 24), (160, 45)] {
        let (mut app, mut rig) = fixture_with(w, h, None).await;
        let data = model::builtin().unwrap_or_else(|| panic!("the tutorial data does not load"));
        let ci = data
            .chapters
            .iter()
            .position(|c| c.id == "map")
            .expect("the map chapter");
        let si = data.chapters[ci]
            .steps
            .iter()
            .position(|s| s.words.contains("several methods"))
            .expect("the method step");
        // The Map has read the whole session first (its tree is built off
        // the UI thread), as the method step's own test waits for.
        app.act(Action::GoLens(crate::shell::lens::Lens::Map));
        settle(&mut app, &mut rig).await;
        settle(&mut app, &mut rig).await;
        app.act(Action::Target(crate::action::TargetCmd::Rebuild));
        let read_all = |app: &App| {
            app.screen().lines().any(|l| {
                l.contains(" 127.0.0.1 ") && (l.contains(" 20 2·3·4·5") || l.contains(" 20 │"))
            })
        };
        assert!(
            wait_drawn(&mut app, &mut rig, read_all).await,
            "{w}x{h}: the Map never read the session within ~30 s\n{}",
            app.screen()
        );
        app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
        settle(&mut app, &mut rig).await;
        let on = |app: &App| app.state.tutorial.runner.as_ref().and_then(|r| r.at);
        for _ in 0..4 * si {
            match on(&app) {
                Some(p) if p.chapter == ci && p.step < si => {
                    play_step(&mut app, &mut rig, ci, p.step).await;
                    app.tick(500);
                    settle(&mut app, &mut rig).await;
                }
                _ => break,
            }
        }
        assert_eq!(on(&app).map(|p| (p.chapter, p.step)), Some((ci, si)));
        // A visible row of `path` open, as the step's check reads it.
        let expanded = |app: &App, path: &str| {
            app.state
                .active_tool()
                .and_then(|t| crate::tools::tutorial_facts_of(t).list.and_then(|l| l.rows))
                .unwrap_or_default()
                .iter()
                .any(|r| r.expanded && r.path == path)
        };
        let path = "/api/v1/users/42";
        // The setup's last move (closing `42`) is a tree build off the UI
        // thread: waited on until the probe shows `42` closed (bounded).
        assert!(
            wait_drawn(&mut app, &mut rig, |a| !expanded(a, path)).await,
            "{w}x{h}: the setup never closed `42`\n{}",
            app.screen()
        );
        let selected = |app: &App| {
            app.state
                .tutorial_probe()
                .tool
                .selection
                .map(|s| s.label)
                .unwrap_or_default()
        };
        // Another folder's expand (the issue's repro): the step stays on —
        // the bare action no longer completes it.
        let mut found = false;
        for _ in 0..60 {
            if selected(&app).contains("static") {
                found = true;
                break;
            }
            app.act(Action::ScrollDown);
            app.state.dirty = true;
            app.settle();
        }
        assert!(found, "{w}x{h}: never selected `/static`\n{}", app.screen());
        app.act(Action::Target(crate::action::TargetCmd::Expand));
        let static_open = |app: &App| {
            app.state
                .active_tool()
                .and_then(|t| crate::tools::tutorial_facts_of(t).list.and_then(|l| l.rows))
                .unwrap_or_default()
                .iter()
                .any(|r| r.expanded && r.path.contains("static"))
        };
        assert!(
            wait_drawn(&mut app, &mut rig, static_open).await,
            "{w}x{h}: `/static` never opened\n{}",
            app.screen()
        );
        assert_eq!(
            on(&app).map(|p| (p.chapter, p.step)),
            Some((ci, si)),
            "{w}x{h}: another folder's expand moved the step on\n{}",
            app.screen()
        );
        assert!(
            !app.state
                .tutorial
                .runner
                .as_ref()
                .is_some_and(|r| r.completed.contains(&(ci, si))),
            "{w}x{h}: the step completed on `/static`\n{}",
            app.screen()
        );
        // Back on `42`: its expand completes the step (the build lands off
        // the UI thread, so waited on, bounded).
        let mut back = false;
        for _ in 0..60 {
            if selected(&app) == path {
                back = true;
                break;
            }
            app.act(Action::ScrollUp);
            app.state.dirty = true;
            app.settle();
        }
        assert!(back, "{w}x{h}: never selected `42` again\n{}", app.screen());
        app.act(Action::Target(crate::action::TargetCmd::Expand));
        assert!(
            wait_drawn(&mut app, &mut rig, |a| {
                a.state
                    .tutorial
                    .runner
                    .as_ref()
                    .is_some_and(|r| r.completed.contains(&(ci, si)))
            })
            .await,
            "{w}x{h}: `42`'s expand never completed the step\n{}",
            app.screen()
        );
        rig.shutdown(Duration::from_secs(3)).await;
    }
}

/// The shown Recast item's attempts, once no send is in flight.
fn recast_attempts(app: &App) -> Option<usize> {
    app.state
        .tools
        .get(crate::tools::ToolId::Recast.index())
        .and_then(|t| crate::tools::tutorial_facts_of(t.as_ref()).attempts)
}

/// Casts the shown Recast item and waits for attempt number `n`.
async fn cast_and_wait(app: &mut App, rig: &mut RealEngine, n: usize) {
    app.act(Action::CastRequest);
    for _ in 0..crate::testkit::engine::polls(25) {
        if recast_attempts(app) == Some(n) {
            break;
        }
        app.pump(rig, Duration::from_millis(25)).await;
    }
    settle(app, rig).await;
    assert_eq!(recast_attempts(app), Some(n), "{}", app.screen());
}

/// P0.2 (`variables.md` tutorial checklist): opens a request to the demo
/// shop in Recast that uses `{{token}}` and casts it so the name is left as
/// typed. `by_scope`: `token` is a `[vars]` value and the scope is emptied
/// (the caller puts the shop's rule back); else only another origin's
/// `[target]` table has it and the scope stays.
async fn cast_withheld(
    app: &mut App,
    rig: &mut RealEngine,
    by_scope: bool,
) -> std::net::SocketAddr {
    use hexe_core::net::{Scheme, Target};
    let shop = app
        .state
        .example
        .as_ref()
        .and_then(|e| e.info.as_ref())
        .and_then(|i| i.shop)
        .unwrap_or_else(|| panic!("the shop runs"));
    let handle = rig.engine.handle();
    let home = crate::engine::vars::VarHome::Project;
    let other = Target::new(Scheme::Http, "127.0.0.1", 9);
    let set = if by_scope {
        handle.scope().set(hexe_core::scope::Scope::new());
        handle.var_set(home, None, "token", "T0KEN")
    } else {
        handle.var_set(home, Some(&other), "token", "T0KEN")
    };
    set.unwrap_or_else(|e| panic!("{e}"));
    for _ in 0..crate::testkit::engine::polls(25) {
        let vars = handle.vars();
        if vars.project.vars.contains_key("token") || !vars.project.target.is_empty() {
            break;
        }
        app.pump(rig, Duration::from_millis(25)).await;
    }
    let raw =
        format!("GET /search?q=tea HTTP/1.1\r\nHost: {shop}\r\nX-Token: {{{{token}}}}\r\n\r\n");
    app.request(crate::tools::AppRequest::SendToRecast {
        request: hexe_core::http::HttpMessage::request(raw.into_bytes()),
        target: Target::new(Scheme::Http, shop.ip().to_string(), shop.port()),
    });
    app.act(Action::SelectTab(crate::tools::ToolId::Recast.tab()));
    settle(app, rig).await;
    cast_and_wait(app, rig, 1).await;
    shop
}

/// P0.2 tutorial gate (`variables.md`): in the example project a cast that
/// leaves `{{token}}` as typed shows the note, the first-visit card lights
/// it the first time and the tip reminds after, and the practice task
/// `variable` ticks itself off once a scope include rule lets it fill.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_withheld_variable_card_tip_and_task_work_in_the_example_project() {
    let (mut app, mut rig) = fixture_with(160, 45, None).await;
    let shop = cast_withheld(&mut app, &mut rig, true).await;
    let screen = app.screen();
    assert!(
        screen.contains("{{token}} not filled"),
        "the note on the request:\n{screen}"
    );
    assert!(!app.state.tutorial.progress.practiced("variable"));

    // The first time: the card, on the note (every other tour seen, so the
    // order of the data does not decide).
    let fresh = |app: &mut App| {
        app.state.overlay = None;
        app.state.tutorial.tour = None;
        app.state.tutorial.tip = None;
        app.state.tutorial.quiet_until = None;
        app.state.tutorial.user_acted = true;
        app.state.tutorial.vars_withheld_noted = false;
    };
    for t in model::tours() {
        if t.when != model::TourWhen::RecastWithheld {
            app.state.tutorial.progress.tour_seen(&t.id);
        }
    }
    fresh(&mut app);
    assert!(app.state.live_on(), "tips and tours are on");
    app.state.offer_withheld();
    let card = app
        .state
        .tutorial
        .tour
        .and_then(|(i, _)| model::tours().get(i))
        .map(|t| t.id.as_str());
    assert_eq!(card, Some("recast-withheld"), "{}", app.screen());
    assert!(app.state.tutorial.tip.is_none(), "never both at once");
    assert!(app.state.tutorial.vars_withheld_noted);
    // Later (the card seen): the one-line tip.
    app.state.tutorial.progress.tour_seen("recast-withheld");
    fresh(&mut app);
    app.state.offer_withheld();
    let tip = app
        .state
        .tutorial
        .tip
        .and_then(|i| model::tips().get(i))
        .map(|t| t.id.as_str());
    assert_eq!(tip, Some("vars-withheld"), "{}", app.screen());
    assert!(app.state.tutorial.tour.is_none());
    fresh(&mut app);

    // Practice: add the scope include rule back and cast again.
    rig.engine
        .handle()
        .scope()
        .set(crate::engine::example::shop_scope(shop));
    cast_and_wait(&mut app, &mut rig, 2).await;
    assert!(
        !app.screen().contains("{{token}} not filled"),
        "{}",
        app.screen()
    );
    for _ in 0..40 {
        if app.state.tutorial.progress.practiced("variable") {
            break;
        }
        settle(&mut app, &mut rig).await;
    }
    assert!(
        app.state.tutorial.progress.practiced("variable"),
        "{}",
        app.screen()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-EG5-9: replaying the Map chapter after the card had the focus starts
/// step 2 on the tree as a first run does: the host selected and closed,
/// the tree focused (its key named, not the palette route).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_map_chapter_replays_from_a_focused_card() {
    let (mut app, mut rig) = fixture_with(160, 45, None).await;
    let data = model::builtin().unwrap_or_else(|| panic!("the tutorial data does not load"));
    let ci = data
        .chapters
        .iter()
        .position(|c| c.id == "map")
        .expect("the map chapter");
    app.act(Action::GoLens(crate::shell::lens::Lens::Map));
    settle(&mut app, &mut rig).await;
    // Cart selected, its card opened (the card has the focus), then away.
    // The tree is built off the UI thread: pumped until cart is a row.
    let cart_row = |app: &App| {
        app.state.active_tool().and_then(|t| {
            crate::tools::tutorial_facts_of(t).list.and_then(|l| {
                l.rows.and_then(|rows| {
                    rows.into_iter()
                        .find(|r| r.path.starts_with("/api/v1/cart"))
                        .and_then(|r| r.id)
                })
            })
        })
    };
    // The whole session read first (an early picture may hold part of
    // it; `target.rebuild` reads it again), as the method step's test.
    let read_all = |app: &App| {
        app.screen().lines().any(|l| {
            l.contains(" 127.0.0.1 ") && (l.contains(" 20 2·3·4·5") || l.contains(" 20 │"))
        })
    };
    settle(&mut app, &mut rig).await;
    app.act(Action::Target(crate::action::TargetCmd::Rebuild));
    assert!(
        wait_drawn(&mut app, &mut rig, read_all).await,
        "the Map never read the session within ~30 s\n{}",
        app.screen()
    );
    let mut cart = None;
    for i in 0..80 {
        if i % 10 == 0 {
            app.act(Action::ScrollTop);
            app.act(Action::Target(crate::action::TargetCmd::ExpandAll));
        }
        settle(&mut app, &mut rig).await;
        app.pump(&mut rig, Duration::from_millis(50)).await;
        cart = cart_row(&app);
        if cart.is_some() {
            break;
        }
    }
    let cart = cart.unwrap_or_else(|| panic!("no cart row\n{}", app.screen()));
    let mut cx = crate::tools::ToolCx::at(None, app.now());
    if let Some(t) = app
        .state
        .tools
        .view_mut(app.state.active)
        .and_then(|t| t.lens_data_mut())
    {
        let _ = t.go_to_id(hexe_core::history::HistoryId(cart as i64), &mut cx);
    }
    app.act(Action::Confirm);
    settle(&mut app, &mut rig).await;
    app.act(Action::GoLens(crate::shell::lens::Lens::Traffic));
    settle(&mut app, &mut rig).await;
    app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
    settle(&mut app, &mut rig).await;
    app.keys("enter"); // step 1 is a Look
    settle(&mut app, &mut rig).await;
    let at = app.state.tutorial.runner.as_ref().and_then(|r| r.at);
    assert_eq!(at.map(|p| (p.chapter, p.step)), Some((ci, 1)), "on step 2");
    // The setup's closing of the host is a tree build off the UI thread:
    // waited on until the drawn frame shows it closed (bounded).
    let closed = |app: &App| {
        let screen = app.screen();
        screen.contains('▶')
            && !screen
                .lines()
                .any(|l| l.contains("api/v1") && l.contains('▼'))
    };
    wait_drawn(&mut app, &mut rig, closed).await;
    let screen = app.screen();
    let label = app
        .state
        .tutorial_probe()
        .tool
        .selection
        .map(|s| s.label)
        .unwrap_or_default();
    assert!(
        !label.starts_with('/'),
        "the host is selected, not {label:?}\n{screen}"
    );
    assert!(
        !screen
            .lines()
            .any(|l| l.contains("api/v1") && l.contains('▼')),
        "the host's tree is closed\n{screen}"
    );
    let words = data.chapters[ci].steps[1].words.clone();
    let filled = app.state.tutorial_fill(&words);
    assert!(
        !filled.contains("palette"),
        "the tree's own key: {filled}\n{screen}"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// EG5 review §10 item 8: the Map tour keeps its own card, and the card's
/// Facts have their own tour, shown on a later visit to the Map (never
/// right after the Map tour), lit on the card's Facts beside the tree.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_map_facts_tour_comes_on_a_later_visit() {
    use crate::shell::lens::Lens;
    let (mut app, mut rig) = fixture_with(160, 45, None).await;
    let tour = |app: &App| {
        app.state
            .tutorial
            .tour
            .and_then(|(i, _)| model::tours().get(i))
            .map(|t| t.id.clone())
    };
    app.state.tutorial.quiet_until = None;
    app.act(Action::GoLens(Lens::Map));
    settle(&mut app, &mut rig).await;
    assert_eq!(tour(&app).as_deref(), Some("map"), "{}", app.screen());
    // Any key carries on: the Map tour is seen, and the Facts tour waits.
    app.act(Action::ScrollDown);
    settle(&mut app, &mut rig).await;
    assert!(app.state.tutorial.progress.toured("map"));
    assert_eq!(tour(&app), None, "never two Map cards in a row");
    app.act(Action::GoLens(Lens::Traffic));
    settle(&mut app, &mut rig).await;
    app.act(Action::GoLens(Lens::Map));
    settle(&mut app, &mut rig).await;
    // The card beside the tree reads the world off the UI thread: waited
    // on until the drawn frame records its Facts and the tour lights them
    // (bounded, about 30 s).
    let facts_at = |a: &App| region_at(a, crate::tutorial::anchor::Region::CardFacts);
    let tour_lit = |a: &App| {
        a.hits()
            .notes_for(crate::ui::live::LIVE_NOTE)
            .find_map(|(slot, n)| match n {
                crate::hit::LayoutNote::Area(r) if slot == crate::ui::live::TOUR_ANCHOR => Some(r),
                _ => None,
            })
    };
    wait_drawn(&mut app, &mut rig, |a| {
        facts_at(a).is_some()
            && tour(a).as_deref() == Some("map-facts")
            && tour_lit(a) == facts_at(a)
    })
    .await;
    let screen = app.screen();
    let facts = facts_at(&app);
    let lit = tour_lit(&app);
    assert!(
        facts.is_some(),
        "the card's Facts never drew within ~30 s\n{screen}"
    );
    assert_eq!(tour(&app).as_deref(), Some("map-facts"), "{screen}");
    assert_eq!(lit, facts, "the tour lights the Facts\n{screen}");
    // EG5b review item 1 (§9 First visit): the card also says where Tags
    // and Note show and how to edit them, by the action's live key (its
    // palette route while it has none), never a written-out key.
    let words = model::tours()
        .iter()
        .find(|t| t.id == "map-facts")
        .and_then(|t| t.steps.first())
        .map(|s| s.words.clone())
        .unwrap_or_default();
    assert!(words.contains("Tags and Note: click to edit"), "{words}");
    assert!(words.contains("{graph.tag_add}"), "{words}");
    assert!(
        screen.contains("Tags and Note: click to edit, or"),
        "{screen}"
    );
    assert!(
        screen.contains("Add a tag…") && !screen.contains("Add a tag…."),
        "the whole sentence shows, one stop (QA-EG5b-6)\n{screen}"
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// QA-EG5b-4: the tags tip whose moment came while the first-visit Map
/// tour hid it shows once the tour closes (the card still on screen); it
/// is not used up.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_tags_tip_waits_for_the_map_tour_to_close() {
    use crate::shell::lens::Lens;
    let (mut app, mut rig) = fixture_with(160, 45, None).await;
    let tip = model::tips()
        .iter()
        .position(|t| t.id == "untagged-host")
        .expect("the tags tip");
    app.state.tutorial.quiet_until = None;
    app.act(Action::GoLens(Lens::Map));
    settle(&mut app, &mut rig).await;
    assert!(app.state.tutorial.tour.is_some(), "{}", app.screen());
    let busy = |app: &App| {
        app.state
            .active_tool()
            .and_then(|t| t.tutorial())
            .is_some_and(|t| t.untagged_busy_host_on_screen())
    };
    for _ in 0..60 {
        if busy(&app) {
            break;
        }
        settle(&mut app, &mut rig).await;
    }
    assert!(busy(&app), "no busy untagged host card\n{}", app.screen());
    assert!(app.state.tutorial.tour.is_some(), "the tour is still up");
    assert_eq!(app.state.tutorial.tip, None, "never over a tour");
    app.act(Action::Cancel);
    let mut shown = false;
    for _ in 0..20 {
        settle(&mut app, &mut rig).await;
        shown |= app.state.tutorial.tip == Some(tip);
        if shown {
            break;
        }
    }
    assert!(shown, "the tip was lost\n{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// EG5b (`entity-graph.md` §9): in the example project the practice task
/// `Tag a host you will come back to` ticks itself off on the fixed check
/// `entity has tag`, played by mouse (a click on the card's `Tags` row)
/// and by key (`graph.tag_add` from the palette); the tag shows on the
/// open card without reopening it (live refresh).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tagging_a_host_ticks_its_practice_task_by_mouse_and_by_key() {
    use crate::app::Overlay;
    use crate::entity_edit::GraphEditCmd;
    use crate::shell::lens::Lens;
    let (mut app, mut rig) = fixture_with(160, 45, None).await;
    assert!(!app.state.tutorial.progress.practiced("tag-host"));
    // The Map's first-visit cards are seen: the live tip may show.
    for id in ["map", "map-facts"] {
        app.state.tutorial.progress.tour_seen(id);
    }
    app.state.tutorial.quiet_until = None;
    app.act(Action::GoLens(Lens::Map));
    settle(&mut app, &mut rig).await;
    // The card beside the tree reads the world; with no tag yet the
    // action row's `Tag…` is the way in (MAP-E2).
    // The demo host has 20 requests and no tags: the tags tip comes.
    let tip = model::tips()
        .iter()
        .position(|t| t.id == "untagged-host")
        .expect("the tags tip");
    let mut tipped = false;
    for _ in 0..60 {
        app.state.dirty = true;
        app.settle();
        tipped |= app.state.tutorial.tip == Some(tip);
        if tipped && app.screen().contains("Tag…") {
            break;
        }
        settle(&mut app, &mut rig).await;
    }
    assert!(tipped, "no tags tip\n{}", app.screen());
    app.state.tutorial.tip = None;
    app.state.tutorial.tour = None;
    app.state.dirty = true;
    app.settle();
    let loaded = |app: &App| match &app.state.overlay {
        Some(Overlay::EntityEdit(d)) => d.loaded && d.waiting.is_none(),
        _ => false,
    };
    let (x, y) = app.find_text("Tag…");
    app.click(x, y);
    for _ in 0..crate::testkit::engine::polls(50) {
        if loaded(&app) {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(50)).await;
    }
    assert!(loaded(&app), "no tags dialog\n{}", app.screen());
    app.type_text("Keep");
    app.keys("enter");
    for _ in 0..crate::testkit::engine::polls(50) {
        let added = matches!(&app.state.overlay,
            Some(Overlay::EntityEdit(d)) if d.tags.iter().any(|t| t == "keep"));
        if added {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(50)).await;
    }
    assert!(
        app.screen().contains("1 of 256 tags"),
        "the tag was not added\n{}",
        app.screen()
    );
    app.keys("esc");
    for _ in 0..60 {
        if app.state.tutorial.progress.practiced("tag-host") && app.screen().contains("#keep") {
            break;
        }
        settle(&mut app, &mut rig).await;
    }
    assert!(
        app.state.tutorial.progress.practiced("tag-host"),
        "{}",
        app.screen()
    );
    assert!(
        app.screen().contains("#keep"),
        "live refresh\n{}",
        app.screen()
    );
    // By key: the palette's `graph.tag_add` opens the same dialog on the
    // card on screen, which now lists the tag.
    app.act(Action::GraphEdit(GraphEditCmd::TagAdd));
    for _ in 0..crate::testkit::engine::polls(50) {
        if loaded(&app) {
            break;
        }
        app.pump(&mut rig, Duration::from_millis(50)).await;
    }
    assert!(app.screen().contains("keep"), "{}", app.screen());
    app.keys("esc");
    assert!(app.state.overlay.is_none());
    rig.shutdown(Duration::from_secs(3)).await;
}
/// TX-T8 (`transmuter-recipe.md` tutorial checklist): in the example
/// project the practice task `Turn the prefs cookie dark with a recipe`
/// ticks itself off on `recipe output is`, played by mouse: the cookie sent
/// to the recipe view, three operations added by double clicks in the
/// Operations pane, Find and Replace typed, the final bake checked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_prefs_cookie_recipe_ticks_its_practice_task_by_mouse() {
    use crate::action::TransmuterCmd;
    let (mut app, mut rig) = fixture_with(160, 45, None).await;
    assert!(!app.state.tutorial.progress.practiced("recipe-dark"));
    app.state.tutorial.quiet_until = None;
    app.act(Action::SelectTab(crate::tools::ToolId::Transmuter.tab()));
    app.act(Action::Transmuter(TransmuterCmd::ShowRecipe));
    settle(&mut app, &mut rig).await;
    app.state.tutorial.tour = None;
    app.state.tutorial.tip = None;
    app.request(crate::tools::AppRequest::SendToTransmuter {
        bytes: b"eyJ0aGVtZSI6ImxpZ2h0In0=".to_vec(),
        from_transmuter: false,
    });
    app.settle();
    // Each operation: search, then a double click on its row.
    for (query, title) in [
        ("base64 dec", "Base64 decode"),
        ("find", "Find & replace"),
        ("base64 enc", "Base64 encode"),
    ] {
        let (x, y) = app.find_text(" › ");
        app.click(x + 1, y);
        app.keys("ctrl+u");
        app.type_text(query);
        let (x, y) = app.find_text(title);
        app.dbl(x, y);
        if title == "Find & replace" {
            // Its form: Find, then Replace, done.
            app.act(Action::Transmuter(TransmuterCmd::Recipe(
                crate::tools::transmuter::recipe::cmd::RecipeCmd::EditArg,
            )));
            app.type_text("light");
            app.keys("tab");
            app.type_text("dark");
            app.keys("enter");
        }
    }
    settle(&mut app, &mut rig).await;
    assert!(
        app.screen().contains("eyJ0aGVtZSI6ImRhcmsifQ=="),
        "{}",
        app.screen()
    );
    assert!(
        app.state.tutorial.progress.practiced("recipe-dark"),
        "{}",
        app.screen()
    );
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The list of checks open on a query value, for a user with tips on who has
/// seen every other tour. Only `intrusive` checks take parameters.
async fn open_check_list(intrusive: bool) -> (App, RealEngine) {
    use crate::action::InsertionCmd;
    use crate::tools::AppRequest;
    use hexe_core::http::HttpMessage;
    use hexe_core::net::{Scheme, Target};
    let mut rig = RealEngine::start_with(crate::engine::notice::UI_CHANNEL_CAPACITY, |o| {
        o.intrusive_checks = intrusive;
    })
    .await;
    let mut app = App::sized(120, 40);
    let config = user_config(rig.dir.path());
    let _ = app.state.config_loaded(&std::sync::Arc::new(config), true);
    app.lens();
    app.attach(&rig);
    // This user scans: active checks are on (a config without the key and
    // without an answered first start has them off, FIRSTRUN).
    rig.engine.handle().configure_scan_classes(true, intrusive);
    settle(&mut app, &mut rig).await;
    app.state.tutorial.mode = crate::tutorial::Mode::Tips;
    app.state.tutorial.quiet_until = None;
    // Every other tour already seen, so only this one can be due.
    for t in model::tours()
        .iter()
        .filter(|t| t.when != model::TourWhen::ParamsCheckRow)
    {
        app.state.tutorial.progress.tour_seen(&t.id);
    }
    app.request(AppRequest::SendToRecast {
        request: HttpMessage::request(b"GET /?q=abc HTTP/1.1\r\nHost: a.test\r\n\r\n".to_vec()),
        target: Target::new(Scheme::Https, "a.test", 443),
    });
    app.act(Action::SelectTab(crate::tools::ToolId::Recast.tab()))
        .keys("ctrl+home right right right right right right right right");
    app.keys("shift+right shift+right shift+right");
    app.tick(10_000);
    app.state.tutorial.tip = None;
    app.act(Action::Insertion(InsertionCmd::Toggle));
    app.act(Action::Insertion(InsertionCmd::Open));
    (app, rig)
}

/// The open list has a check row ending in `…`.
fn lists_an_ellipsis(app: &App) -> bool {
    fn has(entries: &[crate::menu::Entry]) -> bool {
        entries.iter().any(|e| match e {
            crate::menu::Entry::Item(i) => {
                matches!(i.action, Action::InsertionScan { .. }) && i.label.ends_with('…')
            }
            crate::menu::Entry::Submenu(s) => has(&s.entries),
            _ => false,
        })
    }
    match &app.state.overlay {
        Some(crate::app::Overlay::Menu(m)) => has(m.entries()),
        _ => false,
    }
}

/// SC5 (`scanner-params.md` first visit): a real insertion dropdown that
/// lists a check ending in `…` (a params form follows) brings the
/// `params-check-row` tour once the menu is closed, never over it. Only
/// intrusive checks declare params, so this engine allows them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_params_tour_follows_a_real_dropdown_row() {
    let (mut app, mut rig) = open_check_list(true).await;
    let (want, _) = model::tours()
        .iter()
        .enumerate()
        .find(|(_, t)| t.when == model::TourWhen::ParamsCheckRow)
        .unwrap_or_else(|| panic!("no params-check-row tour in the data"));
    assert!(
        lists_an_ellipsis(&app),
        "no check row ending in … in the dropdown:\n{}",
        app.screen()
    );
    assert!(
        app.state.tutorial.tour.is_none(),
        "the tour must not show over the open menu"
    );
    // Esc closes the menu, and that same action brings the tour (a later
    // key would carry on past it and count as seen).
    app.keys("esc");
    settle(&mut app, &mut rig).await;
    assert!(
        app.state.live_on() && !app.state.live_covered(),
        "live tips are off or covered: overlay {:?} mode {:?}",
        app.state.overlay.is_some(),
        app.state.tutorial.mode
    );
    assert_eq!(
        app.state.tutorial.tour.map(|(i, _)| i),
        Some(want),
        "the params tour did not follow the closed dropdown (tip {:?}):\n{}",
        app.state.tutorial.tip.map(|i| model::tips()[i].id.clone()),
        app.screen()
    );
}

/// Its twin with intrusive checks off: no check in the list asks for
/// anything, so no tour says that one does. The rows whose name is only cut
/// end in the same `…` and used to bring it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_check_name_that_is_only_cut_brings_no_params_tour() {
    let (mut app, mut rig) = open_check_list(false).await;
    assert!(lists_an_ellipsis(&app), "no cut name:\n{}", app.screen());
    app.keys("esc");
    settle(&mut app, &mut rig).await;
    assert!(
        app.state.live_on() && !app.state.live_covered(),
        "a tour could show:\n{}",
        app.screen()
    );
    assert!(app.state.tutorial.tour.is_none(), "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}

/// The frame without the tutorial's own layer (callout, lit area, status
/// line), with its styles: what the step's moves changed in the app itself.
fn under_the_tutorial(app: &mut App) -> String {
    let runner = app.state.tutorial.runner.take();
    let screen = app.styled();
    app.state.tutorial.runner = runner;
    screen
}

fn offers(app: &App, cmd: TutorialCmd) -> bool {
    let button = HitTarget::Button(Box::new(Action::Tutorial(cmd)));
    app.hits().regions().iter().any(|(_, t)| *t == button)
}

/// P-DE-1: a step that offers `[ Show me ]` shows something: the app's own
/// frame changes, at once or when an answer lands. A step with nothing to
/// show offers `[ Next ]` instead. Returns what does not.
async fn show_me_shows_at(w: u16, h: u16) -> Vec<String> {
    let data = model::builtin().unwrap_or_else(|| panic!("data"));
    let (mut app, mut rig) = fixture_with(w, h, None).await;
    let mut bad = Vec::new();
    for (ci, ch) in data.chapters.iter().enumerate() {
        app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
        settle(&mut app, &mut rig).await;
        for si in 0..ch.steps.len() {
            let on = app.state.tutorial.runner.as_ref().and_then(|r| r.at);
            if on.map(|a| (a.chapter, a.step)) != Some((ci, si)) {
                // Done by the state it found: nothing was offered.
                continue;
            }
            wait_drawn(&mut app, &mut rig, |a| lit_anchor(a).is_some()).await;
            let at = format!("{w}x{h} chapter {} step {}", ci + 1, si + 1);
            let look = app.state.tutorial_step().map(|s| s.kind) == Some(Kind::Look);
            let (show, next) = (
                offers(&app, TutorialCmd::ShowMe),
                offers(&app, TutorialCmd::Next),
            );
            if (show, next) != (!look, look) {
                bad.push(format!(
                    "{at}: Show me {show}, Next {next}\n{}",
                    app.screen()
                ));
            }
            if look {
                app.act(Action::Tutorial(TutorialCmd::Next));
                settle(&mut app, &mut rig).await;
                continue;
            }
            let before = under_the_tutorial(&mut app);
            app.act(Action::Tutorial(TutorialCmd::ShowMe));
            let mut changed = under_the_tutorial(&mut app) != before;
            settle(&mut app, &mut rig).await;
            changed |= under_the_tutorial(&mut app) != before;
            if !changed {
                bad.push(format!("{at}: Show me changed nothing\n{}", app.screen()));
            }
        }
    }
    rig.shutdown(Duration::from_secs(3)).await;
    bad
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn show_me_always_shows_something() {
    let mut bad = show_me_shows_at(80, 24).await;
    bad.extend(show_me_shows_at(160, 45).await);
    assert!(bad.is_empty(), "{}", bad.join("\n\n"));
}

/// P-DE-1: `[ Show me ]` on the Space menu and the palette leaves them open
/// long enough to be seen, then closes them and goes on; a user who closes
/// it first is not run over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_show_me_opens_stays_long_enough_to_be_seen() {
    let data = model::builtin().unwrap_or_else(|| panic!("data"));
    let ci = data
        .chapters
        .iter()
        .position(|c| c.id == "getting-around")
        .unwrap_or_else(|| panic!("no chapter"));
    let hold = crate::tutorial::SHOW_HOLD.as_millis() as u64;
    let (mut app, mut rig) = fixture_with(100, 30, None).await;
    let on = |app: &App| {
        let at = app.state.tutorial.runner.as_ref().and_then(|r| r.at);
        at.map(|a| (a.chapter, a.step))
    };
    app.act(Action::Tutorial(TutorialCmd::Chapter(ci)));
    settle(&mut app, &mut rig).await;
    for si in 0..4 {
        play_step(&mut app, &mut rig, ci, si).await;
    }
    assert_eq!(on(&app), Some((ci, 4)), "{}", app.screen());
    app.act(Action::Tutorial(TutorialCmd::ShowMe));
    assert!(app.state.overlay.is_some(), "{}", app.screen());
    app.tick(hold - 100);
    assert!(app.state.overlay.is_some(), "closed too soon");
    assert_eq!(on(&app), Some((ci, 4)));
    app.tick(200);
    app.settle();
    assert!(app.state.overlay.is_none(), "{}", app.screen());
    assert_eq!(on(&app), Some((ci, 5)), "{}", app.screen());
    // The palette: the user closes it, and nothing runs after that.
    app.act(Action::Tutorial(TutorialCmd::ShowMe));
    assert!(app.state.overlay.is_some(), "{}", app.screen());
    app.keys("esc");
    app.settle();
    assert!(!app.state.tutorial_holding(), "the rest still waits");
    app.tick(hold * 2);
    app.settle();
    assert!(app.state.tutorial.running(), "{}", app.screen());
    rig.shutdown(Duration::from_secs(3)).await;
}
