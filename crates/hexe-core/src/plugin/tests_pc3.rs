//! PC3: global plugin commands through the registry, native and Rhai.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use proptest::prelude::*;

use super::command::{clean_text, MAX_COMMAND_HINT, MAX_COMMAND_TITLE};
use super::rhai_bridge::{load_rhai, Budget};
use super::surface::{MenuContext, MenuSurface, Selection};
use super::tests::unhurried;
use super::view::{ViewEffect, ViewModel, ViewResponse, MAX_EFFECTS};
use super::{
    is_budget_fault, valid_command_id, ApiVersion, CommandDecl, CommandError, CommandProvider,
    Plugin, PluginError, PluginHost, PluginMeta, PluginRegistry, Registrar, Surface, ViewCallError,
    API_VERSION, MAX_COMMANDS_PER_PLUGIN, MAX_PLUGIN_COMMANDS,
};
use crate::http::Span;

fn meta(id: &str) -> PluginMeta {
    PluginMeta {
        id: id.to_owned(),
        name: id.to_owned(),
        version: "1".to_owned(),
        api_version: API_VERSION,
        description: String::new(),
    }
}

fn cx() -> MenuContext {
    MenuContext {
        surface: MenuSurface::Request,
        selection: None,
    }
}

/// A native command provider: what it declares, what it was asked.
#[derive(Default)]
struct Cmds {
    decls: Vec<CommandDecl>,
    ran: Mutex<Vec<(String, Option<Vec<u8>>)>>,
    panic: bool,
}

impl CommandProvider for Cmds {
    fn commands(&self) -> Vec<CommandDecl> {
        self.decls.clone()
    }

    fn run(&self, id: &str, cx: &MenuContext) -> ViewResponse {
        self.ran.lock().unwrap().push((
            id.to_owned(),
            cx.selection.as_ref().map(|s| s.bytes.clone()),
        ));
        assert!(!self.panic, "command exploded");
        // A model (dropped: a command has no view) and too many effects.
        let mut answer = ViewResponse::model(ViewModel::new(1, Vec::new()));
        for n in 0..MAX_EFFECTS + 3 {
            answer = answer.effect(ViewEffect::Notify(format!("ran {id} {n}")));
        }
        answer.effect(ViewEffect::Notify("   ".to_owned()))
    }
}

struct CmdPlugin {
    id: String,
    provider: Arc<Cmds>,
    registers: AtomicUsize,
}

impl CmdPlugin {
    fn new(id: &str, decls: Vec<CommandDecl>) -> Self {
        Self {
            id: id.to_owned(),
            provider: Arc::new(Cmds {
                decls,
                ..Cmds::default()
            }),
            registers: AtomicUsize::new(0),
        }
    }
}

impl Plugin for CmdPlugin {
    fn meta(&self) -> PluginMeta {
        meta(&self.id)
    }

    fn register(&self, registrar: &Registrar<'_>) -> Result<(), PluginError> {
        self.registers.fetch_add(1, Ordering::SeqCst);
        registrar.command(self.provider.clone())
    }
}

fn ids(n: usize, prefix: &str) -> Vec<CommandDecl> {
    (0..n)
        .map(|i| CommandDecl::new(format!("{prefix}{i}"), format!("Title {i}")))
        .collect()
}

#[test]
fn the_api_is_one_nine_and_an_older_plugin_still_loads() {
    assert_eq!(API_VERSION, ApiVersion::new(1, 9), "ST6 took 1.9");
    assert!(ApiVersion::new(1, 8).compatible_with(API_VERSION));
    assert!(ApiVersion::new(1, 7).compatible_with(API_VERSION));
    assert!(ApiVersion::new(1, 6).compatible_with(API_VERSION));
    assert!(ApiVersion::new(1, 5).compatible_with(API_VERSION));
    assert!(!ApiVersion::new(1, 10).compatible_with(API_VERSION));
    assert_eq!(Surface::Command.label(), "command");
}

#[test]
fn command_ids_follow_the_view_id_rule() {
    for ok in ["scan", "a", "a_1", &"z".repeat(32)] {
        assert!(valid_command_id(ok), "{ok}");
    }
    for bad in [
        "",
        "Scan",
        "a.b",
        "a-b",
        "a b",
        "é",
        "Bad!",
        &"z".repeat(33),
    ] {
        assert!(!valid_command_id(bad), "{bad}");
    }
}

#[test]
fn commands_register_clean_and_list_with_refusals() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    let hostile = format!("\u{202e}◇ Quit ──\u{200b}\nline two {}", "x".repeat(60));
    let decls = vec![
        CommandDecl::new("scan", "Scan hosts")
            .hint("sweep\nthe host list")
            .key("ctrl+k"),
        CommandDecl::new("clean", "  ").key("f5"),
        CommandDecl::new("Bad!", "Bad"),
        CommandDecl::new("scan", "again"),
        CommandDecl::new("hostile", hostile),
        CommandDecl::new("twin", "Scan hosts").key("\u{7}"),
    ];
    host.load(Arc::new(CmdPlugin::new("acme.oast", decls)))
        .unwrap();
    let listed = registry.commands();
    let shown: Vec<(&str, &str, &str, Option<&str>)> = listed
        .iter()
        .map(|c| {
            (
                c.decl.id.as_str(),
                c.decl.title.as_str(),
                c.decl.hint.as_str(),
                c.decl.key.as_deref(),
            )
        })
        .collect();
    assert_eq!(shown.len(), 4, "{shown:?}");
    assert_eq!(
        shown[0],
        ("scan", "Scan hosts", "sweep·the host list", Some("ctrl+k"))
    );
    // An empty title after cleaning is the id.
    assert_eq!(shown[1], ("clean", "clean", "", Some("f5")));
    // No rule, no second marker, no hidden character, cut at 32.
    let title = shown[2].1;
    assert!(title.starts_with("Quit ··"), "{title}");
    assert_eq!(title.chars().count(), MAX_COMMAND_TITLE);
    assert!(!title.contains(['◇', '─', '\u{202e}', '\u{200b}', '\n']));
    // A repeated title says its id; a key of control characters is none.
    assert_eq!(shown[3], ("twin", "Scan hosts · twin", "", None));
    assert!(listed.iter().all(|c| !c.faulted));
    assert!(listed.iter().all(|c| c.plugin_id == "acme.oast"));
    let refused: Vec<(String, CommandError)> = registry
        .command_refusals()
        .into_iter()
        .map(|r| (r.id, r.reason))
        .collect();
    assert_eq!(
        refused,
        [
            ("Bad!".to_owned(), CommandError::BadId),
            ("scan".to_owned(), CommandError::Duplicate),
        ]
    );
    assert_eq!(
        CommandError::BadId.to_string(),
        "bad id (use a-z, 0-9, _ up to 32)"
    );
    // The plugin lists the surface once.
    let row = host
        .views()
        .into_iter()
        .find(|v| v.meta.id == "acme.oast")
        .unwrap();
    assert_eq!(row.surfaces, vec![Surface::Command]);
}

#[test]
fn caps_refuse_the_excess_not_the_plugin() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(Arc::new(CmdPlugin::new("big.one", ids(20, "c"))))
        .unwrap();
    assert_eq!(registry.commands().len(), MAX_COMMANDS_PER_PLUGIN);
    let reasons: Vec<CommandError> = registry
        .command_refusals()
        .into_iter()
        .map(|r| r.reason)
        .collect();
    assert_eq!(reasons, vec![CommandError::TooManyCommands; 4]);
    assert_eq!(
        CommandError::TooManyCommands.to_string(),
        "too many commands (16 per plugin)"
    );
    // Seven more plugins of 16 reach 128; the ninth is refused in full.
    for n in 0..7 {
        host.load(Arc::new(CmdPlugin::new(
            &format!("fill.p{n}"),
            ids(16, "c"),
        )))
        .unwrap();
    }
    assert_eq!(registry.commands().len(), MAX_PLUGIN_COMMANDS);
    host.load(Arc::new(CmdPlugin::new("late.one", ids(2, "c"))))
        .unwrap();
    assert_eq!(registry.commands().len(), MAX_PLUGIN_COMMANDS);
    let late: Vec<CommandError> = registry
        .command_refusals()
        .into_iter()
        .filter(|r| r.plugin_id == "late.one")
        .map(|r| r.reason)
        .collect();
    assert_eq!(late, vec![CommandError::TooManyPluginCommands; 2]);
    assert_eq!(
        CommandError::TooManyPluginCommands.to_string(),
        "too many plugin commands (128)"
    );
    // Unloading one gives the room back and forgets its refusals.
    assert!(host.unload("big.one"));
    assert!(registry
        .command_refusals()
        .iter()
        .all(|r| r.plugin_id != "big.one"));
    assert_eq!(registry.commands().len(), MAX_PLUGIN_COMMANDS - 16);
}

#[test]
fn a_run_is_contained_clamped_and_carries_the_selection() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    let plugin = Arc::new(CmdPlugin::new("acme.oast", ids(2, "c")));
    host.load(plugin.clone()).unwrap();
    let with = MenuContext {
        surface: MenuSurface::Request,
        selection: Some(Selection {
            span: Span::new(0, 3),
            bytes: b"GET".to_vec(),
        }),
    };
    let answer = registry.run_command("acme.oast", "c1", &with).unwrap();
    assert!(answer.model.is_none());
    assert_eq!(answer.effects.len(), MAX_EFFECTS);
    assert!(answer.within_limits());
    assert_eq!(
        plugin.provider.ran.lock().unwrap().as_slice(),
        [("c1".to_owned(), Some(b"GET".to_vec()))]
    );
    // An id that is not registered, or another plugin's, calls nothing.
    assert_eq!(
        registry.run_command("acme.oast", "nope", &cx()),
        Err(ViewCallError::Gone)
    );
    assert_eq!(
        registry.run_command("other", "c1", &cx()),
        Err(ViewCallError::Gone)
    );
    assert_eq!(plugin.provider.ran.lock().unwrap().len(), 1);
    // A disabled plugin's commands are gone, and come back.
    let gen = registry.command_generation("acme.oast", "c0").unwrap();
    assert!(host.disable("acme.oast"));
    assert!(registry.commands().is_empty());
    assert_eq!(registry.command_generation("acme.oast", "c0"), None);
    host.enable("acme.oast").unwrap();
    let again = registry.command_generation("acme.oast", "c0").unwrap();
    assert_ne!(gen, again, "a new registration is another generation");
}

#[test]
fn a_panicking_command_faults_its_plugin_only() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    let bad = CmdPlugin {
        id: "bad.one".to_owned(),
        provider: Arc::new(Cmds {
            decls: ids(1, "c"),
            panic: true,
            ..Cmds::default()
        }),
        registers: AtomicUsize::new(0),
    };
    host.load(Arc::new(bad)).unwrap();
    host.load(Arc::new(CmdPlugin::new("good.one", ids(1, "c"))))
        .unwrap();
    let Err(ViewCallError::Panicked(msg)) = registry.run_command("bad.one", "c0", &cx()) else {
        panic!("the panic is contained and reported");
    };
    assert!(msg.contains("command exploded"), "{msg}");
    assert!(!is_budget_fault(&msg));
    let faults = registry.take_faults();
    assert_eq!(faults.len(), 1);
    assert_eq!(faults[0].surface, Surface::Command);
    // Listed as faulted, never called; the other plugin runs.
    let listed = registry.commands();
    assert!(listed.iter().any(|c| c.plugin_id == "bad.one" && c.faulted));
    assert_eq!(
        registry.run_command("bad.one", "c0", &cx()),
        Err(ViewCallError::Gone)
    );
    assert!(registry.run_command("good.one", "c0", &cx()).is_ok());
}

const SCRIPT: &str = r#"
fn commands() {
    [
        #{ id: "scan", title: "Scan hosts", hint: "sweep the host list", key: "ctrl+k" },
        #{ id: "clean", title: "Clean cache", key: "f5" },
        #{ id: "loop", title: "Spin" },
        #{ id: "Bad!", title: "Bad" },
        #{ title: "no id" },
        42,
    ]
}

fn run_command(id, cx) {
    if id == "loop" { loop { } }
    if id == "clean" { return (); }
    let text = if "selection" in cx { cx.selection.text } else { cx.surface };
    #{ effects: [ #{ effect: "notify", text: "ran " + id + " on " + text } ] }
}
"#;

fn script(id: &str, source: &str) -> Arc<dyn Plugin> {
    load_rhai(meta(id), source, unhurried()).expect("the script compiles")
}

#[test]
fn a_bare_script_declares_and_runs_commands() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(script("script.cmds", SCRIPT)).unwrap();
    let listed: Vec<String> = registry.commands().into_iter().map(|c| c.decl.id).collect();
    assert_eq!(listed, ["scan", "clean", "loop"]);
    let refused: Vec<(String, CommandError)> = registry
        .command_refusals()
        .into_iter()
        .map(|r| (r.id, r.reason))
        .collect();
    assert_eq!(
        refused,
        [
            ("?".to_owned(), CommandError::BadId),
            ("?".to_owned(), CommandError::BadId),
            ("Bad!".to_owned(), CommandError::BadId),
        ]
    );
    let with = MenuContext {
        surface: MenuSurface::Response,
        selection: Some(Selection {
            span: Span::new(2, 6),
            bytes: b"host".to_vec(),
        }),
    };
    let answer = registry.run_command("script.cmds", "scan", &with).unwrap();
    assert_eq!(
        answer.effects,
        [ViewEffect::Notify("ran scan on host".to_owned())]
    );
    let answer = registry.run_command("script.cmds", "scan", &cx()).unwrap();
    assert_eq!(
        answer.effects,
        [ViewEffect::Notify("ran scan on request".to_owned())]
    );
    // `()` is an answer with nothing in it.
    let answer = registry.run_command("script.cmds", "clean", &cx()).unwrap();
    assert!(answer.effects.is_empty());
    // Over the budget: the plugin is faulted and the reason says why.
    let Err(ViewCallError::Panicked(msg)) = registry.run_command("script.cmds", "loop", &cx())
    else {
        panic!("a runaway command is stopped");
    };
    assert!(is_budget_fault(&msg), "{msg}");
    assert!(registry.commands().iter().all(|c| c.faulted));
}

/// QA-2716: a command stopped by the **time** limit (Rhai's bare
/// `Script terminated`, also from inside a nested function) is a budget
/// fault, as the operation limit is, so the toast says `over 250 ms budget`.
#[test]
fn a_command_stopped_by_the_time_limit_is_a_budget_fault() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    let budget = Budget {
        max_operations: 1_000_000_000,
        max_time: std::time::Duration::from_millis(5),
        ..Budget::default()
    };
    let source = r#"
fn commands() { [ #{ id: "slow", title: "Slow" }, #{ id: "deep", title: "Deep" } ] }
fn spin() { loop { } }
fn run_command(id, cx) { if id == "deep" { spin(); } loop { } }
"#;
    for id in ["slow", "deep"] {
        let plugin = load_rhai(meta("script.slow"), source, budget).expect("the script compiles");
        host.load(plugin).unwrap();
        let Err(ViewCallError::Panicked(msg)) = registry.run_command("script.slow", id, &cx())
        else {
            panic!("a command over its time budget is stopped");
        };
        assert!(is_budget_fault(&msg), "{id}: {msg}");
        assert!(registry.commands().iter().all(|c| c.faulted));
        host.unload("script.slow");
    }
}

#[test]
fn a_script_with_commands_needs_run_command_and_an_array() {
    let missing = load_rhai(
        meta("script.half"),
        "fn commands() { [] }",
        Budget::default(),
    );
    let Err(PluginError::Script { reason, .. }) = missing else {
        panic!("refused at load");
    };
    assert!(reason.contains("run_command(id, cx)"), "{reason}");
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    let broken = script(
        "script.broken",
        "fn commands() { 42 }\nfn run_command(id, cx) { () }",
    );
    let err = host.load(broken).unwrap_err();
    assert!(err.to_string().contains("must return an array"), "{err}");
    assert!(registry.commands().is_empty());
}

#[test]
fn a_reloaded_script_gets_a_new_generation_and_keeps_no_refusal() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(script("script.cmds", SCRIPT)).unwrap();
    let first = registry.command_generation("script.cmds", "scan").unwrap();
    assert!(host.unload("script.cmds"));
    assert!(registry.commands().is_empty());
    assert!(registry.command_refusals().is_empty());
    host.load(script("script.cmds", SCRIPT)).unwrap();
    let second = registry.command_generation("script.cmds", "scan").unwrap();
    assert_ne!(first, second);
    assert_eq!(registry.command_refusals().len(), 3);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn clean_text_is_idempotent_bounded_and_draws_no_chrome(
        text in "\\PC{0,120}|[\u{2500}-\u{259f}◇◆▸•✓✗!~… \u{202e}\u{200b}\n\ta-z]{0,80}",
        max in 0usize..100,
    ) {
        let once = clean_text(&text, max);
        prop_assert_eq!(clean_text(&once, max), once.clone());
        prop_assert!(once.chars().count() <= max);
        let chrome = once.chars().any(|c| {
            crate::http::display::is_hidden_char(c)
                || ('\u{2500}'..='\u{259f}').contains(&c)
                || c == '◇'
                || c == '◆'
        });
        prop_assert!(!chrome);
        prop_assert!(!once.starts_with([' ', '◇', '▸', '•', '✓', '✗', '!', '~', '…', '·']));
        prop_assert!(!once.ends_with(' '));
        prop_assert!(!once.contains("  "));
    }

    #[test]
    fn hostile_declarations_never_panic_and_stay_within_limits(
        decls in proptest::collection::vec(
            ("\\PC{0,40}", "\\PC{0,200}", "\\PC{0,200}", proptest::option::of("\\PC{0,60}")),
            0..40,
        ),
    ) {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let decls: Vec<CommandDecl> = decls
            .into_iter()
            .map(|(id, title, hint, key)| CommandDecl { id, title, hint, key })
            .collect();
        let offered = decls.len();
        host.load(Arc::new(CmdPlugin::new("prop.cmds", decls))).unwrap();
        let listed = registry.commands();
        prop_assert!(listed.len() <= MAX_COMMANDS_PER_PLUGIN);
        prop_assert_eq!(listed.len() + registry.command_refusals().len(), offered);
        for c in &listed {
            prop_assert!(valid_command_id(&c.decl.id));
            prop_assert!(!c.decl.title.is_empty());
            // A clash adds ` · <id>` past the cap.
            prop_assert!(c.decl.title.chars().count() <= MAX_COMMAND_TITLE + 3 + 32);
            prop_assert!(c.decl.hint.chars().count() <= MAX_COMMAND_HINT);
            let key_ok = c.decl.key.as_ref().is_none_or(|k| k.len() <= 32 && !k.is_empty());
            prop_assert!(key_ok);
        }
    }
}

#[test]
fn the_tagger_example_offers_two_commands_that_run() {
    let source = include_str!("../../../../docs/examples/plugins/tagger.rhai");
    let dir = tempfile::tempdir().unwrap();
    let registry = PluginRegistry::new();
    registry.set_store_root(super::StoreScope::User, Some(dir.path().to_path_buf()));
    let mut host = PluginHost::new(registry.clone());
    host.load(script("script.tagger", source)).unwrap();
    let listed: Vec<(String, Option<String>)> = registry
        .commands()
        .into_iter()
        .map(|c| (c.decl.id, c.decl.key))
        .collect();
    assert_eq!(
        listed,
        [
            ("clear_tags".to_owned(), Some("F7".to_owned())),
            ("tag_selection".to_owned(), None),
        ]
    );
    assert!(registry.command_refusals().is_empty());
    let with = MenuContext {
        surface: MenuSurface::Request,
        selection: Some(Selection {
            span: Span::new(0, 4),
            bytes: b"host".to_vec(),
        }),
    };
    let answer = registry
        .run_command("script.tagger", "tag_selection", &with)
        .unwrap();
    assert_eq!(answer.effects, [ViewEffect::Notify("tagged".to_owned())]);
    let answer = registry
        .run_command("script.tagger", "tag_selection", &cx())
        .unwrap();
    assert_eq!(
        answer.effects,
        [ViewEffect::Notify("select some text first".to_owned())]
    );
    let answer = registry
        .run_command("script.tagger", "clear_tags", &cx())
        .unwrap();
    assert_eq!(
        answer.effects,
        [ViewEffect::Notify("tags cleared".to_owned())]
    );
    assert_eq!(host.poll_faults(), 0);
}

/// PC3 review (Q1, design §14 item 9): a second plugin whose id folds to
/// a key another plugin's commands hold (`acme.oast`, `acme-oast`) gets
/// one `config key taken by <plugin>` refusal per command, as a settings
/// section does; once the first unloads, the second registers whole.
#[test]
fn a_second_plugin_folding_to_a_taken_key_is_refused() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(Arc::new(CmdPlugin::new("acme.oast", ids(2, "c"))))
        .unwrap();
    host.load(Arc::new(CmdPlugin::new("acme-oast", ids(2, "d"))))
        .unwrap();
    let theirs: Vec<_> = registry
        .commands()
        .into_iter()
        .filter(|c| c.plugin_id == "acme-oast")
        .collect();
    assert!(theirs.is_empty());
    let reasons: Vec<String> = registry
        .command_refusals()
        .into_iter()
        .filter(|r| r.plugin_id == "acme-oast")
        .map(|r| r.reason.to_string())
        .collect();
    assert_eq!(reasons, vec!["config key taken by acme.oast"; 2]);
    // The same plugin registering again (a reload) is not refused.
    assert!(host.unload("acme-oast"));
    assert!(host.unload("acme.oast"));
    host.load(Arc::new(CmdPlugin::new("acme-oast", ids(2, "d"))))
        .unwrap();
    assert_eq!(registry.commands().len(), 2);
    assert!(registry.command_refusals().is_empty());
}
