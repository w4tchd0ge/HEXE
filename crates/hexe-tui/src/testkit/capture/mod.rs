//! UI capture harness (design overhaul): every reachable view of the UI,
//! rendered through the [`App`] driver at fixed sizes and written out as
//! plain text and as ANSI, for the "before" picture of a redesign and a
//! later "after" diff.
//!
//! Test-only and never shipped: it lives under the `#[cfg(test)]` testkit
//! of a bin-only crate. Data is bundled or in-memory fake data (scripted
//! notices, fake history answers, loopback names); nothing here dials a
//! network target.
//!
//! - `capture_all` (ignored): with `HEXE_CAPTURE_DIR` set, writes
//!   `<view>__<state>__<W>x<H>.txt` (buffer text, trailing spaces trimmed)
//!   and `.ansi` (SGR from the real cell styles) for every scenario and
//!   size, plus `MANIFEST.tsv`. A panicking scenario is recorded as
//!   `failed` and the run goes on.
//! - `capture_check` (ignored): renders everything again and fails with
//!   the list of `.txt` captures that differ from `HEXE_CAPTURE_DIR`.
//! - `HEXE_CAPTURE_ONLY=<substring>` limits both to matching file stems.
//!
//! `scripts/capture-ui.sh [--check] [filter]` runs them.

mod ansi;
pub(crate) mod bench;
pub(crate) mod fake;
#[cfg(test)]
mod find;
mod jump;
mod lenses;
mod overlays;
mod plugins;
pub(crate) mod shell;
mod start;
mod vocabulary;
mod wp_01;
mod wp_colours;
mod wp_setup;

use std::fmt::Write as _;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use super::App;

/// The sizes every scenario is drawn at unless it names its own.
pub const SIZES: &[(u16, u16)] = &[(80, 24), (120, 40), (200, 60)];

/// One view in one state.
#[derive(Clone, Copy)]
pub struct Scenario {
    /// File-name slug of the view (`traffic`).
    pub view: &'static str,
    /// File-name slug of the state (`populated`).
    pub state: &'static str,
    /// Short reference into the UI inventory (`Traffic list`).
    pub inventory: &'static str,
    /// Builds the state on a lens app already at the capture size.
    pub setup: fn(&mut App),
    /// Sizes to draw it at.
    pub sizes: &'static [(u16, u16)],
}

/// A view the harness cannot reach, with the reason (listed in the
/// manifest as `skipped`).
#[derive(Clone, Copy)]
pub struct Skipped {
    /// File-name slug of the view.
    pub view: &'static str,
    /// File-name slug of the state.
    pub state: &'static str,
    /// Inventory reference.
    pub inventory: &'static str,
    /// Why it is not captured.
    pub reason: &'static str,
}

/// A scenario at the standard sizes.
pub const fn sc(
    view: &'static str,
    state: &'static str,
    inventory: &'static str,
    setup: fn(&mut App),
) -> Scenario {
    Scenario {
        view,
        state,
        inventory,
        setup,
        sizes: SIZES,
    }
}

/// A scenario at its own sizes.
pub const fn sc_at(
    view: &'static str,
    state: &'static str,
    inventory: &'static str,
    setup: fn(&mut App),
    sizes: &'static [(u16, u16)],
) -> Scenario {
    Scenario {
        view,
        state,
        inventory,
        setup,
        sizes,
    }
}

/// A view listed as skipped.
pub const fn skip(
    view: &'static str,
    state: &'static str,
    inventory: &'static str,
    reason: &'static str,
) -> Skipped {
    Skipped {
        view,
        state,
        inventory,
        reason,
    }
}

/// Every scenario, in manifest order.
pub fn scenarios() -> Vec<Scenario> {
    let mut v = Vec::new();
    v.extend(shell::scenarios());
    v.extend(overlays::scenarios());
    v.extend(bench::scenarios());
    v.extend(lenses::scenarios());
    v.extend(start::scenarios());
    v.extend(wp_01::scenarios());
    v.extend(wp_colours::scenarios());
    v.extend(wp_setup::scenarios());
    // ST6.1: the frozen plugin corpus's views.
    v.extend(plugins::scenarios());
    v
}

/// Every view listed as skipped.
pub fn skipped() -> Vec<Skipped> {
    let mut v = Vec::new();
    v.extend(shell::skipped());
    v.extend(overlays::skipped());
    v.extend(bench::skipped());
    v.extend(lenses::skipped());
    v.extend(start::skipped());
    v
}

/// The file stem of a scenario at a size.
fn stem(view: &str, state: &str, (w, h): (u16, u16)) -> String {
    format!("{view}__{state}__{w}x{h}")
}

/// One rendered frame.
struct Frame {
    text: String,
    ansi: String,
    /// The view's semantic tree in the snapshot format, for views drawn
    /// from the tree (ST2: Recast; ST5: Traffic, Findings, Jobs › Tools);
    /// size-independent (compared at the first size).
    tree: Option<String>,
}

/// The semantic tree of `view` in `app`, for views drawn from the tree
/// (`docs/arch/semantic-tree.md` §15: one `tree__<view>__<state>.txt` per
/// scenario).
/// Traffic (ST5) is drawn from the tree in every view (proxy, all,
/// sockets), and so is Held (ST5 lane C).
fn tree_text(view: &str, app: &App) -> Option<String> {
    match view {
        "recast" => crate::tools::recast::tree::snapshot_of(&app.state),
        "traffic" | "held" => {
            let lens = app.state.active_tool()?.tree();
            Some(crate::tree::snapshot(
                &crate::tree::TreeBuilder::new().build(lens.spec),
            ))
        }
        "findings" => crate::tools::findings::tree::snapshot_of(&app.state),
        // The Jobs lens's Tools view (ST5); its Scans view is not ported.
        "jobs" if app.state.active == crate::tools::ToolId::Tools.tab() => {
            crate::tools::jobs::tree::snapshot_of(&app.state)
        }
        // ST5 lane C: Signals (Oracle, Canary) and Scry.
        "signals" | "scry" | "replay" => {
            let lens = app.state.active_tool()?.tree();
            Some(crate::tree::snapshot(
                &crate::tree::TreeBuilder::new().build(lens.spec),
            ))
        }
        // ST5 lane C: Transmuter (panels and the recipe workbench),
        // Settings and Extensions.
        "transmuter" => crate::tools::transmuter::tree::snapshot_of(&app.state),
        "settings" => crate::tools::settings::tree::snapshot_of(&app.state),
        "extensions" => crate::tools::extensions::tree::snapshot_of(&app.state),
        // ST5 lane C (last views): the Jobs lens's Scans view (the
        // Scanner) and the Apprentice lens.
        "jobs" if app.state.active == crate::tools::ToolId::Scanner.tab() => {
            crate::tools::scanner::tree::snapshot_of(&app.state)
        }
        "apprentice" if app.state.active == crate::tools::ToolId::Apprentice.tab() => {
            crate::tools::apprentice::tree::snapshot_of(&app.state)
        }
        // ST5 lane E: Ritual and the Map lens (Target's views).
        "ritual" => crate::tools::ritual::tree::snapshot_of(&app.state),
        "map" => crate::tools::target::nodes::snapshot_of(&app.state),
        // ST6.1: plugin tabs (the frozen corpus's views).
        "plugin" => crate::tools::plugin_tab::tree::snapshot_of(&app.state),
        _ => None,
    }
}

/// The tree capture's path for a scenario, if its view has a tree.
fn tree_file(dir: &Path, s: &Scenario) -> Option<PathBuf> {
    // Findings and Jobs (ST5 lane B): a theme variant (WP-01) has its base
    // state's tree, so no copy of it. Recast and Traffic keep one per
    // variant; Held (lane C) has no variant scenario.
    (matches!(s.view, "recast" | "traffic" | "held")
        || (matches!(s.view, "findings" | "jobs") && s.inventory != "wp-01 palette")
        // ST5 lane C: Signals, Scry, Transmuter, Settings and Extensions
        // have no theme-variant scenario, one tree each.
        || matches!(
            s.view,
            "signals" | "scry" | "replay" | "transmuter" | "settings" | "extensions"
        )
        // ST5 lane C (last views): one tree each, no theme variants.
        || s.view == "apprentice"
        // ST5 lane E: Ritual and the Map lens; the Map's theme variant
        // (WP-01) has its base state's tree, so no copy of it.
        || (matches!(s.view, "ritual" | "map") && s.inventory != "wp-01 palette")
        // ST6.1: plugin tabs, one tree each.
        || s.view == "plugin")
        .then(|| crate::tree::capture_file_name(s.view, s.state))
        .flatten()
        .map(|n| dir.join(n))
}

/// Builds and draws `s` at `size` (the lens shell, then the setup, then
/// a resize to the capture size and a settle).
fn render(s: &Scenario, size: (u16, u16)) -> Result<Frame, String> {
    let run = panic::catch_unwind(AssertUnwindSafe(|| {
        let mut app = App::sized(size.0, size.1);
        app.lens();
        (s.setup)(&mut app);
        app.resize(size.0, size.1).settle();
        // Whatever stands on it, the left panel is as wide in every view.
        if let Some(panel) = app.state.rail.area {
            let want = crate::shell::levels::rail_width(size.0, app.state.rail.width);
            assert_eq!(panel.width, want, "the left panel's width");
        }
        Frame {
            text: ansi::plain(app.buffer()),
            ansi: ansi::sgr(app.buffer()),
            tree: tree_text(s.view, &app),
        }
    }));
    run.map_err(|e| {
        let msg = e
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| e.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .unwrap_or_else(|| "panic".into());
        one_line(&msg)
    })
}

/// `msg` on one line, short enough for a manifest cell.
fn one_line(msg: &str) -> String {
    let flat: String = msg
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let flat = flat.split_whitespace().collect::<Vec<_>>().join(" ");
    flat.chars().take(240).collect()
}

/// `HEXE_CAPTURE_ONLY` as a filter (empty: everything).
fn only() -> String {
    std::env::var("HEXE_CAPTURE_ONLY").unwrap_or_default()
}

/// The capture directory, or `None` (the tests then do nothing).
fn dir() -> Option<PathBuf> {
    std::env::var_os("HEXE_CAPTURE_DIR")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
}

/// A current-thread runtime entered for the run: some fixtures spawn
/// tasks (a real client inside Recast). Spawned tasks never run, so
/// nothing reaches a frame behind the harness's back.
fn runtime() -> tokio::runtime::Runtime {
    match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => panic!("runtime: {e}"),
    }
}

/// Quiets the default panic message of caught scenario panics (the
/// manifest keeps the reason); returns the previous hook to restore.
fn quiet_panics() -> Box<dyn Fn(&panic::PanicHookInfo<'_>) + Sync + Send + 'static> {
    let prev = panic::take_hook();
    panic::set_hook(Box::new(|info| {
        eprintln!(
            "capture: scenario panicked: {}",
            one_line(&info.to_string())
        );
    }));
    prev
}

/// The capture files (`<view>__<state>__<W>x<H>.txt` / `.ansi`) in `dir`.
fn captures_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut v: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            let ext = p.extension().and_then(|e| e.to_str());
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            matches!(ext, Some("txt" | "ansi")) && name.contains("__")
        })
        .collect();
    v.sort();
    v
}

fn write(path: &Path, body: &str) {
    if let Err(e) = std::fs::write(path, body) {
        panic!("write {}: {e}", path.display());
    }
}

#[test]
#[ignore = "writes UI captures; run with scripts/capture-ui.sh"]
fn capture_all() {
    let Some(dir) = dir() else {
        eprintln!("HEXE_CAPTURE_DIR not set: nothing captured");
        return;
    };
    if let Err(e) = std::fs::create_dir_all(&dir) {
        panic!("create {}: {e}", dir.display());
    }
    let filter = only();
    // A full run replaces the set: captures of removed scenarios go.
    if filter.is_empty() {
        for old in captures_in(&dir) {
            let _ = std::fs::remove_file(old);
        }
        let _ = std::fs::remove_file(dir.join("MANIFEST.partial.tsv"));
    }
    let rt = runtime();
    let _guard = rt.enter();
    let prev = quiet_panics();
    let mut manifest = String::from("view\tstate\tsize\tinventory\tstatus\treason\n");
    let (mut ok, mut failed) = (0usize, 0usize);
    for s in scenarios() {
        for &size in s.sizes {
            let name = stem(s.view, s.state, size);
            if !name.contains(&filter) {
                continue;
            }
            let (status, reason) = match render(&s, size) {
                Ok(f) => {
                    write(&dir.join(format!("{name}.txt")), &f.text);
                    write(&dir.join(format!("{name}.ansi")), &f.ansi);
                    // One tree per scenario, at its first size (the one
                    // the check compares; Traffic's window follows the
                    // height).
                    let first = s.sizes.first() == Some(&size);
                    if let (true, Some(path), Some(tree)) = (first, tree_file(&dir, &s), &f.tree) {
                        write(&path, tree);
                    }
                    ok += 1;
                    ("ok", String::new())
                }
                Err(e) => {
                    failed += 1;
                    ("failed", e)
                }
            };
            let _ = writeln!(
                manifest,
                "{}\t{}\t{}x{}\t{}\t{status}\t{reason}",
                s.view, s.state, size.0, size.1, s.inventory
            );
        }
    }
    let mut n_skipped = 0usize;
    for k in skipped() {
        let name = stem(k.view, k.state, (0, 0));
        if !name.contains(&filter) {
            continue;
        }
        n_skipped += 1;
        let _ = writeln!(
            manifest,
            "{}\t{}\t-\t{}\tskipped\t{}",
            k.view, k.state, k.inventory, k.reason
        );
    }
    panic::set_hook(prev);
    // A filtered run keeps the full manifest of an earlier run.
    let manifest_name = if filter.is_empty() {
        "MANIFEST.tsv".to_owned()
    } else {
        "MANIFEST.partial.tsv".to_owned()
    };
    write(&dir.join(manifest_name), &manifest);
    eprintln!(
        "capture: {ok} ok, {failed} failed, {n_skipped} skipped → {}",
        dir.display()
    );
}

#[test]
#[ignore = "compares UI captures; run with scripts/capture-ui.sh --check"]
fn capture_check() {
    let Some(dir) = dir() else {
        eprintln!("HEXE_CAPTURE_DIR not set: nothing checked");
        return;
    };
    let filter = only();
    let rt = runtime();
    let _guard = rt.enter();
    let prev = quiet_panics();
    let mut changed = Vec::new();
    let mut checked = 0usize;
    let mut wanted = std::collections::BTreeSet::new();
    for s in scenarios() {
        for &size in s.sizes {
            let name = stem(s.view, s.state, size);
            if !name.contains(&filter) {
                continue;
            }
            let file = dir.join(format!("{name}.txt"));
            wanted.insert(file.clone());
            let before = std::fs::read_to_string(&file).ok();
            let rendered = render(&s, size);
            // The tree capture (one per scenario, at its first size).
            if let (
                Some(path),
                Ok(Frame {
                    tree: Some(tree), ..
                }),
            ) = (tree_file(&dir, &s), &rendered)
            {
                let tree_name = path
                    .file_stem()
                    .and_then(|n| n.to_str())
                    .unwrap_or("?")
                    .to_owned();
                if wanted.insert(path.clone()) {
                    match std::fs::read_to_string(&path).ok() {
                        Some(b) if b == *tree => checked += 1,
                        Some(_) => changed.push(format!("changed  {tree_name}")),
                        None => changed.push(format!("new      {tree_name}")),
                    }
                }
            }
            match (rendered, before) {
                (Ok(f), Some(b)) if f.text == b => checked += 1,
                (Ok(_), Some(_)) => changed.push(format!("changed  {name}")),
                (Ok(_), None) => changed.push(format!("new      {name}")),
                // Failed before and now: still not captured, not a change.
                (Err(_), None) => {}
                (Err(e), Some(_)) => changed.push(format!("failed   {name}: {e}")),
            }
        }
    }
    panic::set_hook(prev);
    if filter.is_empty() {
        for old in captures_in(&dir) {
            if old.extension().and_then(|e| e.to_str()) == Some("txt") && !wanted.contains(&old) {
                let name = old.file_stem().and_then(|n| n.to_str()).unwrap_or("?");
                changed.push(format!("gone     {name}"));
            }
        }
    }
    eprintln!("capture: {checked} unchanged");
    assert!(
        changed.is_empty(),
        "{} capture(s) differ from {}:\n{}",
        changed.len(),
        dir.display(),
        changed.join("\n")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every stem is unique, slugs are file-name safe, and every scenario
    /// has a size.
    #[test]
    fn stems_are_unique_and_safe() {
        let mut seen = std::collections::BTreeSet::new();
        for s in scenarios() {
            assert!(!s.sizes.is_empty(), "{}__{}", s.view, s.state);
            for slug in [s.view, s.state] {
                assert!(
                    slug.chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                    "bad slug {slug:?}"
                );
            }
            for &size in s.sizes {
                assert!(
                    seen.insert(stem(s.view, s.state, size)),
                    "{}__{}",
                    s.view,
                    s.state
                );
            }
        }
        for k in skipped() {
            assert!(!k.reason.is_empty());
            assert!(
                !seen
                    .iter()
                    .any(|n| n.starts_with(&format!("{}__{}__", k.view, k.state))),
                "{}__{} is both captured and skipped",
                k.view,
                k.state
            );
        }
    }
}
