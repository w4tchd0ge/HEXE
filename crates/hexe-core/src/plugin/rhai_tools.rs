//! Tools declared by a Rhai script (PC10, design §6.12): the script's maps
//! become the same core types a native plugin builds ([`ToolDecl`],
//! [`ToolOutput`]), and from there on the same code checks, mediates and
//! clamps them.
//!
//! ```text
//! fn tools()                      -> [ #{ id, title, hint, input, args: [ <field map> ] } ]
//! fn tool_run(id, input, args)    -> #{ lines: [ … ], findings: [ … ] }
//! ```
//!
//! - `input` follows the declaration: `#{ hosts: […] }`,
//!   `#{ exchanges: […] }`, `#{ text }` for `"selection"`, `#{}` for
//!   `"none"`. `args` is a map of field values, validated and filled by
//!   hexe against the declared fields before the script sees them.
//! - `tools()` failing or not returning an array fails the load, as a
//!   broken `commands()` does. An entry that is no map, has no text `id`,
//!   names an unknown `input` or carries a malformed argument is refused
//!   with its reason; the script's other tools stand.
//! - `tool_run` raising an error, running over its budget or returning
//!   something that is not a map panics inside the containment the
//!   registry runs every tool under: the plugin is disabled and the
//!   fault names why. A `lines` or `findings` key that is not an array
//!   is a wrong shape too; entries inside the arrays that are malformed
//!   are skipped, never faked.
//! - Both functions are pure data-in/data-out (decision 5): they use a
//!   fresh sandbox with an empty scope and no settings, secrets, stores,
//!   state or view callbacks. Every value comes from the explicit input or
//!   args, so PC8 can mirror them as JSON-RPC params/results. A hidden
//!   function call is an error, never a hidden read or write.

use std::sync::Arc;

use rhai::{Array, Dynamic, Map, AST};

use super::registry::Registrar;
use super::rhai_bridge::{call_pure, get_string, Budget, Script};
use super::tool::{ToolDecl, ToolError, ToolInput, ToolInputData, ToolOutput, ToolProvider};
use super::PluginError;

/// The functions a tool script defines, with their arities.
pub(super) const FUNCTIONS: &[(&str, usize)] = &[("tools", 0), ("tool_run", 3)];

/// The rules of a tool argument field map (the same reader settings and
/// operation arguments use).
const ARG: super::rhai_fields::FieldRules = super::rhai_fields::FieldRules {
    noun: "argument",
    max_text: crate::field::MAX_FIELD_TEXT,
};

/// Registers the tools `tools()` names. An answer that cannot be read
/// fails the load, as a broken `commands()` does.
pub(super) fn register(registrar: &Registrar<'_>, script: &Script) -> Result<(), PluginError> {
    let provider = RhaiTools::new(script).map_err(|reason| PluginError::Script {
        id: registrar.plugin_id().to_owned(),
        reason,
    })?;
    registrar.tool(Arc::new(provider))
}

/// A script's tools. Only the immutable code and its limits are retained:
/// unlike hook providers, this contains no store, settings or view links.
pub(super) struct RhaiTools {
    ast: Arc<AST>,
    budget: Budget,
    decls: Vec<ToolDecl>,
    refused: Vec<(String, ToolError)>,
}

impl RhaiTools {
    /// Calls the script's `tools()` in the isolated pure-data sandbox and
    /// reads what it declares; the error is the reason the load fails.
    pub(super) fn new(script: &Script) -> Result<Self, String> {
        let ast = Arc::clone(&script.ast);
        let budget = script.budget;
        let value = call_pure(&ast, budget, "tools", ())?;
        let arr = value
            .try_cast::<Array>()
            .ok_or_else(|| "tools() must return an array".to_owned())?;
        let (decls, refused) = parse_decls(arr);
        Ok(Self {
            ast,
            budget,
            decls,
            refused,
        })
    }
}

impl ToolProvider for RhaiTools {
    fn tools(&self) -> Vec<ToolDecl> {
        self.decls.clone()
    }

    fn refused_tools(&self) -> Vec<(String, ToolError)> {
        self.refused.clone()
    }

    fn run(&self, id: &str, input: &ToolInputData, args: &super::tool::ToolArgs) -> ToolOutput {
        let Some(decl) = self.decls.iter().find(|d| d.id == id) else {
            // The registry only calls a registered id, so this is a
            // bridge bug, not a script error; containment still holds.
            panic!("rhai tool_run: no declared tool \"{id}\"");
        };
        let input_map = input_map(decl.input, input, self.budget);
        let mut args_map = Map::new();
        for (key, value) in args {
            args_map.insert(
                key.as_str().into(),
                super::rhai_fields::field_dynamic(value),
            );
        }
        let value = match call_pure(
            &self.ast,
            self.budget,
            "tool_run",
            (id.to_owned(), input_map, args_map),
        ) {
            Ok(v) => v,
            // Contained by the registry: the plugin's fault.
            Err(e) => panic!("rhai tool_run: {e}"),
        };
        match parse_output(value) {
            Ok(output) => output,
            Err(e) => panic!("rhai tool_run: {e}"),
        }
    }
}

/// Reads the entries `tools()` returned: the declarations and, with
/// the id each was given, the entries that are not one.
fn parse_decls(arr: Array) -> (Vec<ToolDecl>, Vec<(String, ToolError)>) {
    let mut decls = Vec::new();
    let mut refused = Vec::new();
    // Rhai's array budget bounds this input. Do not take a second,
    // smaller prefix here: a malformed early entry must never hide a
    // valid tail. The registry applies the accepted-tool caps and accounts
    // for every refusal (with an explicit overflow row when its log fills).
    for entry in arr {
        match decl(entry) {
            Ok(d) => decls.push(d),
            Err((id, reason)) => refused.push((id, reason)),
        }
    }
    (decls, refused)
}

/// One declaration; the error is the id to list it under and why.
fn decl(entry: Dynamic) -> Result<ToolDecl, (String, ToolError)> {
    let Some(map) = entry.try_cast::<Map>() else {
        return Err(("?".to_owned(), ToolError::BadId));
    };
    let id = match map.get("id") {
        None => return Err(("?".to_owned(), ToolError::BadId)),
        Some(_) => get_string(&map, "id").ok_or_else(|| {
            (
                "?".to_owned(),
                ToolError::BadArg("id is a string".to_owned()),
            )
        })?,
    };
    let bad = |reason: String| (id.clone(), ToolError::BadArg(reason));
    // An absent optional string is defaulted; a present value of another
    // type is a malformed entry, not an absent value.
    let text = |key: &str| -> Result<String, (String, ToolError)> {
        match map.get(key) {
            None => Ok(String::new()),
            Some(_) => get_string(&map, key).ok_or_else(|| bad(format!("{key} is a string"))),
        }
    };
    let title = text("title")?;
    let hint = text("hint")?;
    let input = match map.get("input") {
        None => ToolInput::None,
        Some(_) => {
            let name =
                get_string(&map, "input").ok_or_else(|| bad("input is a string".to_owned()))?;
            ToolInput::parse(&name).ok_or_else(|| {
                bad(format!(
                    "input is \"hosts\", \"exchanges\", \"selection\" or \"none\", not \"{name}\""
                ))
            })?
        }
    };
    let args = match map.get("args") {
        None => Vec::new(),
        Some(d) => {
            let arr = d
                .clone()
                .try_cast::<Array>()
                .ok_or_else(|| bad("args is an array of field maps".to_owned()))?;
            let mut out = Vec::with_capacity(arr.len());
            for (i, item) in arr.into_iter().enumerate() {
                let Some(field) = item.try_cast::<Map>() else {
                    return Err(bad(format!("argument #{}: not a map", i + 1)));
                };
                out.push(super::rhai_fields::field_spec(&field, &ARG).map_err(&bad)?);
            }
            out
        }
    };
    Ok(ToolDecl {
        id,
        title,
        hint,
        input,
        args,
    })
}

/// The `input` map a `tool_run` gets, shaped by the declaration and
/// capped to the script's string and array budgets.
fn input_map(kind: ToolInput, input: &ToolInputData, budget: Budget) -> Map {
    let mut map = Map::new();
    let strings = |list: &[String]| -> Dynamic {
        Dynamic::from_array(
            list.iter()
                .take(budget.max_array_size)
                .map(|s| capped(s, budget).into())
                .collect(),
        )
    };
    match kind {
        ToolInput::Hosts => {
            map.insert("hosts".into(), strings(&input.hosts));
        }
        ToolInput::Exchanges => {
            map.insert("exchanges".into(), strings(&input.exchanges));
        }
        ToolInput::Selection => {
            map.insert(
                "text".into(),
                capped(input.selection.as_deref().unwrap_or_default(), budget).into(),
            );
        }
        ToolInput::None => {}
    }
    map
}

/// `text` cut to the script's string budget on a character boundary.
fn capped(text: &str, budget: Budget) -> String {
    if text.len() <= budget.max_string_size {
        return text.to_owned();
    }
    let mut end = budget.max_string_size;
    while !text.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    text.get(..end).unwrap_or_default().to_owned()
}

/// Reads `tool_run`'s answer: `#{ lines: [ … ], findings: [ … ] }`.
/// A key that is present but not an array is a wrong shape (the
/// plugin's fault); malformed entries inside the arrays are skipped.
fn parse_output(value: Dynamic) -> Result<ToolOutput, String> {
    let map = value
        .try_cast::<Map>()
        .ok_or_else(|| "tool_run must return a map #{ lines, findings }".to_owned())?;
    let lines = match map.get("lines") {
        None => Vec::new(),
        Some(d) => {
            let arr = d
                .clone()
                .try_cast::<Array>()
                .ok_or_else(|| "tool_run: lines is an array of strings".to_owned())?;
            arr.into_iter()
                .filter_map(|d| d.into_string().ok())
                .collect()
        }
    };
    let findings = match map.get("findings") {
        None => Vec::new(),
        Some(d) => {
            let arr = d
                .clone()
                .try_cast::<Array>()
                .ok_or_else(|| "tool_run: findings is an array of finding maps".to_owned())?;
            super::rhai_bridge::parse_findings(arr)
        }
    };
    Ok(ToolOutput { lines, findings })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use crate::field::FieldValue;
    use crate::plugin::package::read_package;
    use crate::plugin::rhai_bridge::{load_rhai, load_rhai_with, Budget};
    use crate::plugin::tests::unhurried;
    use crate::plugin::{
        is_budget_fault, ApiVersion, DeclaredField, Plugin, PluginAccess, PluginHost, PluginMeta,
        PluginRegistry, Surface, ToolArgs, ToolCallError, ViewEvent, ViewId, API_VERSION,
    };
    use crate::tools::AlwaysAllow;

    fn meta(id: &str) -> PluginMeta {
        PluginMeta {
            id: id.to_owned(),
            name: id.to_owned(),
            version: "1".to_owned(),
            api_version: API_VERSION,
            description: String::new(),
        }
    }

    fn script(id: &str, source: &str) -> Arc<dyn Plugin> {
        load_rhai(meta(id), source, unhurried()).expect("the script compiles")
    }

    const SCRIPT: &str = r#"
fn tools() {
    [
        #{ id: "permute", title: "Permute subdomains", hint: "words per host",
           input: "hosts",
           args: [#{ key: "words", label: "Words", kind: "list", item: "text", max_items: 8 },
                  #{ key: "limit", label: "Limit", kind: "int", min: 1, max: 100, "default": 2 }] },
        #{ id: "echo", title: "Echo selection", input: "selection" },
        #{ id: "rows", title: "Rows", input: "exchanges" },
        #{ id: "plain", title: "Plain" },
        #{ id: "loop", title: "Spin" },
        #{ id: "Bad!", title: "Bad" },
        #{ title: "no id" },
        42,
        #{ id: "badinput", title: "Bad input", input: "everything" },
        #{ id: "badarg", title: "Bad arg", args: [#{ key: "A B", label: "x" }] },
        #{ id: "badargs", title: "Bad args", args: 42 },
    ]
}

fn tool_run(id, input, args) {
    if id == "permute" {
        let out = [];
        for h in input.hosts {
            for w in args.words {
                if out.len() >= args.limit { break; }
                out.push(w + "." + h);
            }
        }
        return #{ lines: out, findings: [#{ title: "permed", severity: "low", detail: "d" }] };
    }
    if id == "echo" { return #{ lines: [input.text] }; }
    if id == "rows" { return #{ lines: input.exchanges }; }
    if id == "plain" { return #{ lines: ["no input"] }; }
    if id == "loop" { loop { } }
    #{ lines: ["unreachable"] }
}
"#;

    fn input() -> ToolInputData {
        ToolInputData {
            hosts: vec!["a.test".to_owned(), "b.test".to_owned()],
            exchanges: vec!["#1".to_owned(), "#2".to_owned()],
            selection: Some("selected text".to_owned()),
        }
    }

    #[test]
    fn a_bare_script_declares_and_runs_tools() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        host.load(script("script.tools", SCRIPT)).unwrap();
        let listed: Vec<String> = registry.tools().into_iter().map(|t| t.decl.id).collect();
        assert_eq!(listed, ["permute", "echo", "rows", "plain", "loop"]);
        // The unreadable entries come first (in array order), then the
        // declarations the registry refused (in array order).
        let refused: Vec<(String, String)> = registry
            .tool_refusals()
            .into_iter()
            .map(|r| (r.id, r.reason.to_string()))
            .collect();
        assert_eq!(
            refused,
            [
                ("?".to_owned(), "bad id (use a-z, 0-9, _ up to 32)".to_owned()),
                ("?".to_owned(), "bad id (use a-z, 0-9, _ up to 32)".to_owned()),
                (
                    "badinput".to_owned(),
                    "bad argument: input is \"hosts\", \"exchanges\", \"selection\" or \"none\", not \"everything\"".to_owned()
                ),
                (
                    "badargs".to_owned(),
                    "bad argument: args is an array of field maps".to_owned()
                ),
                ("Bad!".to_owned(), "bad id (use a-z, 0-9, _ up to 32)".to_owned()),
                (
                    "badarg".to_owned(),
                    "bad argument: the key is 1 to 32 of a-z, 0-9 and _".to_owned()
                ),
            ]
        );
        // The declared argument specs came through the shared field reader.
        let permute = registry
            .tools()
            .into_iter()
            .find(|t| t.decl.id == "permute")
            .unwrap();
        assert_eq!(permute.decl.input, ToolInput::Hosts);
        assert_eq!(permute.decl.args.len(), 2);
        assert_eq!(permute.decl.args[0].key, "words");
        // A run gets the input map its declaration names and the args.
        let mut args = ToolArgs::new();
        args.insert(
            "words".to_owned(),
            FieldValue::List(vec![
                FieldValue::Text("www".to_owned()),
                FieldValue::Text("api".to_owned()),
            ]),
        );
        let output = registry
            .run_tool("script.tools", "permute", &input(), &args, &AlwaysAllow)
            .unwrap();
        // The default limit (2) was filled by hexe.
        assert_eq!(output.lines, ["www.a.test", "api.a.test"]);
        assert_eq!(output.findings.len(), 1);
        assert_eq!(output.findings[0].title, "permed");
        // The other input shapes.
        let output = registry
            .run_tool(
                "script.tools",
                "echo",
                &input(),
                &ToolArgs::new(),
                &AlwaysAllow,
            )
            .unwrap();
        assert_eq!(output.lines, ["selected text"]);
        let output = registry
            .run_tool(
                "script.tools",
                "rows",
                &input(),
                &ToolArgs::new(),
                &AlwaysAllow,
            )
            .unwrap();
        assert_eq!(output.lines, ["#1", "#2"]);
        let output = registry
            .run_tool(
                "script.tools",
                "plain",
                &input(),
                &ToolArgs::new(),
                &AlwaysAllow,
            )
            .unwrap();
        assert_eq!(output.lines, ["no input"]);
        // An argument outside its field is refused; the plugin stands.
        let mut bad = ToolArgs::new();
        bad.insert("limit".to_owned(), FieldValue::Int(500));
        assert!(matches!(
            registry.run_tool("script.tools", "permute", &input(), &bad, &AlwaysAllow),
            Err(ToolCallError::BadArg(_))
        ));
        assert!(!registry.is_disabled("script.tools"));
        assert_eq!(host.poll_faults(), 0);
    }

    #[test]
    fn a_script_with_tools_needs_tool_run_and_an_array() {
        let missing = load_rhai(meta("script.half"), "fn tools() { [] }", Budget::default());
        let Err(PluginError::Script { reason, .. }) = missing else {
            panic!("refused at load");
        };
        assert!(reason.contains("tool_run"), "{reason}");
        assert!(reason.contains("3 arguments"), "{reason}");
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let broken = script(
            "script.broken",
            "fn tools() { 42 }\nfn tool_run(id, input, args) { () }",
        );
        let err = host.load(broken).unwrap_err();
        assert!(err.to_string().contains("must return an array"), "{err}");
        assert!(registry.tools().is_empty());
        // A script that defines only tool_run is no tools surface.
        let none = load_rhai(
            meta("script.none"),
            "fn tool_run(id, input, args) { () }",
            Budget::default(),
        );
        let Err(PluginError::Script { reason, .. }) = none else {
            panic!("refused at load");
        };
        assert!(reason.contains("defines none of"), "{reason}");
    }

    #[test]
    fn an_overrun_faults_the_plugin_only() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        host.load(script("script.tools", SCRIPT)).unwrap();
        host.load(script(
            "script.other",
            "fn tools() { [#{ id: \"ok\", title: \"Ok\" }] }\n\
             fn tool_run(id, input, args) { #{ lines: [\"fine\"] } }",
        ))
        .unwrap();
        // `loop` never returns: the budget stops it, contained.
        let Err(ToolCallError::Panicked(msg)) = registry.run_tool(
            "script.tools",
            "loop",
            &input(),
            &ToolArgs::new(),
            &AlwaysAllow,
        ) else {
            panic!("a runaway tool is stopped");
        };
        assert!(is_budget_fault(&msg), "{msg}");
        let faults = registry.take_faults();
        assert_eq!(faults.len(), 1);
        assert_eq!(faults[0].surface, Surface::Tool);
        assert_eq!(faults[0].plugin_id, "script.tools");
        // The faulted plugin's tools are listed as faulted and never run.
        assert!(registry
            .tools()
            .iter()
            .filter(|t| t.plugin_id == "script.tools")
            .all(|t| t.faulted));
        assert_eq!(
            registry.run_tool(
                "script.tools",
                "plain",
                &input(),
                &ToolArgs::new(),
                &AlwaysAllow
            ),
            Err(ToolCallError::Gone)
        );
        // The other plugin runs.
        let output = registry
            .run_tool(
                "script.other",
                "ok",
                &input(),
                &ToolArgs::new(),
                &AlwaysAllow,
            )
            .unwrap();
        assert_eq!(output.lines, ["fine"]);
    }

    #[test]
    fn a_wrong_shape_answer_faults_like_a_script_error() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        // One plugin per wrong shape: a fault disables its plugin.
        for (id, body) in [
            ("script.shape", "42"),
            ("script.badlines", "#{ lines: \"not an array\" }"),
            ("script.badfindings", "#{ findings: 42 }"),
        ] {
            let source = format!(
                "fn tools() {{ [#{{ id: \"t\", title: \"T\" }}] }}\n\
                 fn tool_run(id, input, args) {{ {body} }}"
            );
            host.load(script(id, &source)).unwrap();
            let Err(ToolCallError::Panicked(msg)) =
                registry.run_tool(id, "t", &input(), &ToolArgs::new(), &AlwaysAllow)
            else {
                panic!("a wrong shape is contained and reported");
            };
            assert!(msg.contains("tool_run"), "{id}: {msg}");
            assert!(registry.is_disabled(id), "{id}");
            assert_eq!(
                registry.run_tool(id, "t", &input(), &ToolArgs::new(), &AlwaysAllow),
                Err(ToolCallError::Gone)
            );
        }
        assert_eq!(registry.take_faults().len(), 3);
    }

    #[test]
    fn the_api_version_is_at_least_one_eight() {
        // PC10 took 1.8; ST6 took 1.9 (additive: a 1.8 plugin still loads).
        assert!(ApiVersion::new(1, 8).compatible_with(API_VERSION));
    }

    /// The shipped example (docs/examples/plugins/host-permutator/) loads
    /// and its tool runs over the mediated hosts input.
    #[test]
    fn the_host_permutator_example_declares_and_runs() {
        let source = include_str!("../../../../docs/examples/plugins/host-permutator/main.rhai");
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        host.load(script("example.host-permutator", source))
            .unwrap();
        let listed: Vec<(String, ToolInput)> = registry
            .tools()
            .into_iter()
            .map(|t| (t.decl.id, t.decl.input))
            .collect();
        assert_eq!(listed, [("permute".to_owned(), ToolInput::Hosts)]);
        assert!(registry.tool_refusals().is_empty());
        let input = ToolInputData {
            hosts: vec!["a.test".to_owned()],
            exchanges: Vec::new(),
            selection: None,
        };
        // No settings section (a bare load): the built-in word list, cut
        // by the default limit argument hexe fills.
        let output = registry
            .run_tool(
                "example.host-permutator",
                "permute",
                &input,
                &ToolArgs::new(),
                &AlwaysAllow,
            )
            .unwrap();
        assert_eq!(
            output.lines,
            ["www.a.test", "api.a.test", "dev.a.test", "test.a.test"]
        );
        assert_eq!(host.poll_faults(), 0);
    }

    #[test]
    fn wrong_typed_declaration_fields_refuse_only_their_entries() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let source = r#"
fn tools() {
    [
        #{ id: "defaults" },
        #{ id: "badtitle", title: 42 },
        #{ id: "badhint", hint: #{} },
        #{ id: "badinput", input: 42 },
        #{ id: 42, title: "Bad id" },
        #{ id: "tail", title: "Tail" },
    ]
}
fn tool_run(id, input, args) { #{ lines: [id], findings: [] } }
"#;
        host.load(script("script.types", source)).unwrap();
        let ids: Vec<String> = registry
            .tools()
            .into_iter()
            .map(|tool| tool.decl.id)
            .collect();
        assert_eq!(ids, ["defaults", "tail"]);
        let refusals = registry.tool_refusals();
        assert_eq!(refusals.len(), 4, "{refusals:?}");
        for row in &refusals {
            assert!(matches!(row.reason, ToolError::BadArg(_)), "{row:?}");
        }
        assert!(refusals.iter().any(|row| {
            row.id == "badtitle"
                && row.reason.to_string().contains("title")
                && row.reason.to_string().contains("string")
        }));
        assert!(refusals.iter().any(|row| {
            row.id == "badhint"
                && row.reason.to_string().contains("hint")
                && row.reason.to_string().contains("string")
        }));
        assert!(refusals.iter().any(|row| {
            row.id == "badinput"
                && row.reason.to_string().contains("input")
                && row.reason.to_string().contains("string")
        }));
        assert!(refusals.iter().any(|row| {
            row.id == "?"
                && row.reason.to_string().contains("id")
                && row.reason.to_string().contains("string")
        }));
        let output = registry
            .run_tool(
                "script.types",
                "tail",
                &ToolInputData::default(),
                &ToolArgs::new(),
                &AlwaysAllow,
            )
            .unwrap();
        assert_eq!(output.lines, ["tail"]);
        assert_eq!(host.poll_faults(), 0);
    }

    #[test]
    fn declarations_past_the_old_prefix_are_processed_and_counted() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let mut source = "fn tools() { [".to_owned();
        for _ in 0..70 {
            source.push_str("42,");
        }
        source.push_str(
            "#{ id: \"tail\", title: \"Tail\" }] }\n\
             fn tool_run(id, input, args) { #{ lines: [id], findings: [] } }",
        );
        host.load(script("script.tail", &source)).unwrap();
        let ids: Vec<String> = registry
            .tools()
            .into_iter()
            .map(|tool| tool.decl.id)
            .collect();
        assert_eq!(ids, ["tail"], "the valid tail must not be truncated");
        let rows = registry.tool_refusals();
        assert_eq!(rows.len(), 64, "the refusal log stays bounded");
        let ordinary = rows
            .iter()
            .filter(|row| !matches!(&row.reason, ToolError::RefusalOverflow(_)))
            .count();
        let overflow: Vec<usize> = rows
            .iter()
            .filter_map(|row| match &row.reason {
                ToolError::RefusalOverflow(count) => Some(*count),
                _ => None,
            })
            .collect();
        assert_eq!(ordinary, 63);
        assert_eq!(overflow, [7]);
        assert_eq!(ordinary + overflow.iter().sum::<usize>(), 70);
        let output = registry
            .run_tool(
                "script.tail",
                "tail",
                &ToolInputData::default(),
                &ToolArgs::new(),
                &AlwaysAllow,
            )
            .unwrap();
        assert_eq!(output.lines, ["tail"]);
    }

    #[test]
    fn malformed_output_elements_skip_but_outer_shapes_still_fault() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let source = r#"
fn tools() { [#{ id: "t", title: "T" }] }
fn tool_run(id, input, args) {
    #{ lines: ["keep", 42, "also"],
       findings: [42, #{ title: "ok" }, #{ title: 42 }, #{ title: "also", detail: "d" }] }
}
"#;
        host.load(script("script.elements", source)).unwrap();
        let output = registry
            .run_tool(
                "script.elements",
                "t",
                &ToolInputData::default(),
                &ToolArgs::new(),
                &AlwaysAllow,
            )
            .unwrap();
        assert_eq!(output.lines, ["keep", "also"]);
        let titles: Vec<String> = output
            .findings
            .into_iter()
            .map(|finding| finding.title)
            .collect();
        assert_eq!(titles, ["ok", "also"]);
        assert!(!registry.is_disabled("script.elements"));
        assert_eq!(host.poll_faults(), 0);
    }

    #[test]
    fn tool_declarations_cannot_read_hidden_settings() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let source = r#"
fn settings() {
    #{ title: "S", fields: [#{ key: "words", label: "Words", kind: "text", "default": "hidden" }] }
}
fn tools() { [#{ id: "t", title: setting("words") }] }
fn tool_run(id, input, args) { #{ lines: [], findings: [] } }
"#;
        let err = host.load(script("script.declpure", source)).unwrap_err();
        assert!(err.to_string().contains("setting"), "{err}");
        assert!(registry.tools().is_empty());
    }

    #[test]
    fn tool_calls_are_isolated_from_hook_state_stores_settings_and_views() {
        let registry = PluginRegistry::new();
        let mut host = PluginHost::new(registry.clone());
        let source = r#"
fn settings() {
    #{ title: "S", fields: [#{ key: "words", label: "Words", kind: "text", "default": "default" }] }
}
fn tools() {
    [#{ id: "pure", title: "Pure", args: [
        #{ key: "value", label: "Value", kind: "text", "default": "explicit" }
    ] }]
}
fn tool_run(id, input, args) {
    let lines = [args.value];
    try { lines.push(setting("words")); } catch (e) { lines.push("setting-blocked"); }
    try { lines.push(state_get("hidden")); } catch (e) { lines.push("state-blocked"); }
    try { lines.push(store_get("user", "hidden")); } catch (e) { lines.push("store-blocked"); }
    try { lines.push(setting_secret("words")); } catch (e) { lines.push("secret-blocked"); }
    try { state_set("hidden", "tool"); } catch (e) { lines.push("state-write-blocked"); }
    try { store_set("user", "hidden", "tool"); } catch (e) { lines.push("store-write-blocked"); }
    #{ lines: lines, findings: [] }
}
fn views() { [#{ id: "v", title: "V", panes: [#{ title: "P", kind: "text" }] }] }
fn view(id) {
    #{ status: `${setting("words")}|${state_get("hidden")}|${store_get("user", "hidden")}`,
       panes: [#{ kind: "text", lines: [] }] }
}
fn on_view_event(id, ev) {
    if ev.kind == "opened" {
        state_set("hidden", "before");
        store_set("user", "hidden", "before");
    }
    ()
}
"#;
        host.load(script("script.pure", source)).unwrap();
        let key = registry.registered_settings()[0].key.clone();
        let mut values = toml::Table::new();
        values.insert(
            "words".to_owned(),
            toml::Value::String("changed".to_owned()),
        );
        assert!(registry.set_values(&key, values).is_empty());
        let view = ViewId::new("v").unwrap();
        registry
            .view_event("script.pure", &view, ViewEvent::Opened)
            .unwrap();
        let status = || {
            registry
                .view_model("script.pure", &view)
                .unwrap()
                .status
                .as_ref()
                .map(|line| line.text())
                .unwrap_or_default()
        };
        let before = status();
        assert_eq!(before, "changed|before|before");
        let _ = registry.take_dirty_views();
        let wakes = Arc::new(AtomicUsize::new(0));
        let worker_wakes = Arc::clone(&wakes);
        registry.set_view_waker(Some(Arc::new(move || {
            worker_wakes.fetch_add(1, Ordering::SeqCst);
        })));
        let mut args = ToolArgs::new();
        args.insert("value".to_owned(), FieldValue::Text("explicit".to_owned()));
        let output = registry
            .run_tool(
                "script.pure",
                "pure",
                &ToolInputData::default(),
                &args,
                &AlwaysAllow,
            )
            .unwrap();
        assert_eq!(
            output.lines,
            [
                "explicit",
                "setting-blocked",
                "state-blocked",
                "store-blocked",
                "secret-blocked",
                "state-write-blocked",
                "store-write-blocked",
            ]
        );
        // No notifier or dirty-view callback belongs to a pure tool call.
        assert_eq!(wakes.load(Ordering::SeqCst), 0);
        assert!(registry.take_dirty_views().is_empty());
        // Neither the attempted writes nor the hidden reads changed the
        // hook-visible settings/state/store snapshot.
        assert_eq!(status(), before);
        assert_eq!(wakes.load(Ordering::SeqCst), 0);
        assert_eq!(
            registry
                .settings_handle("script.pure")
                .and_then(|handle| handle.get("words")),
            Some(FieldValue::Text("changed".to_owned()))
        );
        assert!(registry.take_faults().is_empty());
    }

    #[test]
    fn host_permutator_directory_package_uses_explicit_args_not_manifest_settings() {
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/examples/plugins/host-permutator");
        let package = read_package(&dir, "host-permutator").unwrap();
        let manifest = package.manifest.clone();
        assert!(manifest.settings.is_some());
        let meta = PluginMeta {
            id: manifest.id.clone(),
            name: manifest.name.clone(),
            version: manifest.version.clone(),
            api_version: manifest.api,
            description: manifest.description.clone(),
        };
        let plugin = load_rhai_with(
            meta,
            package.entry_source().unwrap(),
            unhurried(),
            manifest.settings.clone(),
        )
        .unwrap();
        let registry = PluginRegistry::new();
        registry.set_access(
            &manifest.id,
            PluginAccess::manifest(
                manifest.capabilities.clone(),
                Vec::new(),
                manifest.settings.as_ref().map(DeclaredField::all),
                Vec::new(),
            ),
        );
        let mut host = PluginHost::new(registry.clone());
        host.load(plugin).unwrap();
        let section = registry.registered_settings();
        assert_eq!(section.len(), 1);
        let key = section[0].key.clone();
        let mut values = toml::Table::new();
        values.insert(
            "words".to_owned(),
            toml::Value::String("manifest,hidden".to_owned()),
        );
        assert!(registry.set_values(&key, values).is_empty());
        let input = ToolInputData {
            hosts: vec!["a.test".to_owned()],
            ..ToolInputData::default()
        };
        let mut args = ToolArgs::new();
        args.insert("words".to_owned(), FieldValue::Text("one,two".to_owned()));
        args.insert("limit".to_owned(), FieldValue::Int(8));
        let output = registry
            .run_tool(&manifest.id, "permute", &input, &args, &AlwaysAllow)
            .unwrap();
        assert_eq!(output.lines, ["one.a.test", "two.a.test"]);
        // Changing the hidden manifest value and running again still uses
        // only the new explicit argument, never the setting.
        let mut changed = toml::Table::new();
        changed.insert(
            "words".to_owned(),
            toml::Value::String("changed,hidden".to_owned()),
        );
        assert!(registry.set_values(&key, changed).is_empty());
        args.insert("words".to_owned(), FieldValue::Text("three".to_owned()));
        let output = registry
            .run_tool(&manifest.id, "permute", &input, &args, &AlwaysAllow)
            .unwrap();
        assert_eq!(output.lines, ["three.a.test"]);
        assert_eq!(
            registry
                .settings_handle(&manifest.id)
                .and_then(|handle| handle.get("words")),
            Some(FieldValue::Text("changed,hidden".to_owned()))
        );
        assert!(registry.take_faults().is_empty());
    }
}
