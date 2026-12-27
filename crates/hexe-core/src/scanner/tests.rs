//! Loader/compile unit tests for the check model (no network; the runner is
//! exercised end-to-end against a local server in
//! `crates/hexe-core/tests/scanner_check.rs`).

use super::check::{
    Check, CheckKind, NoFileResolver, NoRecipeResolver, PayloadResolver, RecipeResolver,
};
use super::error::CheckLoadError;
use crate::recipe::Recipe;

/// A resolver that returns a fixed payload list for any `@file` reference.
struct FixedResolver(Vec<Vec<u8>>);

impl PayloadResolver for FixedResolver {
    fn resolve(&self, _reference: &str) -> Result<Vec<Vec<u8>>, String> {
        Ok(self.0.clone())
    }
}

fn load(toml: &str) -> Result<Check, CheckLoadError> {
    Check::from_toml(toml.as_bytes(), &NoFileResolver)
}

#[test]
fn loads_a_minimal_single_check() {
    let check = load(
        r#"
        [check]
        id = "x"
        kind = "single"
        payloads = ["a", "b"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["root:.*:0:0:"]
        "#,
    )
    .expect("loads");
    assert_eq!(check.id(), "x");
    assert_eq!(check.name(), "x"); // defaults to id
    assert_eq!(check.kind(), CheckKind::Single);
    assert_eq!(check.payloads().len(), 2);
    assert_eq!(check.steps().len(), 1);
    assert!(check.steps()[0].is_insertion());
    assert_eq!(check.insertion_index(), 0);
    assert_eq!(check.detect_on_index(), 0);
}

#[test]
fn single_and_one_step_sequence_compile_identically() {
    let single = load(
        r#"
        [check]
        id = "s"
        kind = "single"
        payloads = ["p"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["x"]
        "#,
    )
    .unwrap();
    let sequence = load(
        r#"
        [check]
        id = "s"
        kind = "sequence"
        payloads = ["p"]
        [[check.step]]
        id = "probe"
        source = "insertion"
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["x"]
        "#,
    )
    .unwrap();
    assert_eq!(single.steps().len(), sequence.steps().len());
    assert_eq!(single.insertion_index(), sequence.insertion_index());
    assert_eq!(single.detect_on_index(), sequence.detect_on_index());
}

#[test]
fn rejects_unknown_key_with_position() {
    let err = load(
        r#"
        [check]
        id = "x"
        kind = "single"
        bogus = 1
        payloads = ["p"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["x"]
        "#,
    )
    .unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("TOML parse error"), "got: {msg}");
    assert!(msg.contains("line"), "error should carry a position: {msg}");
    assert!(msg.contains("bogus"), "error should name the key: {msg}");
}

#[test]
fn a_callback_member_needs_a_planted_oracle_payload() {
    let check = |payloads: &str, wait: &str| {
        load(&format!(
            r#"
            [check]
            id = "oob"
            kind = "single"
            payloads = {payloads}
            [check.detect]
            mode = "any"
              [[check.detect.of]]
              type = "callback"
              channels = ["dns", "smtp"]
            [check.run]
            {wait}
            "#
        ))
    };
    let err = check(r#"["plain"]"#, "").unwrap_err().to_string();
    assert!(err.contains("{{oast.host}}"), "{err}");
    let ok = check(r#"["x@{{oast.host}}"]"#, "oast_wait_secs = 999").unwrap();
    assert!(ok.uses_oast());
    assert!(ok.has_callback());
    // The wait is clamped to the ceiling.
    assert_eq!(
        ok.run_config().oast_wait.as_secs(),
        super::check::MAX_OAST_WAIT_SECS
    );
    let default = check(r#"["{{oast.url}}"]"#, "").unwrap();
    assert_eq!(
        default.run_config().oast_wait.as_secs(),
        super::check::DEFAULT_OAST_WAIT_SECS
    );
    // A planted payload without a callback member is fine (reflection of it).
    let reflect = load(
        r#"
        [check]
        id = "r"
        kind = "single"
        payloads = ["{{oast.id}}"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "reflect"
        "#,
    )
    .unwrap();
    assert!(reflect.uses_oast());
    assert!(!reflect.has_callback());
}

#[test]
fn rejects_unknown_matcher_key() {
    let err = load(
        r#"
        [check]
        id = "x"
        kind = "single"
        payloads = ["p"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["x"]
          nonsense = true
        "#,
    )
    .unwrap_err();
    assert!(err.to_string().contains("nonsense"));
}

#[test]
fn rejects_two_insertion_steps() {
    let err = load(
        r#"
        [check]
        id = "x"
        kind = "sequence"
        payloads = ["p"]
        [[check.step]]
        id = "a"
        source = "insertion"
        [[check.step]]
        id = "b"
        source = "insertion"
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["x"]
        "#,
    )
    .unwrap_err();
    assert!(err.to_string().contains("exactly one `insertion`"));
}

#[test]
fn rejects_zero_insertion_steps() {
    let err = load(
        r#"
        [check]
        id = "x"
        kind = "sequence"
        payloads = ["p"]
        [[check.step]]
        id = "a"
        source = "template"
        request = "GET / HTTP/1.1\nHost: h"
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["x"]
        "#,
    )
    .unwrap_err();
    assert!(err.to_string().contains("exactly one `insertion`"));
}

#[test]
fn detect_on_names_a_step() {
    let check = load(
        r#"
        [check]
        id = "x"
        kind = "sequence"
        payloads = ["p"]
        [[check.step]]
        id = "poison"
        source = "insertion"
        [[check.step]]
        id = "observe"
        source = "template"
        request = "GET /c HTTP/1.1\nHost: h"
        [check.detect]
        on = "observe"
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["x"]
        "#,
    )
    .unwrap();
    assert_eq!(check.detect_on_index(), 1);
    assert_eq!(check.insertion_index(), 0);
}

#[test]
fn unknown_detect_on_is_an_error() {
    let err = load(
        r#"
        [check]
        id = "x"
        kind = "sequence"
        payloads = ["p"]
        [[check.step]]
        id = "probe"
        source = "insertion"
        [check.detect]
        on = "nope"
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["x"]
        "#,
    )
    .unwrap_err();
    assert!(err.to_string().contains("names no step"));
}

#[test]
fn requires_payloads() {
    let err = load(
        r#"
        [check]
        id = "x"
        kind = "single"
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["x"]
        "#,
    )
    .unwrap_err();
    assert!(err.to_string().contains("payloads"));
}

#[test]
fn file_payloads_need_a_resolver() {
    let toml = r#"
        [check]
        id = "x"
        kind = "single"
        payloads = "@sqli/time.txt"
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["x"]
    "#;
    assert!(Check::from_toml(toml.as_bytes(), &NoFileResolver).is_err());
    let resolver = FixedResolver(vec![b"a".to_vec(), b"b".to_vec()]);
    let check = Check::from_toml(toml.as_bytes(), &resolver).unwrap();
    assert_eq!(check.payloads().len(), 2);
}

#[test]
fn inline_recipe_transforms_payloads() {
    let check = load(
        r#"
        [check]
        id = "x"
        kind = "single"
        payloads = ["a b"]
        [[check.recipe.steps]]
        op = "url-encode"
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["x"]
        "#,
    )
    .unwrap();
    // url_encode turns the space into %20 (the exact op is validated by the
    // recipe engine; we only assert the chain is wired and changes the bytes).
    let out = check.transform(b"a b").unwrap();
    assert_ne!(out, b"a b");
    assert!(out.windows(3).any(|w| w == b"%20"));
}

/// A resolver that returns one fixed recipe for any name.
struct FixedRecipe(Recipe);

impl RecipeResolver for FixedRecipe {
    fn resolve(&self, _name: &str) -> Result<Recipe, String> {
        Ok(self.0.clone())
    }
}

#[test]
fn named_recipe_reference_resolves_and_transforms() {
    const CHECK: &str = r#"
        [check]
        id = "x"
        kind = "single"
        payloads = ["a b"]
        recipe = "double-url-upper"
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["x"]
        "#;
    // Without a recipe resolver the named reference is a clear load error.
    let err = Check::from_toml(CHECK.as_bytes(), &NoFileResolver).unwrap_err();
    assert!(
        matches!(err, CheckLoadError::RecipeResolve { .. }),
        "{err:?}"
    );
    // A resolver that returns a url-encode recipe wires the transform.
    let recipe = Recipe::from_toml(b"id = \"double-url-upper\"\n[[steps]]\nop = \"url-encode\"\n")
        .expect("recipe parses");
    let check =
        Check::from_toml_with(CHECK.as_bytes(), &NoFileResolver, &FixedRecipe(recipe)).unwrap();
    let out = check.transform(b"a b").unwrap();
    assert!(out.windows(3).any(|w| w == b"%20"));
}

#[test]
fn unresolvable_named_recipe_is_a_clear_error() {
    const CHECK: &str = r#"
        [check]
        id = "x"
        kind = "single"
        payloads = ["a"]
        recipe = "missing"
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["x"]
        "#;
    let err =
        Check::from_toml_with(CHECK.as_bytes(), &NoFileResolver, &NoRecipeResolver).unwrap_err();
    let msg = err.to_string();
    assert!(msg.contains("recipe `missing`"), "{msg}");
}

#[test]
fn bad_capture_regex_is_a_positioned_load_error() {
    let err = load(
        r#"
        [check]
        id = "x"
        kind = "sequence"
        payloads = ["p"]
        [[check.step]]
        id = "fetch"
        source = "template"
        request = "GET / HTTP/1.1\nHost: h"
          [[check.step.capture]]
          name = "csrf"
          via = "regex"
          pattern = "("
          required = true
        [[check.step]]
        id = "submit"
        source = "insertion"
        [check.detect]
        on = "submit"
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["x"]
        "#,
    )
    .unwrap_err();
    assert!(matches!(err, CheckLoadError::CaptureRegex { .. }));
}

#[test]
fn builtin_checks_load() {
    // Every shipped file loads on its own (named in the failure), rather
    // than pinning how many there are: adding a check must not need a test
    // edit, dropping or breaking one must fail here.
    for (name, src) in super::check::builtin_check_files() {
        if let Err(e) = Check::from_toml(src.as_bytes(), &super::check::NoFileResolver) {
            panic!("built-in check {name} does not load: {e}");
        }
    }
    let checks = super::check::load_builtin_checks().expect("built-ins load");
    assert_eq!(checks.len(), super::check::builtin_check_files().len());
    // The registry holds every one of them (none shadowed by an id clash).
    let reg = super::CheckRegistry::builtin().expect("registry");
    for c in &checks {
        assert!(
            reg.get(c.id()).is_some(),
            "{} missing from the registry",
            c.id()
        );
    }
    // QA-2641 (SC5): `@base` checks derive their payloads at run time and
    // pair checks carry pairs; every other built-in has a payload list.
    assert!(checks.iter().all(|c| match c.payload_kind() {
        super::PayloadKind::Lines => !c.payloads().is_empty(),
        super::PayloadKind::Base(_) => true,
        super::PayloadKind::Pairs => !c.pairs().is_empty(),
    }));
    assert!(checks.iter().all(|c| !c.contexts().is_empty()));
    // Ids are unique (a duplicate would silently shadow in the registry).
    let mut ids: Vec<&str> = checks.iter().map(|c| c.id()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), checks.len());
    assert!(checks.iter().any(|c| c.id() == "reflected-input"));
    assert!(checks.iter().any(|c| c.id() == "time-blind"));
    assert!(checks.iter().any(|c| c.id() == "host-injection"));
    assert!(checks
        .iter()
        .any(|c| c.id() == "oob-interaction" && c.has_callback()));
}

/// F1: a `time` member judges the fastest test sample, so the loader sends at
/// least `samples` copies of each payload — one stalled response cannot match.
#[test]
fn time_member_raises_the_insertion_repeat_to_its_samples() {
    let builtin = super::check::load_builtin_checks().expect("built-ins load");
    let time_blind = builtin.iter().find(|c| c.id() == "time-blind").unwrap();
    assert_eq!(time_blind.steps()[0].repeat, 2);

    let three = load(
        r#"
        [check]
        id = "t"
        kind = "single"
        payloads = ["x"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "time"
          threshold_ms = 1000
          samples = 3
        "#,
    )
    .unwrap();
    assert_eq!(three.steps()[0].repeat, 3);

    // A hostile `samples` cannot inflate the cost past the cap.
    let huge = load(
        r#"
        [check]
        id = "t"
        kind = "single"
        payloads = ["x"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "time"
          threshold_ms = 1000
          samples = 100000
        "#,
    )
    .unwrap();
    assert_eq!(huge.steps()[0].repeat, 8);

    // No `time` member: untouched.
    let plain = builtin
        .iter()
        .find(|c| c.id() == "reflected-input")
        .unwrap();
    assert_eq!(plain.steps()[0].repeat, 1);
}

/// F4: a `signature` pattern may carry its own weight.
#[test]
fn signature_patterns_take_per_pattern_weights() {
    let check = load(
        r#"
        [check]
        id = "w"
        kind = "single"
        payloads = ["x"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = ["strong", { pattern = "weak", weight = 0.25 }]
        "#,
    )
    .unwrap();
    assert_eq!(check.detect().of.len(), 1);

    // An unknown key inside the pattern table is refused, positioned.
    let err = load(
        r#"
        [check]
        id = "w"
        kind = "single"
        payloads = ["x"]
        [check.detect]
        mode = "any"
          [[check.detect.of]]
          type = "signature"
          patterns = [{ pattern = "weak", wieght = 0.25 }]
        "#,
    )
    .unwrap_err();
    assert!(matches!(err, CheckLoadError::Toml(_)), "{err:?}");
}

fn check_with(extra_check: &str, member: &str, run: &str) -> Result<Check, CheckLoadError> {
    load(&format!(
        r#"
        [check]
        id = "e"
        kind = "single"
        payloads = ["x"]
        {extra_check}
        [check.detect]
        mode = "all"
          [[check.detect.of]]
          {member}
        [check.run]
        {run}
        "#
    ))
}

/// E4: `negate` and `min_matched` load onto the member; nonsense is refused.
#[test]
fn negate_and_min_matched_load_and_validate() {
    let c = check_with("", "type = \"diff\"\nnegate = true", "").unwrap();
    assert!(c.detect().of[0].negate);
    assert_eq!(c.detect().of[0].min_matched, None);

    let c = check_with(
        "",
        "type = \"signature\"\npatterns = [\"ok\"]\nmin_matched = 2",
        "",
    )
    .unwrap();
    assert_eq!(c.detect().of[0].min_matched, Some(2));
    assert!(!c.detect().of[0].negate);

    for bad in [
        "type = \"signature\"\npatterns = [\"ok\"]\nmin_matched = 0",
        "type = \"time\"\nthreshold_ms = 10\nmin_matched = 2",
        "type = \"callback\"\nmin_matched = 2",
        "type = \"diff\"\nnew_only = true",
    ] {
        let err = check_with("", bad, "").unwrap_err();
        assert!(
            matches!(err, CheckLoadError::Invalid { .. }),
            "{bad}: {err:?}"
        );
    }
}

/// E5 / E12: run knobs.
#[test]
fn control_kind_and_stop_on_first_load() {
    use super::ControlKind;
    let d = check_with("", "type = \"reflect\"", "").unwrap();
    assert_eq!(d.run_config().control, ControlKind::Canary);
    assert!(d.run_config().stop_on_first);
    let c = check_with(
        "",
        "type = \"reflect\"",
        "control = \"repeat\"\nstop_on_first = false",
    )
    .unwrap();
    assert_eq!(c.run_config().control, ControlKind::Repeat);
    assert!(!c.run_config().stop_on_first);
    let c = check_with("", "type = \"reflect\"", "control = \"typed\"").unwrap();
    assert_eq!(c.run_config().control, ControlKind::Typed);
    assert!(check_with("", "type = \"reflect\"", "control = \"magic\"").is_err());
}

/// E6 / E10 / E11: preconditions decide whether a baseline is needed; class and
/// descriptive text load; unknown values are refused.
#[test]
fn when_class_and_info_load() {
    use super::ScanClass;
    let plain = check_with("", "type = \"reflect\"", "calibrate = false").unwrap();
    assert!(!plain.needs_baseline());
    assert_eq!(plain.class(), ScanClass::Active);
    assert_eq!(plain.info(), &super::CheckInfo::default());

    // A request-only precondition sends nothing extra.
    let method = check_with(
        "[check.when]\nmethod = [\"post\"]\nvalue = \"^[0-9]+$\"",
        "type = \"reflect\"",
        "calibrate = false",
    )
    .unwrap();
    assert!(!method.needs_baseline());
    // A response precondition and a `new_only` signature both need one.
    let status = check_with(
        "[check.when]\nstatus = [401, 403]\nmedia_type = [\"application/json\"]\nheader = [\"etag\"]",
        "type = \"reflect\"",
        "calibrate = false",
    )
    .unwrap();
    assert!(status.needs_baseline());
    let new_only = check_with(
        "",
        "type = \"signature\"\npatterns = [\"x\"]\nnew_only = true",
        "calibrate = false",
    )
    .unwrap();
    assert!(new_only.needs_baseline());

    let meta = check_with(
        "class = \"intrusive\"\ndescription = \"d\"\nremediation = \"r\"\nverify = \"v\"\nreferences = [\"CWE-1\"]",
        "type = \"reflect\"",
        "",
    )
    .unwrap();
    assert!(meta.is_intrusive());
    assert_eq!(meta.info().description.as_deref(), Some("d"));
    assert_eq!(meta.info().verify.as_deref(), Some("v"));
    assert_eq!(meta.info().references, ["CWE-1"]);

    for bad in [
        "class = \"passive\"",
        "class = \"nuclear\"",
        "[check.when]\nvalue = \"(\"",
        "[check.when]\nstatus = [99]",
        "[check.when]\nmethod = [\"\"]",
    ] {
        let err = check_with(bad, "type = \"reflect\"", "").unwrap_err();
        assert!(
            matches!(err, CheckLoadError::Invalid { .. }),
            "{bad}: {err:?}"
        );
    }
    // An unknown precondition key is a positioned TOML error.
    let err = check_with("[check.when]\nstatsu = [200]", "type = \"reflect\"", "").unwrap_err();
    assert!(matches!(err, CheckLoadError::Toml(_)), "{err:?}");
}

/// Only the built-ins that leave state behind are intrusive (plan §6 + Q4:
/// `rendered-fetch` stores a marker, `mail-interaction` sends mail through
/// the target; plan §7, §11 Q4: the SC4/SC5 state-changing checks; QA-2641:
/// SC5 adds three that store data or poison a cache); every other built-in
/// is not (they would vanish from the dropdown by default). Every tentative
/// "nothing changed" check says what to verify.
#[test]
fn builtin_checks_declare_class_and_verify_text() {
    const INTRUSIVE: &[&str] = &[
        "mass-assignment",
        "prototype-pollution-server",
        "stored-reflection",
        "cache-poisoning-confirm",
        "persistent-mass-assignment",
        "rendered-fetch",
        "mail-interaction",
        // SC6 (plan §7): the race and rate checks spend a one-time action,
        // can leave half-written state or lock an account — intrusive.
        "limit-overrun",
        "parallel-divergence",
        "rate-limit-missing",
        // SC7 (plan §8, baseline defaults 12–13): alias batching probes a
        // rate limit, the upload checks store a file — intrusive.
        "graphql-alias-batching",
        "upload-filename-reflection",
        "upload-type-trust",
        // SC8.c: the stored-input tracer ships as a built-in and plants a
        // marker on the target (stores data) — intrusive.
        "stored-input-tracer",
        // SR3 (2026-12-26): the command-injection rework split its aggressive
        // quote-breakout / chaining / Windows-wait variants into a separate
        // sibling gated behind `[scanner] intrusive_checks` — intrusive.
        "command-injection-intrusive",
        // SR4 (roadmap §5 M4): Elli's payload decision 2026-12-22 —
        // an accepted negative/out-of-range value and a GraphQL mutation
        // honoured over GET can both change data on the target, so both are
        // intrusive, off by default and never in a default profile.
        "negative-value-accepted",
        "graphql-get-mutation",
    ];
    let checks = super::check::load_builtin_checks().expect("built-ins load");
    for c in &checks {
        assert_eq!(c.is_intrusive(), INTRUSIVE.contains(&c.id()), "{}", c.id());
        // "Nothing changed" = a negated `diff` (a negated signature, such
        // as cache-key-candidate's "not private", is not that family).
        let negated = c
            .detect()
            .of
            .iter()
            .any(|m| m.negate && m.matcher.meta().kind == crate::matcher::MatcherKind::Diff);
        if negated || c.id() == "identifier-enumeration" {
            assert!(c.info().verify.is_some(), "{} needs a verify line", c.id());
            assert_eq!(
                c.run_config().control,
                super::ControlKind::Repeat,
                "{}",
                c.id()
            );
        }
    }
}

/// SC1 grade keys: `max_confidence` on a member, `[[check.raise]]` and
/// `[check.run] corroborate` load, and their bad forms are refused.
#[test]
fn grade_keys_load_and_validate() {
    let base = |extra_member: &str, tail: &str| {
        format!(
            r#"
            [check]
            id = "g"
            kind = "single"
            payloads = ["p"]
            [check.detect]
            mode = "any"
              [[check.detect.of]]
              type = "reflect"
              {extra_member}
            {tail}
            "#
        )
    };
    let ok = load(&base(
        "max_confidence = 0.5",
        r#"
        [[check.raise]]
        severity = "medium"
        confidence = 0.95
          [check.raise.if]
          type = "signature"
          patterns = ["x"]
        [check.run]
        corroborate = true
        recheck = true
        "#,
    ))
    .expect("loads");
    // `[check.run] recheck` (renamed from `confirm`, which collided with
    // the scope confirm). Read through Debug so the test does not pin the
    // Rust field name.
    assert!(
        format!("{:?}", ok.run_config()).contains("recheck: true"),
        "{:?}",
        ok.run_config()
    );
    assert_eq!(ok.detect().of[0].max_confidence, Some(0.5));
    assert_eq!(ok.raises().len(), 1);
    assert_eq!(ok.raises()[0].confidence, Some(0.95));
    assert!(ok.run_config().corroborate);

    for (member, tail, needle) in [
        ("max_confidence = 1.5", "", "max_confidence"),
        (
            "",
            "[[check.raise]]\n[check.raise.if]\ntype = \"reflect\"",
            "needs `severity` or `confidence`",
        ),
        (
            "",
            "[[check.raise]]\nconfidence = 2.0\n[check.raise.if]\ntype = \"reflect\"",
            "within 0.0..=1.0",
        ),
        (
            "",
            "[[check.raise]]\nconfidence = 0.9\n[check.raise.if]\ntype = \"time\"\nthreshold_ms = 5",
            "cannot use `time`",
        ),
        (
            "",
            "[check.run]\ncorroborate = true\nstop_on_first = false",
            "`corroborate` needs `stop_on_first`",
        ),
        (
            "",
            "[[check.raise]]\nconfidence = 0.9\nbogus = 1\n[check.raise.if]\ntype = \"reflect\"",
            "bogus",
        ),
    ] {
        let err = load(&base(member, tail)).unwrap_err().to_string();
        assert!(err.contains(needle), "{needle}: {err}");
    }
}

/// Every built-in check still compiles with the SC1 grade keys.
#[test]
fn builtin_checks_compile() {
    for (name, src) in super::check::builtin_check_files() {
        Check::from_toml(src.as_bytes(), &NoFileResolver).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

/// SR2: `control = "sibling"` loads, needs calibration, and the active
/// `dedup = "host"` key loads while other dedup values are refused.
#[test]
fn sibling_control_and_host_dedup_load() {
    use super::ControlKind;
    let c = check_with("", "type = \"diff\"", "control = \"sibling\"").unwrap();
    assert_eq!(c.run_config().control, ControlKind::Sibling);
    assert!(!c.dedup_host());
    let err = check_with(
        "",
        "type = \"diff\"",
        "control = \"sibling\"\ncalibrate = false",
    )
    .unwrap_err();
    assert!(matches!(err, CheckLoadError::Invalid { .. }), "{err:?}");

    let h = check_with("dedup = \"host\"", "type = \"reflect\"", "").unwrap();
    assert!(h.dedup_host());
    for bad in ["dedup = \"path\"", "dedup = \"nope\""] {
        let err = check_with(bad, "type = \"reflect\"", "").unwrap_err();
        assert!(
            matches!(err, CheckLoadError::Invalid { .. }),
            "{bad}: {err:?}"
        );
    }
}

/// SR2: `when.path` / `when.path_not` compile; a bad regex is a load error.
#[test]
fn when_path_loads_and_bad_regexes_are_refused() {
    let ok = check_with(
        "[check.when]\npath = '\\.[a-z]+\\z'\npath_not = '/api/'",
        "type = \"reflect\"",
        "",
    );
    assert!(ok.is_ok(), "{ok:?}");
    for bad in ["path = '('", "path_not = '['"] {
        let err =
            check_with(&format!("[check.when]\n{bad}"), "type = \"reflect\"", "").unwrap_err();
        assert!(
            matches!(err, CheckLoadError::Invalid { .. }),
            "{bad}: {err:?}"
        );
    }
}

proptest::proptest! {
    /// A real check with a piece replaced: a check or an error, never a
    /// panic (check files are shared between testers).
    #[test]
    fn a_damaged_check_file_is_read_without_a_panic(
        at in 0usize..4096,
        len in 0usize..64,
        with in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..16),
    ) {
        let mut src = include_bytes!("checks/auth-header-not-enforced.toml").to_vec();
        let at = at % (src.len() + 1);
        let end = (at + len).min(src.len());
        src.splice(at..end, with);
        let _ = Check::from_toml(&src, &NoFileResolver);
    }
}
