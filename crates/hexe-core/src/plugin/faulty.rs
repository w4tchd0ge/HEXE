//! Misbehaving demo plugins (TV5), for looking at what hexe does when a
//! plugin fails: the error pane, the waiting state and the `LOADING` row.
//!
//! They are **never loaded by default**. The engine adds them to the
//! built-in samples only when the user asks for them (the environment
//! variable `HEXE_DEMO_PLUGINS=faulty`, read when plugins are loaded;
//! `docs/PLUGIN_VIEWS.md` "Testing the failure states"). Each misbehaves
//! only when the user runs one of its actions, each wait is bounded, and
//! none touches a file, the network or a target.
//!
//! - [`faulty_demo_plugin`] (`hexe.demo.faulty`): a view with three
//!   actions: one panics (the error pane), one answers after
//!   [`STALL`] (the waiting state), one after [`STALL_LONG`] (the hint
//!   the strip adds once a plugin has been silent for 30 s).
//! - [`slow_start_demo_plugin`] (`hexe.demo.slow_start`): its `register`
//!   takes [`SLOW_START`], so its row reads `LOADING` meanwhile and the
//!   rest of hexe keeps working.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::view::{
    ActionDecl, PaneDecl, PaneKind, PaneModel, StyleRole, StyledLine, ViewEvent, ViewId, ViewModel,
    ViewProvider, ViewResponse, ViewSpec,
};
use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, Choice, OpCx, OpDef, OpError, OpGroup, OpMeta, Operation,
};

use super::{Plugin, PluginError, PluginMeta, Registrar, API_VERSION};

/// The id of the plugin [`faulty_demo_plugin`] makes.
pub const FAULTY_ID: &str = "hexe.demo.faulty";
/// The id of the plugin [`slow_start_demo_plugin`] makes.
pub const SLOW_START_ID: &str = "hexe.demo.slow_start";
/// The id of the one view each of them has.
pub const FAULTY_VIEW_ID: &str = "states";
/// The action that panics.
pub const ACTION_PANIC: &str = "fail";
/// The action that answers after [`STALL`].
pub const ACTION_STALL: &str = "stall";
/// The action that answers after [`STALL_LONG`].
pub const ACTION_STALL_LONG: &str = "stall_long";
/// The name of [`faulty_demo_plugin`]: it says how it got here, so nobody
/// takes it for a plugin of their own.
pub const FAULTY_NAME: &str = "Demo faults (HEXE_DEMO_PLUGINS)";
/// The name of [`slow_start_demo_plugin`].
pub const SLOW_START_NAME: &str = "Demo slow start (HEXE_DEMO_PLUGINS)";
/// The tab title of the faulty demo's view: a test aid, said in the tab.
pub const FAULTY_TITLE: &str = "Fault states · test aid";
/// The tab title of the slow-start demo's view.
pub const SLOW_START_TITLE: &str = "Slow start · test aid";
/// The first line of the faulty demo's view, in the `warn` role.
pub const TEST_AID_LINE: &str = "Test aid · panics and stalls on purpose";
/// The first line of the slow-start demo's view, in the `warn` role.
pub const SLOW_START_AID_LINE: &str = "Test aid · slow to register on purpose";
/// How long `Answer in 6 s` takes: past the 2 s after which a view shows
/// as waiting.
pub const STALL: Duration = Duration::from_secs(6);
/// How long `Answer in 40 s` takes: past the 30 s after which the strip
/// names the way to Extensions.
pub const STALL_LONG: Duration = Duration::from_secs(40);
/// How long [`slow_start_demo_plugin`]'s `register` takes.
pub const SLOW_START: Duration = Duration::from_secs(8);

/// A native plugin whose view fails on request: see the module text.
pub fn faulty_demo_plugin() -> Arc<dyn Plugin> {
    Arc::new(FaultyPlugin {
        stall: STALL,
        stall_long: STALL_LONG,
    })
}

/// [`faulty_demo_plugin`] with other waits (tests use short ones).
pub fn faulty_demo_plugin_with(stall: Duration, stall_long: Duration) -> Arc<dyn Plugin> {
    Arc::new(FaultyPlugin { stall, stall_long })
}

/// A native plugin whose `register` takes [`SLOW_START`].
pub fn slow_start_demo_plugin() -> Arc<dyn Plugin> {
    slow_start_demo_plugin_with(SLOW_START)
}

/// [`slow_start_demo_plugin`] with another wait.
pub fn slow_start_demo_plugin_with(wait: Duration) -> Arc<dyn Plugin> {
    Arc::new(SlowStartPlugin { wait })
}

#[derive(Debug)]
struct FaultyPlugin {
    stall: Duration,
    stall_long: Duration,
}

impl Plugin for FaultyPlugin {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: FAULTY_ID.to_owned(),
            name: FAULTY_NAME.to_owned(),
            version: "1.0".to_owned(),
            api_version: API_VERSION,
            description: "Sample: a view that fails or stalls when asked to (testing only)."
                .to_owned(),
        }
    }

    fn register(&self, registrar: &Registrar<'_>) -> Result<(), PluginError> {
        registrar.view(Arc::new(FaultyView {
            stall: self.stall,
            stall_long: self.stall_long,
            rev: AtomicU64::new(1),
        }))?;
        registrar.operation(Arc::new(Misbehave))?;
        Ok(())
    }
}

/// The id the faulty demo's operation is listed under.
pub const FAULTY_OP_ID: &str = "plugin.hexe.demo.faulty.misbehave";
/// The longest the faulty operation's `spin` keeps going when nothing stops
/// it (the run's plugin time always does first).
pub const SPIN_CAP: Duration = Duration::from_secs(30);

/// The faulty demo's transmutation operation (TX-T10): misbehaves the way
/// its `mode` says, to show each containment.
struct Misbehave;

const MISBEHAVE_MODES: &[Choice<'static>] = &[
    Choice {
        value: "panic",
        label: "Panic",
    },
    Choice {
        value: "spin",
        label: "Spin past the time budget",
    },
    Choice {
        value: "oversize",
        label: "Return too much",
    },
];

const MISBEHAVE_ARGS: &[ArgSpec<'static>] = &[ArgSpec {
    key: "mode",
    label: "Mode",
    help: "How it fails: panic, spin until stopped, or return past the cap",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Choice {
        choices: MISBEHAVE_MODES,
        default: "panic",
    },
}];

impl OpDef for Misbehave {
    fn meta(&self) -> OpMeta<'_> {
        OpMeta {
            id: "misbehave",
            title: "Misbehave (test aid)",
            group: OpGroup::Plugins,
            help: "Fails on purpose: panics, spins or returns too much (testing only)",
            description: "From the faulty demo plugin (HEXE_DEMO_PLUGINS=faulty). Panic: \
                          the step fails and the plugin is disabled. Spin: the run's \
                          plugin time stops it. Oversize: the step's output cap \
                          refuses what it returns.",
            names: &[],
            keywords: &[],
            args: MISBEHAVE_ARGS,
            flow: false,
            plugin: true,
            checks: &[],
        }
    }

    fn build(&self, args: &Args) -> Result<Box<dyn Operation>, ArgsError> {
        Ok(Box::new(MisbehaveOp {
            mode: args.choice("mode").to_owned(),
        }))
    }
}

#[derive(Debug)]
struct MisbehaveOp {
    mode: String,
}

impl Operation for MisbehaveOp {
    fn id(&self) -> &str {
        "misbehave"
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.run(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        match self.mode.as_str() {
            "panic" => panic!("demo fault: the misbehave operation was run"),
            "spin" => {
                // Cooperative, as a native operation must be: the run's
                // plugin time (its deadline) ends it, SPIN_CAP at worst.
                let start = std::time::Instant::now();
                loop {
                    cx.check()?;
                    if start.elapsed() > SPIN_CAP {
                        return Ok(input.to_vec());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
            // One byte past the cap: the registry refuses it, never this.
            _ => Ok(vec![
                b'x';
                cx.limit.saturating_add(1).min(64 * 1024 * 1024 + 1)
            ]),
        }
    }
}

struct FaultyView {
    stall: Duration,
    stall_long: Duration,
    rev: AtomicU64,
}

impl FaultyView {
    fn model(&self, last: &str) -> ViewModel {
        let mut model = ViewModel::new(
            self.rev.fetch_add(1, Ordering::Relaxed),
            vec![PaneModel::text(vec![
                StyledLine::role(TEST_AID_LINE, StyleRole::Warn),
                StyledLine::role("Fault states", StyleRole::Heading),
                StyledLine::plain("This view exists to show what hexe does when a plugin fails."),
                StyledLine::plain(""),
                StyledLine::plain("Fail now: the plugin panics. The tab shows the error pane."),
                StyledLine::plain(format!(
                    "Answer in {} s: the tab shows `waiting` after 2 s, then this text again.",
                    self.stall.as_secs()
                )),
                StyledLine::plain(format!(
                    "Answer in {} s: after 30 s the strip names the way to Extensions.",
                    self.stall_long.as_secs()
                )),
                StyledLine::plain(""),
                StyledLine::role(format!("last: {last}"), StyleRole::Muted),
            ])],
        );
        model.actions = vec![
            ActionDecl::new(ACTION_PANIC, "Fail now"),
            ActionDecl::new(
                ACTION_STALL,
                format!("Answer in {} s", self.stall.as_secs()),
            ),
            ActionDecl::new(
                ACTION_STALL_LONG,
                format!("Answer in {} s", self.stall_long.as_secs()),
            ),
        ];
        model.status = Some(StyledLine::plain("testing only"));
        model
    }
}

impl ViewProvider for FaultyView {
    fn view_specs(&self) -> Vec<ViewSpec> {
        let Ok(id) = ViewId::new(FAULTY_VIEW_ID) else {
            return Vec::new();
        };
        vec![ViewSpec::new(
            id,
            FAULTY_TITLE,
            vec![PaneDecl::new("What this is", PaneKind::Text)],
        )]
    }

    fn view_model(&self, _view: &ViewId) -> ViewModel {
        self.model("nothing yet")
    }

    fn on_view_event(&self, _view: &ViewId, event: ViewEvent) -> ViewResponse {
        let ViewEvent::Invoke { action } = event else {
            return ViewResponse::default();
        };
        match action.as_str() {
            ACTION_PANIC => panic!("demo fault: Fail now was run"),
            ACTION_STALL => {
                // Bounded, and on this plugin's own view thread: nothing
                // else waits for it.
                std::thread::sleep(self.stall);
                ViewResponse::model(self.model("answered late"))
            }
            ACTION_STALL_LONG => {
                std::thread::sleep(self.stall_long);
                ViewResponse::model(self.model("answered very late"))
            }
            _ => ViewResponse::default(),
        }
    }
}

#[derive(Debug)]
struct SlowStartPlugin {
    wait: Duration,
}

impl Plugin for SlowStartPlugin {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: SLOW_START_ID.to_owned(),
            name: SLOW_START_NAME.to_owned(),
            version: "1.0".to_owned(),
            api_version: API_VERSION,
            description: "Sample: takes a while to register (testing only).".to_owned(),
        }
    }

    fn register(&self, registrar: &Registrar<'_>) -> Result<(), PluginError> {
        std::thread::sleep(self.wait);
        registrar.view(Arc::new(SlowStartView))?;
        Ok(())
    }
}

struct SlowStartView;

impl ViewProvider for SlowStartView {
    fn view_specs(&self) -> Vec<ViewSpec> {
        let Ok(id) = ViewId::new(FAULTY_VIEW_ID) else {
            return Vec::new();
        };
        vec![ViewSpec::new(
            id,
            SLOW_START_TITLE,
            vec![PaneDecl::new("What this is", PaneKind::Text)],
        )]
    }

    fn view_model(&self, _view: &ViewId) -> ViewModel {
        ViewModel::new(
            1,
            vec![PaneModel::text(vec![
                StyledLine::role(SLOW_START_AID_LINE, StyleRole::Warn),
                StyledLine::plain(
                    "This plugin took a while to register. Its row read LOADING meanwhile.",
                ),
            ])],
        )
    }
}
