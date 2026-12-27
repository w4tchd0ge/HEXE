//! Boundary tests: handles deregister, unload drops all, panics are contained,
//! Rhai budgets stop runaways, incompatible versions are refused, the demo
//! fires.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::Duration;

use crate::http::HttpMessage;

use super::demo::{demo_plugin, rhai_demo_plugin};
use super::rhai_bridge::{load_rhai, Budget};
use super::surface::{
    HttpOutcome, MenuContext, MenuSurface, ObservedExchange, PassiveCheck, PluginEffect,
    PluginFinding, Selection, SurfaceMeta,
};
use super::{
    ApiVersion, Plugin, PluginContext, PluginError, PluginHost, PluginMeta, PluginRegistry,
    Registrar, Source, API_VERSION,
};

const RESP_NO_HEADERS: &[u8] = b"HTTP/1.1 200 OK\r\nServer: nginx\r\nContent-Length: 0\r\n\r\n";
const RESP_HARDENED: &[u8] =
    b"HTTP/1.1 200 OK\r\nX-Content-Type-Options: nosniff\r\nContent-Length: 0\r\n\r\n";
const REQ: &[u8] = b"GET / HTTP/1.1\r\nHost: example.test\r\n\r\n";

fn cx() -> PluginContext {
    PluginContext::new(Source::Proxy)
}

// ---- a counting passive check for handle/unload tests --------------------

struct CountingCheck {
    meta: SurfaceMeta,
    calls: Arc<AtomicU32>,
}

impl PassiveCheck for CountingCheck {
    fn meta(&self) -> &SurfaceMeta {
        &self.meta
    }
    fn inspect(&self, _ex: &ObservedExchange<'_>, _cx: &PluginContext) -> Vec<PluginFinding> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Vec::new()
    }
}

fn exchange<'a>(req: &'a HttpMessage, resp: &'a HttpMessage) -> ObservedExchange<'a> {
    ObservedExchange {
        request: req,
        response: Some(resp),
        source: Source::Proxy,
    }
}

#[test]
fn handle_deregisters_on_drop() {
    let registry = PluginRegistry::new();
    let calls = Arc::new(AtomicU32::new(0));
    let check = Arc::new(CountingCheck {
        meta: SurfaceMeta::current("t.count", "count"),
        calls: Arc::clone(&calls),
    });
    let req = HttpMessage::request(REQ);
    let resp = HttpMessage::response(RESP_NO_HEADERS);

    let reg = registry.register_passive_check("t", check).unwrap();
    assert_eq!(registry.handler_count(), 1);
    registry.passive_findings(&exchange(&req, &resp), &cx());
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    drop(reg); // the handle deregisters the check
    assert_eq!(registry.handler_count(), 0);
    registry.passive_findings(&exchange(&req, &resp), &cx());
    assert_eq!(
        calls.load(Ordering::SeqCst),
        1,
        "deregistered check must not fire"
    );
}

#[test]
fn unload_drops_all_of_a_plugins_handles() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(demo_plugin()).unwrap();
    // demo registers three surfaces.
    assert_eq!(registry.handler_count(), 3);
    assert!(host.is_loaded("hexe.demo"));

    assert!(host.unload("hexe.demo"));
    assert_eq!(registry.handler_count(), 0, "unload drops every handle");
    assert!(!host.is_loaded("hexe.demo"));
    assert!(!host.unload("hexe.demo"), "second unload is a no-op");
}

// ---- panic containment ---------------------------------------------------

struct PanicCheck {
    meta: SurfaceMeta,
}

impl PassiveCheck for PanicCheck {
    fn meta(&self) -> &SurfaceMeta {
        &self.meta
    }
    fn inspect(&self, _ex: &ObservedExchange<'_>, _cx: &PluginContext) -> Vec<PluginFinding> {
        panic!("boom in a plugin hook");
    }
}

#[test]
fn panicking_hook_is_contained_and_disables_only_that_plugin() {
    let registry = PluginRegistry::new();
    let calls = Arc::new(AtomicU32::new(0));
    // A good plugin and a bad plugin on the same surface. Keep the handles
    // alive (dropping a Registration deregisters it).
    let _bad = registry
        .register_passive_check(
            "bad",
            Arc::new(PanicCheck {
                meta: SurfaceMeta::current("bad.p", "bad"),
            }),
        )
        .unwrap();
    let _good = registry
        .register_passive_check(
            "good",
            Arc::new(CountingCheck {
                meta: SurfaceMeta::current("good.p", "good"),
                calls: Arc::clone(&calls),
            }),
        )
        .unwrap();

    let req = HttpMessage::request(REQ);
    let resp = HttpMessage::response(RESP_NO_HEADERS);

    // The panic is contained: this call returns normally.
    let _ = registry.passive_findings(&exchange(&req, &resp), &cx());
    // The good plugin still ran.
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(registry.is_disabled("bad"));
    assert!(!registry.is_disabled("good"));

    let faults = registry.take_faults();
    assert_eq!(faults.len(), 1);
    assert_eq!(faults[0].plugin_id, "bad");
    assert!(faults[0].message.contains("boom"));

    // The disabled plugin no longer fires; the good one keeps going.
    let _ = registry.passive_findings(&exchange(&req, &resp), &cx());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert!(
        registry.take_faults().is_empty(),
        "no new fault once disabled"
    );
}

// ---- ApiVersion refusal --------------------------------------------------

struct FutureApiPlugin;

impl Plugin for FutureApiPlugin {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "from.future".to_owned(),
            name: "future".to_owned(),
            version: "9".to_owned(),
            api_version: ApiVersion::new(API_VERSION.major + 1, 0),
            description: String::new(),
        }
    }
    fn register(&self, _registrar: &Registrar<'_>) -> Result<(), PluginError> {
        Ok(())
    }
}

#[test]
fn incompatible_api_version_is_refused() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    let err = host.load(Arc::new(FutureApiPlugin)).unwrap_err();
    match err {
        PluginError::IncompatibleApi { id, needs, host } => {
            assert_eq!(id, "from.future");
            assert_eq!(needs.major, API_VERSION.major + 1);
            assert_eq!(host, API_VERSION);
        }
        other => panic!("expected IncompatibleApi, got {other:?}"),
    }
    assert_eq!(registry.handler_count(), 0, "nothing registered on refusal");
}

#[test]
fn duplicate_plugin_id_is_refused() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry);
    host.load(demo_plugin()).unwrap();
    let err = host.load(demo_plugin()).unwrap_err();
    assert!(matches!(err, PluginError::Duplicate(id) if id == "hexe.demo"));
}

// ---- demo plugin fires ---------------------------------------------------

#[test]
fn demo_passive_check_fires_on_missing_header() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(demo_plugin()).unwrap();

    let req = HttpMessage::request(REQ);
    let resp = HttpMessage::response(RESP_NO_HEADERS);
    let findings = registry.passive_findings(&exchange(&req, &resp), &cx());
    assert!(
        findings
            .iter()
            .any(|f| f.title.contains("X-Content-Type-Options")),
        "demo should flag the missing header: {findings:?}"
    );

    // A hardened response produces nothing.
    let hardened = HttpMessage::response(RESP_HARDENED);
    let none = registry.passive_findings(&exchange(&req, &hardened), &cx());
    assert!(none.is_empty(), "hardened response is clean: {none:?}");
}

#[test]
fn demo_http_handler_annotates_insecure_cookie() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(demo_plugin()).unwrap();

    let req = HttpMessage::request(REQ);
    let resp = HttpMessage::response(
        b"HTTP/1.1 200 OK\r\nSet-Cookie: id=abc; Path=/\r\nContent-Length: 0\r\n\r\n".as_slice(),
    );
    let outcomes: Vec<HttpOutcome> = registry.on_response(&req, &resp, &cx());
    assert!(
        outcomes
            .iter()
            .flat_map(|o| &o.annotations)
            .any(|a| a.label.contains("Secure")),
        "demo should annotate the insecure cookie: {outcomes:?}"
    );
}

#[test]
fn demo_context_menu_offers_base64_on_selection() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(demo_plugin()).unwrap();

    let no_sel = MenuContext {
        surface: MenuSurface::Response,
        selection: None,
    };
    assert!(registry.context_menu_items(&no_sel).is_empty());

    let with_sel = MenuContext {
        surface: MenuSurface::Response,
        selection: Some(Selection {
            span: crate::http::Span::new(0, 5),
            bytes: b"hello".to_vec(),
        }),
    };
    let items = registry.context_menu_items(&with_sel);
    assert_eq!(items.len(), 1);
    let (plugin_id, item) = &items[0];
    let effects = registry.invoke_menu(plugin_id, &item.id, &with_sel);
    match effects.as_slice() {
        [PluginEffect::CopyToClipboard(bytes)] => {
            assert_eq!(bytes, b"aGVsbG8=", "base64 of 'hello'");
        }
        other => panic!("expected one clipboard effect, got {other:?}"),
    }
}

// ---- Rhai bridge ---------------------------------------------------------

#[test]
fn rhai_demo_plugin_loads_and_fires() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(rhai_demo_plugin().unwrap()).unwrap();
    assert_eq!(registry.handler_count(), 1);

    let req = HttpMessage::request(REQ);
    let resp = HttpMessage::response(RESP_NO_HEADERS); // has a Server header
    let findings = registry.passive_findings(&exchange(&req, &resp), &cx());
    assert!(
        findings.iter().any(|f| f.title.contains("Server header")),
        "rhai demo should flag the Server header: {findings:?}"
    );
}

#[test]
fn rhai_script_over_operation_budget_is_stopped_and_disables_the_plugin() {
    let registry = PluginRegistry::new();
    // A tiny op budget; the script loops forever.
    let budget = Budget {
        max_operations: 10_000,
        ..Budget::default()
    };
    let plugin = load_rhai(
        PluginMeta {
            id: "runaway".to_owned(),
            name: "runaway".to_owned(),
            version: "1".to_owned(),
            api_version: API_VERSION,
            description: String::new(),
        },
        "fn inspect(msg) { let x = 0; loop { x += 1; } }",
        budget,
    )
    .unwrap();
    let mut host = PluginHost::new(registry.clone());
    host.load(plugin).unwrap();

    let req = HttpMessage::request(REQ);
    let resp = HttpMessage::response(RESP_NO_HEADERS);
    // Must return (not hang) with no findings; the plugin is then disabled.
    let findings = registry.passive_findings(&exchange(&req, &resp), &cx());
    assert!(findings.is_empty());
    assert!(registry.is_disabled("runaway"));
    let faults = registry.take_faults();
    assert_eq!(faults.len(), 1);
    assert_eq!(faults[0].plugin_id, "runaway");
}

/// QA-2625: on the thread's processor clock a call that only waited (as on
/// a machine busy with other work) keeps its budget, and one that used it
/// up is stopped; on the wall clock waiting counts.
#[cfg(unix)]
#[test]
fn a_processor_time_budget_counts_work_not_waiting() {
    use super::rhai_bridge::{sandboxed_engine_on, BudgetClock};
    let budget = Budget {
        max_operations: 1_000_000_000,
        max_time: Duration::from_millis(100),
        ..Budget::default()
    };
    let eval = |clock, script: &str| {
        let mut engine = sandboxed_engine_on(budget, clock);
        engine.register_fn("nap", || std::thread::sleep(Duration::from_millis(150)));
        engine.eval::<i64>(script).map_err(|e| e.to_string())
    };
    let waits = "nap(); let i = 0; while i < 100 { i += 1; } i";
    assert_eq!(eval(BudgetClock::ThreadCpu, waits), Ok(100));
    assert!(eval(BudgetClock::Wall, waits).is_err(), "wall time ran out");
    assert!(eval(BudgetClock::ThreadCpu, "nap(); loop { }").is_err());
}

#[test]
fn rhai_script_over_time_budget_is_stopped() {
    let registry = PluginRegistry::new();
    // Generous op budget, tiny time budget.
    let budget = Budget {
        max_operations: 1_000_000_000,
        max_time: Duration::from_millis(5),
        ..Budget::default()
    };
    let plugin = load_rhai(
        PluginMeta {
            id: "slow".to_owned(),
            name: "slow".to_owned(),
            version: "1".to_owned(),
            api_version: API_VERSION,
            description: String::new(),
        },
        "fn inspect(msg) { let x = 0; loop { x += 1; } }",
        budget,
    )
    .unwrap();
    let mut host = PluginHost::new(registry.clone());
    host.load(plugin).unwrap();

    let req = HttpMessage::request(REQ);
    let resp = HttpMessage::response(RESP_NO_HEADERS);
    let start = std::time::Instant::now();
    let _ = registry.passive_findings(&exchange(&req, &resp), &cx());
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "time budget must stop the script promptly"
    );
    assert!(registry.is_disabled("slow"));
}

#[test]
fn rhai_script_without_a_surface_is_refused() {
    let result = load_rhai(
        PluginMeta {
            id: "empty".to_owned(),
            name: "empty".to_owned(),
            version: "1".to_owned(),
            api_version: API_VERSION,
            description: String::new(),
        },
        "fn helper() { 42 }",
        Budget::default(),
    );
    // `dyn Plugin` is not Debug, so match rather than `unwrap_err`.
    assert!(matches!(result, Err(PluginError::Script { .. })));
}

#[test]
fn rhai_script_has_no_file_access() {
    // `open_file` / `import "fs"` must not exist in the sandbox: the script
    // fails to evaluate, which disables the plugin (contained, no hang).
    let registry = PluginRegistry::new();
    let plugin = load_rhai(
        PluginMeta {
            id: "sandbox".to_owned(),
            name: "sandbox".to_owned(),
            version: "1".to_owned(),
            api_version: API_VERSION,
            description: String::new(),
        },
        r#"fn inspect(msg) { import "std::fs" as fs; [] }"#,
        Budget::default(),
    );
    // `import` of a non-resolvable module fails at compile or run; either way
    // the sandbox grants no filesystem reach.
    match plugin {
        Err(PluginError::Script { .. }) => {}
        Ok(p) => {
            let mut host = PluginHost::new(registry.clone());
            host.load(p).unwrap();
            let req = HttpMessage::request(REQ);
            let resp = HttpMessage::response(RESP_NO_HEADERS);
            let _ = registry.passive_findings(&exchange(&req, &resp), &cx());
            assert!(registry.is_disabled("sandbox"));
        }
        Err(other) => panic!("unexpected error: {other:?}"),
    }
}

#[test]
fn api_version_compatibility() {
    let host = API_VERSION;
    assert!(ApiVersion::new(host.major, host.minor).compatible_with(host));
    assert!(ApiVersion::new(host.major, 0).compatible_with(host));
    assert!(!ApiVersion::new(host.major + 1, 0).compatible_with(host));
    // A plugin needing a newer minor than the host is refused.
    assert!(!ApiVersion::new(host.major, host.minor + 1).compatible_with(host));
}

// ---- enable / disable / views (I2) ---------------------------------------

#[test]
fn disable_drops_handles_enable_re_registers_live() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(demo_plugin()).unwrap();
    assert_eq!(registry.handler_count(), 3);
    assert_eq!(host.state("hexe.demo"), Some(super::PluginState::Enabled));

    // Disable drops every handler, keeping the plugin.
    assert!(host.disable("hexe.demo"));
    assert_eq!(registry.handler_count(), 0, "disable deregisters handlers");
    assert_eq!(host.state("hexe.demo"), Some(super::PluginState::Disabled));
    assert!(host.is_loaded("hexe.demo"));

    // Enable re-registers them live.
    assert!(host.enable("hexe.demo").unwrap());
    assert_eq!(registry.handler_count(), 3, "enable re-registers");
    assert_eq!(host.state("hexe.demo"), Some(super::PluginState::Enabled));
}

#[test]
fn views_report_source_surfaces_and_state() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(demo_plugin()).unwrap();
    host.load(rhai_demo_plugin().unwrap()).unwrap();
    host.disable("hexe.demo.rhai");

    let views = host.views();
    assert_eq!(views.len(), 2);
    let native = &views[0];
    assert_eq!(native.meta.id, "hexe.demo");
    assert_eq!(native.source, super::PluginSource::Native);
    // HTTP handler, passive check, context menu, (TV3) the view and
    // (TX-T10) the ROT-n operation.
    assert_eq!(native.surfaces.len(), 5);
    assert_eq!(native.state, super::PluginState::Enabled);

    let rhai = &views[1];
    assert_eq!(rhai.source, super::PluginSource::Rhai);
    assert_eq!(rhai.state, super::PluginState::Disabled);
}

#[test]
fn a_contained_panic_shows_as_faulted_and_reload_recovers() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(super::demo::panicking_demo_plugin()).unwrap();
    host.load(demo_plugin()).unwrap();

    let req = HttpMessage::request(REQ);
    let resp = HttpMessage::response(RESP_NO_HEADERS);
    // Dispatch: the panic plugin's check panics and is contained, disabling
    // only it; the good plugin still produces its finding.
    let findings = registry.passive_findings(&exchange(&req, &resp), &cx());
    assert!(findings
        .iter()
        .any(|f| f.title.contains("X-Content-Type-Options")));

    host.poll_faults();
    let views = host.views();
    let panic = views
        .iter()
        .find(|v| v.meta.id == "hexe.demo.panic")
        .unwrap();
    assert_eq!(panic.state, super::PluginState::Faulted);
    assert!(panic
        .fault
        .as_ref()
        .is_some_and(|f| f.message.contains("demo panic")));
    let good = views.iter().find(|v| v.meta.id == "hexe.demo").unwrap();
    assert_eq!(good.state, super::PluginState::Enabled);

    // Reload (enable) clears the fault.
    assert!(host.enable("hexe.demo.panic").unwrap());
    host.poll_faults();
    assert_eq!(
        host.state("hexe.demo.panic"),
        Some(super::PluginState::Enabled)
    );
}

#[test]
fn register_panic_is_contained_as_a_load_error() {
    struct RegPanic;
    impl Plugin for RegPanic {
        fn meta(&self) -> PluginMeta {
            PluginMeta {
                id: "reg.panic".to_owned(),
                name: "reg panic".to_owned(),
                version: "1".to_owned(),
                api_version: API_VERSION,
                description: String::new(),
            }
        }
        fn register(&self, _registrar: &Registrar<'_>) -> Result<(), PluginError> {
            panic!("boom in register");
        }
    }
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    let err = host.load(Arc::new(RegPanic)).unwrap_err();
    assert!(matches!(err, PluginError::Registration(_)));
    assert!(!host.is_loaded("reg.panic"));
    assert_eq!(registry.handler_count(), 0);
}

#[test]
fn rhai_http_demo_registers_an_http_handler() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(super::demo::rhai_http_demo_plugin().unwrap())
        .unwrap();
    let views = host.views();
    assert_eq!(views[0].source, super::PluginSource::Rhai);
    assert_eq!(views[0].surfaces, vec![super::Surface::Http]);

    let req = HttpMessage::request(REQ);
    let resp = HttpMessage::response(RESP_NO_HEADERS);
    let outcomes = registry.on_response(&req, &resp, &cx());
    assert!(outcomes
        .iter()
        .flat_map(|o| &o.notes)
        .any(|n| n.contains("Content-Security-Policy")));
}

#[test]
fn rhai_parse_error_loads_as_a_fault_not_a_panic() {
    // A script with a syntax error is refused at load with a Script error,
    // never a panic.
    let result = load_rhai(
        PluginMeta {
            id: "bad.rhai".to_owned(),
            name: "bad".to_owned(),
            version: "1".to_owned(),
            api_version: API_VERSION,
            description: String::new(),
        },
        "fn inspect(msg) { this is not rhai",
        Budget::default(),
    );
    assert!(matches!(result, Err(PluginError::Script { .. })));
}

// ---- F3: pluggable insertion-point detectors --------------------------------

use super::scanner::{
    BuiltinInsertionDetector, DetectedPoint, InsertionDetector, InsertionDetectorMeta,
};
use crate::http::Span;
use crate::insertion::{Context, DiscoverOptions};

/// A toy detector that marks the whole request-line path as one point.
struct WholePathDetector {
    meta: InsertionDetectorMeta,
}

impl InsertionDetector for WholePathDetector {
    fn meta(&self) -> &InsertionDetectorMeta {
        &self.meta
    }

    fn detect(&self, request: &HttpMessage, _options: DiscoverOptions) -> Vec<DetectedPoint> {
        // `/x` in `GET /x ...`: the token after the first space to the next.
        let bytes = request.as_bytes();
        let Some(start) = bytes.iter().position(|&b| b == b' ').map(|i| i + 1) else {
            return Vec::new();
        };
        let end = bytes[start..]
            .iter()
            .position(|&b| b == b' ')
            .map_or(bytes.len(), |i| start + i);
        vec![DetectedPoint::new(
            Span::new(start, end),
            Context::PathFull,
            "path",
        )]
    }
}

fn span_detector(id: &str) -> Arc<dyn InsertionDetector> {
    Arc::new(WholePathDetector {
        meta: InsertionDetectorMeta {
            id: id.to_owned(),
            name: "whole path".to_owned(),
            api_version: API_VERSION,
        },
    })
}

#[test]
fn insertion_detector_registers_emits_and_deregisters_on_drop() {
    let registry = PluginRegistry::new();
    let msg = HttpMessage::request(b"GET /x HTTP/1.1\r\nHost: h\r\n\r\n".to_vec());

    // No detectors registered: no points.
    assert!(registry
        .discover_insertion_points(&msg, DiscoverOptions::default())
        .is_empty());

    let reg = registry
        .register_insertion_detector("vendor.path", span_detector("vendor.path"))
        .expect("register");
    let points = registry.discover_insertion_points(&msg, DiscoverOptions::default());
    assert_eq!(points.len(), 1);
    assert_eq!(points[0].context, Context::PathFull);
    assert_eq!(points[0].base_value, b"/x");

    // Dropping the handle deregisters it (rule 8).
    drop(reg);
    assert!(registry
        .discover_insertion_points(&msg, DiscoverOptions::default())
        .is_empty());
}

#[test]
fn builtin_detector_runs_through_the_boundary() {
    let registry = PluginRegistry::new();
    let msg = HttpMessage::request(b"GET /a?id=1 HTTP/1.1\r\nHost: h\r\n\r\n".to_vec());
    let reg = registry
        .register_insertion_detector(
            "builtin.insertion",
            Arc::new(BuiltinInsertionDetector::new()),
        )
        .expect("register builtin");
    let points = registry.discover_insertion_points(&msg, DiscoverOptions::default());
    // The built-in detector finds the path segment and the query value.
    assert!(points
        .iter()
        .any(|p| p.context == Context::ParamValue && p.name == "id"));
    assert!(points.iter().any(|p| p.context == Context::PathSegment));
    drop(reg);
}

// ---- Rhai context-menu + insertion-detector surfaces ------------------------

/// The limits of a user's script with time to spare, for a test that is about
/// something else: wall time is the one limit a busy machine can trip.
pub(super) fn unhurried() -> Budget {
    Budget {
        max_time: Duration::from_secs(20),
        ..Budget::default()
    }
}

/// Loads a Rhai plugin from `src`.
fn rhai_plugin(id: &str, src: &str) -> Arc<dyn Plugin> {
    load_rhai(
        PluginMeta {
            id: id.to_owned(),
            name: id.to_owned(),
            version: "1".to_owned(),
            api_version: API_VERSION,
            description: String::new(),
        },
        src,
        unhurried(),
    )
    .expect("rhai plugin compiles")
}

const MENU_SRC: &str = r#"
fn context_menu(cx) {
    let items = [];
    if cx.selection != () {
        items.push(#{ id: "shout", label: "Shout selection" });
    }
    items
}
fn invoke(item_id, cx) {
    if item_id == "shout" && cx.selection != () {
        return [#{ effect: "notice", text: "sel=" + cx.selection.text }];
    }
    []
}
"#;

#[test]
fn rhai_context_menu_item_appears_and_fires() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(rhai_plugin("rhai.menu", MENU_SRC)).unwrap();
    // The Rhai plugin registered a context-menu surface like a native one.
    assert_eq!(host.views()[0].surfaces, vec![super::Surface::ContextMenu]);

    // No selection: the script contributes nothing.
    let no_sel = MenuContext {
        surface: MenuSurface::Request,
        selection: None,
    };
    assert!(registry.context_menu_items(&no_sel).is_empty());

    // With a selection the item appears and its effect fires through invoke.
    let with_sel = MenuContext {
        surface: MenuSurface::Request,
        selection: Some(Selection {
            span: crate::http::Span::new(0, 2),
            bytes: b"hi".to_vec(),
        }),
    };
    let items = registry.context_menu_items(&with_sel);
    assert_eq!(items.len(), 1);
    let (plugin_id, item) = &items[0];
    assert_eq!(item.label, "Shout selection");
    let effects = registry.invoke_menu(plugin_id, &item.id, &with_sel);
    match effects.as_slice() {
        [PluginEffect::Notice(text)] => assert_eq!(text, "sel=hi"),
        other => panic!("expected one notice effect, got {other:?}"),
    }
}

#[test]
fn rhai_menu_without_invoke_contributes_but_fires_nothing() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(rhai_plugin(
        "rhai.menu2",
        r#"fn context_menu(cx) { [#{ id: "a", label: "A" }] }"#,
    ))
    .unwrap();
    let ctx = MenuContext {
        surface: MenuSurface::Response,
        selection: None,
    };
    let items = registry.context_menu_items(&ctx);
    assert_eq!(items.len(), 1);
    // No `invoke` function: invoking is a no-op, not a fault.
    assert!(registry
        .invoke_menu(&items[0].0, &items[0].1.id, &ctx)
        .is_empty());
    assert!(!registry.is_disabled("rhai.menu2"));
}

const DETECT_SRC: &str = r#"
fn detect(req) {
    // Mark the two bytes after the first space (the path `/x`) and claim an
    // invalid-context point that must be skipped.
    let raw = req.raw;
    let sp = 0;
    while sp < raw.len() && raw[sp] != 32 { sp += 1; }
    let start = sp + 1;
    let end = start;
    while end < raw.len() && raw[end] != 32 { end += 1; }
    [
        #{ start: start, end: end, context: "path.full", name: "path" },
        #{ start: start, end: end, context: "not a context" },
    ]
}
"#;

#[test]
fn rhai_insertion_detector_discovers_points_and_skips_invalid_context() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(rhai_plugin("rhai.detect", DETECT_SRC)).unwrap();
    assert_eq!(
        host.views()[0].surfaces,
        vec![super::Surface::InsertionDetector]
    );

    let msg = HttpMessage::request(b"GET /x HTTP/1.1\r\nHost: h\r\n\r\n".to_vec());
    let points = registry.discover_insertion_points(&msg, DiscoverOptions::default());
    // One valid point (`/x`); the invalid-context entry is skipped, not faked.
    assert_eq!(points.len(), 1);
    assert_eq!(points[0].context, Context::PathFull);
    assert_eq!(points[0].base_value, b"/x");
    assert!(!registry.is_disabled("rhai.detect"));
}

#[test]
fn rhai_detector_out_of_bounds_point_is_dropped_not_fatal() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    // A point reaching past the end of the request is dropped by the dispatcher.
    host.load(rhai_plugin(
        "rhai.oob",
        r#"fn detect(req) { [#{ start: 0, end: 99999, context: "custom" }] }"#,
    ))
    .unwrap();
    let msg = HttpMessage::request(b"GET /x HTTP/1.1\r\nHost: h\r\n\r\n".to_vec());
    let points = registry.discover_insertion_points(&msg, DiscoverOptions::default());
    assert!(points.is_empty());
    assert!(!registry.is_disabled("rhai.oob"));
}

#[test]
fn rhai_detector_over_budget_is_contained_and_disables_the_plugin() {
    let registry = PluginRegistry::new();
    let budget = Budget {
        max_operations: 10_000,
        ..Budget::default()
    };
    let plugin = load_rhai(
        PluginMeta {
            id: "rhai.runaway_detect".to_owned(),
            name: "runaway".to_owned(),
            version: "1".to_owned(),
            api_version: API_VERSION,
            description: String::new(),
        },
        "fn detect(req) { let x = 0; loop { x += 1; } }",
        budget,
    )
    .unwrap();
    let mut host = PluginHost::new(registry.clone());
    host.load(plugin).unwrap();

    let msg = HttpMessage::request(b"GET /x HTTP/1.1\r\nHost: h\r\n\r\n".to_vec());
    // Must return (not hang) with no points; the plugin is then disabled.
    let points = registry.discover_insertion_points(&msg, DiscoverOptions::default());
    assert!(points.is_empty());
    assert!(registry.is_disabled("rhai.runaway_detect"));
    assert_eq!(
        registry.take_faults()[0].surface,
        super::Surface::InsertionDetector
    );
}

#[test]
fn rhai_menu_malformed_output_is_contained() {
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    // `context_menu` must return an array; returning a non-array faults the
    // plugin (contained) rather than crashing.
    host.load(rhai_plugin("rhai.badmenu", r#"fn context_menu(cx) { 42 }"#))
        .unwrap();
    let ctx = MenuContext {
        surface: MenuSurface::Request,
        selection: None,
    };
    assert!(registry.context_menu_items(&ctx).is_empty());
    assert!(registry.is_disabled("rhai.badmenu"));
    assert_eq!(
        registry.take_faults()[0].surface,
        super::Surface::ContextMenu
    );
}

#[test]
fn rhai_example_plugins_compile() {
    // The shipped docs/examples/plugins/*.rhai samples load and register.
    let menu = include_str!("../../../../docs/examples/plugins/selection-menu.rhai");
    let registry = PluginRegistry::new();
    let mut host = PluginHost::new(registry.clone());
    host.load(rhai_plugin("script.selection-menu", menu))
        .unwrap();
    let with_sel = MenuContext {
        surface: MenuSurface::Request,
        selection: Some(Selection {
            span: crate::http::Span::new(0, 3),
            bytes: b"abc".to_vec(),
        }),
    };
    let items = registry.context_menu_items(&with_sel);
    assert_eq!(items.len(), 2);
    let (pid, item) = items
        .iter()
        .find(|(_, i)| i.id == "to_transmuter")
        .expect("transmuter item");
    match registry.invoke_menu(pid, &item.id, &with_sel).as_slice() {
        [PluginEffect::OpenTransmuter(bytes)] => assert_eq!(bytes, b"abc"),
        other => panic!("expected a transmuter effect, got {other:?}"),
    }

    let detect = include_str!("../../../../docs/examples/plugins/bearer-insertion.rhai");
    host.load(rhai_plugin("script.bearer-insertion", detect))
        .unwrap();
    let msg = HttpMessage::request(
        b"GET / HTTP/1.1\r\nHost: h\r\nAuthorization: Bearer abc.def.ghi\r\n\r\n".to_vec(),
    );
    let points = registry.discover_insertion_points(&msg, DiscoverOptions::default());
    assert!(
        points
            .iter()
            .any(|p| p.context == Context::JwtClaim && p.base_value == b"abc.def.ghi"),
        "bearer detector should mark the token: {points:?}"
    );
}

// ---- views (TV3) ----------------------------------------------------------

mod views {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    use super::super::demo::{
        demo_plugin, DEMO_ACTION_FLAG, DEMO_ACTION_NOTE, DEMO_ACTION_RECAST, DEMO_VIEW_ID,
    };
    use super::super::view::{
        ActionId, KeyHint, PaneDecl, PaneKind, PaneModel, StyledLine, Truncation, ViewEffect,
        ViewError, ViewEvent, ViewId, ViewModel, ViewProvider, ViewResponse, ViewSpec, MAX_EFFECTS,
        MAX_PLUGIN_VIEWS, MAX_ROWS, MAX_VIEWS_PER_PLUGIN,
    };
    use super::super::{
        Plugin, PluginError, PluginHost, PluginMeta, PluginRegistry, PluginState, Registrar,
        Surface, ViewCallError, API_VERSION,
    };
    use super::{cx, REQ};
    use crate::http::HttpMessage;

    fn id(s: &str) -> ViewId {
        ViewId::new(s).unwrap()
    }

    fn spec(view: &str, panes: usize) -> ViewSpec {
        ViewSpec::new(
            id(view),
            "Title",
            vec![PaneDecl::new("Pane", PaneKind::List); panes],
        )
    }

    /// A provider offering `specs`; its model is `rows` list rows, or a
    /// panic.
    struct Fixed {
        specs: Vec<ViewSpec>,
        rows: usize,
        panic: bool,
        calls: Arc<AtomicU32>,
    }

    impl Fixed {
        fn new(specs: Vec<ViewSpec>) -> Self {
            Self {
                specs,
                rows: 2,
                panic: false,
                calls: Arc::new(AtomicU32::new(0)),
            }
        }
    }

    impl ViewProvider for Fixed {
        fn view_specs(&self) -> Vec<ViewSpec> {
            self.specs.clone()
        }

        fn view_model(&self, _view: &ViewId) -> ViewModel {
            self.calls.fetch_add(1, Ordering::SeqCst);
            assert!(!self.panic, "view model exploded\nsecond line");
            ViewModel::new(
                3,
                vec![PaneModel::list(vec![StyledLine::plain("row"); self.rows])],
            )
        }
    }

    struct ViewPlugin {
        id: &'static str,
        provider: Arc<Fixed>,
    }

    impl Plugin for ViewPlugin {
        fn meta(&self) -> PluginMeta {
            PluginMeta {
                id: self.id.to_owned(),
                name: "View test".to_owned(),
                version: "1".to_owned(),
                api_version: API_VERSION,
                description: String::new(),
            }
        }

        fn register(&self, registrar: &Registrar<'_>) -> Result<(), PluginError> {
            registrar.view(self.provider.clone()).map(|_| ())
        }
    }

    #[test]
    fn a_view_lives_as_long_as_its_registration() {
        let registry = PluginRegistry::new();
        let (handle, _notifier) = registry
            .register_view("acme.notes", Arc::new(Fixed::new(vec![spec("hosts", 2)])))
            .unwrap();
        let views = registry.views();
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].plugin_id, "acme.notes");
        assert_eq!(views[0].spec.id, id("hosts"));
        assert_eq!(registry.view_provider_count(), 1);
        // A view is not a traffic handler: the hook dispatcher stays idle.
        assert_eq!(registry.handler_count(), 0);
        let model = registry.view_model("acme.notes", &id("hosts")).unwrap();
        assert_eq!(model.rev, 3);
        assert_eq!(
            registry.view_model("acme.notes", &id("other")),
            Err(ViewCallError::Gone)
        );
        assert_eq!(
            registry.view_model("someone.else", &id("hosts")),
            Err(ViewCallError::Gone)
        );
        drop(handle);
        assert!(registry.views().is_empty());
        assert_eq!(registry.view_provider_count(), 0);
        assert_eq!(
            registry.view_model("acme.notes", &id("hosts")),
            Err(ViewCallError::Gone)
        );
    }

    #[test]
    fn a_disabled_or_unloaded_plugin_exposes_no_views() {
        let mut host = PluginHost::new(PluginRegistry::new());
        let provider = Arc::new(Fixed::new(vec![spec("hosts", 1)]));
        host.load(Arc::new(ViewPlugin {
            id: "acme.notes",
            provider,
        }))
        .unwrap();
        assert_eq!(host.registry().views().len(), 1);
        assert_eq!(host.views()[0].surfaces, [Surface::View]);
        assert!(host.disable("acme.notes"));
        assert!(host.registry().views().is_empty());
        assert!(host.registry().faulted_views().is_empty());
        assert!(host.enable("acme.notes").unwrap());
        assert_eq!(host.registry().views().len(), 1);
        assert!(host.unload("acme.notes"));
        assert!(host.registry().views().is_empty());
    }

    #[test]
    fn a_panicking_provider_is_contained_and_faulted() {
        let mut host = PluginHost::new(PluginRegistry::new());
        let mut bad = Fixed::new(vec![spec("hosts", 1)]);
        bad.panic = true;
        let calls = bad.calls.clone();
        host.load(Arc::new(ViewPlugin {
            id: "acme.bad",
            provider: Arc::new(bad),
        }))
        .unwrap();
        host.load(Arc::new(ViewPlugin {
            id: "acme.good",
            provider: Arc::new(Fixed::new(vec![spec("hosts", 1)])),
        }))
        .unwrap();
        let registry = host.registry().clone();
        let err = registry.view_model("acme.bad", &id("hosts")).unwrap_err();
        // First line of the panic only.
        assert_eq!(
            err,
            ViewCallError::Panicked("view model exploded".to_owned())
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // Faulted: no views, nothing calls it again, the fault is recorded.
        assert_eq!(
            registry.view_model("acme.bad", &id("hosts")),
            Err(ViewCallError::Gone)
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        let ids: Vec<String> = registry.views().into_iter().map(|v| v.plugin_id).collect();
        assert_eq!(ids, ["acme.good"]);
        let faulted: Vec<String> = registry
            .faulted_views()
            .into_iter()
            .map(|v| v.plugin_id)
            .collect();
        assert_eq!(faulted, ["acme.bad"]);
        assert_eq!(host.poll_faults(), 1);
        let row = host
            .views()
            .into_iter()
            .find(|v| v.meta.id == "acme.bad")
            .unwrap();
        assert_eq!(row.state, PluginState::Faulted);
        let fault = row.fault.unwrap();
        assert_eq!(fault.surface, Surface::View);
        assert_eq!(fault.message, "view model exploded");
        // The other plugin still answers.
        assert!(registry.view_model("acme.good", &id("hosts")).is_ok());
    }

    #[test]
    fn a_panic_in_view_specs_fails_the_registration_only() {
        struct Explodes;
        impl ViewProvider for Explodes {
            fn view_specs(&self) -> Vec<ViewSpec> {
                panic!("no specs for you");
            }
            fn view_model(&self, _view: &ViewId) -> ViewModel {
                ViewModel::default()
            }
        }
        let registry = PluginRegistry::new();
        let err = registry
            .register_view("acme.notes", Arc::new(Explodes))
            .unwrap_err();
        assert!(err.to_string().contains("no specs for you"), "{err}");
        assert_eq!(registry.view_provider_count(), 0);
    }

    #[test]
    fn models_leave_the_registry_clamped() {
        let registry = PluginRegistry::new();
        let mut big = Fixed::new(vec![spec("hosts", 1)]);
        big.rows = MAX_ROWS + 10;
        let (_handle, _n) = registry.register_view("acme.notes", Arc::new(big)).unwrap();
        let model = registry.view_model("acme.notes", &id("hosts")).unwrap();
        assert!(model.within_limits());
        assert_eq!(model.panes[0].len(), MAX_ROWS);
        assert_eq!(model.panes[0].truncated(), Some(Truncation::Rows));
    }

    #[test]
    fn refused_views_are_reported_and_the_rest_stand() {
        let registry = PluginRegistry::new();
        let mut specs = vec![
            spec("ok", 1),
            spec("none", 0),
            spec("five", 5),
            spec("ok", 1),
        ];
        specs[0].title = "T".repeat(60);
        let (_h, _n) = registry
            .register_view("acme.notes", Arc::new(Fixed::new(specs)))
            .unwrap();
        let views = registry.views();
        assert_eq!(views.len(), 1);
        // The accepted spec is clamped at registration.
        assert_eq!(views[0].spec.title.chars().count(), 32);
        let refused: Vec<(String, ViewError)> = registry
            .view_refusals()
            .into_iter()
            .map(|r| (r.view, r.reason))
            .collect();
        assert_eq!(
            refused,
            [
                ("none".to_owned(), ViewError::NoPanes),
                ("five".to_owned(), ViewError::TooManyPanes),
                ("ok".to_owned(), ViewError::Duplicate),
            ]
        );
        assert_eq!(ViewError::NoPanes.to_string(), "no panes");
        assert_eq!(ViewError::TooManyPanes.to_string(), "more than 4 panes");
        assert_eq!(
            ViewError::BadViewId.to_string(),
            "bad id (use a-z, 0-9, _ up to 32)"
        );
    }

    #[test]
    fn a_plugin_id_that_cannot_be_keyed_gets_no_views() {
        for bad in ["Acme.Notes", "script.my script", "a/b", ""] {
            let registry = PluginRegistry::new();
            let (_h, _n) = registry
                .register_view(bad, Arc::new(Fixed::new(vec![spec("hosts", 1)])))
                .unwrap();
            assert!(registry.views().is_empty(), "{bad}");
            let refused = registry.view_refusals();
            assert_eq!(refused.len(), 1, "{bad}");
            assert_eq!(refused[0].reason, ViewError::BadPluginId);
        }
    }

    #[test]
    fn eight_views_per_plugin_and_thirty_two_in_all() {
        let registry = PluginRegistry::new();
        let many: Vec<ViewSpec> = (0..MAX_VIEWS_PER_PLUGIN + 2)
            .map(|i| spec(&format!("v{i}"), 1))
            .collect();
        let (_first, _n) = registry
            .register_view("p0", Arc::new(Fixed::new(many)))
            .unwrap();
        assert_eq!(registry.views().len(), MAX_VIEWS_PER_PLUGIN);
        let refused = registry.view_refusals();
        assert_eq!(refused.len(), 2);
        assert!(refused.iter().all(|r| r.reason == ViewError::TooManyViews));
        assert_eq!(
            ViewError::TooManyViews.to_string(),
            "too many views (8 per plugin)"
        );
        // A second registration of the same plugin counts against the same
        // eight.
        let (_again, _n) = registry
            .register_view("p0", Arc::new(Fixed::new(vec![spec("late", 1)])))
            .unwrap();
        assert_eq!(registry.views().len(), MAX_VIEWS_PER_PLUGIN);

        // Fill up to 32 with other plugins, then one more is refused.
        let mut handles = Vec::new();
        for p in 1..(MAX_PLUGIN_VIEWS / MAX_VIEWS_PER_PLUGIN) {
            let specs: Vec<ViewSpec> = (0..MAX_VIEWS_PER_PLUGIN)
                .map(|i| spec(&format!("v{i}"), 1))
                .collect();
            handles.push(
                registry
                    .register_view(&format!("p{p}"), Arc::new(Fixed::new(specs)))
                    .unwrap(),
            );
        }
        assert_eq!(registry.views().len(), MAX_PLUGIN_VIEWS);
        let (over, _n) = registry
            .register_view("one.more", Arc::new(Fixed::new(vec![spec("v", 1)])))
            .unwrap();
        assert_eq!(registry.views().len(), MAX_PLUGIN_VIEWS);
        let last = registry.view_refusals().pop().unwrap();
        assert_eq!(last.plugin_id, "one.more");
        assert_eq!(last.reason, ViewError::TooManyPluginViews);
        assert_eq!(last.reason.to_string(), "too many plugin tabs (32)");
        // Room again once a plugin goes: the refused one must register
        // again to get it (a refusal is not a queue).
        drop(over);
        handles.pop();
        let (_ok, _n) = registry
            .register_view("one.more", Arc::new(Fixed::new(vec![spec("v", 1)])))
            .unwrap();
        assert!(registry.views().iter().any(|v| v.plugin_id == "one.more"));
    }

    #[test]
    fn a_taken_config_key_is_refused() {
        let registry = PluginRegistry::new();
        let (first, _n) = registry
            .register_view("acme.notes", Arc::new(Fixed::new(vec![spec("hosts", 1)])))
            .unwrap();
        // `acme-notes` writes the same `plugin-acme-notes-hosts` table.
        let (_second, _n) = registry
            .register_view(
                "acme-notes",
                Arc::new(Fixed::new(vec![spec("hosts", 1), spec("other", 1)])),
            )
            .unwrap();
        let ids: Vec<(String, String)> = registry
            .views()
            .into_iter()
            .map(|v| (v.plugin_id, v.spec.id.to_string()))
            .collect();
        assert_eq!(
            ids,
            [
                ("acme.notes".to_owned(), "hosts".to_owned()),
                ("acme-notes".to_owned(), "other".to_owned()),
            ]
        );
        let refused = registry.view_refusals();
        assert_eq!(refused.len(), 1);
        assert_eq!(
            refused[0].reason,
            ViewError::KeyTaken("acme.notes".to_owned())
        );
        drop(first);
    }

    #[test]
    fn invalidate_marks_a_view_once_and_wakes() {
        let registry = PluginRegistry::new();
        let (handle, notifier) = registry
            .register_view("acme.notes", Arc::new(Fixed::new(vec![spec("hosts", 1)])))
            .unwrap();
        let woken = Arc::new(AtomicU32::new(0));
        let w = woken.clone();
        registry.set_view_waker(Some(Arc::new(move || {
            w.fetch_add(1, Ordering::SeqCst);
        })));
        for _ in 0..5 {
            notifier.invalidate(&id("hosts"));
        }
        assert_eq!(woken.load(Ordering::SeqCst), 5);
        // Five calls, one model to fetch.
        assert_eq!(
            registry.take_dirty_views(),
            [("acme.notes".to_owned(), id("hosts"))]
        );
        assert!(registry.take_dirty_views().is_empty());
        // Ids nobody registered are bounded too.
        for i in 0..1000 {
            notifier.invalidate(&id(&format!("v{i}")));
        }
        assert!(registry.take_dirty_views().len() <= 2 * MAX_PLUGIN_VIEWS);
        // A notifier that outlives the registry does nothing.
        let clone = notifier.clone();
        registry.set_view_waker(None);
        drop(handle);
        drop(registry);
        clone.invalidate(&id("hosts"));
    }

    #[test]
    fn the_demo_view_follows_the_traffic() {
        let mut host = PluginHost::new(PluginRegistry::new());
        host.load(demo_plugin()).unwrap();
        let registry = host.registry().clone();
        let views = registry.views();
        assert_eq!(views.len(), 1);
        assert_eq!(views[0].plugin_id, "hexe.demo");
        assert_eq!(views[0].spec.id.as_str(), DEMO_VIEW_ID);
        assert_eq!(views[0].spec.panes.len(), 2);
        assert!(registry.view_refusals().is_empty());
        let view = id(DEMO_VIEW_ID);
        let empty = registry.view_model("hexe.demo", &view).unwrap();
        assert!(empty.panes[0].is_empty());
        assert!(!empty.panes[1].is_empty());

        let req = HttpMessage::request(REQ.to_vec());
        registry.on_request(&req, &cx());
        registry.on_request(&req, &cx());
        // The hook marked the view dirty, once.
        assert_eq!(
            registry.take_dirty_views(),
            [("hexe.demo".to_owned(), view.clone())]
        );
        let model = registry.view_model("hexe.demo", &view).unwrap();
        assert!(model.rev > empty.rev);
        let PaneModel::List { rows, .. } = &model.panes[0] else {
            panic!("a list");
        };
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].text(), "example.test  2");
        assert_eq!(
            model.status.as_ref().map(StyledLine::text).as_deref(),
            Some("1 host, 2 requests")
        );
        // Disabled and enabled again: the same plugin, the same counts, a
        // working notifier.
        host.disable("hexe.demo");
        assert!(registry.views().is_empty());
        host.enable("hexe.demo").unwrap();
        registry.on_request(&req, &cx());
        assert_eq!(registry.take_dirty_views().len(), 1);
        let model = registry.view_model("hexe.demo", &view).unwrap();
        assert_eq!(model.panes[0].len(), 1);
    }

    // ---- events and effects (TV4) ------------------------------------------

    /// A provider that answers every event with ten notices and a model
    /// with one good and one bad action; it counts its calls and can be
    /// told to panic.
    struct Chatty {
        calls: Arc<AtomicU32>,
        panic: bool,
    }

    impl ViewProvider for Chatty {
        fn view_specs(&self) -> Vec<ViewSpec> {
            vec![spec("hosts", 1)]
        }

        fn view_model(&self, _view: &ViewId) -> ViewModel {
            ViewModel::new(1, vec![PaneModel::list(Vec::new())])
        }

        fn on_view_event(&self, _view: &ViewId, event: ViewEvent) -> ViewResponse {
            self.calls.fetch_add(1, Ordering::SeqCst);
            assert!(!self.panic, "event handler exploded");
            let mut model = ViewModel::new(
                2,
                vec![PaneModel::list(vec![StyledLine::plain("r"); MAX_ROWS + 4])],
            );
            model.actions = vec![
                super::super::view::ActionDecl::new("ok", "Fine"),
                super::super::view::ActionDecl::new("app.quit", "Quit hexe"),
            ];
            let mut response = ViewResponse::model(model);
            for i in 0..10 {
                response = response.effect(ViewEffect::Notify(format!("{event:?} {i}")));
            }
            response
        }
    }

    fn invoke(id: &str) -> ViewEvent {
        ViewEvent::Invoke {
            action: ActionId(id.to_owned()),
        }
    }

    #[test]
    fn an_event_answer_is_clamped_before_it_leaves_the_registry() {
        let registry = PluginRegistry::new();
        let calls = Arc::new(AtomicU32::new(0));
        let _handle = registry
            .register_view(
                "acme.notes",
                Arc::new(Chatty {
                    calls: calls.clone(),
                    panic: false,
                }),
            )
            .unwrap();
        let view = id("hosts");
        // A deliberate event: eight effects at most, the model clamped,
        // the action with a bad id gone.
        let r = registry
            .view_event("acme.notes", &view, invoke("ok"))
            .unwrap();
        assert_eq!(r.effects.len(), MAX_EFFECTS);
        assert!(r.within_limits());
        let model = r.model.unwrap();
        assert_eq!(model.panes[0].len(), MAX_ROWS);
        assert_eq!(model.panes[0].truncated(), Some(Truncation::Rows));
        assert_eq!(model.actions.len(), 1);
        // Moving the selection, showing and leaving the tab: the model
        // arrives, the effects do not.
        for passive in [
            ViewEvent::Select { pane: 0, row: 1 },
            ViewEvent::Opened,
            ViewEvent::Closed,
        ] {
            let r = registry
                .view_event("acme.notes", &view, passive.clone())
                .unwrap();
            assert!(r.effects.is_empty(), "{passive:?}");
            assert!(r.model.is_some());
        }
        assert_eq!(calls.load(Ordering::SeqCst), 4);
        // An action id that is not one never reaches the plugin.
        let r = registry
            .view_event("acme.notes", &view, invoke("app.quit"))
            .unwrap();
        assert_eq!(r, ViewResponse::default());
        assert_eq!(calls.load(Ordering::SeqCst), 4);
        // No such view, no such plugin.
        assert_eq!(
            registry.view_event("acme.notes", &id("nope"), invoke("ok")),
            Err(ViewCallError::Gone)
        );
        assert_eq!(
            registry.view_event("someone.else", &view, invoke("ok")),
            Err(ViewCallError::Gone)
        );
        // A read-only view (the default method) answers nothing.
        let _plain = registry
            .register_view("acme.plain", Arc::new(Fixed::new(vec![spec("v", 1)])))
            .unwrap();
        assert_eq!(
            registry.view_event("acme.plain", &id("v"), invoke("ok")),
            Ok(ViewResponse::default())
        );
    }

    #[test]
    fn a_panic_in_an_event_handler_is_a_fault_not_a_crash() {
        let mut host = PluginHost::new(PluginRegistry::new());
        let registry = host.registry().clone();
        let calls = Arc::new(AtomicU32::new(0));
        let _handle = registry
            .register_view(
                "acme.bad",
                Arc::new(Chatty {
                    calls: calls.clone(),
                    panic: true,
                }),
            )
            .unwrap();
        let err = registry
            .view_event("acme.bad", &id("hosts"), invoke("ok"))
            .unwrap_err();
        assert_eq!(
            err,
            ViewCallError::Panicked("event handler exploded".to_owned())
        );
        // Disabled: not called again, its views are the faulted ones.
        assert_eq!(
            registry.view_event("acme.bad", &id("hosts"), invoke("ok")),
            Err(ViewCallError::Gone)
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(registry.views().is_empty());
        assert_eq!(registry.faulted_views().len(), 1);
        // The host has nothing loaded under that id; the fault is still
        // taken off the registry without a panic.
        let _ = host.poll_faults();
    }

    fn detail(model: &ViewModel, label: &str) -> Option<String> {
        let PaneModel::KeyValue { pairs, .. } = &model.panes[1] else {
            panic!("a key/value pane");
        };
        pairs
            .iter()
            .find(|(k, _)| k == label)
            .map(|(_, v)| v.text())
    }

    fn action<'a>(model: &'a ViewModel, id: &str) -> &'a super::super::view::ActionDecl {
        model
            .actions
            .iter()
            .find(|a| a.id.as_str() == id)
            .unwrap_or_else(|| panic!("action {id}"))
    }

    #[test]
    fn the_demo_view_answers_selection_activation_and_its_actions() {
        let mut host = PluginHost::new(PluginRegistry::new());
        host.load(demo_plugin()).unwrap();
        let registry = host.registry().clone();
        let view = id(DEMO_VIEW_ID);
        let event = |e: ViewEvent| registry.view_event("hexe.demo", &view, e).unwrap();

        // Its suggested keys are data on the spec.
        let spec = &registry.views()[0].spec;
        assert_eq!(
            spec.keys,
            [
                KeyHint::new("n", DEMO_ACTION_NOTE),
                KeyHint::new("s", DEMO_ACTION_RECAST),
            ]
        );

        // Nothing seen: every action is there, disabled, and says why.
        let empty = registry.view_model("hexe.demo", &view).unwrap();
        assert_eq!(empty.actions.len(), 3);
        for a in &empty.actions {
            assert!(!a.enabled, "{a:?}");
            assert_eq!(a.reason.as_deref(), Some("select a host"));
        }
        // Invoking one anyway asks for nothing.
        for id in [DEMO_ACTION_NOTE, DEMO_ACTION_RECAST, DEMO_ACTION_FLAG] {
            assert_eq!(event(invoke(id)), ViewResponse::default(), "{id}");
        }

        let get = |host: &str| {
            HttpMessage::request(format!("GET /cart HTTP/1.1\r\nHost: {host}\r\n\r\n").into_bytes())
        };
        registry.on_request(&get("shop.test"), &cx());
        registry.on_request(&get("api.shop.test:8080"), &cx());
        registry.on_request(&get("api.shop.test:8080"), &cx());

        // The first host is selected: the detail pane is about it.
        let first = registry.view_model("hexe.demo", &view).unwrap();
        assert_eq!(detail(&first, "host").as_deref(), Some("shop.test"));
        assert_eq!(first.panes[1].title(), Some("Host"));
        assert!(first.actions.iter().all(|a| a.enabled));

        // Selecting the second row changes the detail pane, with no effect.
        let r = event(ViewEvent::Select { pane: 0, row: 1 });
        assert!(r.effects.is_empty());
        let second = r.model.expect("a model");
        assert!(second.rev > first.rev);
        assert_eq!(
            detail(&second, "host").as_deref(),
            Some("api.shop.test:8080")
        );
        assert_eq!(detail(&second, "requests").as_deref(), Some("2"));
        assert_eq!(
            detail(&second, "last").as_deref(),
            Some("GET /cart HTTP/1.1")
        );
        // A selection past the end stands on the last row.
        let r = event(ViewEvent::Select { pane: 0, row: 99 });
        assert_eq!(
            detail(r.model.as_ref().unwrap(), "host").as_deref(),
            Some("api.shop.test:8080")
        );

        // Note this host: a notice and a new model with the mark.
        let r = event(invoke(DEMO_ACTION_NOTE));
        assert_eq!(
            r.effects,
            [ViewEffect::Notify("noted api.shop.test:8080".to_owned())]
        );
        let noted = r.model.expect("a model");
        assert_eq!(detail(&noted, "noted").as_deref(), Some("yes"));
        assert_eq!(action(&noted, DEMO_ACTION_NOTE).label, "Clear the note");
        let PaneModel::List { rows, .. } = &noted.panes[0] else {
            panic!("a list");
        };
        assert_eq!(rows[1].text(), "api.shop.test:8080  2  noted");

        // Activating a row (Enter, double click) flips its note too.
        let r = event(ViewEvent::Activate { pane: 0, row: 0 });
        assert_eq!(
            r.effects,
            [ViewEffect::Notify("noted shop.test".to_owned())]
        );
        assert_eq!(
            detail(r.model.as_ref().unwrap(), "host").as_deref(),
            Some("shop.test")
        );

        // Send to Recast: the bytes it saw and where the Host
        // header says they go. Nothing is sent by anyone.
        let r = event(invoke(DEMO_ACTION_RECAST));
        assert!(r.model.is_none());
        let [ViewEffect::SendToRecast(req)] = r.effects.as_slice() else {
            panic!("one request for Recast, got {:?}", r.effects);
        };
        assert_eq!(req.request, get("shop.test").as_bytes());
        assert_eq!(
            (req.host.as_str(), req.port, req.tls),
            ("shop.test", 443, true)
        );
        event(ViewEvent::Select { pane: 0, row: 1 });
        let r = event(invoke(DEMO_ACTION_RECAST));
        let [ViewEffect::SendToRecast(req)] = r.effects.as_slice() else {
            panic!("one request for Recast, got {:?}", r.effects);
        };
        assert_eq!(
            (req.host.as_str(), req.port, req.tls),
            ("api.shop.test", 8080, false)
        );

        // Record as a finding: a benign draft.
        let r = event(invoke(DEMO_ACTION_FLAG));
        let [ViewEffect::EmitFinding(f)] = r.effects.as_slice() else {
            panic!("one finding, got {:?}", r.effects);
        };
        assert_eq!(f.title, "Host seen: api.shop.test:8080");
        assert_eq!(f.severity, crate::findings::Severity::Info);

        // An action it does not have, and events it does not use.
        assert_eq!(event(invoke("nope")), ViewResponse::default());
        assert_eq!(event(ViewEvent::Opened), ViewResponse::default());
        assert_eq!(
            event(ViewEvent::Select { pane: 1, row: 0 }),
            ViewResponse::default()
        );
    }

    #[test]
    fn the_demo_view_disables_what_it_cannot_do_for_a_host() {
        let mut host = PluginHost::new(PluginRegistry::new());
        host.load(demo_plugin()).unwrap();
        let registry = host.registry().clone();
        let view = id(DEMO_VIEW_ID);
        // A Host header that is no host name, and a request too large to
        // keep.
        let odd = HttpMessage::request(b"GET / HTTP/1.1\r\nHost: a b/c\r\n\r\n".to_vec());
        registry.on_request(&odd, &cx());
        let mut big = b"POST / HTTP/1.1\r\nHost: big.test\r\n\r\n".to_vec();
        big.extend(std::iter::repeat_n(b'x', 20_000));
        registry.on_request(&HttpMessage::request(big), &cx());

        let model = registry.view_model("hexe.demo", &view).unwrap();
        let recast = action(&model, DEMO_ACTION_RECAST);
        assert!(!recast.enabled);
        assert_eq!(recast.reason.as_deref(), Some("no request kept"));
        assert!(action(&model, DEMO_ACTION_NOTE).enabled);
        assert_eq!(
            registry
                .view_event("hexe.demo", &view, invoke(DEMO_ACTION_RECAST))
                .unwrap(),
            ViewResponse::default()
        );
        let r = registry
            .view_event("hexe.demo", &view, ViewEvent::Select { pane: 0, row: 1 })
            .unwrap();
        let model = r.model.unwrap();
        assert_eq!(
            detail(&model, "last").as_deref(),
            Some("not kept (too large)")
        );
        assert!(!action(&model, DEMO_ACTION_RECAST).enabled);
    }
}
