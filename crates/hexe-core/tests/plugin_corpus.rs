//! PC1: the frozen plugin conformance corpus and its pins.
//!
//! **These pins are the Phase PC compatibility oracle**
//! (`docs/arch/plugin-contributions.md` §9, §12 risk 1). The corpus in
//! `plugin_corpus/` is today's plugins (the shipped examples and the
//! built-in Rhai demos), frozen at plugin API 1.2; the pins in
//! `plugin_corpus_pins/` are what each registers and how it answers, taken
//! before Phase PC changed anything. Every later phase must pass this file
//! with **no corpus file and no pin edited**. A phase that needs to change
//! one is breaking a 1.2 plugin and must stop; new behaviour gets a new
//! corpus entry and a new pin beside the old ones.
//!
//! How it holds:
//!
//! - [`CORPUS`] has the SHA-256 of every corpus file; a changed, missing
//!   or unlisted file fails `the_corpus_is_frozen`.
//! - Each script is loaded with `api_version` **1.2 exactly** (not
//!   `API_VERSION`, which moves) under the id `script.<stem>`, alone in a
//!   fresh `PluginHost`, and described by [`describe`] through the public
//!   API only. The native demo (`demo_plugin()`, no file) is pinned the
//!   same way.
//! - The description is written out field by field instead of with
//!   `Debug` on the boundary structs, so a field added to one of them
//!   (additive, as Phase PC does) cannot change a pin by itself. Small
//!   enums (roles, pane kinds, severities, insertion contexts and
//!   encodings) are printed with `Debug`.
//! - A pin is a text file compared byte for byte. An existing pin is never
//!   written: `HEXE_PC_NEW_PINS=1` only creates the ones that are missing
//!   (a new corpus entry).
//!
//! Nothing is normalised: every plugin runs alone and on one thread, so
//! registration order, view revisions (`rev`) and dirty-view order are
//! what they are. The Rhai time budget is raised (a loaded machine must
//! not fail a pin); the operation budget is the default. The graph
//! driver's own 250 ms run budget is a product constant: a plugin struck
//! for wall time only is described again from scratch, up to
//! [`ATTEMPTS`] times, so load cannot fail a pin but real slowness does.
//!
//! **Two kinds of pin, two rules.** The pins here (and the corpus) are the
//! hard freeze: no Phase PC commit and no later commit edits one. The TUI
//! snapshots in `plugin_tab/corpus_pins.rs` draw the plugin tab alone,
//! without hexe's tab bar, rail or status line; they may change only in a
//! commit whose one purpose is hexe's own look (a UI-overhaul package, or
//! the WP-18 look items when `PC4`/`PC5` take them, in a commit of their
//! own), and only in frames, glyphs and spacing, never in a plugin's
//! text, rows, order, actions or state. A commit that adds or changes a
//! plugin API surface never changes one.
//!
//! A missing pin is created under `HEXE_PC_NEW_PINS=1` only when `CI` is
//! not set; an existing pin is never written.
//!
//! **Entries after the 1.2 freeze.** A file whose stem ends in `-v<N>` is a
//! later entry, written against the API minor its [`entry_api`] names, and
//! loaded as that version (`rows-v2.rhai` and `limits-v2.rhai`: plugin API
//! 1.9, ST6.3, the `rows` pane). Its file and pin are frozen like the 1.2
//! ones from the commit that adds them. The corpus README is itself frozen,
//! so these entries are described here. For a `rows` pane the event script
//! adds the row events (`RowSelect`, `RowActivate`, `RowInvoke` for each
//! row action of its first keyed row, and a key no row has); no 1.2 pin
//! has such a pane, so theirs read as they always did.
//!
//! hexe-core has no `insta` (a hexe-tui dev-dependency only); the pins use
//! this crate's own convention of golden files (`familiar_wire.rs`), with
//! no new dependency.

#![allow(clippy::unwrap_used, clippy::expect_used)] // test helpers fail loudly

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::num::NonZeroU16;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};

use hexe_core::assets::Proto;
use hexe_core::findings::FindingId;
use hexe_core::graph::world::{Commands, DurableKey, EntityKey, HostKey, RelKind};
use hexe_core::graph::{PivotAction, SharedWorld};
use hexe_core::http::{HttpMessage, Span};
use hexe_core::insertion::DiscoverOptions;
use hexe_core::ops::ArgKind;
use hexe_core::plugin::demo::{demo_plugin, RHAI_DEMO_SOURCE, RHAI_HTTP_SOURCE};
use hexe_core::plugin::rhai_bridge::{load_rhai, Budget};
use hexe_core::plugin::view::{
    config_key, ActionId, PaneModel, StyledLine, ViewEffect, ViewEvent, ViewId, ViewModel,
    ViewResponse, ViewSpec,
};
use hexe_core::plugin::{
    ApiVersion, GraphDriver, HttpOutcome, MenuContext, MenuSurface, ObservedExchange, Plugin,
    PluginContext, PluginEffect, PluginFinding, PluginHost, PluginMeta, PluginRegistry, Selection,
    Source, Surface,
};
use hexe_core::recipe::{Profile, Recipe, RecipeOp, RunLimits};

/// The frozen fixture (data only).
mod fixture {
    #![allow(dead_code)]
    include!("plugin_corpus/fixture.rs");
}

/// Every file of the corpus with its SHA-256. FROZEN: a line here is never
/// changed or removed; a new corpus entry adds a line.
const CORPUS: &[(&str, &str)] = &[
    (
        "README.md",
        "567146d960ee1b85265272e0c52fb790fc7020742d0247d7ecab4f0488a3ba5e",
    ),
    (
        "bearer-insertion.rhai",
        "54b972c2142762273a5f73ec24845fc0ca51552021cc6956d668e1a35af54a0c",
    ),
    (
        "csp-note.rhai",
        "fa0f3b10b8ed318301f06e0f0a33dbcf13ac06660be26157749ec0e95c5b5d2a",
    ),
    (
        "demo-rhai-http.rhai",
        "b30ca056fea2e9e9699a16e1b82615821fe2586b9f620445c9b5d47fa3d2195f",
    ),
    (
        "demo-rhai.rhai",
        "c06c2db2164fbac042a3dc745a9a003dfc68dc291dcfdf68bf609f516bf95609",
    ),
    (
        "fixture.rs",
        "a1867e7afa9cc6fd0c854cdff22fd8061e87ef3e1445ce382ad638a0d0298012",
    ),
    (
        "graph-risk.rhai",
        "0baef1e25c2c4059e3da83ef1c50ed62bda5c6ffd4e561f19eddd6549777f0a3",
    ),
    (
        "header-tally.rhai",
        "2f6353fe05c1c29ec5f5677a1d3610fbdc2f4ff9311b977600c1c0dd8e2dec47",
    ),
    (
        "limits.rhai",
        "f1723ed8e6b9fcd490758a8bf57c4d2d05d11ddd6f44492ca4e54c25ed52733a",
    ),
    (
        "selection-menu.rhai",
        "80e77025c97098fc3ed1318555be941a4155775a2796fd0def4f47d29fefa578",
    ),
    (
        "server-header.rhai",
        "2d425fd74fe1f5e76f45009f34d5fa0dfa857a2b8f64687baa93142dfe41a1c9",
    ),
    (
        "xor-key.rhai",
        "5ea20a8c4dc66c41927c5dcee19716f7c5c24756a8068e5fe5817e25690a852b",
    ),
    // ST6.3, plugin API 1.9: the `rows` pane.
    (
        "rows-v2.rhai",
        "1c9299b01e26dfc0927082705f56c11d6984ba3be9b37a385b7a763d450149a0",
    ),
    (
        "limits-v2.rhai",
        "60a8b90683859cc9bacef0b389077ec7a8be18639fe39111c60309a7a55e8c7f",
    ),
];

/// Every pin in `plugin_corpus_pins/` (without `.txt`). FROZEN like
/// [`CORPUS`]: lines are only added.
const PINS: &[&str] = &[
    "bearer-insertion",
    "csp-note",
    "demo-rhai",
    "demo-rhai-http",
    "graph-risk",
    "header-tally",
    "limits",
    "native-demo",
    "selection-menu",
    "server-header",
    "xor-key",
    // ST6.3, plugin API 1.9.
    "rows-v2",
    "limits-v2",
];

/// The plugin API the corpus was written against: 1.2, for ever.
const CORPUS_API: ApiVersion = ApiVersion::new(1, 2);

/// The API an entry was written against: 1.2 for the frozen corpus, the
/// version a later entry (`<stem>-v2`) names (the `rows` pane: 1.9).
fn entry_api(stem: &str) -> ApiVersion {
    if stem.ends_with("-v2") {
        ApiVersion::new(1, 9)
    } else {
        CORPUS_API
    }
}

/// All twelve surface kinds, in declaration order
/// (`hexe-core/src/plugin/registry.rs`).
const SURFACES: [(Surface, &str); 12] = [
    (Surface::Http, "Http"),
    (Surface::Passive, "Passive"),
    (Surface::ContextMenu, "ContextMenu"),
    (Surface::InsertionDetector, "InsertionDetector"),
    (Surface::Matcher, "Matcher"),
    (Surface::View, "View"),
    (Surface::GraphComponent, "GraphComponent"),
    (Surface::GraphRelation, "GraphRelation"),
    (Surface::GraphSystem, "GraphSystem"),
    (Surface::GraphPivot, "GraphPivot"),
    (Surface::Operation, "Operation"),
    (Surface::Register, "Register"),
];

fn tests_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests")
}

fn corpus_dir() -> PathBuf {
    tests_dir().join("plugin_corpus")
}

fn pins_dir() -> PathBuf {
    tests_dir().join("plugin_corpus_pins")
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// The names of the plain files in `dir`; anything else in it fails.
fn files_in(dir: &PathBuf) -> BTreeSet<String> {
    std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .map(|entry| {
            let entry = entry.unwrap();
            let name = entry.file_name().to_str().unwrap().to_owned();
            assert!(
                entry.file_type().unwrap().is_file(),
                "{}: `{name}` is not a plain file",
                dir.display()
            );
            name
        })
        .collect()
}

// ---- the freeze ---------------------------------------------------------------

#[test]
fn the_corpus_is_frozen() {
    let dir = corpus_dir();
    let mut wrong = Vec::new();
    for (name, pinned) in CORPUS {
        match std::fs::read(dir.join(name)) {
            Ok(bytes) => {
                let now = sha256_hex(&bytes);
                if now != *pinned {
                    wrong.push(format!("{name}: changed (sha256 {now}, frozen {pinned})"));
                }
            }
            Err(e) => wrong.push(format!("{name}: missing ({e})")),
        }
    }
    let listed: BTreeSet<String> = CORPUS.iter().map(|(n, _)| (*n).to_owned()).collect();
    for name in files_in(&dir).difference(&listed) {
        wrong.push(format!(
            "{name}: not in CORPUS (a new entry needs its hash)"
        ));
    }
    assert_eq!(listed.len(), CORPUS.len(), "a name is listed twice");
    assert!(
        wrong.is_empty(),
        "the plugin corpus is frozen (PC1): restore the files, never edit them or their \
         hashes.\n{}",
        wrong.join("\n")
    );
}

#[test]
fn the_pins_folder_holds_exactly_the_listed_pins() {
    let listed: BTreeSet<String> = PINS.iter().map(|n| format!("{n}.txt")).collect();
    assert_eq!(files_in(&pins_dir()), listed);
}

/// The corpus really is what shipped when it was frozen: the examples in
/// `docs/examples/plugins/` and the sources the built-in Rhai demos are
/// made from.
///
/// This is the **one test of this file a later phase may relax**: when an
/// example or a demo is deliberately updated (to show a newer API), take
/// its name out of this test. The corpus copy, its hash and its pin stay
/// as they are: the old script must go on working.
#[test]
fn the_corpus_is_what_ships() {
    let examples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/examples/plugins");
    for stem in [
        "bearer-insertion",
        "csp-note",
        "graph-risk",
        "header-tally",
        "selection-menu",
        "server-header",
        "xor-key",
    ] {
        let name = format!("{stem}.rhai");
        let shipped = std::fs::read(examples.join(&name)).unwrap();
        let frozen = std::fs::read(corpus_dir().join(&name)).unwrap();
        assert!(
            shipped == frozen,
            "docs/examples/plugins/{name} is no longer the corpus copy (see this test's comment)"
        );
    }
    for (name, source) in [
        ("demo-rhai.rhai", RHAI_DEMO_SOURCE),
        ("demo-rhai-http.rhai", RHAI_HTTP_SOURCE),
    ] {
        let frozen = std::fs::read_to_string(corpus_dir().join(name)).unwrap();
        assert!(
            frozen == source,
            "the built-in demo is no longer made from the corpus copy {name} (see this test's \
             comment)"
        );
    }
}

// ---- the pins -----------------------------------------------------------------

/// Compares `actual` with the pin `name`: `Err` with the first difference
/// when it differs. An existing pin is never written, whatever the
/// environment says; a missing one is created only under
/// `HEXE_PC_NEW_PINS=1`, and never under CI (`CI` set), where a missing
/// pin always fails.
fn check_pin(name: &str, actual: &str) -> Result<(), String> {
    if !PINS.contains(&name) {
        return Err(format!("`{name}` is not listed in PINS"));
    }
    let path = pins_dir().join(format!("{name}.txt"));
    match std::fs::read_to_string(&path) {
        Ok(pinned) => {
            if pinned == actual {
                return Ok(());
            }
            let at = pinned
                .lines()
                .zip(actual.lines())
                .position(|(a, b)| a != b)
                .unwrap_or_else(|| pinned.lines().count().min(actual.lines().count()));
            Err(format!(
                "the corpus plugin `{name}` no longer behaves as pinned (PC1). This breaks a \
                 plugin written against API 1.2: fix the change, never the pin.\n\
                 first difference at line {}:\n  pinned: {}\n  now:    {}\n\
                 ---- now, in full ----\n{actual}",
                at + 1,
                pinned.lines().nth(at).unwrap_or("<end of pin>"),
                actual.lines().nth(at).unwrap_or("<end of output>"),
            ))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let create = std::env::var_os("HEXE_PC_NEW_PINS").is_some_and(|v| v == "1");
            if create && std::env::var_os("CI").is_none() {
                std::fs::create_dir_all(pins_dir()).unwrap();
                std::fs::write(&path, actual).unwrap();
                Ok(())
            } else {
                Err(format!(
                    "no pin {}: a new corpus entry is pinned once, locally, with \
                     HEXE_PC_NEW_PINS=1 (existing pins are never rewritten; CI never \
                     creates one)",
                    path.display()
                ))
            }
        }
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// How many times a plugin is described from scratch when a run was
/// struck for wall time only. The graph driver times every system and
/// pivot provider run against `NATIVE_RUN_BUDGET` (250 ms, a product
/// constant the corpus cannot raise); a loaded machine can trip it, which
/// would change the pin (a batch not applied, `strikes 1`). A plugin that
/// really is slow is struck every time and still fails.
const ATTEMPTS: usize = 3;

/// [`describe`], again from scratch (a fresh `make()`, host and world)
/// while the only reason it differs could be the machine's load.
fn describe_steady(
    id: &str,
    make: impl Fn() -> Arc<dyn Plugin>,
    as_: Option<ApiVersion>,
) -> String {
    let mut last = String::new();
    for _ in 0..ATTEMPTS {
        let (text, struck_for_time) = describe(id, make(), as_);
        if !struck_for_time {
            return text;
        }
        last = text;
    }
    last
}

/// The corpus script `<stem>.rhai`, loaded as the API it was written
/// against ([`entry_api`]: 1.2 for the frozen corpus) under
/// `script.<stem>`.
fn script(stem: &str) -> (String, Arc<dyn Plugin>) {
    let source = std::fs::read_to_string(corpus_dir().join(format!("{stem}.rhai"))).unwrap();
    let id = format!("script.{stem}");
    let meta = PluginMeta {
        id: id.clone(),
        name: stem.to_owned(),
        version: "1".to_owned(),
        api_version: entry_api(stem),
        description: String::new(),
    };
    let budget = Budget {
        // Wall time is the one limit a busy machine can trip.
        max_time: Duration::from_secs(60),
        ..Budget::default()
    };
    let plugin = load_rhai(meta, &source, budget)
        .unwrap_or_else(|e| panic!("the corpus script {stem}.rhai no longer loads: {e}"));
    (id, plugin)
}

/// Every script listed in [`CORPUS`] (so a new entry cannot be added
/// without being checked) loads as API 1.2 and behaves as its pin says.
/// All of them are checked before the test fails, so one report names
/// every plugin a change broke.
#[test]
fn every_corpus_script_is_as_pinned() {
    let mut broken = Vec::new();
    let mut checked = 0;
    for (name, _) in CORPUS {
        let Some(stem) = name.strip_suffix(".rhai") else {
            continue;
        };
        checked += 1;
        let (id, first) = script(stem);
        assert_eq!(first.meta().api_version, entry_api(stem));
        let text = describe_steady(&id, || script(stem).1, Some(entry_api(stem)));
        if let Err(e) = check_pin(stem, &text) {
            broken.push(e);
        }
    }
    assert!(checked >= 10, "the corpus has its ten scripts: {checked}");
    assert!(broken.is_empty(), "{}", broken.join("\n\n"));
}

/// The native demo has no file: its surfaces, views, models and answers
/// are pinned as the scripts' are. The API version it declares is not
/// part of the pin (it is `API_VERSION`, which moves).
#[test]
fn the_native_demo_is_as_pinned() {
    let id = demo_plugin().meta().id;
    let text = describe_steady(&id, demo_plugin, None);
    if let Err(e) = check_pin("native-demo", &text) {
        panic!("{e}");
    }
}

// ---- describing a plugin --------------------------------------------------------

/// Bytes as printable text (`\r\n`, `\xff`).
fn esc(bytes: &[u8]) -> String {
    bytes.escape_ascii().to_string()
}

fn span(span: Span) -> String {
    format!("{}..{}", span.start, span.end)
}

fn opt(text: Option<&str>) -> String {
    text.map_or_else(|| "-".to_owned(), |t| format!("{t:?}"))
}

/// More rows, lines, pairs, columns, spans or actions than this are
/// written as their count with the first two and the last two (a model at
/// the caps has 5000 rows). No plugin pinned before `limits.rhai` has as
/// many, so their pins read as they always did.
const SHOWN: usize = 12;

/// Text longer than this many bytes is written as its length with its
/// first and last characters.
const SHOWN_BYTES: usize = 240;

/// `text` quoted; a long one as `"head"…"tail" (N bytes, M chars)`.
fn quoted(text: &str) -> String {
    if text.len() <= SHOWN_BYTES {
        return format!("{text:?}");
    }
    let chars = text.chars().count();
    let head: String = text.chars().take(16).collect();
    let tail: String = text.chars().skip(chars - 8).collect();
    format!("{head:?}…{tail:?} ({} bytes, {chars} chars)", text.len())
}

/// `items` written by `one`, one per line after `pad`; more than
/// [`SHOWN`] as their count, the first two and the last two.
fn listed<T>(out: &mut String, pad: &str, what: &str, items: &[T], one: impl Fn(&T) -> String) {
    if items.len() <= SHOWN {
        for item in items {
            let _ = writeln!(out, "{pad}{}", one(item));
        }
        return;
    }
    let _ = writeln!(
        out,
        "{pad}{} {what}, the first two and the last two:",
        items.len()
    );
    for item in items.iter().take(2).chain(&items[items.len() - 2..]) {
        let _ = writeln!(out, "{pad}{}", one(item));
    }
}

/// A styled line: each span as `Role"text"`; `(empty)` for none.
fn line(l: &StyledLine) -> String {
    if l.spans.is_empty() {
        return "(empty)".to_owned();
    }
    let one = |s: &hexe_core::plugin::view::StyledSpan| format!("{:?}{}", s.role, quoted(&s.text));
    if l.spans.len() > SHOWN {
        let n = l.spans.len();
        return format!(
            "{n} spans: {} {} … {} {}",
            one(&l.spans[0]),
            one(&l.spans[1]),
            one(&l.spans[n - 2]),
            one(&l.spans[n - 1])
        );
    }
    l.spans.iter().map(one).collect::<Vec<_>>().join(" ")
}

fn finding(out: &mut String, pad: &str, f: &PluginFinding) {
    let _ = writeln!(out, "{pad}finding {}", quoted(&f.title));
    let _ = writeln!(
        out,
        "{pad}  severity: {:?}, side: {:?}, span: {}",
        f.severity,
        f.side,
        f.span.map_or_else(|| "-".to_owned(), span)
    );
    let _ = writeln!(out, "{pad}  detail: {:?}", f.detail);
}

fn plugin_effects(out: &mut String, pad: &str, effects: &[PluginEffect]) {
    if effects.is_empty() {
        let _ = writeln!(out, "{pad}effects: none");
    }
    for effect in effects {
        match effect {
            PluginEffect::Notice(text) => {
                let _ = writeln!(out, "{pad}effect notice {text:?}");
            }
            PluginEffect::CopyToClipboard(bytes) => {
                let _ = writeln!(out, "{pad}effect clipboard \"{}\"", esc(bytes));
            }
            PluginEffect::OpenTransmuter(bytes) => {
                let _ = writeln!(out, "{pad}effect transmuter \"{}\"", esc(bytes));
            }
            PluginEffect::Finding(f) => {
                let _ = writeln!(out, "{pad}effect finding:");
                finding(out, &format!("{pad}  "), f);
            }
            other => {
                let _ = writeln!(out, "{pad}effect not known to the corpus: {other:?}");
            }
        }
    }
}

fn outcomes(out: &mut String, what: &str, got: &[HttpOutcome]) {
    if got.is_empty() {
        let _ = writeln!(out, "  {what}: nothing");
        return;
    }
    for o in got {
        let _ = writeln!(out, "  {what}:");
        for a in &o.annotations {
            let _ = writeln!(
                out,
                "    annotation {} {:?} {:?}",
                span(a.span),
                a.level,
                a.label
            );
        }
        for n in &o.notes {
            let _ = writeln!(out, "    note {n:?}");
        }
    }
}

fn view_spec(out: &mut String, plugin: &str, spec: &ViewSpec) {
    let _ = writeln!(out, "view {}", spec.id.as_str());
    let _ = writeln!(out, "  title: {:?}", spec.title);
    for (i, pane) in spec.panes.iter().enumerate() {
        let _ = writeln!(out, "  pane {i}: {:?} {:?}", pane.kind, pane.title);
    }
    let _ = writeln!(
        out,
        "  split: {:?} {:?}",
        spec.split.axis, spec.split.shares
    );
    let _ = writeln!(
        out,
        "  lens hint: {}",
        opt(spec.lens_hint.as_ref().map(|l| l.as_str()))
    );
    if spec.keys.is_empty() {
        let _ = writeln!(out, "  suggested keys: none");
    }
    for key in &spec.keys {
        let _ = writeln!(
            out,
            "  suggested key: {:?} -> {}",
            key.key,
            key.action.as_str()
        );
    }
    let _ = writeln!(
        out,
        "  config key: {}",
        opt(config_key(plugin, spec.id.as_str()).as_deref())
    );
}

fn view_model(out: &mut String, pad: &str, model: &ViewModel) {
    let _ = writeln!(out, "{pad}rev: {}", model.rev);
    let _ = writeln!(
        out,
        "{pad}status: {}",
        model.status.as_ref().map_or_else(|| "-".to_owned(), line)
    );
    for (i, pane) in model.panes.iter().enumerate() {
        let cut = pane
            .truncated()
            .map_or_else(|| "-".to_owned(), |t| format!("{t:?}"));
        let head = |kind: &str| {
            format!(
                "{pad}pane {i}: {kind}, title {}, truncated {cut}",
                opt(pane.title())
            )
        };
        match pane {
            PaneModel::List { rows, .. } => {
                let _ = writeln!(out, "{}", head("List"));
                listed(out, &format!("{pad}  "), "rows", rows, |row| {
                    format!("row: {}", line(row))
                });
            }
            PaneModel::Table { columns, rows, .. } => {
                let _ = writeln!(out, "{}", head("Table"));
                listed(out, &format!("{pad}  "), "columns", columns, |c| {
                    let align = c.align.map_or_else(|| "-".to_owned(), |a| format!("{a:?}"));
                    format!("column: {:?}, align {align}", c.header)
                });
                listed(out, &format!("{pad}  "), "rows", rows, |row| {
                    if row.len() > SHOWN {
                        let n = row.len();
                        return format!(
                            "row: {n} cells: {} | {} | … | {} | {}",
                            line(&row[0]),
                            line(&row[1]),
                            line(&row[n - 2]),
                            line(&row[n - 1])
                        );
                    }
                    let cells: Vec<String> = row.iter().map(line).collect();
                    format!("row: {}", cells.join(" | "))
                });
            }
            PaneModel::Text { lines, .. } => {
                let _ = writeln!(out, "{}", head("Text"));
                listed(out, &format!("{pad}  "), "lines", lines, |l| {
                    format!("line: {}", line(l))
                });
            }
            PaneModel::KeyValue { pairs, .. } => {
                let _ = writeln!(out, "{}", head("KeyValue"));
                listed(
                    out,
                    &format!("{pad}  "),
                    "pairs",
                    pairs,
                    |(label, value)| format!("pair: {label:?} = {}", line(value)),
                );
            }
            PaneModel::Unsupported { kind, .. } => {
                let _ = writeln!(out, "{}", head(&format!("Unsupported {kind:?}")));
            }
            // API 1.9 (ST6.3): field by field, like every boundary type.
            PaneModel::Rows(r) => {
                let _ = writeln!(out, "{}", head("Rows"));
                let pad2 = format!("{pad}  ");
                listed(out, &pad2, "columns", &r.columns, |c| {
                    let align = c.align.map_or_else(|| "-".to_owned(), |a| format!("{a:?}"));
                    format!("column: {:?}, align {align}", c.header)
                });
                listed(out, &pad2, "rows", &r.rows, |row| {
                    let cells: Vec<String> = if row.cells.len() > SHOWN {
                        vec![format!("{} cells", row.cells.len())]
                    } else {
                        row.cells.iter().map(line).collect()
                    };
                    let actions: Vec<&str> = row.actions.iter().map(|a| a.as_str()).collect();
                    format!(
                        "row {}: {} | entity {} | actions [{}]",
                        quoted(&row.key),
                        cells.join(" | "),
                        opt(row.entity.as_deref()),
                        actions.join(", ")
                    )
                });
                let _ = writeln!(
                    out,
                    "{pad2}empty: {}",
                    r.empty.as_ref().map_or_else(|| "-".to_owned(), line)
                );
                let _ = writeln!(
                    out,
                    "{pad2}rejected: keys {}, entities {}, actions {}",
                    r.rejected.keys, r.rejected.entities, r.rejected.actions
                );
            }
            other => {
                let _ = writeln!(out, "{pad}pane {i}: not known to the corpus: {other:?}");
            }
        }
    }
    if model.actions.is_empty() {
        let _ = writeln!(out, "{pad}actions: none");
    }
    listed(out, pad, "actions", &model.actions, |a| {
        let state = if a.enabled { "enabled" } else { "disabled" };
        format!(
            "action {}: {}, {state}, reason {}",
            a.id.as_str(),
            quoted(&a.label),
            opt(a.reason.as_deref())
        )
    });
    let _ = writeln!(
        out,
        "{pad}panes truncated: {}, actions truncated: {}",
        model.panes_truncated, model.actions_truncated
    );
}

fn view_response(out: &mut String, response: &ViewResponse) {
    match &response.model {
        Some(model) => {
            let _ = writeln!(out, "    answer model:");
            view_model(out, "      ", model);
        }
        None => {
            let _ = writeln!(out, "    answer model: none");
        }
    }
    if response.effects.is_empty() {
        let _ = writeln!(out, "    answer effects: none");
    }
    for effect in &response.effects {
        match effect {
            ViewEffect::SendToRecast(r) => {
                let _ = writeln!(
                    out,
                    "    answer effect recast: host {:?}, port {}, tls {}, request \"{}\"",
                    r.host,
                    r.port,
                    r.tls,
                    esc(&r.request)
                );
            }
            ViewEffect::OpenExchange(id) => {
                let _ = writeln!(out, "    answer effect open exchange: {}", id.0);
            }
            ViewEffect::EmitFinding(f) => {
                let _ = writeln!(out, "    answer effect finding:");
                finding(out, "      ", f);
            }
            ViewEffect::Notify(text) => {
                let _ = writeln!(out, "    answer effect notify: {}", quoted(text));
            }
            other => {
                let _ = writeln!(out, "    answer effect not known to the corpus: {other:?}");
            }
        }
    }
}

/// The views marked dirty since the last call, oldest first.
fn dirty(registry: &PluginRegistry) -> String {
    let views = registry.take_dirty_views();
    if views.is_empty() {
        return "none".to_owned();
    }
    views
        .iter()
        .map(|(plugin, view)| format!("{plugin}/{}", view.as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The menu fixture: `surface` over the first exchange's request, with
/// [`fixture::SELECTION`] selected or nothing.
fn menu_context(surface: MenuSurface, selected: bool) -> MenuContext {
    let request = fixture::EXCHANGES[0].1;
    let selection = selected.then(|| {
        let start = request
            .windows(fixture::SELECTION.len())
            .position(|w| w == fixture::SELECTION)
            .expect("the selection is in the first request");
        Selection {
            span: Span {
                start,
                end: start + fixture::SELECTION.len(),
            },
            bytes: fixture::SELECTION.to_vec(),
        }
    });
    MenuContext { surface, selection }
}

/// Loads `plugin` alone into a fresh host and writes down everything the
/// corpus pins: what it registered, then how it answers the fixture. The
/// flag is true when a graph run was struck for its wall time (see
/// [`ATTEMPTS`]).
fn describe(id: &str, plugin: Arc<dyn Plugin>, loaded_as: Option<ApiVersion>) -> (String, bool) {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(plugin)
        .unwrap_or_else(|e| panic!("the corpus plugin {id} no longer registers: {e}"));
    let cx = PluginContext::new(Source::Proxy);
    let mut out = String::new();
    let o = &mut out;

    // ---- what it is ----
    let listed = host.views();
    assert_eq!(listed.len(), 1, "one plugin is loaded");
    let me = &listed[0];
    let _ = writeln!(o, "plugin: {id}");
    let _ = writeln!(o, "source: {}", me.source.label());
    match loaded_as {
        Some(api) => {
            let _ = writeln!(o, "loaded as plugin API: {api}");
        }
        None => {
            let _ = writeln!(o, "loaded as plugin API: its own (not pinned)");
        }
    }
    let _ = writeln!(o, "state: {}", me.state.label());

    // ---- surfaces ----
    let _ = writeln!(o, "\n[surfaces]");
    let order: Vec<&str> = me
        .surfaces
        .iter()
        .map(|s| {
            SURFACES
                .iter()
                .find(|(kind, _)| kind == s)
                .map_or("not known to the corpus", |(_, name)| *name)
        })
        .collect();
    let _ = writeln!(o, "in registration order: {}", order.join(", "));
    for (kind, name) in SURFACES {
        let n = me.surfaces.iter().filter(|s| **s == kind).count();
        let _ = writeln!(o, "{name}: {n}");
    }
    let _ = writeln!(o, "handlers in the registry: {}", registry.handler_count());

    // ---- views ----
    let _ = writeln!(o, "\n[views]");
    let views = registry.views();
    if views.is_empty() {
        let _ = writeln!(o, "none");
    }
    for v in &views {
        assert_eq!(v.plugin_id, id);
        view_spec(o, id, &v.spec);
    }
    let refused = registry.view_refusals();
    if refused.is_empty() {
        let _ = writeln!(o, "refused views: none");
    }
    for r in &refused {
        let _ = writeln!(o, "refused view {:?}: {}", r.view, r.reason);
    }

    // ---- operations ----
    let _ = writeln!(o, "\n[operations]");
    let ops = registry.registered_operations();
    if ops.is_empty() {
        let _ = writeln!(o, "none");
    }
    assert_eq!(
        me.operations,
        ops.iter().map(|op| op.id.clone()).collect::<Vec<_>>()
    );
    for op in &ops {
        let _ = writeln!(o, "operation {} (alive: {})", op.id, op.alive);
        let def = registry
            .operations()
            .lookup(&op.id)
            .unwrap_or_else(|| panic!("{} is not in the live operation registry", op.id));
        let meta = def.meta();
        let _ = writeln!(o, "  id: {}", meta.id);
        let _ = writeln!(o, "  title: {:?}", meta.title);
        let _ = writeln!(o, "  group: {:?}", meta.group);
        let _ = writeln!(o, "  help: {:?}", meta.help);
        let _ = writeln!(o, "  description: {:?}", meta.description);
        let _ = writeln!(o, "  names: {:?}", meta.names);
        let _ = writeln!(o, "  keywords: {:?}", meta.keywords);
        let _ = writeln!(o, "  flow: {}, plugin: {}", meta.flow, meta.plugin);
        if meta.args.is_empty() {
            let _ = writeln!(o, "  arguments: none");
        }
        for arg in meta.args {
            let kind = match &arg.kind {
                ArgKind::Int { min, max, default } => {
                    format!("int {min}..={max}, default {default}")
                }
                ArgKind::Bool { default } => format!("bool, default {default}"),
                ArgKind::Text { max, default } => format!("text up to {max}, default {default:?}"),
                other => format!("{other:?}"),
            };
            let _ = writeln!(
                o,
                "  argument {}: label {:?}, help {:?}, secret {}, required {}, random {:?}, {kind}",
                arg.key, arg.label, arg.help, arg.secret, arg.required, arg.random_len
            );
        }
        let mut recipe = Recipe::new("corpus");
        recipe.operations.push(RecipeOp::new(&op.id));
        match recipe.build(&registry.operations(), Profile::Workbench) {
            Ok(built) => {
                let ran = built.run(fixture::OP_INPUT, &RunLimits::default());
                let _ = writeln!(
                    o,
                    "  run on \"{}\" with the defaults: {:?}, output \"{}\"",
                    esc(fixture::OP_INPUT),
                    ran.status,
                    esc(&ran.output)
                );
            }
            Err(e) => {
                let _ = writeln!(o, "  does not build with the defaults: {e:?}");
            }
        }
    }
    let refused = registry.operation_refusals();
    if refused.is_empty() {
        let _ = writeln!(o, "refused operations: none");
    }
    for r in &refused {
        let _ = writeln!(o, "refused operation {:?}: {}", r.op, r.reason);
    }

    // ---- matchers ----
    let _ = writeln!(o, "\n[matchers]");
    let matchers = registry.matcher_ids();
    if matchers.is_empty() {
        let _ = writeln!(o, "none");
    }
    for m in &matchers {
        let _ = writeln!(o, "matcher {m}");
    }

    // ---- graph declarations ----
    let _ = writeln!(o, "\n[graph declarations]");
    let components = registry.graph_components();
    if components.is_empty() {
        let _ = writeln!(o, "components: none");
    }
    for (name, title) in &components {
        let _ = writeln!(o, "component {name}, title {}", opt(title.as_deref()));
    }
    let declared = registry.graph_declared(id);
    // A set: sorted here.
    let relations: BTreeSet<&String> = declared.relations.iter().collect();
    if relations.is_empty() {
        let _ = writeln!(o, "relations: none");
    }
    for r in relations {
        let _ = writeln!(o, "relation {r}");
    }
    let _ = writeln!(o, "systems: {}", registry.graph_system_count());
    let _ = writeln!(
        o,
        "pivot providers: {}",
        me.surfaces
            .iter()
            .filter(|s| **s == Surface::GraphPivot)
            .count()
    );

    // ---- context menu ----
    let _ = writeln!(o, "\n[context menu]");
    for (surface, selected) in [
        (MenuSurface::Request, true),
        (MenuSurface::Request, false),
        (MenuSurface::Response, true),
        (MenuSurface::Response, false),
        (MenuSurface::ListRow, true),
        (MenuSurface::ListRow, false),
    ] {
        let menu = menu_context(surface, selected);
        let where_ = match surface {
            MenuSurface::Request => "request pane",
            MenuSurface::Response => "response pane",
            MenuSurface::ListRow => "list row",
            _ => "a surface not known to the corpus",
        };
        let _ = writeln!(
            o,
            "{where_}, {}:",
            if selected {
                format!("\"{}\" selected", esc(fixture::SELECTION))
            } else {
                "nothing selected".to_owned()
            }
        );
        let items = registry.context_menu_items(&menu);
        if items.is_empty() {
            let _ = writeln!(o, "  items: none");
        }
        for (owner, item) in &items {
            assert_eq!(owner, id);
            let _ = writeln!(o, "  item {}: {:?}", item.id, item.label);
            plugin_effects(o, "    ", &registry.invoke_menu(id, &item.id, &menu));
        }
    }

    // ---- insertion points ----
    let _ = writeln!(o, "\n[insertion points]");
    for (name, request, _) in fixture::EXCHANGES {
        let request = HttpMessage::request(request.to_vec());
        let points = registry.discover_insertion_points(&request, DiscoverOptions::default());
        if points.is_empty() {
            let _ = writeln!(o, "request `{name}`: none");
        }
        for p in &points {
            let _ = writeln!(
                o,
                "request `{name}`: {} {:?} {:?}, base \"{}\", encoding {:?}",
                span(p.span),
                p.context,
                p.name,
                esc(&p.base_value),
                p.encoding
            );
        }
    }

    // ---- traffic ----
    let _ = writeln!(o, "\n[traffic]");
    for (name, request, response) in fixture::EXCHANGES {
        let request = HttpMessage::request(request.to_vec());
        let response = HttpMessage::response(response.to_vec());
        let _ = writeln!(o, "exchange `{name}`:");
        outcomes(o, "on request", &registry.on_request(&request, &cx));
        outcomes(
            o,
            "on response",
            &registry.on_response(&request, &response, &cx),
        );
        let found = registry.passive_findings(
            &ObservedExchange {
                request: &request,
                response: Some(&response),
                source: Source::Proxy,
            },
            &cx,
        );
        if found.is_empty() {
            let _ = writeln!(o, "  passive findings: none");
        }
        for f in &found {
            finding(o, "  ", f);
        }
        let _ = writeln!(o, "  views marked dirty: {}", dirty(&registry));
    }

    // ---- each view after the traffic, then the event script ----
    for v in &views {
        let view: &ViewId = &v.spec.id;
        let _ = writeln!(o, "\n[view {} after the traffic]", view.as_str());
        let model = registry
            .view_model(id, view)
            .unwrap_or_else(|e| panic!("{id}/{}: {e}", view.as_str()));
        view_model(o, "", &model);

        let _ = writeln!(o, "\n[view {} events]", view.as_str());
        let mut events = vec![
            ("opened".to_owned(), ViewEvent::Opened),
            (
                "select pane 0 row 0".to_owned(),
                ViewEvent::Select { pane: 0, row: 0 },
            ),
            (
                "activate pane 0 row 0".to_owned(),
                ViewEvent::Activate { pane: 0, row: 0 },
            ),
            (
                "select pane 0 row 1".to_owned(),
                ViewEvent::Select { pane: 0, row: 1 },
            ),
            (
                "activate pane 0 row 1".to_owned(),
                ViewEvent::Activate { pane: 0, row: 1 },
            ),
            // Past the rows and the panes: what the plugin makes of an
            // index it never offered (it must not change with a new clamp).
            (
                "select pane 0 row 1000".to_owned(),
                ViewEvent::Select { pane: 0, row: 1000 },
            ),
            (
                "activate pane 9 row 0".to_owned(),
                ViewEvent::Activate { pane: 9, row: 0 },
            ),
            (
                "input pane 0 \"corpus\"".to_owned(),
                ViewEvent::Input {
                    pane: 0,
                    text: "corpus".to_owned(),
                },
            ),
            (
                "invoke an action it never offered".to_owned(),
                ViewEvent::Invoke {
                    action: ActionId("not_offered".to_owned()),
                },
            ),
            ("closed".to_owned(), ViewEvent::Closed),
            ("opened again".to_owned(), ViewEvent::Opened),
            (
                "select pane 0 row 0 again".to_owned(),
                ViewEvent::Select { pane: 0, row: 0 },
            ),
        ];
        // API 1.9: a `rows` pane is told about rows by key. Its first keyed
        // row is selected, activated and has each of its actions run; a
        // key no row has is asked about too.
        for (pane, p) in model.panes.iter().enumerate() {
            let PaneModel::Rows(r) = p else {
                continue;
            };
            let Some(row) = r.rows.iter().find(|row| row.is_keyed()) else {
                continue;
            };
            let key = row.key.clone();
            events.push((
                format!("row_select pane {pane} {key:?}"),
                ViewEvent::RowSelect {
                    pane,
                    key: key.clone(),
                },
            ));
            events.push((
                format!("row_activate pane {pane} {key:?}"),
                ViewEvent::RowActivate {
                    pane,
                    key: key.clone(),
                },
            ));
            for action in &row.actions {
                events.push((
                    format!("row_invoke pane {pane} {key:?} {}", action.as_str()),
                    ViewEvent::RowInvoke {
                        pane,
                        key: key.clone(),
                        action: action.clone(),
                    },
                ));
            }
            events.push((
                format!("row_activate pane {pane} a key no row has"),
                ViewEvent::RowActivate {
                    pane,
                    key: "no-such-row".to_owned(),
                },
            ));
        }
        // Every action the model declared after the traffic, in its order.
        for action in &model.actions {
            events.push((
                format!("invoke {}", action.id.as_str()),
                ViewEvent::Invoke {
                    action: ActionId(action.id.as_str().to_owned()),
                },
            ));
        }
        for (name, event) in events {
            let _ = writeln!(o, "event {name}:");
            match registry.view_event(id, view, event) {
                Ok(response) => view_response(o, &response),
                Err(e) => {
                    let _ = writeln!(o, "    refused: {e}");
                }
            }
            let _ = writeln!(o, "    views marked dirty: {}", dirty(&registry));
            match registry.view_model(id, view) {
                Ok(after) => {
                    let _ = writeln!(o, "    the view then:");
                    view_model(o, "      ", &after);
                }
                Err(e) => {
                    let _ = writeln!(o, "    the view then: refused: {e}");
                }
            }
        }
    }

    // ---- the graph fixture ----
    let _ = writeln!(o, "\n[graph run]");
    graph_run(o, id, &registry);

    // ---- how it ends ----
    let _ = writeln!(o, "\n[end]");
    host.poll_faults();
    let _ = writeln!(
        o,
        "state: {}",
        host.state(id).map_or("not loaded", |s| s.label())
    );
    let faults = registry.take_faults();
    if faults.is_empty() {
        let _ = writeln!(o, "faults: none");
    }
    for f in &faults {
        let _ = writeln!(o, "fault: {f:?}");
    }
    let struck_for_time = registry
        .graph_stats(id)
        .last_strike
        .is_some_and(|why| why.contains("(over budget)"));
    (out, struck_for_time)
}

/// Runs the plugin's graph systems over the graph fixture as the world
/// task would (first resync, then one batch per finding), then writes what
/// the plugin left on the host and the pivots it offers there.
fn graph_run(o: &mut String, id: &str, registry: &PluginRegistry) {
    let driver = GraphDriver::new(registry.clone());
    let world = Arc::new(SharedWorld::new());
    let host_key = || HostKey::parse(fixture::GRAPH_HOST).expect("the fixture host");
    let mut c = Commands::new();
    let h = c.host(host_key());
    c.port(
        h,
        Proto::Tcp,
        NonZeroU16::new(fixture::GRAPH_PORT).expect("the fixture port"),
    );
    world.apply(c);

    let apply = |subs: Vec<hexe_core::plugin::Submission>| -> usize {
        let n = subs.len();
        for sub in subs {
            let plan = sub.plan(registry.clone());
            let commands = world.read(|w, _| plan(w));
            world.apply(commands);
        }
        n
    };
    let _ = writeln!(o, "systems to resync: {}", driver.sync_slots().len());
    let _ = writeln!(
        o,
        "first resync: {} batches applied",
        apply(driver.step(&world))
    );
    for n in fixture::GRAPH_FINDINGS {
        let mut c = Commands::new();
        let h = c.host(host_key());
        let f = c.upsert(EntityKey::Finding(FindingId::from_bytes([*n; 16])));
        c.relate(f, RelKind::FoundOn, h);
        let log = world.apply(c);
        let offered = driver.offer(&log, world.resets(), None, false).len();
        let applied = apply(driver.step(&world));
        let _ = writeln!(
            o,
            "finding {n} found on the host: offered to {offered} systems, {applied} batches \
             applied"
        );
    }
    let stats = registry.graph_stats(id);
    let _ = writeln!(
        o,
        "stats: runs {}, strikes {}, refused {}, missing {}, applied {}, resyncs {}",
        stats.runs, stats.strikes, stats.refused, stats.missing, stats.applied, stats.resyncs
    );

    let key: DurableKey = fixture::GRAPH_HOST_KEY.parse().expect("the fixture key");
    let host = world
        .read(|w, _| w.lookup_durable(&key))
        .expect("the fixture host exists");
    let values: Vec<(String, String)> = world.read(|w, _| {
        w.component_names(host)
            .iter()
            .filter(|name| name.as_str().starts_with("plugin."))
            .map(|name| {
                let value = w
                    .get_dyn(host, name.as_str())
                    .map_or_else(|| "-".to_owned(), ToString::to_string);
                (name.as_str().to_owned(), value)
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    });
    if values.is_empty() {
        let _ = writeln!(o, "plugin components on {}: none", fixture::GRAPH_HOST_KEY);
    }
    for (name, value) in &values {
        let _ = writeln!(o, "on {}: {name} = {value}", fixture::GRAPH_HOST_KEY);
    }
    let pivots = world.read(|w, _| registry.graph_pivots(w, host));
    if pivots.is_empty() {
        let _ = writeln!(o, "pivots on {}: none", fixture::GRAPH_HOST_KEY);
    }
    for p in &pivots {
        let _ = writeln!(
            o,
            "pivot {:?} {:?}, disabled {}",
            p.group,
            p.label,
            opt(p.disabled.as_deref())
        );
        match &p.action {
            PivotAction::Plugin {
                plugin,
                item,
                entity_key,
            } => {
                let _ = writeln!(o, "  plugin {plugin}, item {item:?}, on {entity_key}");
                plugin_effects(
                    o,
                    "  ",
                    &registry.invoke_graph_pivot(plugin, item, entity_key),
                );
            }
            other => {
                let _ = writeln!(o, "  not a plugin pivot: {other:?}");
            }
        }
    }
}
