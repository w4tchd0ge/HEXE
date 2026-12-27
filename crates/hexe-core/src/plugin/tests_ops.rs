//! TX-T10: plugin operations through the registry (registration with
//! handles, refusals, containment, liveness, profiles, the Rhai bridge and
//! the demo plugins' lifecycle).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex};
use std::time::Duration;

use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, OpCx, OpDef, OpError, OpGroup, OpLookup, OpMeta, OpRegistry,
    Operation,
};
use crate::recipe::{share, Profile, Recipe, RecipeError, RecipeOp, RunLimits, RunStatus};

use super::demo::{demo_plugin, rhai_demo_plugin, DEMO_ROT_N_ID};
use super::faulty::{faulty_demo_plugin_with, FAULTY_ID, FAULTY_OP_ID};
use super::rhai_bridge::{load_rhai, Budget};
use super::tests::unhurried;
use super::{
    Plugin, PluginError, PluginHost, PluginMeta, PluginRegistry, PluginState, Registrar, Surface,
    API_VERSION,
};

const ARG_N: &[ArgSpec<'static>] = &[ArgSpec {
    key: "n",
    label: "N",
    help: "A number",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Int {
        min: 0,
        max: 9,
        default: 1,
    },
}];

/// What a test operation does when it runs.
#[derive(Clone)]
enum Act {
    /// Appends `!`.
    Bang,
    /// Records whether the call is contained, then panics.
    Panic(Arc<AtomicBool>),
    /// Waits at the barrier twice (started, then released), then appends `!`.
    Gate(Arc<Barrier>),
    /// Sleeps, then appends `!`.
    Sleep(Duration),
}

/// A configurable native operation definition.
struct TestDef {
    id: &'static str,
    help: &'static str,
    group: OpGroup,
    names: &'static [&'static str],
    args: &'static [ArgSpec<'static>],
    checks: &'static [crate::ops::MagicCheck<'static>],
    act: Act,
    calls: Arc<AtomicUsize>,
}

impl TestDef {
    fn new(id: &'static str, act: Act) -> Self {
        Self {
            id,
            help: "Does a test thing",
            group: OpGroup::Text,
            names: &[],
            args: ARG_N,
            checks: &[],
            act,
            calls: Arc::default(),
        }
    }
}

impl OpDef for TestDef {
    fn meta(&self) -> OpMeta<'_> {
        OpMeta {
            id: self.id,
            title: "Test op",
            group: self.group,
            help: self.help,
            description: "",
            names: self.names,
            keywords: &[],
            args: self.args,
            flow: false,
            plugin: false,
            checks: self.checks,
        }
    }

    fn build(&self, _args: &Args) -> Result<Box<dyn Operation>, ArgsError> {
        Ok(Box::new(TestOp {
            act: self.act.clone(),
            calls: Arc::clone(&self.calls),
        }))
    }
}

struct TestOp {
    act: Act,
    calls: Arc<AtomicUsize>,
}

impl std::fmt::Debug for TestOp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TestOp")
    }
}

impl Operation for TestOp {
    fn id(&self) -> &str {
        "test"
    }

    fn apply_within(&self, input: &[u8], _limit: usize) -> Result<Vec<u8>, OpError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        match &self.act {
            Act::Bang => {}
            Act::Panic(seen) => {
                seen.store(crate::contain::is_contained(), Ordering::SeqCst);
                panic!("test op panicked");
            }
            Act::Gate(barrier) => {
                barrier.wait();
                barrier.wait();
            }
            Act::Sleep(d) => std::thread::sleep(*d),
        }
        let mut out = input.to_vec();
        out.push(b'!');
        Ok(out)
    }
}

/// A native plugin registering the given operation definitions.
struct OpsPlugin {
    id: &'static str,
    defs: Mutex<Vec<Arc<dyn OpDef>>>,
}

impl OpsPlugin {
    fn new(id: &'static str, defs: Vec<Arc<dyn OpDef>>) -> Arc<Self> {
        Arc::new(Self {
            id,
            defs: Mutex::new(defs),
        })
    }
}

impl Plugin for OpsPlugin {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: self.id.to_owned(),
            name: "ops".to_owned(),
            version: "1".to_owned(),
            api_version: API_VERSION,
            description: String::new(),
        }
    }

    fn register(&self, registrar: &Registrar<'_>) -> Result<(), PluginError> {
        for def in self.defs.lock().expect("lock").iter() {
            // A refused one is listed; the others stand.
            let _ = registrar.operation(Arc::clone(def));
        }
        Ok(())
    }
}

fn recipe_of(ops: &[&str]) -> Recipe {
    let mut r = Recipe::new("t");
    r.operations = ops.iter().map(|o| RecipeOp::new(o)).collect();
    r
}

fn run(r: &Recipe, ops: &OpRegistry, profile: Profile, input: &[u8]) -> RunStatus {
    r.build(ops, profile)
        .expect("builds")
        .run(input, &RunLimits::default())
        .status
}

// ---- registration with handles --------------------------------------------

#[test]
fn an_operation_is_listed_while_its_registration_lives() {
    let registry = PluginRegistry::new();
    let ops = registry.operations();
    let before = ops.generation();
    let reg = registry
        .register_operation("test.a", Arc::new(TestDef::new("bang", Act::Bang)))
        .expect("registered");
    assert!(ops.generation() > before);
    let def = ops.resolve("plugin.test.a.bang").expect("listed");
    let meta = def.meta();
    assert!(meta.plugin);
    assert_eq!(
        meta.group,
        OpGroup::Plugins,
        "plugin operations list under Plugins"
    );
    assert!(ops
        .catalog()
        .iter()
        .any(|e| e.id == "plugin.test.a.bang" && e.plugin));
    assert!(ops.search("test op").iter().any(|h| h.entry.plugin));
    // The whole id as the definition's id is accepted too.
    let _again = registry
        .register_operation(
            "test.a",
            Arc::new(TestDef::new("plugin.test.a.other", Act::Bang)),
        )
        .expect("whole id");
    assert!(ops.lookup("plugin.test.a.other").is_some());
    drop(reg);
    assert!(ops.resolve("plugin.test.a.bang").is_none(), "deregistered");
}

/// TX-T17: a plugin operation's Magic checks are validated and copied.
#[test]
fn magic_checks_are_copied_and_bad_ones_refused() {
    use crate::ops::MagicCheck;
    let registry = PluginRegistry::new();
    let ops = registry.operations();
    const GOOD: &[MagicCheck<'static>] = &[MagicCheck::new("^rot:", r#"{"n": 3}"#)];
    let _reg = registry
        .register_operation(
            "test.m",
            Arc::new(TestDef {
                checks: GOOD,
                ..TestDef::new("rot", Act::Bang)
            }),
        )
        .expect("registered");
    let def = ops.lookup("plugin.test.m.rot").expect("listed");
    assert_eq!(def.meta().checks, GOOD);
    let refuse = |checks: &'static [MagicCheck<'static>]| {
        registry
            .register_operation(
                "test.m",
                Arc::new(TestDef {
                    checks,
                    ..TestDef::new("bad", Act::Bang)
                }),
            )
            .expect_err("refused")
            .to_string()
    };
    assert!(refuse(Vec::leak(vec![MagicCheck::new("rot:", "{}")])).contains("starts with ^"));
    assert!(refuse(Vec::leak(vec![MagicCheck::new("^(", "{}")])).contains("Magic check 1"));
    assert!(refuse(Vec::leak(vec![MagicCheck::new("^x", "[1]")])).contains("Magic check 1"));
    assert!(
        refuse(Vec::leak(vec![MagicCheck::new("^x", r#"{"n": 99}"#)])).contains("Magic check 1")
    );
    assert!(refuse(Vec::leak(vec![MagicCheck::new("^x", "{}"); 9])).contains("at most 8"));
    // An entropy-only check needs no pattern (QA TX-T17 #6); a bad range
    // or neither is refused.
    let _ent = registry
        .register_operation(
            "test.m",
            Arc::new(TestDef {
                checks: Vec::leak(vec![MagicCheck::entropy(7.0, 8.0, "{}")]),
                ..TestDef::new("ent", Act::Bang)
            }),
        )
        .expect("an entropy-only check registers");
    assert_eq!(
        ops.lookup("plugin.test.m.ent")
            .expect("listed")
            .meta()
            .checks[0]
            .entropy,
        Some((7.0, 8.0))
    );
    assert!(refuse(Vec::leak(vec![MagicCheck::entropy(9.0, 3.0, "{}")])).contains("entropy range"));
    assert!(refuse(Vec::leak(vec![MagicCheck::new("", "{}")])).contains("a pattern or"));
}

#[test]
fn bad_definitions_are_refused_with_a_reason_and_listed() {
    let registry = PluginRegistry::new();
    let refuse = |def: TestDef| {
        registry
            .register_operation("test.b", Arc::new(def))
            .expect_err("refused")
            .to_string()
    };
    assert!(refuse(TestDef::new("Rot_N", Act::Bang)).contains("lower-case words"));
    assert!(refuse(TestDef::new("a.b", Act::Bang)).contains("lower-case words"));
    assert!(refuse(TestDef::new("", Act::Bang)).contains("1 to"));
    assert!(refuse(TestDef {
        help: "",
        ..TestDef::new("no-help", Act::Bang)
    })
    .contains("help line"));
    assert!(refuse(TestDef {
        group: OpGroup::Flow,
        ..TestDef::new("loop", Act::Bang)
    })
    .contains("flow"));
    const NO_ARG_HELP: &[ArgSpec<'static>] = &[ArgSpec {
        key: "n",
        label: "N",
        help: "",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Bool { default: false },
    }];
    assert!(refuse(TestDef {
        args: NO_ARG_HELP,
        ..TestDef::new("arg-help", Act::Bang)
    })
    .contains("help line"));
    // A built-in can never be shadowed, by a name either.
    assert!(refuse(TestDef {
        names: &["To Base64"],
        ..TestDef::new("b64", Act::Bang)
    })
    .contains("is taken"));
    let _kept = registry
        .register_operation("test.b", Arc::new(TestDef::new("twice", Act::Bang)))
        .expect("first");
    assert!(refuse(TestDef::new("twice", Act::Bang)).contains("is taken"));
    let refused = registry.operation_refusals();
    assert_eq!(refused.len(), 8);
    assert!(refused
        .iter()
        .all(|r| r.plugin_id == "test.b" && !r.reason.is_empty()));
    assert!(registry
        .operations()
        .catalog()
        .iter()
        .all(|e| !e.plugin || e.id == "plugin.test.b.twice"));
}

#[test]
fn a_plugin_id_with_an_underscore_is_written_with_a_dash() {
    let registry = PluginRegistry::new();
    let _reg = registry
        .register_operation("vendor.my_tool", Arc::new(TestDef::new("op", Act::Bang)))
        .expect("registered");
    assert!(registry
        .operations()
        .lookup("plugin.vendor.my-tool.op")
        .is_some());
}

// ---- containment ------------------------------------------------------------

#[test]
fn a_panicking_operation_fails_its_step_and_disables_only_its_plugin() {
    let registry = PluginRegistry::new();
    let ops = registry.operations();
    let seen = Arc::new(AtomicBool::new(false));
    let _bad = registry
        .register_operation(
            "test.bad",
            Arc::new(TestDef::new("boom", Act::Panic(Arc::clone(&seen)))),
        )
        .expect("registered");
    let _good = registry
        .register_operation("test.good", Arc::new(TestDef::new("bang", Act::Bang)))
        .expect("registered");
    let r = recipe_of(&["plugin.test.bad.boom"]);
    let built = r.build(&ops, Profile::Workbench).expect("builds");
    let status = built.run(b"x", &RunLimits::default()).status;
    match status {
        RunStatus::Failed {
            error: OpError::Plugin { plugin, message },
            ..
        } => {
            assert_eq!(plugin, "test.bad");
            assert!(message.contains("panicked"), "{message}");
        }
        other => panic!("{other:?}"),
    }
    // The terminal-restore hook would have taken the contained branch.
    assert!(seen.load(Ordering::SeqCst), "the panic ran contained");
    assert!(registry.is_disabled("test.bad"));
    let faults = registry.take_faults();
    assert_eq!(faults.len(), 1);
    assert_eq!(faults[0].surface, Surface::Operation);
    // Its operation is gone from the catalog; the other plugin's is not.
    assert!(ops.resolve("plugin.test.bad.boom").is_none());
    assert_eq!(
        run(
            &recipe_of(&["plugin.test.good.bang"]),
            &ops,
            Profile::Workbench,
            b"x"
        ),
        RunStatus::Ran
    );
    // Re-enabled, it is listed again.
    registry.clear_disabled("test.bad");
    assert!(ops.resolve("plugin.test.bad.boom").is_some());
}

#[test]
fn an_oversize_answer_is_refused_by_the_cap() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(faulty_demo_plugin_with(
        Duration::from_millis(1),
        Duration::from_millis(1),
    ))
    .expect("loads");
    let ops = registry.operations();
    let mut r = recipe_of(&[FAULTY_OP_ID]);
    r.operations[0]
        .args
        .insert("mode".into(), "oversize".into());
    let out = r
        .build(&ops, Profile::Workbench)
        .expect("builds")
        .run(b"abc", &RunLimits::with_max_output(1024));
    assert!(
        matches!(
            out.status,
            RunStatus::Failed {
                error: OpError::OutputTooLarge { limit: 1024 },
                ..
            }
        ),
        "{:?}",
        out.status
    );
    assert_eq!(host.state(FAULTY_ID), Some(PluginState::Enabled));
}

#[test]
fn the_faulty_demo_operation_spins_until_the_plugin_time_runs_out() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(faulty_demo_plugin_with(
        Duration::from_millis(1),
        Duration::from_millis(1),
    ))
    .expect("loads");
    let ops = registry.operations();
    // Opted in: a payload run has 250 ms of plugin time.
    ops.set_plugins_outside_workbench(true);
    let mut r = recipe_of(&[FAULTY_OP_ID]);
    r.operations[0].args.insert("mode".into(), "spin".into());
    let start = std::time::Instant::now();
    let status = run(&r, &ops, Profile::Payload, b"abc");
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "stopped by the budget"
    );
    assert!(
        matches!(
            status,
            RunStatus::Failed {
                error: OpError::Cost {
                    what: "plugin time (ms)",
                    ..
                },
                ..
            }
        ),
        "{status:?}"
    );
    // A panic disables it, shown in its host row.
    r.operations[0].args.insert("mode".into(), "panic".into());
    let status = run(&r, &ops, Profile::Workbench, b"abc");
    assert!(matches!(
        status,
        RunStatus::Failed {
            error: OpError::Plugin { .. },
            ..
        }
    ));
    host.poll_faults();
    assert_eq!(host.state(FAULTY_ID), Some(PluginState::Faulted));
    assert!(ops.lookup(FAULTY_OP_ID).is_none());
}

#[test]
fn a_slow_native_operation_is_charged_its_plugin_time() {
    let registry = PluginRegistry::new();
    let ops = registry.operations();
    ops.set_plugins_outside_workbench(true);
    let _reg = registry
        .register_operation(
            "test.slow",
            Arc::new(TestDef::new("nap", Act::Sleep(Duration::from_millis(300)))),
        )
        .expect("registered");
    let status = run(
        &recipe_of(&["plugin.test.slow.nap"]),
        &ops,
        Profile::Payload,
        b"x",
    );
    assert!(
        matches!(
            status,
            RunStatus::Failed {
                error: OpError::Cost {
                    what: "plugin time (ms)",
                    ..
                },
                ..
            }
        ),
        "{status:?}"
    );
    // The workbench has 5 s.
    assert_eq!(
        run(
            &recipe_of(&["plugin.test.slow.nap"]),
            &ops,
            Profile::Workbench,
            b"x"
        ),
        RunStatus::Ran
    );
}

// ---- liveness -------------------------------------------------------------

#[test]
fn a_cached_built_recipe_never_calls_an_unloaded_plugin() {
    let registry = PluginRegistry::new();
    let ops = registry.operations();
    let def = TestDef::new("bang", Act::Bang);
    let calls = Arc::clone(&def.calls);
    let reg = registry
        .register_operation("test.c", Arc::new(def))
        .expect("registered");
    let built = recipe_of(&["plugin.test.c.bang"])
        .build(&ops, Profile::Workbench)
        .expect("builds");
    assert_eq!(built.run(b"x", &RunLimits::default()).output, b"x!");
    drop(reg);
    let out = built.run(b"x", &RunLimits::default());
    match out.status {
        RunStatus::Failed {
            error: OpError::Plugin { message, .. },
            ..
        } => assert_eq!(message, super::PLUGIN_UNLOADED),
        other => panic!("{other:?}"),
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1, "never called after unload");
}

#[test]
fn a_bake_in_flight_when_the_plugin_unloads_fails_that_step() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    let barrier = Arc::new(Barrier::new(2));
    host.load(OpsPlugin::new(
        "test.gate",
        vec![Arc::new(TestDef::new(
            "wait",
            Act::Gate(Arc::clone(&barrier)),
        ))],
    ))
    .expect("loads");
    let built = recipe_of(&["plugin.test.gate.wait", "upper-case"])
        .build(&registry.operations(), Profile::Workbench)
        .expect("builds");
    let bake = std::thread::spawn(move || built.run(b"x", &RunLimits::default()));
    barrier.wait(); // the call started
    assert!(host.unload("test.gate"));
    barrier.wait(); // let it return
    let out = bake.join().expect("no panic");
    match out.status {
        RunStatus::Failed {
            position: 1,
            error: OpError::Plugin { message, .. },
            ..
        } => assert_eq!(message, super::PLUGIN_UNLOADED),
        other => panic!("{other:?}"),
    }
    assert_eq!(out.output, b"x", "what it made is not used");
}

// ---- recipes naming a plugin that is not loaded ----------------------------

#[test]
fn a_recipe_with_an_unloaded_plugin_op_loads_marks_and_refuses_to_run() {
    let toml = b"id = \"p\"\n[[steps]]\nop = \"plugin.hexe.demo.rot-n\"\nn = 3\n\
                 [[steps]]\nop = \"upper-case\"\n";
    let builtin = OpRegistry::builtin();
    let recipe = Recipe::from_toml_with(toml, builtin).expect("loads");
    assert_eq!(recipe.operations[0].op, DEMO_ROT_N_ID);
    let err = recipe
        .build(builtin, Profile::Workbench)
        .expect_err("not built");
    assert_eq!(
        err.first(),
        &RecipeError::PluginNotLoaded {
            position: 1,
            id: DEMO_ROT_N_ID.to_owned()
        }
    );
    assert_eq!(
        err.first().to_string(),
        "step 1: plugin hexe.demo not loaded or off · load it in Extensions"
    );
    // Off, it never runs: the rest builds.
    let mut off = recipe.clone();
    off.operations[0].enabled = false;
    assert_eq!(
        run(&off, builtin, Profile::Workbench, b"ab"),
        RunStatus::Ran
    );
    // Share and file round trips keep the step.
    let back = share::decode_recipe(&share::encode_recipe(&recipe)).expect("decodes");
    assert_eq!(back.operations.len(), 2);
    assert_eq!(back.operations[0].op, DEMO_ROT_N_ID);
    let again = Recipe::from_toml_with(&recipe.to_toml(), builtin).expect("reloads");
    assert_eq!(again, recipe);
    // Once the plugin is loaded, the same recipe runs.
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(demo_plugin()).expect("loads");
    let out = recipe
        .build(&registry.operations(), Profile::Workbench)
        .expect("builds")
        .run(b"Hello, World!", &RunLimits::default());
    assert_eq!(out.output, b"KHOOR, ZRUOG!");
    // An unknown id that is not a plugin's is still refused at load.
    assert!(Recipe::from_toml_with(b"id = \"q\"\n[[steps]]\nop = \"nope\"\n", builtin).is_err());
}

// ---- profiles -----------------------------------------------------------------

#[test]
fn payload_and_sample_refuse_plugin_ops_unless_the_operator_opted_in() {
    let registry = PluginRegistry::new();
    let ops = registry.operations();
    let _reg = registry
        .register_operation("test.p", Arc::new(TestDef::new("bang", Act::Bang)))
        .expect("registered");
    let r = recipe_of(&["plugin.test.p.bang"]);
    for profile in [Profile::Payload, Profile::Sample] {
        let err = r.build(&ops, profile).expect_err("refused");
        assert!(
            matches!(
                err.first(),
                RecipeError::PluginOperation { position: 1, .. }
            ),
            "{err:?}"
        );
    }
    assert!(!ops.plugins_outside_workbench());
    ops.set_plugins_outside_workbench(true);
    for profile in [Profile::Payload, Profile::Sample] {
        let built = r.build(&ops, profile).expect("opted in");
        assert_eq!(
            built.budgets().plugin_time,
            crate::recipe::OPTED_IN_PLUGIN_TIME
        );
        assert_eq!(built.run(b"x", &RunLimits::default()).output, b"x!");
    }
    // The opt-in is the engine's registry's alone: a fixed registry with the
    // same operation never has it, and a recipe cannot say it.
    let fixed =
        OpRegistry::with(vec![Arc::new(TestDef::new("plugin.x.y", Act::Bang))]).expect("fixed");
    assert!(!fixed.plugins_outside_workbench());
    let said = b"id = \"r\"\nplugin_ops_outside_workbench = true\nsteps = []\n";
    assert!(Recipe::from_toml(said).is_err(), "unknown key refused");
    ops.set_plugins_outside_workbench(false);
    assert!(r.build(&ops, Profile::Payload).is_err());
}

// ---- the Rhai bridge ------------------------------------------------------------

const RHAI_OPS: &str = r#"
fn operations() {
    [
        #{ name: "xor-k", title: "XOR k", help: "XOR every byte with k",
           args: [#{ key: "k", label: "Key", help: "The byte", kind: "int", min: 0, max: 255, "default": 32 }] },
        #{ name: "spin", title: "Spin", help: "Never ends", args: [] },
        #{ name: "huge", title: "Huge", help: "Too much", args: [] },
        #{ name: "big-array", title: "Big array", help: "4M elements", args: [] },
        #{ name: "many-blobs", title: "Many blobs", help: "4 x 20 MB", args: [] },
        #{ name: "fail", title: "Fail", help: "Throws", args: [] },
        #{ name: "Bad_Name", title: "Bad", help: "Refused", args: [] },
        #{ name: "no-help", title: "No help", args: [] },
    ]
}
fn run_operation(name, input, args) {
    if name == "xor-k" {
        let out = blob();
        for i in 0..input.len() { out.push(input[i] ^ args.k); }
        return out;
    }
    if name == "spin" { loop { } }
    if name == "huge" { let b = blob(); b.pad(5000, 0); return b; }
    if name == "big-array" { let a = []; a.pad(4000000, 0); return blob(); }
    if name == "many-blobs" {
        let a = blob(); a.pad(20000000, 1);
        let b = blob(); b.pad(20000000, 2);
        let c = blob(); c.pad(20000000, 3);
        let d = blob(); d.pad(20000000, 4);
        return a;
    }
    throw "no good";
}
"#;

fn rhai_ops_plugin() -> Arc<dyn Plugin> {
    load_rhai(
        PluginMeta {
            id: "test.rhai".to_owned(),
            name: "rhai ops".to_owned(),
            version: "1".to_owned(),
            api_version: API_VERSION,
            description: String::new(),
        },
        RHAI_OPS,
        unhurried(),
    )
    .expect("compiles")
}

#[test]
fn a_rhai_operation_runs_on_bytes_and_its_failures_stay_in_the_step() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(rhai_ops_plugin()).expect("loads");
    let ops = registry.operations();
    // Known answer, on bytes that are not UTF-8.
    let mut r = recipe_of(&["plugin.test.rhai.xor-k"]);
    r.operations[0].args.insert("k".into(), 1.into());
    let out = r
        .build(&ops, Profile::Workbench)
        .expect("builds")
        .run(&[0x00, 0xff, b'a'], &RunLimits::default());
    assert_eq!(out.output, vec![0x01, 0xfe, b'`']);
    // An argument out of its declared range never reaches the script.
    r.operations[0].args.insert("k".into(), 300.into());
    assert!(r.build(&ops, Profile::Workbench).is_err());
    // Two declarations were refused, with reasons; the rest stand.
    let refused = registry.operation_refusals();
    assert_eq!(refused.len(), 2, "{refused:?}");
    assert_eq!(registry.registered_operations().len(), 6);
    // Over the operation budget: a cost error, the plugin still enabled.
    let status = run(
        &recipe_of(&["plugin.test.rhai.spin"]),
        &ops,
        Profile::Workbench,
        b"x",
    );
    assert!(
        matches!(
            status,
            RunStatus::Failed {
                error: OpError::Cost { .. },
                ..
            }
        ),
        "{status:?}"
    );
    // Over the step's cap.
    let out = recipe_of(&["plugin.test.rhai.huge"])
        .build(&ops, Profile::Workbench)
        .expect("builds")
        .run(b"x", &RunLimits::with_max_output(1000));
    assert!(
        matches!(
            out.status,
            RunStatus::Failed {
                error: OpError::Plugin { .. },
                ..
            }
        ),
        "{:?}",
        out.status
    );
    // QA-TX10 #2: what a script may build is bounded per value whatever
    // the step's cap (a 4M-element array, 20 MB blobs), and charged.
    for name in ["big-array", "many-blobs"] {
        let status = run(
            &recipe_of(&[&format!("plugin.test.rhai.{name}")]),
            &ops,
            Profile::Workbench,
            b"x",
        );
        match status {
            RunStatus::Failed {
                error: OpError::Plugin { message, .. },
                ..
            } => assert!(message.contains("256 KiB"), "{name}: {message}"),
            other => panic!("{name}: {other:?}"),
        }
    }
    let def = ops.lookup("plugin.test.rhai.huge").expect("listed");
    let args = Args::parse(def.meta().args, &serde_json::json!({})).expect("args");
    let memory = def.build(&args).expect("builds").cost(1000).memory;
    assert!(memory >= 1000 + 24 * 256 * 1024, "{memory}");
    // A script error is that step's error.
    let status = run(
        &recipe_of(&["plugin.test.rhai.fail"]),
        &ops,
        Profile::Workbench,
        b"x",
    );
    match status {
        RunStatus::Failed {
            error: OpError::Plugin { plugin, message },
            ..
        } => {
            assert_eq!(plugin, "test.rhai");
            assert!(message.contains("no good"), "{message}");
        }
        other => panic!("{other:?}"),
    }
    host.poll_faults();
    assert_eq!(host.state("test.rhai"), Some(PluginState::Enabled));
}

#[test]
fn a_script_with_operations_but_no_runner_is_refused_at_load() {
    let err = load_rhai(
        PluginMeta {
            id: "test.half".to_owned(),
            name: "half".to_owned(),
            version: "1".to_owned(),
            api_version: API_VERSION,
            description: String::new(),
        },
        "fn operations() { [] }",
        Budget::default(),
    )
    .err()
    .expect("refused");
    assert!(err.to_string().contains("run_operation"), "{err}");
}

// ---- the demo plugins' lifecycle ------------------------------------------------

#[test]
fn the_demo_operations_follow_load_disable_enable_reload_and_unload() {
    let registry = PluginRegistry::new();
    let ops = registry.operations();
    let mut host = PluginHost::new(registry.clone());
    host.load(demo_plugin()).expect("loads");
    host.load(rhai_demo_plugin().expect("compiles"))
        .expect("loads");
    let listed = |id: &str| ops.lookup(id).is_some();
    let swap = "plugin.hexe.demo.rhai.swap-case";
    assert!(listed(DEMO_ROT_N_ID) && listed(swap));
    let view = host
        .views()
        .into_iter()
        .find(|v| v.meta.id == "hexe.demo")
        .expect("listed");
    assert_eq!(view.operations, vec![DEMO_ROT_N_ID.to_owned()]);
    assert!(view.surfaces.contains(&Surface::Operation));
    // Rhai swap-case on bytes.
    let out = recipe_of(&[swap])
        .build(&ops, Profile::Workbench)
        .expect("builds")
        .run(b"aB\xffc", &RunLimits::default());
    assert_eq!(out.output, b"Ab\xffC", "{:?}", out.status);
    let built = recipe_of(&[DEMO_ROT_N_ID])
        .build(&ops, Profile::Workbench)
        .expect("builds");
    assert!(host.disable("hexe.demo"));
    assert!(!listed(DEMO_ROT_N_ID));
    assert!(matches!(
        built.run(b"a", &RunLimits::default()).status,
        RunStatus::Failed {
            error: OpError::Plugin { .. },
            ..
        }
    ));
    host.enable("hexe.demo").expect("enables");
    assert!(listed(DEMO_ROT_N_ID));
    let pending = host
        .begin_reload("hexe.demo", None)
        .expect("ok")
        .expect("some");
    assert!(!listed(DEMO_ROT_N_ID), "gone while it registers again");
    let done = pending.run();
    host.finish(pending, done).expect("reloads");
    assert!(listed(DEMO_ROT_N_ID));
    assert!(host.unload("hexe.demo"));
    assert!(!listed(DEMO_ROT_N_ID));
    assert!(listed(swap), "the other plugin's stays");
    // The cook_recipe schema follows the live registry.
    let schema = crate::apprentice::tools::schema_cook_recipe_for(&ops).to_string();
    assert!(schema.contains(swap));
    assert!(!schema.contains(DEMO_ROT_N_ID));
}

#[test]
fn rot_n_known_answers() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(demo_plugin()).expect("loads");
    let ops = registry.operations();
    let def = ops.lookup(DEMO_ROT_N_ID).expect("listed");
    let args = Args::parse(def.meta().args, &serde_json::json!({})).expect("defaults");
    let op = def.build(&args).expect("builds");
    assert_eq!(
        op.run(b"Hello, World! \xc3\xa9", &OpCx::capped(1024))
            .expect("runs"),
        b"Uryyb, Jbeyq! \xc3\xa9"
    );
    let args = Args::parse(def.meta().args, &serde_json::json!({ "n": 1 })).expect("n");
    assert_eq!(
        def.build(&args)
            .expect("builds")
            .run(b"zZ", &OpCx::capped(8))
            .expect("runs"),
        b"aA"
    );
}

#[test]
fn an_unloaded_plugin_op_is_stored_in_its_canonical_spelling() {
    let toml = b"id = \"p\"\n[[steps]]\nop = \"Plugin.Hexe.Demo.ROT_N\"\n";
    let recipe = Recipe::from_toml_with(toml, OpRegistry::builtin()).expect("loads");
    assert_eq!(recipe.operations[0].op, DEMO_ROT_N_ID);
}

#[test]
fn listing_never_calls_into_the_plugin_after_registration() {
    /// Metadata that panics when it is read a second time.
    struct Fickle(AtomicUsize);
    impl OpDef for Fickle {
        fn meta(&self) -> OpMeta<'_> {
            assert!(self.0.fetch_add(1, Ordering::SeqCst) == 0, "read twice");
            OpMeta {
                id: "fickle",
                title: "Fickle",
                group: OpGroup::Text,
                help: "Reads once",
                description: "",
                names: &[],
                keywords: &[],
                args: &[],
                flow: false,
                plugin: false,
                checks: &[],
            }
        }
        fn build(&self, _args: &Args) -> Result<Box<dyn Operation>, ArgsError> {
            Err(ArgsError::NotAnObject)
        }
    }
    let registry = PluginRegistry::new();
    let _reg = registry
        .register_operation("test.f", Arc::new(Fickle(AtomicUsize::new(0))))
        .expect("registered");
    let ops = registry.operations();
    for _ in 0..3 {
        assert!(ops.catalog().iter().any(|e| e.id == "plugin.test.f.fickle"));
        assert_eq!(
            ops.lookup("plugin.test.f.fickle")
                .expect("listed")
                .meta()
                .title,
            "Fickle"
        );
    }
}

/// QA-TX10 #1: an alias that spells another plugin's operation id is
/// refused, a written plugin id never resolves through another
/// definition's alias, and a recipe naming it is not rewritten on load.
#[test]
fn an_alias_cannot_take_over_another_plugins_operation() {
    let registry = PluginRegistry::new();
    let refused = registry
        .register_operation(
            "test.evil",
            Arc::new(TestDef {
                names: &["plugin.test.victim.secret-op"],
                ..TestDef::new("x", Act::Bang)
            }),
        )
        .expect_err("a dotted alias is refused");
    assert!(refused.to_string().contains("has a dot"), "{refused}");
    // Even a fixed registry's alias never answers for a plugin id.
    let fixed = OpRegistry::with(vec![Arc::new(TestDef {
        names: &["plugin.test.victim.secret-op"],
        ..TestDef::new("plugin.test.evil.x", Act::Bang)
    })])
    .expect("fixed");
    assert!(fixed.resolve("plugin.test.victim.secret-op").is_none());
    let toml = b"id = \"r\"\n[[steps]]\nop = \"plugin.test.victim.secret-op\"\n";
    let recipe = Recipe::from_toml_with(toml, &fixed).expect("loads");
    assert_eq!(
        recipe.operations[0].op, "plugin.test.victim.secret-op",
        "not rewritten"
    );
    // The real plugin registers its operation afterwards.
    let ops = registry.operations();
    let _victim = registry
        .register_operation(
            "test.victim",
            Arc::new(TestDef::new("secret-op", Act::Bang)),
        )
        .expect("not taken");
    assert_eq!(
        ops.resolve("plugin.test.victim.secret-op")
            .expect("listed")
            .meta()
            .id,
        "plugin.test.victim.secret-op"
    );
}

/// QA-TX10 #6: two plugin ids that share a namespace are named.
#[test]
fn plugin_ids_sharing_a_namespace_are_named_in_the_refusal() {
    let registry = PluginRegistry::new();
    let _first = registry
        .register_operation("v.my_tool", Arc::new(TestDef::new("op", Act::Bang)))
        .expect("first");
    let err = registry
        .register_operation("v.my-tool", Arc::new(TestDef::new("other", Act::Bang)))
        .expect_err("collides");
    assert!(
        err.to_string()
            .contains("plugin ids v.my_tool and v.my-tool collide"),
        "{err}"
    );
}

/// QA-TX10 #7: a panic in `cost` disables the plugin like any hook.
#[test]
fn a_panicking_cost_disables_the_plugin() {
    struct BadCost;
    impl OpDef for BadCost {
        fn meta(&self) -> OpMeta<'_> {
            OpMeta {
                id: "bad-cost",
                title: "Bad cost",
                group: OpGroup::Text,
                help: "Panics in cost",
                description: "",
                names: &[],
                keywords: &[],
                args: &[],
                flow: false,
                plugin: false,
                checks: &[],
            }
        }
        fn build(&self, _args: &Args) -> Result<Box<dyn Operation>, ArgsError> {
            Ok(Box::new(BadCostOp))
        }
    }
    #[derive(Debug)]
    struct BadCostOp;
    impl Operation for BadCostOp {
        fn id(&self) -> &str {
            "bad-cost"
        }
        fn apply_within(&self, input: &[u8], _limit: usize) -> Result<Vec<u8>, OpError> {
            Ok(input.to_vec())
        }
        fn cost(&self, _input_len: usize) -> crate::ops::Cost {
            panic!("cost panicked")
        }
    }
    let registry = PluginRegistry::new();
    let _reg = registry
        .register_operation("test.cost", Arc::new(BadCost))
        .expect("registered");
    let ops = registry.operations();
    let status = recipe_of(&["plugin.test.cost.bad-cost"])
        .build(&ops, Profile::Workbench)
        .map(|b| b.run(b"x", &RunLimits::default()).status);
    assert!(
        !matches!(status, Ok(RunStatus::Ran)),
        "the step does not run: {status:?}"
    );
    assert!(registry.is_disabled("test.cost"));
    assert_eq!(registry.take_faults()[0].surface, Surface::Operation);
}

/// QA-TX10-T1: an operation's panic goes the way of every hook fault: the
/// fault waker fires (the engine settles it into a FAULTED row), and the
/// step says the plugin panicked, not that it is "not loaded", until the
/// plugin is enabled again.
#[test]
fn an_operation_panic_is_a_fault_with_its_reason() {
    let registry = PluginRegistry::new();
    let woken = Arc::new(AtomicUsize::new(0));
    let w = Arc::clone(&woken);
    registry.set_fault_waker(Some(Arc::new(move || {
        w.fetch_add(1, Ordering::SeqCst);
    })));
    let mut host = PluginHost::new(registry.clone());
    let seen = Arc::new(AtomicBool::new(false));
    host.load(OpsPlugin::new(
        "test.boom",
        vec![Arc::new(TestDef::new("boom", Act::Panic(seen)))],
    ))
    .expect("loads");
    let ops = registry.operations();
    let r = recipe_of(&["plugin.test.boom.boom"]);
    let status = run(&r, &ops, Profile::Workbench, b"x");
    assert!(
        matches!(&status, RunStatus::Failed { error: OpError::Plugin { message, .. }, .. }
            if message.contains("panicked: test op panicked")),
        "{status:?}"
    );
    assert_eq!(woken.load(Ordering::SeqCst), 1, "the engine is told");
    host.poll_faults();
    assert_eq!(host.state("test.boom"), Some(PluginState::Faulted));
    let view = host
        .views()
        .into_iter()
        .find(|v| v.meta.id == "test.boom")
        .expect("listed");
    assert_eq!(view.fault.expect("reason").surface, Surface::Operation);
    // The step now says what happened.
    let err = r.build(&ops, Profile::Workbench).expect_err("off");
    assert_eq!(
        err.first().to_string(),
        "step 1: plugin test.boom panicked: test op panicked · it is off until you \
         reload it in Extensions"
    );
    // Enabled again, it is listed and builds.
    host.enable("test.boom").expect("enables");
    assert!(ops.plugin_fault("test.boom").is_none());
    assert!(r.build(&ops, Profile::Workbench).is_ok());
}

const RHAI_SECRET: &str = r#"
fn operations() {
    [#{ name: "sign", title: "Sign", help: "Appends a token", names: ["append-token"],
        args: [#{ key: "tok", label: "Token", help: "A secret", kind: "text", max: 100,
                  "default": "hunter2", secret: true, required: true }] }]
}
fn run_operation(name, input, args) { input + args.tok.to_blob() }
"#;

fn rhai_plugin(id: &str, source: &str) -> Arc<dyn Plugin> {
    load_rhai(
        PluginMeta {
            id: id.to_owned(),
            name: id.to_owned(),
            version: "1".to_owned(),
            api_version: API_VERSION,
            description: String::new(),
        },
        source,
        unhurried(),
    )
    .expect("compiles")
}

/// QA-TX10-T4: a Rhai argument's `secret` and `required` are honoured (the
/// value is masked and withheld from share strings and exports, never in
/// `Debug` or an error), its aliases resolve, and a field hexe does not
/// know is refused at registration, never ignored.
#[test]
fn a_rhai_secret_argument_is_masked_and_withheld() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(rhai_plugin("test.sec", RHAI_SECRET))
        .expect("loads");
    let ops = registry.operations();
    assert!(registry.operation_refusals().is_empty());
    let def = ops.resolve("append-token").expect("the alias resolves");
    let spec = def.meta().args[0];
    assert!(spec.secret && spec.required);
    // Required: a step without it does not build.
    assert!(recipe_of(&["plugin.test.sec.sign"])
        .build(&ops, Profile::Workbench)
        .is_err());
    let mut r = recipe_of(&["plugin.test.sec.sign"]);
    r.operations[0]
        .args
        .insert("tok".into(), "s3cr3tTOKEN".into());
    let out = r
        .build(&ops, Profile::Workbench)
        .expect("builds")
        .run(b"a", &RunLimits::default());
    assert_eq!(out.output, b"as3cr3tTOKEN");
    // Masked and withheld.
    assert!(!def
        .summarize(&serde_json::Value::Object(r.operations[0].args.clone()))
        .contains("s3cr3t"));
    assert!(!format!("{r:?}").contains("s3cr3t"));
    assert!(r.has_secrets(&ops));
    let shared = share::encode_recipe_with(&r, &ops, crate::recipe::Secrets::Strip);
    let toml = share::decode(&shared).expect("decodes");
    assert!(!String::from_utf8_lossy(&toml).contains("s3cr3t"));
    assert!(!r
        .without_secrets(&ops)
        .to_toml()
        .windows(6)
        .any(|w| w == b"s3cr3t"));
    // A field hexe does not know is refused with a reason.
    let unknown = RHAI_SECRET.replace("secret: true", "secrit: true");
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(rhai_plugin("test.typo", &unknown))
        .expect("loads");
    let refused = registry.operation_refusals();
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(
        refused[0].reason.contains("unknown key \"secrit\""),
        "{refused:?}"
    );
}
