//! Flow-control tests. Each test's name says which behaviour of
//! docs/design/transmutations-engine.md §5.1 it pins; where hexe differs from
//! CyberChef on purpose, the comment gives CyberChef's answer.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use proptest::prelude::*;

use super::*;
use crate::ops::{
    ArgKind, ArgSpec, Args, ArgsError, Cost, OpDef, OpError, OpGroup, OpMeta, Operation,
};

// ---- helpers -------------------------------------------------------------

/// One `[[steps]]` table: `st("fork", "split = ','")`.
fn st(op: &str, args: &str) -> String {
    format!("[[steps]]\nop = \"{op}\"\n{args}\n")
}

fn recipe(steps: &[String]) -> Recipe {
    let text = format!("id = \"t\"\n{}", steps.concat());
    Recipe::from_toml(text.as_bytes()).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

fn build_error(steps: &[String]) -> String {
    let text = format!("id = \"t\"\n{}", steps.concat());
    Recipe::from_toml(text.as_bytes())
        .expect_err("refused")
        .to_string()
}

fn run(steps: &[String], input: &[u8]) -> RunOutput {
    recipe(steps)
        .build(OpRegistry::builtin(), Profile::Workbench)
        .expect("builds")
        .run(input, &RunLimits::default())
}

/// The output as text of a run that must complete.
fn text(steps: &[String], input: &str) -> String {
    let out = run(steps, input.as_bytes());
    assert_eq!(out.status, RunStatus::Ran, "{:?}", out.steps);
    String::from_utf8(out.output).expect("text out")
}

fn fork(split: &str, join: &str) -> String {
    st("fork", &format!("split = '{split}'\njoin = '{join}'"))
}

fn replace(find: &str, with: &str) -> String {
    st(
        "find-replace",
        &format!("find = '{find}'\nreplace = '{with}'"),
    )
}

fn hex() -> String {
    st("hex-encode", "")
}

fn upper() -> String {
    st("upper-case", "")
}

// ---- the value after each step -------------------------------------------

fn value(out: &RunOutput, i: usize) -> Option<(&[u8], usize)> {
    out.steps
        .get(i)
        .and_then(|r| r.value.as_ref())
        .map(|v| (v.head.as_slice(), v.len))
}

#[test]
fn every_operation_reports_the_start_of_what_it_made() {
    let out = run(&[upper(), hex()], b"ab");
    assert_eq!(value(&out, 0), Some((&b"AB"[..], 2)));
    assert_eq!(value(&out, 1), Some((&b"4142"[..], 4)));
    // Empty is a value, not a missing one.
    let out = run(&[upper()], b"");
    assert_eq!(value(&out, 0), Some((&b""[..], 0)));
    // A long one keeps its start and says how long it was.
    let out = run(&[upper()], &vec![b'a'; MAX_VALUE + 9]);
    let (head, len) = value(&out, 0).expect("a value");
    assert_eq!((head.len(), len), (MAX_VALUE, MAX_VALUE + 9));
    assert!(head.iter().all(|b| *b == b'A'));
}

#[test]
fn steps_that_made_nothing_have_no_value() {
    let off = "[[steps]]\nop = \"upper-case\"\nenabled = false\n".to_owned();
    let out = run(
        &[
            st("comment", "text = 'note'"),
            off,
            st("hex-decode", ""),
            upper(),
        ],
        b"zz",
    );
    assert!(matches!(out.status, RunStatus::Failed { .. }));
    for i in 0..4 {
        assert_eq!(value(&out, i), None, "step {i}");
    }
}

#[test]
fn a_block_reports_its_result_and_its_steps_their_first_branch() {
    let out = run(&[fork(",", ";"), upper(), st("merge", "")], b"a,b,c");
    assert_eq!(out.output, b"A;B;C");
    assert_eq!(value(&out, 0), Some((&b"A;B;C"[..], 5)));
    assert_eq!(value(&out, 1), Some((&b"A"[..], 1)));
    assert_eq!(out.steps[1].runs, 3);
}

/// A branch that failed made nothing: the value names the branch it is of.
#[test]
fn a_value_in_a_block_names_its_branch() {
    let drop = st("fork", "split = ','\njoin = ';'\non_error = 'drop'");
    let out = run(&[drop, st("hex-decode", ""), st("merge", "")], b"zz,41,42");
    assert_eq!(value(&out, 1), Some((&b"A"[..], 1)));
    let branch = |i: usize| out.steps[i].value.as_ref().map(|v| v.branch.clone());
    assert_eq!(branch(1), Some(vec![1]));
    assert_eq!(branch(0), Some(vec![]), "the fork itself is in no block");
}

// ---- CyberChef's own pairs -----------------------------------------------

#[test]
fn cyberchef_flow_test_pairs_give_the_same_output() {
    let data: toml::Table =
        toml::from_str(include_str!("../ops/testdata/cyberchef/flow.toml")).expect("valid TOML");
    let cases = data["case"].as_array().expect("cases");
    assert_eq!(cases.len(), 10);
    for case in cases {
        let name = case["name"].as_str().expect("name");
        let mut r = Recipe::new("case");
        for (i, step) in case["steps"].as_array().expect("steps").iter().enumerate() {
            r.operations.push(
                op_from_toml_table(step.as_table().expect("a table"), i + 1).expect("a step"),
            );
        }
        let built = r.build(OpRegistry::builtin(), Profile::Workbench);
        if let Some(refusal) = case.get("build_error") {
            // A deliberate difference: hexe refuses what CyberChef accepts.
            assert!(case.get("why").is_some(), "{name}: say why");
            assert_eq!(
                built.expect_err(name).to_string(),
                refusal.as_str().expect("text"),
                "{name}"
            );
            continue;
        }
        let out = built.expect(name).run(
            case["input"].as_str().expect("input").as_bytes(),
            &RunLimits::default(),
        );
        assert_eq!(out.status, RunStatus::Ran, "{name}");
        assert_eq!(
            String::from_utf8_lossy(&out.output),
            case["expected"].as_str().expect("expected"),
            "{name}"
        );
    }
}

// ---- rows 1–3: where a block ends ------------------------------------------

#[test]
fn row1_merge_all_is_the_default_and_closes_every_open_block() {
    // After the merge the last step runs once, on everything.
    let steps = [
        fork(",", ","),
        fork(";", ";"),
        hex(),
        st("merge", ""),
        st("base64-encode", ""),
    ];
    let whole = text(&[st("base64-encode", "")], "61;62,63");
    assert_eq!(text(&steps, "a;b,c"), whole);
}

#[test]
fn row1_merge_with_all_off_closes_only_the_innermost_block() {
    // After the merge the last step still runs per outer branch.
    let steps = [
        fork(",", ","),
        fork(";", ";"),
        hex(),
        st("merge", "all = false"),
        st("base64-encode", ""),
    ];
    let b64 = |s: &str| text(&[st("base64-encode", "")], s);
    assert_eq!(
        text(&steps, "a;b,c"),
        format!("{},{}", b64("61;62"), b64("63"))
    );
}

#[test]
fn row1_the_end_of_the_recipe_closes_a_fork_left_open() {
    assert_eq!(text(&[fork(",", ","), hex()], "a,b"), "61,62");
    // And a merge with nothing open is a no-op with a note.
    let out = run(&[hex(), st("merge", "")], b"a");
    assert_eq!(out.output, b"61");
    assert_eq!(
        out.steps[1].state,
        StepState::Note {
            warning: Some("nothing to merge")
        }
    );
}

#[test]
fn row2_a_disabled_merge_is_ignored() {
    // The second hex is still inside the fork.
    let steps = [fork(",", ","), hex(), st("merge", "enabled = false"), hex()];
    assert_eq!(text(&steps, "a,b"), "3631,3632");
}

#[test]
fn row3_a_disabled_fork_still_pairs_with_its_merge() {
    // The merge closes the (off) inner fork, not the outer one.
    let steps = [
        fork(",", ","),
        st("fork", "enabled = false"),
        st("merge", "all = false"),
        hex(),
    ];
    assert_eq!(text(&steps, "a,b"), "61,62");
    // With `all`, the merge closes the outer fork as well.
    let steps = [
        fork(",", ","),
        st("fork", "enabled = false"),
        st("merge", ""),
        hex(),
    ];
    assert_eq!(text(&steps, "a,b"), "612c62");
}

// ---- rows 4–7: fork ----------------------------------------------------------

#[test]
fn row4_fork_joins_between_branches_without_a_trailing_delimiter() {
    assert_eq!(text(&[fork(",", "+"), hex()], "a,b"), "61+62");
    // A trailing delimiter in the input is a last, empty branch.
    assert_eq!(text(&[fork(",", "+"), hex()], "a,"), "61+");
    // The defaults are a line feed both ways.
    assert_eq!(text(&[st("fork", ""), hex()], "a\nb"), "61\n62");
}

#[test]
fn row5_fork_on_empty_input_runs_one_empty_branch() {
    // CyberChef: no branch, then the body runs once on the empty data as
    // ordinary steps. Same bytes.
    let out = run(&[st("fork", ""), st("md5", "")], b"");
    assert_eq!(out.output, b"d41d8cd98f00b204e9800998ecf8427e");
    assert_eq!(out.steps[0].branches.map(|b| b.total), Some(1));
    assert_eq!(out.steps[1].runs, 1);
}

#[test]
fn row6_a_failing_branch_stops_the_run_and_puts_no_error_text_in_the_data() {
    // CyberChef: the branch's data becomes the error message, the other
    // branches go on, and the body runs again on the joined output.
    let out = run(&[fork(",", ","), st("hex-decode", "")], b"61,zz,62");
    match &out.status {
        RunStatus::Failed {
            position, branch, ..
        } => assert_eq!((*position, branch.as_slice()), (2, &[1u32][..])),
        other => panic!("{other:?}"),
    }
    // The bytes the recipe had before the failing top-level step.
    assert_eq!(out.output, b"61,zz,62");
    assert!(matches!(out.steps[1].state, StepState::Failed(_)));
}

#[test]
fn row7_on_error_keep_gives_the_branch_the_bytes_it_held() {
    let steps = [
        st("fork", "split = ','\njoin = ','\non_error = 'keep'"),
        upper(),
        st("hex-decode", ""),
    ];
    let out = run(&steps, b"61,zz,62");
    assert_eq!(out.status, RunStatus::Ran);
    // The failing branch holds what its failing step received (`ZZ`).
    assert_eq!(out.output, b"a,ZZ,b");
    assert_eq!(
        out.steps[0].branches,
        Some(BranchStats {
            total: 3,
            failed: 1,
            first_failed: Some(1)
        })
    );
    assert!(matches!(
        out.steps[0].state,
        StepState::Ran {
            warning: Some("some branches failed"),
            ..
        }
    ));
}

#[test]
fn row7_on_error_drop_leaves_the_branch_out() {
    let steps = [
        st("fork", "split = ','\njoin = ','\non_error = 'drop'"),
        st("hex-decode", ""),
    ];
    assert_eq!(text(&steps, "61,zz,62"), "a,b");
    assert_eq!(text(&steps, "zz"), "");
}

// ---- rows 8–14: registers ------------------------------------------------------

#[test]
fn row8_a_register_set_in_a_branch_is_private_to_that_branch() {
    let steps = [
        fork(",", ","),
        st("register", "pattern = '(.)'"),
        replace("?", "$R0"),
    ];
    assert_eq!(text(&steps, "a?,b?"), "aa,bb");
    // After the block it is out of scope: a reference there is refused.
    let steps = [
        fork(",", ","),
        st("register", "pattern = '(.)'"),
        st("merge", ""),
        replace("?", "$R0"),
    ];
    assert_eq!(
        build_error(&steps),
        "step 4 (Find & replace): $R0: no register 0 here (0 set); write \\$R0 for the text"
    );
}

#[test]
fn row8_a_register_set_before_a_fork_is_seen_in_every_branch() {
    let steps = [
        st("register", "pattern = '^(.)'"),
        fork(",", ","),
        replace("?", "$R0"),
    ];
    assert_eq!(text(&steps, "a?,b?"), "aa,ba");
}

#[test]
fn row8_sibling_blocks_number_their_registers_from_the_same_base() {
    let steps = [
        fork(",", ","),
        st("register", "pattern = '(.)'"),
        replace("?", "$R0"),
        st("merge", ""),
        fork(",", ","),
        st("register", "pattern = '(.)$'"),
        replace("a", "$R0"),
    ];
    assert_eq!(text(&steps, "a?,b?"), "aa,bb");
}

#[test]
fn row9_a_reference_fills_a_byte_argument_before_its_format_is_decoded() {
    // `2c` is read as hex: the fork splits on a comma (a late flow step).
    let steps = [
        st("register", "pattern = '^(..)'"),
        st("fork", "split = { hex = '$R0' }"),
        hex(),
    ];
    assert_eq!(text(&steps, "2ca,b"), "326361\n62");
    // The two characters `\t` are read by the `escaped` format as a TAB.
    let steps = [
        st("register", "pattern = '^(..)'"),
        st("fork", "split = '$R0'"),
        hex(),
    ];
    assert_eq!(text(&steps, "\\ta\tb"), "5c7461\n62");
}

#[test]
fn row9_a_register_rerun_by_a_loop_updates_its_value() {
    // Each pass moves the first character to the end. CyberChef substitutes
    // once, so its second pass would append `a` again: `caa`.
    let steps = [
        st("label", "name = 'again'"),
        st("register", "pattern = '^(.)'"),
        st(
            "find-replace",
            "find = '^.(.*)$'\nreplace = '$1$R0'\nregex = true",
        ),
        st("jump", "label = 'again'\nmax_jumps = 1"),
    ];
    assert_eq!(text(&steps, "abc"), "cab");
}

#[test]
fn row10_a_step_above_the_register_is_never_interpolated_even_after_a_jump_back() {
    // The replace is above the register: `$R0` there is plain text on every
    // pass.
    let steps = [
        st("label", "name = 'top'"),
        replace("?", "$R0"),
        st("register", "pattern = '(.)'"),
        st("jump", "label = 'top'\nmax_jumps = 1"),
    ];
    assert_eq!(text(&steps, "a?"), "a$R0");
}

#[test]
fn row11_register_without_a_match_fails_by_default() {
    // CyberChef: nothing happens and `$R0` goes on as literal text.
    let out = run(
        &[st("register", "pattern = '(\\d+)'"), replace("b", "$R0")],
        b"abc",
    );
    assert!(matches!(
        out.status,
        RunStatus::Failed {
            position: 1,
            error: OpError::Refused(ref m),
            ..
        } if m == "the pattern does not match"
    ));
    assert_eq!(out.output, b"abc");
}

#[test]
fn row11_register_leave_keeps_the_reference_as_written() {
    let steps = [
        st("register", "pattern = '(\\d+)'\nif_unmatched = 'leave'"),
        replace("b", "$R0"),
    ];
    assert_eq!(text(&steps, "abc"), "a$R0c");
}

#[test]
fn row12_an_unmatched_optional_group_is_an_empty_register() {
    // CyberChef inserts the text `undefined` for `$R0`.
    let steps = [
        st("register", "pattern = '(a)|(b)'"),
        replace("b", "[$R0|$R1]"),
    ];
    assert_eq!(text(&steps, "b"), "[|b]");
}

#[test]
fn row13_an_unset_register_reference_is_a_build_error() {
    // CyberChef leaves it as written.
    let steps = [st("register", "pattern = '(.)(.)'"), replace("a", "$R5")];
    assert_eq!(
        build_error(&steps),
        "step 2 (Find & replace): $R5: no register 5 here (2 set); write \\$R5 for the text"
    );
}

#[test]
fn row13_an_odd_number_of_backslashes_makes_the_reference_text() {
    let steps = [st("register", "pattern = '(.)'"), replace("a", "\\$R0")];
    assert_eq!(text(&steps, "a"), "$R0");
    // Escaped, any number is fine.
    let steps = [st("register", "pattern = '(.)'"), replace("a", "\\$R9")];
    assert_eq!(text(&steps, "a"), "$R9");
}

#[test]
fn row13_an_even_number_of_backslashes_stays_and_the_value_follows() {
    let steps = [st("register", "pattern = '(.)'"), replace("a", "\\\\$R0")];
    assert_eq!(text(&steps, "a"), "\\\\a");
}

#[test]
fn row13_a_recipe_without_a_register_is_never_scanned() {
    assert_eq!(text(&[replace("a", "$R0")], "a"), "$R0");
    // And Find & replace keeps its own rule for `$` in regex mode.
    assert!(build_error(&[st(
        "find-replace",
        "find = 'a'\nreplace = '$R0'\nregex = true"
    )])
    .contains("lone $"));
}

#[test]
fn row13_a_register_feeds_find_replace_before_its_own_group_references() {
    let steps = [
        st("register", "pattern = '^(.)'"),
        st(
            "find-replace",
            "find = '(b)'\nreplace = '$1-$R0'\nregex = true",
        ),
    ];
    assert_eq!(text(&steps, "ab"), "ab-a");
}

#[test]
fn row13_a_register_that_is_not_utf8_cannot_enter_a_text_argument() {
    let steps = [st("register", "pattern = '(?-u)(.)$'"), replace("a", "$R0")];
    let out = run(&steps, b"a\xff");
    assert!(matches!(
        out.status,
        RunStatus::Failed {
            position: 2,
            error: OpError::Refused(ref m),
            ..
        } if m == "register $R0 is not UTF-8 text"
    ));
}

#[test]
fn row14_register_defaults_are_cyberchefs() {
    // The default pattern captures everything; matching ignores case.
    let steps = [st("register", ""), st("md5", ""), replace("9", "$R0")];
    assert_eq!(
        text(&steps, "abc"),
        "abc00150abc83cd24fb0d6abc63f7d28e17f72"
    );
    let steps = [st("register", "pattern = '(ABC)'"), replace("b", "$R0")];
    assert_eq!(text(&steps, "abc"), "aabcc");
    assert!(build_error(&[st("register", "pattern = 'no group'")])
        .contains("the pattern has no capture group"));
}

// ---- rows 15–17: subsection ------------------------------------------------------

#[test]
fn row15_subsection_runs_on_group_one_at_its_real_offsets() {
    // CyberChef looks for the group's text inside the match and finds the
    // first `a`: `Aa-Aa`.
    let steps = [st("subsection", "pattern = 'a(a)'"), upper()];
    assert_eq!(text(&steps, "aa-aa"), "aA-aA");
}

#[test]
fn row15_subsection_takes_the_whole_match_without_a_group_or_when_it_took_no_part() {
    assert_eq!(
        text(&[st("subsection", "pattern = '\\d+'"), hex()], "a12b"),
        "a3132b"
    );
    assert_eq!(
        text(&[st("subsection", "pattern = '(x)|b'"), upper()], "abc"),
        "aBc"
    );
}

#[test]
fn row15_subsection_flags_first_match_only_and_case() {
    let first = [st("subsection", "pattern = 'a'\nglobal = false"), upper()];
    assert_eq!(text(&first, "aba"), "Aba");
    let any_case = [
        st("subsection", "pattern = 'a'\ncase_insensitive = true"),
        hex(),
    ];
    assert_eq!(text(&any_case, "aA"), "6141");
}

#[test]
fn row16_subsection_without_a_match_skips_its_body() {
    let steps = [
        st("subsection", "pattern = 'z'"),
        hex(),
        st("merge", ""),
        upper(),
    ];
    assert_eq!(text(&steps, "ab"), "AB");
    assert_eq!(text(&steps, ""), "");
}

#[test]
fn row17_subsection_zero_length_matches_terminate() {
    // CyberChef's match loop does not advance here.
    let out = run(&[st("subsection", "pattern = 'x*'"), st("md5", "")], b"ab");
    assert_eq!(out.status, RunStatus::Ran);
    let md5_empty = "d41d8cd98f00b204e9800998ecf8427e";
    assert_eq!(
        String::from_utf8_lossy(&out.output),
        format!("{md5_empty}a{md5_empty}b{md5_empty}")
    );
}

#[test]
fn nested_fork_and_subsection_work_per_branch() {
    // Per line, upper-case only the value after `=`.
    let steps = [
        st("fork", ""),
        st("subsection", "pattern = '=(.*)$'"),
        upper(),
    ];
    assert_eq!(text(&steps, "a=x\nb=y"), "a=X\nb=Y");
    // A fork inside a subsection splits the section.
    let steps = [
        st("subsection", "pattern = '\\[(.*)\\]'"),
        fork(",", "+"),
        hex(),
    ];
    assert_eq!(text(&steps, "x[a,b]y"), "x[61+62]y");
}

// ---- rows 18–20: jumps -------------------------------------------------------------

#[test]
fn row18_a_jump_falls_through_at_its_limit_and_is_marked() {
    let steps = [
        st("label", "name = 'l'"),
        st("base64-encode", ""),
        st("jump", "label = 'l'\nmax_jumps = 2"),
    ];
    let out = run(&steps, b"a");
    assert_eq!(out.status, RunStatus::Ran);
    let b64 = |s: &str| text(&[st("base64-encode", "")], s);
    assert_eq!(String::from_utf8_lossy(&out.output), b64(&b64(&b64("a"))));
    assert_eq!(out.steps[1].runs, 3);
    assert!(matches!(
        out.steps[2].state,
        StepState::Ran {
            warning: Some("jump limit reached"),
            ..
        }
    ));
}

#[test]
fn row18_the_jump_counter_is_shared_by_every_jump_of_the_block() {
    // The forward jump already counts one, so the loop turns once, not twice.
    let steps = [
        st("jump", "label = 'f'"),
        st("label", "name = 'f'"),
        st("label", "name = 'a'"),
        hex(),
        st("jump", "label = 'a'\nmax_jumps = 2"),
    ];
    assert_eq!(run(&steps, b"a").steps[3].runs, 2);
}

#[test]
fn row18_a_conditional_jump_whose_test_fails_resets_the_counter() {
    let steps = [
        st("jump", "label = 'f'"),
        st("label", "name = 'f'"),
        st("jump-if", "pattern = 'never'\nlabel = 'f'"),
        st("label", "name = 'a'"),
        hex(),
        st("jump", "label = 'a'\nmax_jumps = 2"),
    ];
    assert_eq!(run(&steps, b"a").steps[4].runs, 3);
}

#[test]
fn row18_two_backward_jumps_that_reset_each_other_end_on_the_runs_budget() {
    // In CyberChef this recipe never ends.
    let steps = [
        st("label", "name = 'a'"),
        st("label", "name = 'b'"),
        upper(),
        st("jump-if", "pattern = '.'\nlabel = 'b'\nmax_jumps = 2"),
        st("jump", "label = 'a'\nmax_jumps = 3"),
    ];
    let out = recipe(&steps)
        .build(OpRegistry::builtin(), Profile::Sample)
        .expect("builds")
        .run(b"x", &RunLimits::default());
    assert!(matches!(
        out.status,
        RunStatus::Failed {
            error: OpError::Cost { what: "runs", .. },
            ..
        }
    ));
    let total: u32 = out.steps.iter().map(|s| s.runs).sum();
    assert!(total <= Profile::Sample.budgets().runs);
}

#[test]
fn row19_a_jump_to_an_unknown_label_is_a_build_error() {
    // CyberChef falls through silently.
    assert_eq!(
        build_error(&[st("jump", "label = 'nowhere'")]),
        "step 1 (Jump): no label \"nowhere\" in this block"
    );
}

#[test]
fn row19_a_jump_cannot_cross_a_block_boundary() {
    // Into a fork's body from outside.
    let into = [
        st("jump", "label = 'in'"),
        st("fork", ""),
        st("label", "name = 'in'"),
    ];
    assert!(build_error(&into).contains("no label \"in\" in this block"));
    // Out of a fork's body.
    let out_of = [
        st("label", "name = 'out'"),
        st("fork", ""),
        st("jump", "label = 'out'"),
    ];
    assert!(build_error(&out_of).contains("step 3 (Jump): no label \"out\" in this block"));
    // Inside one body it is fine, and runs per branch.
    let inside = [
        fork(",", ","),
        st("jump", "label = 'skip'"),
        hex(),
        st("label", "name = 'skip'"),
        upper(),
    ];
    assert_eq!(text(&inside, "a,b"), "A,B");
}

#[test]
fn row19_a_disabled_label_is_not_a_target() {
    // CyberChef jumps to it all the same.
    let steps = [
        st("jump", "label = 'l'"),
        hex(),
        st("label", "name = 'l'\nenabled = false"),
    ];
    assert!(build_error(&steps).contains("no label \"l\" in this block"));
}

#[test]
fn row20_conditional_jump_tests_the_data_and_can_be_inverted() {
    let grow = |invert: bool| {
        [
            st("label", "name = 'more'"),
            st("base64-encode", ""),
            st(
                "jump-if",
                &format!("pattern = '^.{{0,8}}$'\nlabel = 'more'\ninvert = {invert}"),
            ),
        ]
    };
    // Encodes until the text is longer than eight characters.
    assert_eq!(text(&grow(false), "a").len(), 12);
    // Inverted, the short text does not jump at all.
    assert_eq!(text(&grow(true), "a").len(), 4);
    // An empty pattern never jumps.
    let never = [
        st("label", "name = 'l'"),
        hex(),
        st("jump-if", "label = 'l'"),
    ];
    assert_eq!(run(&never, b"a").steps[1].runs, 1);
}

// ---- rows 21–22: return, comment ---------------------------------------------------

#[test]
fn row21_return_ends_the_branch_inside_a_fork_and_the_recipe_outside() {
    assert_eq!(text(&[hex(), st("return", ""), hex()], "a"), "61");
    // Inside a fork only the branch ends; the steps after the merge run.
    let steps = [
        fork(",", ","),
        st("return", ""),
        hex(),
        st("merge", ""),
        upper(),
    ];
    assert_eq!(text(&steps, "a,b"), "A,B");
}

#[test]
fn row22_a_comment_never_runs() {
    let out = run(&[st("comment", "text = 'why'"), hex()], b"a");
    assert_eq!(out.output, b"61");
    assert_eq!(out.steps[0].state, StepState::Note { warning: None });
    assert_eq!(out.steps[0].runs, 0);
}

// ---- budgets -----------------------------------------------------------------------

/// A fake operation with a declared cost that counts its calls.
#[derive(Debug)]
struct Counted {
    work: u64,
    calls: Arc<AtomicUsize>,
}

impl Operation for Counted {
    fn id(&self) -> &str {
        "costly"
    }
    fn apply_within(&self, input: &[u8], _limit: usize) -> Result<Vec<u8>, OpError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        Ok(input.to_vec())
    }
    fn cost(&self, _input_len: usize) -> Cost {
        Cost {
            work: self.work,
            memory: 0,
        }
    }
}

struct CountedDef(Arc<AtomicUsize>);

const WORK_ARG: &[ArgSpec] = &[ArgSpec {
    key: "work",
    label: "Work",
    help: "",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Int {
        min: 0,
        max: i64::MAX,
        default: 0,
    },
}];

impl OpDef for CountedDef {
    fn meta(&self) -> OpMeta<'_> {
        OpMeta {
            id: "costly",
            title: "Costly",
            group: OpGroup::Crypto,
            help: "A fake operation with a declared cost",
            description: "Test only.",
            names: &[],
            keywords: &[],
            args: WORK_ARG,
            flow: false,
            plugin: false,
            checks: &[],
        }
    }
    fn build(&self, args: &Args) -> Result<Box<dyn Operation>, ArgsError> {
        Ok(Box::new(Counted {
            work: u64::try_from(args.int("work")).unwrap_or(0),
            calls: self.0.clone(),
        }))
    }
}

fn costly_registry() -> (OpRegistry, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let reg = OpRegistry::with(vec![Arc::new(CountedDef(calls.clone()))]).expect("fresh id");
    (reg, calls)
}

fn with_ops(steps: &[String], ops: &OpRegistry, profile: Profile) -> BuiltRecipe {
    let mut r = Recipe::new("t");
    let table: toml::Table = toml::from_str(&steps.concat()).expect("valid TOML");
    for (i, step) in table["steps"].as_array().expect("steps").iter().enumerate() {
        r.operations
            .push(op_from_toml_table(step.as_table().expect("a table"), i + 1).expect("a step"));
    }
    r.build(ops, profile).expect("builds")
}

#[test]
fn ten_thousand_branches_of_a_costly_step_are_refused_before_the_first_call() {
    // The design's case: argon2 at 256 MiB and 3 passes is 12,582,912 units.
    let (reg, calls) = costly_registry();
    let steps = [st("fork", ""), st("costly", "work = 12_582_912")];
    let built = with_ops(&steps, &reg, Profile::Workbench);
    let input = "x\n".repeat(9_999) + "x";
    let out = built.run(input.as_bytes(), &RunLimits::default());
    match out.status {
        RunStatus::Failed {
            position,
            error: OpError::Cost { what, need, have },
            ..
        } => {
            assert_eq!((position, what), (1, "work"));
            assert_eq!(need, 125_829_120_000);
            // The whole budget, less the fork's own scan of its input.
            assert!(have <= 1 << 28 && have > (1 << 28) - 1000, "{have}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(calls.load(Ordering::Relaxed), 0, "never entered");
    // Twenty-one such calls fit the workbench budget; twenty-two do not.
    let fits = built.run("x\n".repeat(20).as_bytes(), &RunLimits::default());
    assert_eq!(fits.status, RunStatus::Ran);
    assert_eq!(calls.load(Ordering::Relaxed), 21);
    let over = built.run("x\n".repeat(21).as_bytes(), &RunLimits::default());
    assert!(!over.status.is_complete());
    assert_eq!(calls.load(Ordering::Relaxed), 21, "refused up front again");
}

#[test]
fn the_pre_charge_counts_nested_blocks_and_a_loop_pays_each_pass() {
    let (reg, calls) = costly_registry();
    // 300 × 300 inner branches of 4,000 units: 3.6e8 > 2^28, known at the
    // outer fork from the first inner one on.
    let steps = [fork(",", ","), fork(";", ";"), st("costly", "work = 4000")];
    let built = with_ops(&steps, &reg, Profile::Workbench);
    let line = "x;".repeat(299) + "x";
    let input = vec![line; 300].join(",");
    let out = built.run(input.as_bytes(), &RunLimits::default());
    assert!(matches!(
        out.status,
        RunStatus::Failed {
            error: OpError::Cost { what: "work", .. },
            ..
        }
    ));
    assert!(calls.load(Ordering::Relaxed) < 300 * 300);

    // A loop pays for the step on every pass.
    let (reg, calls) = costly_registry();
    let steps = [
        st("label", "name = 'l'"),
        st("costly", "work = 100_000_000"),
        st("jump", "label = 'l'\nmax_jumps = 100"),
    ];
    let out = with_ops(&steps, &reg, Profile::Workbench).run(b"x", &RunLimits::default());
    assert!(matches!(
        out.status,
        RunStatus::Failed {
            position: 2,
            error: OpError::Cost { what: "work", .. },
            ..
        }
    ));
    assert_eq!(
        calls.load(Ordering::Relaxed),
        2,
        "2 × 10^8 fit in 2^28, a third does not"
    );
}

#[test]
fn more_branches_than_the_profile_allows_are_refused() {
    let built = recipe(&[st("fork", ""), hex()])
        .build(OpRegistry::builtin(), Profile::Sample)
        .expect("builds");
    let ok = "x\n".repeat(999);
    assert_eq!(
        built.run(ok.as_bytes(), &RunLimits::default()).status,
        RunStatus::Ran
    );
    let over = "x\n".repeat(1000);
    assert!(matches!(
        built.run(over.as_bytes(), &RunLimits::default()).status,
        RunStatus::Failed {
            position: 1,
            error: OpError::Cost {
                what: "branches",
                need: 1001,
                have: 1000
            },
            ..
        }
    ));
}

#[test]
fn the_largest_legitimate_shape_fits_the_workbench_runs_budget() {
    // 10,000 branches × 98 steps, plus the fork: under 1,000,000 runs.
    let mut steps = vec![st("fork", "")];
    steps.extend(std::iter::repeat_with(upper).take(98));
    let input = "x\n".repeat(9_999) + "x";
    let out = run(&steps, input.as_bytes());
    assert_eq!(out.status, RunStatus::Ran);
    assert_eq!(out.steps[98].runs, 10_000);
}

#[test]
fn a_fork_cannot_hold_more_than_the_output_cap() {
    // 100 branches each growing to 32 KiB of hex: over the sample's 1 MiB.
    let built = recipe(&[st("fork", ""), hex()])
        .build(OpRegistry::builtin(), Profile::Sample)
        .expect("builds");
    let line = "a".repeat(16 * 1024);
    let input = vec![line; 100].join("\n");
    assert!(matches!(
        built.run(input.as_bytes(), &RunLimits::default()).status,
        RunStatus::Failed {
            position: 1,
            error: OpError::OutputTooLarge { limit: 1_048_576 },
            ..
        }
    ));
}

#[test]
fn nesting_deeper_than_eight_is_a_build_error() {
    let eight: Vec<String> = std::iter::repeat_with(|| st("fork", "")).take(8).collect();
    assert_eq!(text(&eight, "a"), "a");
    let nine: Vec<String> = std::iter::repeat_with(|| st("fork", "")).take(9).collect();
    assert_eq!(build_error(&nine), "step 9 (Fork): nested more than 8 deep");
}

#[test]
fn more_than_a_hundred_registers_in_scope_is_a_build_error() {
    let ten = "(.)".repeat(10);
    let mut steps: Vec<String> =
        std::iter::repeat_with(|| st("register", &format!("pattern = '{ten}'")))
            .take(10)
            .collect();
    assert_eq!(text(&steps, "0123456789"), "0123456789");
    steps.push(st("register", "pattern = '(.)'"));
    assert!(build_error(&steps).contains("step 11 (Register): more than 100 registers in scope"));
}

// ---- profiles -----------------------------------------------------------------------

#[test]
fn payload_refuses_loops_and_allows_the_bounded_flow_steps() {
    let build = |steps: &[String]| recipe(steps).build(OpRegistry::builtin(), Profile::Payload);
    for looping in [st("label", "name = 'l'"), st("jump", ""), st("jump-if", "")] {
        let err = build(&[looping]).expect_err("refused").to_string();
        assert!(
            err.ends_with("loops are not allowed where a recipe runs per payload"),
            "{err}"
        );
    }
    // A switched-off one is no loop.
    assert!(build(&[st("jump", "enabled = false")]).is_ok());
    // Per line, sign only the value: everything a payload encoder needs.
    let steps = [
        st("comment", "text = 'k=v per line'"),
        st("register", "pattern = '^(.)'"),
        st("fork", ""),
        st("subsection", "pattern = '=(.*)$'"),
        hex(),
        st("merge", "all = false"),
        replace("=", "=$R0:"),
        st("return", ""),
        upper(),
    ];
    let built = build(&steps).expect("allowed");
    assert_eq!(built.apply(b"a=x\nb=y").expect("runs"), b"a=a:78\nb=a:79");
    // The workbench and a sample take the loop.
    for profile in [Profile::Workbench, Profile::Sample] {
        assert!(recipe(&[st("jump", "")])
            .build(OpRegistry::builtin(), profile)
            .is_ok());
    }
}

#[test]
fn apply_gives_the_bytes_or_the_failure_never_a_half_transformed_buffer() {
    let built = recipe(&[upper(), st("hex-decode", "")])
        .build(OpRegistry::builtin(), Profile::Payload)
        .expect("builds");
    assert_eq!(built.apply(b"6a").expect("runs"), b"j");
    // `run` reports the bytes the failing step received (`ZZ`); `apply`
    // hands out nothing.
    let failure = built.apply(b"zz").expect_err("fails");
    assert!(
        failure.to_string().starts_with("step 2 (Hex decode): "),
        "{failure}"
    );
    assert_eq!(built.run(b"zz", &RunLimits::default()).output, b"ZZ");
}

// ---- inline, previews, reports, cancel ------------------------------------------------

#[test]
fn an_inline_run_gives_up_as_soon_as_it_stops_being_small() {
    let built = recipe(&[st("fork", ""), hex()])
        .build(OpRegistry::builtin(), Profile::Workbench)
        .expect("builds");
    let limits = RunLimits::default();
    // Small: the same result as a full run.
    let small = built.run_inline(b"a\nb", &limits).expect("inline");
    assert_eq!(small, built.run(b"a\nb", &limits));
    // 300 branches are more than 256 step executions.
    assert!(built
        .run_inline("x\n".repeat(300).as_bytes(), &limits)
        .is_none());
    // An input over 16 KiB is not tried at all.
    assert!(built
        .run_inline(&vec![b'a'; INLINE_MAX_INPUT + 1], &limits)
        .is_none());
    // An output over 64 KiB (hex of 16 KiB twice) gives up.
    let grow = recipe(&[hex(), hex(), hex()])
        .build(OpRegistry::builtin(), Profile::Workbench)
        .expect("builds");
    assert!(grow
        .run_inline(&vec![b'a'; INLINE_MAX_INPUT], &limits)
        .is_none());
    // A real failure on the input is still an inline answer.
    let bad = recipe(&[st("hex-decode", "")])
        .build(OpRegistry::builtin(), Profile::Workbench)
        .expect("builds");
    assert!(matches!(
        bad.run_inline(b"zz", &limits).map(|o| o.status),
        Some(RunStatus::Failed { .. })
    ));
    // A loop that keeps going stops on the inline runs budget.
    let looping = recipe(&[
        st("label", "name = 'l'"),
        upper(),
        st("jump", "label = 'l'\nmax_jumps = 10000"),
    ])
    .build(OpRegistry::builtin(), Profile::Workbench)
    .expect("builds");
    assert!(looping.run_inline(b"a", &limits).is_none());
    assert_eq!(looping.run(b"a", &limits).status, RunStatus::Ran);
}

#[test]
fn steps_inside_a_fork_report_how_often_they_ran_and_what_they_produced() {
    let out = run(
        &[fork(",", ","), hex(), upper(), st("merge", ""), hex()],
        b"a,b,c",
    );
    let runs: Vec<u32> = out.steps.iter().map(|s| s.runs).collect();
    assert_eq!(runs, [1, 3, 3, 0, 1]);
    assert_eq!(
        out.steps[0].branches.map(|b| (b.total, b.failed)),
        Some((3, 0))
    );
    // Bytes summed over the branches; the fork row holds the joined size.
    assert_eq!(
        out.steps[1].state,
        StepState::Ran {
            len: 6,
            warning: None
        }
    );
    assert_eq!(
        out.steps[0].state,
        StepState::Ran {
            len: 8,
            warning: None
        }
    );
    assert_eq!(out.steps[3].state, StepState::Note { warning: None });
    assert!(out.steps[4].branches.is_none());
}

#[test]
fn a_preview_stops_as_if_the_recipe_ended_there() {
    let steps = [
        fork(",", ","),
        hex(),
        upper(),
        st("merge", ""),
        st("md5", ""),
    ];
    let built = recipe(&steps)
        .build(OpRegistry::builtin(), Profile::Workbench)
        .expect("builds");
    let at = |n: usize| {
        let limits = RunLimits {
            stop_after: Some(n),
            ..RunLimits::default()
        };
        let out = built.run(b"k,l", &limits);
        assert_eq!(out.status, RunStatus::Ran);
        (String::from_utf8(out.output).expect("text"), out.steps)
    };
    // Inside the fork: every branch up to that step, joined.
    assert_eq!(at(1).0, "k,l");
    assert_eq!(at(2).0, "6b,6c");
    assert_eq!(at(3).0, "6B,6C");
    assert_eq!(at(2).1[2].state, StepState::NotRun);
    assert_eq!(at(2).1[4].state, StepState::NotRun);
    // A jump to a label beyond the last step falls through.
    let jump = recipe(&[
        st("jump", "label = 'end'"),
        hex(),
        st("label", "name = 'end'"),
    ])
    .build(OpRegistry::builtin(), Profile::Workbench)
    .expect("builds");
    let limits = RunLimits {
        stop_after: Some(2),
        ..RunLimits::default()
    };
    assert_eq!(jump.run(b"a", &limits).output, b"61");
    assert_eq!(jump.run(b"a", &RunLimits::default()).output, b"a");
}

#[test]
fn a_focused_preview_shows_one_branch() {
    let steps = [fork(",", ","), fork(";", ";"), hex()];
    let built = recipe(&steps)
        .build(OpRegistry::builtin(), Profile::Workbench)
        .expect("builds");
    let focus = |path: &[u32]| {
        let limits = RunLimits {
            focus: path.to_vec(),
            ..RunLimits::default()
        };
        String::from_utf8(built.run(b"a;b,c;d", &limits).output).expect("text")
    };
    assert_eq!(focus(&[]), "61;62,63;64");
    assert_eq!(focus(&[1]), "63;64");
    assert_eq!(focus(&[1, 0]), "63");
    // Past the last branch: the last one.
    assert_eq!(focus(&[9, 9]), "64");
}

/// TX-REV #1: the focus follows only the blocks that hold the previewed
/// step; a fork closed before it runs every branch.
#[test]
fn a_focused_preview_leaves_an_earlier_closed_fork_whole() {
    let steps = [
        fork(",", ","),
        upper(),
        st("merge", ""),
        fork(";", ";"),
        hex(),
    ];
    let built = recipe(&steps)
        .build(OpRegistry::builtin(), Profile::Workbench)
        .expect("builds");
    let limits = RunLimits {
        stop_after: Some(5),
        focus: vec![1],
        ..RunLimits::default()
    };
    let out = built.run(b"a,b;c,d", &limits);
    assert_eq!(out.status, RunStatus::Ran);
    // The first fork joins `A,B;C,D`; the second's branch 1 is `C,D`.
    assert_eq!(String::from_utf8_lossy(&out.output), "432c44");
    // The closed fork ran (and counted) all three branches.
    assert_eq!(out.steps[0].branches.map(|b| b.total), Some(3));
}

/// TX-REV #1: a focus path names one branch per level of the previewed
/// step's nesting; a sibling block at a level is not on the path.
#[test]
fn a_focus_path_follows_the_nested_blocks_of_the_previewed_step() {
    let steps = [
        fork(",", ","),
        fork(":", ":"),
        upper(),
        st("merge", "all = false"),
        fork(";", ";"),
        hex(),
    ];
    let built = recipe(&steps)
        .build(OpRegistry::builtin(), Profile::Workbench)
        .expect("builds");
    let at = |focus: &[u32]| {
        let limits = RunLimits {
            stop_after: Some(6),
            focus: focus.to_vec(),
            ..RunLimits::default()
        };
        String::from_utf8(built.run(b"a:b;c,d;e", &limits).output).expect("text")
    };
    // Outer branch 0 is `a:b;c` → `A:B;C` (the `:` fork closed, whole);
    // its `;` branch 1 is `C`.
    assert_eq!(at(&[0, 1]), "43");
    assert_eq!(at(&[0, 0]), "413a42");
    assert_eq!(at(&[1, 0]), "44");
    assert_eq!(at(&[0]), "413a42;43");
}

/// TX-REV #2: every run of a block is reported with the path of branches
/// it ran in and how many branches it had, so a preview can name each one.
#[test]
fn each_run_of_a_nested_block_reports_its_path_and_branch_count() {
    let steps = [fork(",", ","), fork(";", ";"), hex()];
    let out = run(&steps, b"a;b,c,d;e;f");
    assert_eq!(out.status, RunStatus::Ran);
    let runs = |i: usize| -> Vec<(Vec<u32>, u32)> {
        out.steps[i]
            .block_runs
            .iter()
            .map(|r| (r.path.clone(), r.branches))
            .collect()
    };
    assert_eq!(runs(0), [(vec![], 3)]);
    assert_eq!(runs(1), [(vec![0], 2), (vec![1], 1), (vec![2], 3)]);
    assert!(out.steps[2].block_runs.is_empty());
}

/// TX-REV #3: a focus past the last branch follows the last one, and a
/// failure there names the branch that ran.
#[test]
fn a_failure_in_a_clamped_focus_names_the_branch_that_ran() {
    let steps = [fork(",", ","), st("hex-decode", "")];
    let built = recipe(&steps)
        .build(OpRegistry::builtin(), Profile::Workbench)
        .expect("builds");
    let limits = RunLimits {
        focus: vec![9],
        ..RunLimits::default()
    };
    match built.run(b"61,zz", &limits).status {
        RunStatus::Failed { branch, .. } => assert_eq!(branch, [1]),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_cancelled_run_stops_inside_a_fork_and_inside_a_loop() {
    let cancel = Arc::new(AtomicBool::new(true));
    let limits = RunLimits {
        cancel: Some(cancel.clone()),
        ..RunLimits::default()
    };
    let out = run_limited(&[st("fork", ""), hex()], b"a\nb", &limits);
    assert_eq!(out.status, RunStatus::Cancelled { position: 1 });
    assert_eq!(out.output, b"a\nb");
    cancel.store(false, Ordering::Relaxed);
    assert_eq!(
        run_limited(&[st("fork", ""), hex()], b"a\nb", &limits).status,
        RunStatus::Ran
    );
    // A past deadline stops a workbench run at its first step.
    let past = RunLimits {
        deadline: Some(std::time::Instant::now()),
        ..RunLimits::default()
    };
    assert_eq!(
        run_limited(
            &[st("label", "name = 'l'"), st("jump", "label = 'l'")],
            b"",
            &past
        )
        .status,
        RunStatus::TimedOut { position: 1 }
    );
}

fn run_limited(steps: &[String], input: &[u8], limits: &RunLimits) -> RunOutput {
    recipe(steps)
        .build(OpRegistry::builtin(), Profile::Workbench)
        .expect("builds")
        .run(input, limits)
}

#[test]
fn a_recipe_without_flow_steps_reports_exactly_as_before() {
    let out = run(
        &[
            st("url-encode", "mode = 'all_chars'"),
            upper(),
            st("md5", "enabled = false"),
        ],
        b"a b",
    );
    assert_eq!(out.status, RunStatus::Ran);
    assert_eq!(out.output, b"%61%20%62");
    let states: Vec<&StepState> = out.steps.iter().map(|s| &s.state).collect();
    assert_eq!(
        states,
        [
            &StepState::Ran {
                len: 9,
                warning: None
            },
            &StepState::Ran {
                len: 9,
                warning: None
            },
            &StepState::Off
        ]
    );
    assert!(out
        .steps
        .iter()
        .all(|s| s.branches.is_none() && s.runs <= 1));
    let built = recipe(&[upper()])
        .build(OpRegistry::builtin(), Profile::Workbench)
        .expect("builds");
    assert!(!built.has_flow());
}

// ---- hostile recipes ------------------------------------------------------------------

fn any_step() -> impl Strategy<Value = String> {
    let pick = |items: &'static [&'static str]| prop::sample::select(items);
    let on = prop::sample::select(&["", "", "", "enabled = false"][..]);
    let step = prop_oneof![
        (
            pick(&[",", "a", "\\n", "$R0"]),
            pick(&["stop", "keep", "drop"])
        )
            .prop_map(|(s, e)| st("fork", &format!("split = '{s}'\non_error = '{e}'"))),
        any::<bool>().prop_map(|all| st("merge", &format!("all = {all}"))),
        (
            pick(&["(.)", "(a)|(b)", "^(..)", "(\\d+)"]),
            pick(&["fail", "leave"])
        )
            .prop_map(|(p, u)| st(
                "register",
                &format!("pattern = '{p}'\nif_unmatched = '{u}'")
            )),
        (pick(&["a+", "(b)", "x*", ".", "$R1"]), any::<bool>())
            .prop_map(|(p, g)| st("subsection", &format!("pattern = '{p}'\nglobal = {g}"))),
        pick(&["l0", "l1"]).prop_map(|n| st("label", &format!("name = '{n}'"))),
        (pick(&["l0", "l1", ""]), 0u32..40)
            .prop_map(|(l, m)| st("jump", &format!("label = '{l}'\nmax_jumps = {m}"))),
        (
            pick(&[".", "a", "", "^.{0,40}$"]),
            any::<bool>(),
            pick(&["l0", "l1"])
        )
            .prop_map(|(p, i, l)| st(
                "jump-if",
                &format!("pattern = '{p}'\ninvert = {i}\nlabel = '{l}'")
            )),
        Just(st("return", "")),
        Just(st("comment", "text = 'x'")),
        Just(st("hex-encode", "")),
        Just(st("hex-decode", "")),
        Just(st("base64-encode", "")),
        Just(st("upper-case", "")),
        Just(st("md5", "")),
        pick(&["$R0", "b", "\\$R1", "$R1$R0", "aaaaaaaaaaaaaaaa"])
            .prop_map(|r| st("find-replace", &format!("find = 'a'\nreplace = '{r}'"))),
    ];
    (step, on).prop_map(|(step, on)| {
        if on.is_empty() {
            step
        } else {
            format!("{step}{on}\n")
        }
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Whatever the recipe and the input, a build is a typed refusal or a
    /// recipe that runs to an end within its budgets, in every profile and
    /// inline, without a panic.
    #[test]
    fn random_flow_recipes_always_terminate_within_budget(
        steps in prop::collection::vec(any_step(), 0..14),
        input in prop::collection::vec(prop_oneof![Just(b'a'), Just(b','), Just(b'\n'), Just(b'1'), any::<u8>()], 0..2000),
        stop_after in prop::option::of(0usize..15),
        focus in prop::collection::vec(0u32..4, 0..3),
    ) {
        let text = format!("id = \"t\"\n{}", if steps.is_empty() { "steps = []\n".to_owned() } else { steps.concat() });
        let Ok(table) = toml::from_str::<toml::Table>(&text) else { return Ok(()); };
        let mut r = Recipe::new("t");
        if let Some(list) = table.get("steps").and_then(|s| s.as_array()) {
            for (i, step) in list.iter().enumerate() {
                if let Some(Ok(op)) = step.as_table().map(|t| op_from_toml_table(t, i + 1)) {
                    r.operations.push(op);
                }
            }
        }
        for profile in [Profile::Workbench, Profile::Sample, Profile::Payload] {
            let Ok(built) = r.build(OpRegistry::builtin(), profile) else { continue; };
            let budgets = profile.budgets();
            let limits = RunLimits { stop_after, focus: focus.clone(), ..RunLimits::default() };
            let out = built.run(&input, &limits);
            prop_assert_eq!(out.steps.len(), r.operations.len());
            let runs: u64 = out.steps.iter().map(|s| u64::from(s.runs)).sum();
            prop_assert!(runs <= u64::from(budgets.runs));
            prop_assert!(out.output.len() <= budgets.output.max(input.len()));
            if let Some(inline) = built.run_inline(&input, &limits) {
                // An inline answer is the full run's answer.
                prop_assert_eq!(&inline.output, &out.output);
                prop_assert_eq!(inline.status.is_complete(), out.status.is_complete());
            }
            let _ = built.apply(&input);
        }
    }
}
