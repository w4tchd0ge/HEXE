//! Regression tests for the TX-T1 review round, each with the hostile
//! recipe the review gave.

use std::sync::Arc;

use super::*;
use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, Cost, OpDef, OpError, OpGroup, OpMeta, Operation,
};

fn st(op: &str, args: &str) -> String {
    format!("[[steps]]\nop = \"{op}\"\n{args}\n")
}

fn recipe_in(steps: &[String], ops: &OpRegistry) -> Result<Recipe, RecipeErrors> {
    let text = format!("id = \"t\"\n{}", steps.concat());
    Recipe::from_toml_with(text.as_bytes(), ops)
}

fn built(steps: &[String], profile: Profile) -> BuiltRecipe {
    let ops = ops();
    recipe_in(steps, &ops)
        .expect("valid")
        .build(&ops, profile)
        .expect("builds")
}

fn run(steps: &[String], profile: Profile, input: &[u8]) -> RunOutput {
    built(steps, profile).run(input, &RunLimits::default())
}

fn cost_of(out: &RunOutput) -> Option<(usize, &'static str)> {
    match &out.status {
        RunStatus::Failed {
            position,
            error: OpError::Cost { what, .. },
            ..
        } => Some((*position, *what)),
        _ => None,
    }
}

/// A fake operation: declares `work`, ignores `tag`, and returns `grow`
/// bytes (or its input when `grow` is 0).
#[derive(Debug)]
struct Fake {
    work: u64,
    grow: usize,
}

impl Operation for Fake {
    fn id(&self) -> &str {
        "fake"
    }
    fn apply_within(&self, input: &[u8], _limit: usize) -> Result<Vec<u8>, OpError> {
        Ok(if self.grow == 0 {
            input.to_vec()
        } else {
            vec![b'g'; self.grow]
        })
    }
    fn cost(&self, _input_len: usize) -> Cost {
        Cost {
            work: self.work,
            memory: 0,
        }
    }
}

const fn int(key: &'static str) -> ArgSpec<'static> {
    ArgSpec {
        key,
        label: "N",
        help: "",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Int {
            min: 0,
            max: i64::MAX,
            default: 0,
        },
    }
}

const FAKE_ARGS: &[ArgSpec] = &[
    int("work"),
    int("grow"),
    ArgSpec {
        key: "tag",
        label: "Tag",
        help: "",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Text {
            max: 64,
            default: "",
        },
    },
];

struct FakeDef;

impl OpDef for FakeDef {
    fn meta(&self) -> OpMeta<'_> {
        OpMeta {
            id: "fake",
            title: "Fake",
            group: OpGroup::Crypto,
            help: "A fake operation",
            description: "Test only.",
            names: &[],
            keywords: &[],
            args: FAKE_ARGS,
            flow: false,
            plugin: false,
            checks: &[],
        }
    }
    fn build(&self, args: &Args) -> Result<Box<dyn Operation>, ArgsError> {
        Ok(Box::new(Fake {
            work: u64::try_from(args.int("work")).unwrap_or(0),
            grow: usize::try_from(args.int("grow")).unwrap_or(0),
        }))
    }
}

fn ops() -> OpRegistry {
    OpRegistry::with(vec![Arc::new(FakeDef)]).expect("fresh id")
}

// ---- 1: unbounded range collection -----------------------------------------------

#[test]
fn a_fork_never_looks_for_more_pieces_than_one_past_the_cap() {
    // 8 MiB of `a` split on `a`: eight million pieces, were they collected.
    let input = vec![b'a'; 8 * 1024 * 1024];
    let out = run(&[st("fork", "split = 'a'")], Profile::Workbench, &input);
    assert!(matches!(
        out.status,
        RunStatus::Failed {
            position: 1,
            error: OpError::Cost {
                what: "branches",
                need: 10_001,
                have: 10_000
            },
            ..
        }
    ));
    assert_eq!(out.output.len(), input.len(), "the input is handed back");
}

#[test]
fn a_subsection_never_collects_more_sections_than_one_past_the_cap() {
    // `x*` matches the empty string before every byte.
    let input = vec![b'a'; 8 * 1024 * 1024];
    let out = run(
        &[st("subsection", "pattern = 'x*'")],
        Profile::Workbench,
        &input,
    );
    assert!(matches!(
        out.status,
        RunStatus::Failed {
            position: 1,
            error: OpError::Cost {
                what: "branches",
                need: 10_001,
                ..
            },
            ..
        }
    ));
    // At the cap exactly it runs.
    let ok = run(
        &[st("subsection", "pattern = 'a'"), st("upper-case", "")],
        Profile::Workbench,
        &vec![b'a'; 10_000],
    );
    assert_eq!(ok.status, RunStatus::Ran);
    assert_eq!(ok.output, vec![b'A'; 10_000]);
}

// ---- 2: uncharged regex work ---------------------------------------------------------

#[test]
fn register_scans_are_charged_by_input_and_pattern_size() {
    // 40 registers with a 4 KiB pattern over a 1 MiB payload: about 262,000
    // units each. Uncharged, this ran to the end with no deadline.
    let pattern = format!("({})?(.)", "x".repeat(4000));
    let steps: Vec<String> =
        std::iter::repeat_with(|| st("register", &format!("pattern = '{pattern}'")))
            .take(40)
            .collect();
    let out = run(&steps, Profile::Payload, &vec![b'a'; 1024 * 1024]);
    let (position, what) = cost_of(&out).expect("stopped on a budget");
    assert_eq!(what, "work");
    assert!(position > 1 && position <= 40, "{position}");
}

#[test]
fn subsection_and_conditional_jump_scans_are_charged() {
    let big = vec![b'a'; 1024 * 1024];
    // Each pass scans 1 MiB twice (the jump's test, the subsection's search).
    let steps = [
        st("label", "name = 'l'"),
        st("subsection", "pattern = 'zzz'"),
        st("merge", ""),
        st("jump-if", "pattern = 'a'\nlabel = 'l'\nmax_jumps = 10000"),
    ];
    let out = run(&steps, Profile::Sample, &big);
    assert_eq!(cost_of(&out).map(|c| c.1), Some("work"));
    let passes = out.steps[3].runs;
    assert!(passes > 0 && passes < 100, "{passes} passes on 2^20 units");
}

#[test]
fn a_step_rebuilt_from_a_register_on_every_pass_is_charged_each_time() {
    // The conditional jump's pattern holds `$R0`: it is compiled again on
    // each of up to 10,000 passes.
    let steps = [
        st("label", "name = 'l'"),
        st("register", "pattern = '(.)'"),
        st("jump-if", "pattern = '$R0'\nlabel = 'l'\nmax_jumps = 10000"),
    ];
    let out = run(&steps, Profile::Sample, b"a");
    assert_eq!(cost_of(&out).map(|c| c.1), Some("work"));
    assert!(out.steps[2].runs < 10_000);
}

// ---- 3: caps swallowed by keep / drop ---------------------------------------------------

/// The review's recipe: the first branch grows to 68 KB, over the inline
/// output cap but well within the full one.
fn growing_fork() -> [String; 2] {
    [
        st("fork", "split = ','\njoin = ','\non_error = 'drop'"),
        st(
            "find-replace",
            &format!("find = 'a'\nreplace = '{}'", "x".repeat(4000)),
        ),
    ]
}

#[test]
fn an_inline_run_that_hits_a_cap_in_a_dropped_branch_goes_async() {
    let recipe = built(&growing_fork(), Profile::Workbench);
    let limits = RunLimits::default();
    // Before: `Some` with the big branch silently dropped (`b`).
    assert!(recipe.run_inline(b"aaaaaaaaaaaaaaaaa,b", &limits).is_none());
    let full = recipe.run(b"aaaaaaaaaaaaaaaaa,b", &limits);
    assert_eq!(full.status, RunStatus::Ran);
    assert_eq!(full.output.len(), 17 * 4000 + 2);
    // Where inline does answer, it answers as the full run does.
    let small = recipe.run_inline(b"a,b", &limits).expect("small");
    assert_eq!(small, recipe.run(b"a,b", &limits));
}

#[test]
fn keep_and_drop_never_swallow_a_cap_or_a_budget() {
    for on_error in ["keep", "drop"] {
        // The output cap, in a branch.
        let steps = [
            st("fork", &format!("split = ','\non_error = '{on_error}'")),
            st("hex-encode", ""),
        ];
        let out = built(&steps, Profile::Workbench).run(b"aaaa,b", &RunLimits::with_max_output(4));
        assert!(
            matches!(
                out.status,
                RunStatus::Failed {
                    position: 2,
                    error: OpError::OutputTooLarge { limit: 4 },
                    ..
                }
            ),
            "{on_error}: {:?}",
            out.status
        );
        // The runs budget, in a branch: 300 branches of a 200-turn loop.
        let steps = [
            st("fork", &format!("on_error = '{on_error}'")),
            st("label", "name = 'l'"),
            st("upper-case", ""),
            st("jump", "label = 'l'\nmax_jumps = 200"),
        ];
        let out = run(&steps, Profile::Sample, "x\n".repeat(299).as_bytes());
        assert_eq!(
            cost_of(&out).map(|c| c.1),
            Some("runs"),
            "{on_error}: {:?}",
            out.status
        );
    }
}

#[test]
fn the_output_of_a_call_is_charged_as_work_too() {
    // Each step declares 1 unit and returns 1 MiB: 16,385 units of output.
    // The sample budget (2^20) pays for 63 of them.
    let steps: Vec<String> = std::iter::repeat_with(|| st("fake", "work = 1\ngrow = 1048576"))
        .take(80)
        .collect();
    let out = run(&steps, Profile::Sample, b"x");
    assert_eq!(cost_of(&out), Some((64, "work")));
    // Find & replace's own declaration is linear in its input; its growth is
    // paid for here: 1,000 bytes becoming 1 MiB cost what 1 MiB costs.
    let grow = st(
        "find-replace",
        &format!("find = 'a'\nreplace = '{}'", "x".repeat(1024)),
    );
    let once = run(
        std::slice::from_ref(&grow),
        Profile::Sample,
        &vec![b'a'; 1000],
    );
    assert_eq!(once.status, RunStatus::Ran);
    assert_eq!(once.output.len(), 1_024_000);
    // Shrinking it back and growing it again, 40 times over, is 80 MiB of
    // output from 1 KiB of input: stopped by the work budget.
    let shrink = st(
        "find-replace",
        &format!("find = '{}'\nreplace = 'a'", "x".repeat(1024)),
    );
    let mut steps = Vec::new();
    for _ in 0..40 {
        steps.push(grow.clone());
        steps.push(shrink.clone());
    }
    let out = run(&steps, Profile::Sample, &vec![b'a'; 1000]);
    assert_eq!(cost_of(&out).map(|c| c.1), Some("work"));
}

// ---- 4: a register that never ran ----------------------------------------------------------

#[test]
fn a_reference_to_a_register_whose_step_was_jumped_over_is_a_run_error() {
    // Before: the payload went out with a literal `$R0`.
    let steps = [
        st("jump-if", "pattern = 'x'\nlabel = 'L'"),
        st("register", "pattern = '(.)'"),
        st("label", "name = 'L'"),
        st("find-replace", "find = 'a'\nreplace = '$R0'"),
    ];
    let out = run(&steps, Profile::Workbench, b"xa");
    match &out.status {
        RunStatus::Failed {
            position: 4,
            error: OpError::Refused(message),
            ..
        } => assert_eq!(
            message,
            "register $R0 was never set: its register step did not run"
        ),
        other => panic!("{other:?}"),
    }
    assert_eq!(out.output, b"xa");
    // When the register step does run, the same recipe is fine.
    assert_eq!(run(&steps, Profile::Workbench, b"ya").output, b"yy");
}

// ---- 5: truthful rows under keep / drop ---------------------------------------------------

#[test]
fn a_step_that_failed_in_a_kept_branch_reports_what_it_did_overall() {
    let steps = [
        st("fork", "split = ','\njoin = ','\non_error = 'keep'"),
        st("upper-case", ""),
        st("hex-decode", ""),
    ];
    // The middle branch fails; then the last one.
    for (input, output, failed_branch) in [("61,zz,62", "a,ZZ,b", 1), ("61,62,zz", "a,b,ZZ", 2)] {
        let out = run(&steps, Profile::Workbench, input.as_bytes());
        assert_eq!(out.status, RunStatus::Ran);
        assert_eq!(out.output, output.as_bytes());
        let row = &out.steps[2];
        // Two bytes from the two good branches, whatever the order.
        assert_eq!(
            row.state,
            StepState::Ran {
                len: 2,
                warning: Some("failed in some branches")
            },
            "{input}"
        );
        assert_eq!((row.runs, row.failed), (2, 1), "{input}");
        assert_eq!(out.steps[1].failed, 0);
        assert_eq!(
            out.steps[0].branches.and_then(|b| b.first_failed),
            Some(failed_branch)
        );
    }
    // Every branch failing is still a run that ran.
    let out = run(&steps, Profile::Workbench, b"zz");
    assert_eq!(out.status, RunStatus::Ran);
    assert_eq!(
        out.steps[2].state,
        StepState::Ran {
            len: 0,
            warning: Some("failed in some branches")
        }
    );
    assert_eq!((out.steps[2].runs, out.steps[2].failed), (0, 1));
}

// ---- 6: the jump limit and the condition -----------------------------------------------------

#[test]
fn only_a_jump_that_would_be_taken_is_stopped_by_the_limit() {
    // The test fails with the counter at the limit: no jump, no note.
    let steps = [
        st("jump", "label = 'f'"),
        st("label", "name = 'f'"),
        st("jump-if", "pattern = 'never'\nlabel = 'f'\nmax_jumps = 1"),
    ];
    let out = run(&steps, Profile::Workbench, b"a");
    assert_eq!(
        out.steps[2].state,
        StepState::Ran {
            len: 1,
            warning: None
        }
    );
    // Taken at the limit: stopped, with the note.
    let steps = [
        st("jump", "label = 'f'"),
        st("label", "name = 'f'"),
        st("jump-if", "pattern = 'a'\nlabel = 'f'\nmax_jumps = 1"),
    ];
    let out = run(&steps, Profile::Workbench, b"a");
    assert!(matches!(
        out.steps[2].state,
        StepState::Ran {
            warning: Some("jump limit reached"),
            ..
        }
    ));
}

#[test]
fn a_conditional_jump_with_an_empty_pattern_does_not_reset_the_counter() {
    // The forward jump counts one; the empty-pattern step leaves that alone,
    // so the loop turns once (a reset would let it turn twice).
    let steps = [
        st("jump", "label = 'f'"),
        st("label", "name = 'f'"),
        st("jump-if", "label = 'f'"),
        st("label", "name = 'a'"),
        st("hex-encode", ""),
        st("jump", "label = 'a'\nmax_jumps = 2"),
    ];
    assert_eq!(run(&steps, Profile::Workbench, b"a").steps[4].runs, 2);
}

// ---- 8: steps built from a register ---------------------------------------------------------

#[test]
fn a_step_with_a_register_reference_still_has_its_other_arguments_checked_at_build() {
    let ops = ops();
    let err = |steps: &[String]| {
        recipe_in(steps, &ops)
            .and_then(|r| r.build(&ops, Profile::Payload).map(drop))
            .expect_err("refused")
            .to_string()
    };
    let register = st("register", "pattern = '(.)'");
    // A mistyped argument beside the reference.
    assert_eq!(
        err(&[
            register.clone(),
            st(
                "find-replace",
                "find = '$R0'\nreplace = 'x'\nglobal = 'yes'"
            )
        ]),
        "step 2 (Find & replace): global: expected true or false"
    );
    assert_eq!(
        err(&[
            register.clone(),
            st("fork", "split = '$R0'\non_error = 'ignore'")
        ]),
        "step 2 (Fork): on_error: expected one of \"stop\", \"keep\", \"drop\""
    );
    // Its argument-only cost is refused like any step's.
    assert_eq!(
        err(&[register.clone(), st("fake", "tag = '$R0'\nwork = 5000000")]),
        "step 2 (Fake): work 5000000 is over the limit of 4194304 here"
    );
    // What depends on the register waits for the run: this pattern is only
    // known then, and is refused there.
    let steps = [register, st("subsection", "pattern = '$R0'")];
    let out = run(&steps, Profile::Workbench, b"(");
    assert!(matches!(
        out.status,
        RunStatus::Failed {
            position: 2,
            error: OpError::Args(_),
            ..
        }
    ));
}

#[test]
fn a_step_with_a_register_reference_counts_in_the_forks_up_front_check() {
    // 1,000 branches of 1,000,000 units: refused at the fork, before any call.
    let steps = [
        st("register", "pattern = '(.)'"),
        st("fork", ""),
        st("fake", "tag = '$R0'\nwork = 1000000"),
    ];
    let input = "x\n".repeat(999) + "x";
    let out = run(&steps, Profile::Workbench, input.as_bytes());
    assert_eq!(cost_of(&out), Some((2, "work")));
    assert_eq!(out.steps[2].runs, 0);
}

// ---- 9: bytes held across nesting levels -------------------------------------------------------

#[test]
fn the_bytes_blocks_hold_at_once_are_capped_across_nesting_levels() {
    // 900 KiB with no delimiter in it: every level of nesting holds a copy
    // of the piece and one of the result. The sample allows 4 MiB.
    let input = vec![b'a'; 900 * 1024];
    let nested = |levels: usize| -> Vec<String> {
        std::iter::repeat_with(|| st("fork", "split = ','"))
            .take(levels)
            .collect()
    };
    assert_eq!(
        run(&nested(1), Profile::Sample, &input).status,
        RunStatus::Ran
    );
    assert_eq!(
        run(&nested(2), Profile::Sample, &input).status,
        RunStatus::Ran
    );
    let out = run(&nested(8), Profile::Sample, &input);
    assert_eq!(cost_of(&out).map(|c| c.1), Some("memory held"));
    // The workbench's 192 MiB takes all eight levels of this.
    assert_eq!(
        run(&nested(8), Profile::Workbench, &input).status,
        RunStatus::Ran
    );
    // `keep` does not hide it.
    let kept: Vec<String> = std::iter::repeat_with(|| st("fork", "split = ','\non_error = 'keep'"))
        .take(8)
        .collect();
    assert_eq!(
        cost_of(&run(&kept, Profile::Sample, &input)).map(|c| c.1),
        Some("memory held")
    );
}
