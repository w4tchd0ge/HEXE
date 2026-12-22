//! The texts HEXE sends to the Tier-3 models: role rules for the planner and
//! the worker, the closing safety rules, the setup stage's instructions, the
//! note in front of a framed tool result, and the descriptions of the setup
//! tools.
//!
//! They are HEXE's own, written clean-room on 2026-12-22 (item AT-CLEAN; the
//! history is in `docs/design/decisions.md`). Each text lives once, as a file
//! under `prompt_texts/`; everything else refers to the constant here. To
//! change a text, edit its file: no test repeats the wording. The tests check
//! what a model depends on instead: that every tool, argument and value a text
//! names exists for the role that reads it, that stated limits are the real
//! ones, and that the texts stay small, because they go out with every request.
//!
//! Pure data and pure functions: nothing here calls a model or the network.

use crate::apprentice::role::Role;

/// Planner: how to choose and word the next steps.
pub const PLANNER_STEPS: &str = include_str!("prompt_texts/planner_steps.txt");

/// Worker: its reply and time limits.
pub const WORKER_LIMITS: &str = include_str!("prompt_texts/worker_limits.txt");
/// Worker: what to do when a call is dropped, denied or impossible.
pub const WORKER_BLOCKED: &str = include_str!("prompt_texts/worker_blocked.txt");
/// Worker: how to record results with `write_fact`.
pub const WORKER_RECORDING: &str = include_str!("prompt_texts/worker_recording.txt");
/// Worker: doubting a suspected weakness before reporting it.
pub const WORKER_DOUBT: &str = include_str!("prompt_texts/worker_doubt.txt");
/// Worker: what a `report_finding` call must hold.
pub const WORKER_FINDING: &str = include_str!("prompt_texts/worker_finding.txt");

/// Planner: the closing safety rules, last in its system message.
pub const PLANNER_CLOSING: &str = include_str!("prompt_texts/closing_planner.txt");
/// Worker: the closing safety rules, last of HEXE's fixed text (only the
/// assigned step follows).
pub const WORKER_CLOSING: &str = include_str!("prompt_texts/closing_worker.txt");

/// The line in front of a framed tool result ([`super::envelope`]).
pub const TOOL_OUTPUT_NOTE: &str = include_str!("prompt_texts/tool_output_note.txt");

/// The whole system message of the setup stage ([`super::decompose`]).
pub const SETUP: &str = include_str!("prompt_texts/setup.txt");

/// Tool-list texts of the three setup tools (`tools::DECOMPOSE_TOOLS`).
pub mod setup_tools {
    /// `set_goals`: the tool.
    pub const SET_GOALS: &str = include_str!("prompt_texts/tools/set_goals.txt");
    /// `set_goals`: `goals`.
    pub const SET_GOALS_GOALS: &str = include_str!("prompt_texts/tools/set_goals.goals.txt");
    /// `set_goals`: a goal's `text`.
    pub const SET_GOALS_TEXT: &str = include_str!("prompt_texts/tools/set_goals.text.txt");
    /// `set_goals`: a goal's `kind`.
    pub const SET_GOALS_KIND: &str = include_str!("prompt_texts/tools/set_goals.kind.txt");
    /// `set_goals`: a goal's `target_count`.
    pub const SET_GOALS_TARGET_COUNT: &str =
        include_str!("prompt_texts/tools/set_goals.target_count.txt");
    /// `set_constraints`: the tool.
    pub const SET_CONSTRAINTS: &str = include_str!("prompt_texts/tools/set_constraints.txt");
    /// `set_constraints`: `constraints`.
    pub const SET_CONSTRAINTS_CONSTRAINTS: &str =
        include_str!("prompt_texts/tools/set_constraints.constraints.txt");
    /// `set_constraints`: a constraint's `kind`.
    pub const SET_CONSTRAINTS_KIND: &str =
        include_str!("prompt_texts/tools/set_constraints.kind.txt");
    /// `set_constraints`: a constraint's `value`.
    pub const SET_CONSTRAINTS_VALUE: &str =
        include_str!("prompt_texts/tools/set_constraints.value.txt");
    /// `add_test_scope`: the tool.
    pub const ADD_TEST_SCOPE: &str = include_str!("prompt_texts/tools/add_test_scope.txt");
    /// `add_test_scope`: `scope`.
    pub const ADD_TEST_SCOPE_SCOPE: &str =
        include_str!("prompt_texts/tools/add_test_scope.scope.txt");
}

/// The closing safety rules for a Tier-3 role. Any other role never asks; it
/// would get the worker's, the wider of the two.
pub fn closing_rules(role: Role) -> &'static str {
    match role {
        Role::Planner => PLANNER_CLOSING,
        _ => WORKER_CLOSING,
    }
}

/// The worker's role rules in reading order, separated by blank lines.
pub fn worker_role_body() -> String {
    [
        WORKER_LIMITS,
        WORKER_BLOCKED,
        WORKER_RECORDING,
        WORKER_DOUBT,
        WORKER_FINDING,
    ]
    .join("\n\n")
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::collections::BTreeSet;

    use serde_json::Value;

    use super::super::envelope::MARKER_WORD;
    use super::super::orchestrator::{MAX_WORKERS, WORKER_DEADLINE};
    use super::super::planner::planner_offer;
    use super::super::store::Provenance;
    use super::super::worker::{worker_offer, WORKER_MAX_ROUNDS};
    use super::*;
    use crate::apprentice::driver::prompt::system_prompt;
    use crate::apprentice::tier::Tier;
    use crate::apprentice::tools::{self, offered, SendOutcome, ToolDef};

    /// Every text a model reads, by name, for the checks that hold for all.
    fn all() -> Vec<(&'static str, &'static str)> {
        let mut v = role_texts();
        v.push(("tool_output_note", TOOL_OUTPUT_NOTE));
        v.extend(tool_texts());
        v
    }

    fn role_texts() -> Vec<(&'static str, &'static str)> {
        vec![
            ("planner_steps", PLANNER_STEPS),
            ("worker_limits", WORKER_LIMITS),
            ("worker_blocked", WORKER_BLOCKED),
            ("worker_recording", WORKER_RECORDING),
            ("worker_doubt", WORKER_DOUBT),
            ("worker_finding", WORKER_FINDING),
            ("closing_planner", PLANNER_CLOSING),
            ("closing_worker", WORKER_CLOSING),
            ("setup", SETUP),
        ]
    }

    fn tool_texts() -> Vec<(&'static str, &'static str)> {
        use setup_tools::*;
        vec![
            ("set_goals", SET_GOALS),
            ("set_goals.goals", SET_GOALS_GOALS),
            ("set_goals.text", SET_GOALS_TEXT),
            ("set_goals.kind", SET_GOALS_KIND),
            ("set_goals.target_count", SET_GOALS_TARGET_COUNT),
            ("set_constraints", SET_CONSTRAINTS),
            ("set_constraints.constraints", SET_CONSTRAINTS_CONSTRAINTS),
            ("set_constraints.kind", SET_CONSTRAINTS_KIND),
            ("set_constraints.value", SET_CONSTRAINTS_VALUE),
            ("add_test_scope", ADD_TEST_SCOPE),
            ("add_test_scope.scope", ADD_TEST_SCOPE_SCOPE),
        ]
    }

    /// Collects a schema's property names and enum values, at any depth.
    fn schema_words(v: &Value, into: &mut BTreeSet<String>) {
        match v {
            Value::Object(map) => {
                if let Some(Value::Object(props)) = map.get("properties") {
                    into.extend(props.keys().cloned());
                }
                if let Some(Value::Array(values)) = map.get("enum") {
                    into.extend(values.iter().filter_map(Value::as_str).map(str::to_owned));
                }
                map.values().for_each(|v| schema_words(v, into));
            }
            Value::Array(items) => items.iter().for_each(|v| schema_words(v, into)),
            _ => {}
        }
    }

    /// What a text may put in backticks for a reader offered `tools`: tool
    /// names, their arguments and enum values, and what HEXE itself shows.
    fn vocabulary<'a>(tools: impl Iterator<Item = &'a ToolDef>) -> BTreeSet<String> {
        let mut words = BTreeSet::new();
        for t in tools {
            words.insert(t.name.to_owned());
            schema_words(&(t.schema)(), &mut words);
        }
        for p in [Provenance::Verified, Provenance::Unverified] {
            words.insert(p.tag().to_owned());
            words.insert(format!("[{}]", p.tag()));
        }
        words
    }

    /// The result fields of a sent request, which only a sender ever sees.
    fn send_result_fields() -> BTreeSet<String> {
        let outcome = SendOutcome {
            sent: true,
            dropped: None,
            mutating: false,
            awaited_confirm: false,
            status: Some(200),
            response_len: Some(0),
            history_id: Some(1),
        };
        let Value::Object(map) = serde_json::to_value(outcome).unwrap() else {
            panic!("a send outcome is an object");
        };
        map.keys().cloned().collect()
    }

    fn quoted(text: &str) -> Vec<&str> {
        assert_eq!(text.matches('`').count() % 2, 0, "unbalanced backticks");
        text.split('`').skip(1).step_by(2).collect()
    }

    fn words(text: &str) -> impl Iterator<Item = &str> {
        text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
    }

    /// Every name HEXE knows for a tool, including the reserved ones that have
    /// no definition yet and so can never be called.
    fn every_tool_name() -> BTreeSet<&'static str> {
        tools::every_tool()
            .map(|t| t.name)
            .chain(tools::PLANNER_PLAN_TOOLS.iter().copied())
            .chain(tools::WORKER_WRITEBACK_TOOLS.iter().copied())
            // `scan` and `canary` are also plain English; the backtick check
            // covers them where a text means the tool.
            .filter(|n| n.contains('_'))
            .collect()
    }

    /// A model calls what it is told about. A text that names a tool, argument
    /// or value its reader does not have costs a round on a refused call.
    #[test]
    fn a_text_names_only_what_its_reader_has() {
        let planner: Vec<&ToolDef> = offered(planner_offer(Tier::Send)).collect();
        let worker: Vec<&ToolDef> = offered(worker_offer(Tier::Send)).collect();
        let setup: Vec<&ToolDef> = tools::DECOMPOSE_TOOLS.iter().collect();

        let mut cases: Vec<(&str, &str, &Vec<&ToolDef>, bool)> = vec![
            ("planner_steps", PLANNER_STEPS, &planner, false),
            ("closing_planner", PLANNER_CLOSING, &planner, false),
            ("setup", SETUP, &setup, false),
        ];
        for (name, text) in [
            ("worker_limits", WORKER_LIMITS),
            ("worker_blocked", WORKER_BLOCKED),
            ("worker_recording", WORKER_RECORDING),
            ("worker_doubt", WORKER_DOUBT),
            ("worker_finding", WORKER_FINDING),
            ("closing_worker", WORKER_CLOSING),
        ] {
            cases.push((name, text, &worker, true));
        }
        for (name, text) in tool_texts() {
            cases.push((name, text, &setup, false));
        }

        let all_tools = every_tool_name();
        for (name, text, tools, sends) in cases {
            let mut known = vocabulary(tools.iter().copied());
            if sends {
                known.extend(send_result_fields());
            }
            for q in quoted(text) {
                assert!(known.contains(q), "{name} names `{q}`");
            }
            for w in words(text).filter(|w| all_tools.contains(w)) {
                assert!(tools.iter().any(|t| t.name == w), "{name} names {w}");
            }
        }
    }

    /// The names a role cannot do its job without are in its text.
    #[test]
    fn each_role_is_told_about_its_own_tools() {
        for want in ["`record_intent`", "`goal_id`", "`[unverified]`"] {
            assert!(PLANNER_STEPS.contains(want), "{want}");
        }
        assert!(WORKER_BLOCKED.contains("`write_fact`"));
        for want in ["`write_fact`", "`evidence`", "`history_id`", "`unverified`"] {
            assert!(WORKER_RECORDING.contains(want), "{want}");
        }
        assert!(WORKER_FINDING.contains("`report_finding`"));
        for t in tools::DECOMPOSE_TOOLS {
            assert!(SETUP.contains(&format!("`{}`", t.name)), "{}", t.name);
        }
        // Every value of the two enums a worker must choose between.
        let write_fact = tools::TIER3_TOOLS
            .iter()
            .find(|t| t.name == "write_fact")
            .unwrap();
        let schema = (write_fact.schema)();
        for field in ["source", "confidence"] {
            for v in schema["properties"][field]["enum"].as_array().unwrap() {
                let v = format!("`{}`", v.as_str().unwrap());
                assert!(WORKER_RECORDING.contains(&v), "{field} {v}");
            }
        }
    }

    /// The numbers a text states are the ones the code enforces.
    #[test]
    fn stated_limits_are_the_real_ones() {
        assert!(WORKER_LIMITS.contains(&format!("{WORKER_MAX_ROUNDS} replies")));
        let minutes = WORKER_DEADLINE.as_secs() / 60;
        assert_eq!(WORKER_DEADLINE.as_secs() % 60, 0);
        assert!(WORKER_LIMITS.contains(&format!("{minutes} minutes")));
        // The planner text says two steps can run side by side.
        assert_eq!(MAX_WORKERS, 2);
    }

    /// The model sees exactly the file: no stray line ending, nothing but
    /// ASCII, and never the frame's marker word (a text that spells it would
    /// teach a model to read it outside a frame).
    #[test]
    fn texts_are_clean() {
        for (name, text) in all() {
            assert!(!text.is_empty(), "{name} is empty");
            assert_eq!(text, text.trim(), "{name} has outer whitespace");
            assert!(!text.contains('\r'), "{name} has a carriage return");
            assert!(text.is_ascii(), "{name} is not ASCII");
            assert!(
                !text.to_ascii_uppercase().contains(MARKER_WORD),
                "{name} spells the marker word"
            );
        }
    }

    /// These go out with every request to a small local model.
    #[test]
    fn texts_stay_small() {
        for (name, text) in role_texts() {
            assert!(text.len() <= 2048, "{name}: {} bytes", text.len());
        }
        for (name, text) in tool_texts() {
            let n = text.split_whitespace().count();
            assert!(n <= 40, "{name}: {n} words");
        }
        assert_eq!(TOOL_OUTPUT_NOTE.lines().count(), 1);
        for offer in [planner_offer(Tier::Send), worker_offer(Tier::Send)] {
            let n = system_prompt(offer).len();
            assert!(n <= 8 * 1024, "{:?}: {n} bytes", offer.role);
        }
    }

    #[test]
    fn worker_body_holds_each_text_once_in_order() {
        let body = worker_role_body();
        let mut rest = body.as_str();
        for text in [
            WORKER_LIMITS,
            WORKER_BLOCKED,
            WORKER_RECORDING,
            WORKER_DOUBT,
            WORKER_FINDING,
        ] {
            assert_eq!(body.matches(text).count(), 1);
            rest = rest.strip_prefix(text).expect("next text in order");
            rest = rest.strip_prefix("\n\n").unwrap_or(rest);
        }
        assert!(rest.is_empty());
    }

    #[test]
    fn each_role_gets_its_own_closing_rules() {
        assert_eq!(closing_rules(Role::Planner), PLANNER_CLOSING);
        assert_eq!(closing_rules(Role::Worker), WORKER_CLOSING);
        assert_ne!(PLANNER_CLOSING, WORKER_CLOSING);
    }
}
