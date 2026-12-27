//! Recipe format (TOML `[[steps]]`), validation, runner and library tests
//! (docs/ux/cauldron.md §16 "Core", N2; spec §7).

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use proptest::prelude::*;
use serde_json::{json, Value};

use super::*;
use crate::ops::{builtins, OpError, OpRegistry};

fn parse(toml: &str) -> Result<Recipe, RecipeErrors> {
    Recipe::from_toml(toml.as_bytes())
}

fn refusal(toml: &str) -> String {
    parse(toml).unwrap_err().to_string()
}

const JWT_RECIPE: &str = r#"
id = "jwt-payload"

[[steps]]
op = "find-replace"
find = "^[^.]*\\.([^.]*)\\..*$"
replace = "$1"
regex = true

[[steps]]
op = "base64-decode"

[[steps]]
op = "json-beautify"
indent = "2"
"#;

fn jwt_recipe() -> Recipe {
    parse(JWT_RECIPE).expect("jwt recipe parses")
}

#[test]
fn spec_example_parses_and_runs() {
    let r = jwt_recipe();
    assert_eq!(r.name, "jwt-payload");
    assert_eq!(r.operations.len(), 3);
    let jwt = b"eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjMiLCJhZG1pbiI6dHJ1ZX0.sig";
    let out = r
        .build(OpRegistry::builtin(), Profile::Workbench)
        .unwrap()
        .run(jwt, &RunLimits::default());
    assert_eq!(out.status, RunStatus::Ran);
    assert_eq!(out.output, b"{\n  \"sub\": \"123\",\n  \"admin\": true\n}");
    assert_eq!(out.steps.len(), 3);
    assert_eq!(&*out.steps[0].title, "Find & replace");
    assert!(matches!(
        out.steps[2].state,
        StepState::Ran {
            len: 35,
            warning: None
        }
    ));
}

/// AP4 acceptance 3: `url-encode` twice (default arguments) then
/// `base32-encode` turns `<script>` into `base32("%253Cscript%253E")`.
#[test]
fn double_url_then_base32_recipe() {
    let r = parse(
        "id = \"double-url-b32\"\n\
         [[steps]]\nop = \"url-encode\"\n\
         [[steps]]\nop = \"url-encode\"\n\
         [[steps]]\nop = \"base32-encode\"\n",
    )
    .unwrap();
    let out = r
        .build(OpRegistry::builtin(), Profile::Workbench)
        .unwrap()
        .run(b"<script>", &RunLimits::default());
    assert_eq!(out.status, RunStatus::Ran);
    assert_eq!(
        String::from_utf8(out.output).unwrap(),
        "EUZDKM2DONRXE2LQOQSTENJTIU======"
    );
    // And back: base32-decode, url-decode twice.
    let back = parse(
        "id = \"undo\"\n\
         [[steps]]\nop = \"base32-decode\"\n\
         [[steps]]\nop = \"url-decode\"\n\
         [[steps]]\nop = \"url-decode\"\n",
    )
    .unwrap();
    let out = back
        .build(OpRegistry::builtin(), Profile::Workbench)
        .unwrap()
        .run(b"euzdkm2donrxe2lqoqstenjtiu", &RunLimits::default());
    assert_eq!(out.output, b"<script>");
}

#[test]
fn defaults_and_round_trip() {
    let r = parse("id = \"x\"\n[[steps]]\nop = \"md5\"\n").unwrap();
    assert_eq!(r.operations[0], RecipeOp::new("md5"));
    let text = String::from_utf8(r.to_toml()).unwrap();
    // The top-level identity is written as `id`; `op` leads each step table.
    assert!(text.contains("id = \"x\""), "{text}");
    assert!(text.contains("[[steps]]"), "{text}");
    assert!(text.contains("op = \"md5\""), "{text}");
    assert!(text.ends_with('\n'), "{text:?}");
    assert_eq!(Recipe::from_toml(text.as_bytes()).unwrap(), r);
    // The spec-shaped recipe round-trips byte-for-byte through the parser.
    let full = jwt_recipe();
    assert_eq!(Recipe::from_toml(&full.to_toml()).unwrap(), full);
    // Argument key order is kept (alphabetical, so find before replace).
    let j = String::from_utf8(full.to_toml()).unwrap();
    assert!(j.find("find =").unwrap() < j.find("replace =").unwrap());
    // A BOM is tolerated.
    let mut bom = b"\xEF\xBB\xBF".to_vec();
    bom.extend_from_slice(&full.to_toml());
    assert_eq!(Recipe::from_toml(&bom).unwrap(), full);
}

#[test]
fn name_alias_is_accepted_on_read() {
    // A file hand-written against an older draft used `name`; still read.
    let r = parse("name = \"legacy\"\nsteps = []\n").unwrap();
    assert_eq!(r.name, "legacy");
    // `id` wins when both are present.
    let r = parse("id = \"new\"\nname = \"old\"\nsteps = []\n").unwrap();
    assert_eq!(r.name, "new");
}

#[test]
fn description_is_optional_and_capped() {
    let r = parse("id = \"x\"\ndescription = \"d\"\nsteps = []\n").unwrap();
    assert_eq!(r.description.as_deref(), Some("d"));
    assert!(String::from_utf8(r.to_toml())
        .unwrap()
        .contains("description = \"d\""));
    let long = "d".repeat(MAX_DESCRIPTION_BYTES + 1);
    assert_eq!(
        refusal(&format!(
            "id = \"x\"\ndescription = \"{long}\"\nsteps = []\n"
        )),
        "\"description\" is over 1 KiB"
    );
}

/// One test per row of the §3.7 refusal table (TOML edition).
#[test]
fn refusal_table() {
    // too big
    let big = vec![b' '; MAX_RECIPE_BYTES + 1];
    assert_eq!(
        Recipe::from_toml(&big).unwrap_err().to_string(),
        "file is over 1 MiB"
    );
    // not UTF-8
    assert_eq!(
        Recipe::from_toml(&[0xff, 0xfe, 0x00])
            .unwrap_err()
            .to_string(),
        "file is not valid UTF-8"
    );
    // not TOML
    assert!(refusal("id = \"x\"\n[[steps]\nop =").starts_with("not valid TOML:"));
    // no id
    assert_eq!(refusal("steps = []\n"), "\"id\" is missing or empty");
    for id in ["\"\"", "\"   \""] {
        assert_eq!(
            refusal(&format!("id = {id}\nsteps = []\n")),
            "\"id\" is missing or empty"
        );
    }
    // id wrong type
    assert_eq!(refusal("id = 7\nsteps = []\n"), "\"id\" must be text");
    // steps missing / wrong type
    assert_eq!(refusal("id = \"x\"\n"), "\"steps\" is missing");
    assert_eq!(
        refusal("id = \"x\"\nsteps = {}\n"),
        "\"steps\" must be a list"
    );
    // step not a table
    assert_eq!(refusal("id = \"x\"\nsteps = [3]\n"), "step 1: not a table");
    // step without op
    assert_eq!(
        refusal("id = \"x\"\n[[steps]]\nfoo = \"bar\"\n"),
        "step 1: no \"op\""
    );
    // enabled wrong type
    assert_eq!(
        refusal("id = \"x\"\n[[steps]]\nop = \"md5\"\nenabled = \"yes\"\n"),
        "step 1: \"enabled\" must be true or false"
    );
    // unknown op
    assert_eq!(
        refusal(
            "id = \"x\"\n[[steps]]\nop = \"md5\"\n[[steps]]\nop = \"md5\"\n[[steps]]\nop = \"no-such-op\"\n"
        ),
        "step 3: unknown operation \"no-such-op\""
    );
    // unknown argument (refused by the operation, flattened args)
    assert_eq!(
        refusal("id = \"x\"\n[[steps]]\nop = \"md5\"\n[[steps]]\nop = \"find-replace\"\nflags = \"g\"\n"),
        "step 2 (Find & replace): unknown argument \"flags\""
    );
    // invalid argument
    assert_eq!(
        refusal("id = \"x\"\n[[steps]]\nop = \"md5\"\n[[steps]]\nop = \"find-replace\"\nfind = \"abcdefg(\"\nregex = true\n"),
        "step 2 (Find & replace): regex: unclosed group at 7"
    );
    // too many
    let mut many = String::from("id = \"x\"\n");
    for _ in 0..120 {
        many.push_str("[[steps]]\nop = \"md5\"\n");
    }
    assert_eq!(refusal(&many), "120 steps (at most 100)");
}

#[test]
fn unknown_keys_refused_at_every_level() {
    // Top-level unknown key.
    assert_eq!(
        refusal("id = \"x\"\nsteps = []\nauthor = \"me\"\n"),
        "unknown key \"author\""
    );
    // A stray step key is an argument, so the operation refuses it.
    assert_eq!(
        refusal("id = \"x\"\n[[steps]]\nop = \"md5\"\ndisabled = true\n"),
        "step 1 (MD5): unknown argument \"disabled\""
    );
}

#[test]
fn schema_types_and_names() {
    assert_eq!(refusal("id = \"x\"\nsteps = [3]\n"), "step 1: not a table");
    // A control char must be a TOML escape (raw control bytes are invalid TOML).
    assert_eq!(
        refusal("id = \"a\\u0007b\"\nsteps = []\n"),
        "\"id\" has control characters"
    );
    let long: String = "é".repeat(81);
    assert_eq!(
        refusal(&format!("id = \"{long}\"\nsteps = []\n")),
        "\"id\" is over 80 characters"
    );
    assert!(parse(&format!("id = \"{}\"\nsteps = []\n", "é".repeat(80))).is_ok());
}

#[test]
fn errors_are_collected_with_and_n_more() {
    let mut doc = String::from("id = \"x\"\n");
    for i in 0..8 {
        doc.push_str(&format!("[[steps]]\nop = \"nope{i}\"\n"));
    }
    let e = parse(&doc).unwrap_err();
    assert_eq!(e.total(), 8);
    assert_eq!(e.errors().count(), MAX_REPORTED);
    assert_eq!(e.first().position(), Some(1));
    assert_eq!(
        e.to_string(),
        "step 1: unknown operation \"nope0\" · and 7 more"
    );
    // Schema problems win over later stages.
    let e = parse("id = \"\"\nextra = 1\n[[steps]]\nop = \"no-such-op\"\n").unwrap_err();
    assert_eq!(e.total(), 2);
    assert_eq!(e.to_string(), "unknown key \"extra\" · and 1 more");
}

#[test]
fn off_operations_are_still_validated() {
    assert!(refusal(
        "id = \"x\"\n[[steps]]\nop = \"find-replace\"\nfind = \"(\"\nregex = true\nenabled = false\n"
    )
    .contains("regex: unclosed group"));
}

#[test]
fn caps_on_text_arguments() {
    let big = "a".repeat(64 * 1024 + 1);
    assert_eq!(
        refusal(&format!(
            "id = \"x\"\n[[steps]]\nop = \"find-replace\"\nreplace = \"{big}\"\n"
        )),
        "step 1 (Find & replace): replace: over 64 KiB"
    );
}

#[test]
fn validate_in_memory() {
    let mut r = Recipe::default();
    assert_eq!(r.name, UNTITLED);
    assert!(r.validate().is_ok());
    r.operations.push(RecipeOp::new("no-such-op"));
    assert_eq!(
        r.validate().unwrap_err().to_string(),
        "step 1: unknown operation \"no-such-op\""
    );
    r.operations.clear();
    r.name = String::new();
    assert_eq!(
        r.validate().unwrap_err().to_string(),
        "\"id\" is missing or empty"
    );
    assert_eq!(name_problem("ok"), None);
    assert_eq!(name_problem("a\nb"), Some(RecipeError::NameControl));
}

#[test]
fn run_states() {
    let input = b"hi";
    // No operations / all off pass the input through.
    let out = Recipe::default()
        .build(OpRegistry::builtin(), Profile::Workbench)
        .unwrap()
        .run(input, &RunLimits::default());
    assert_eq!(
        (out.status, out.output),
        (RunStatus::NoOperations, input.to_vec())
    );
    let mut r = single("hex-encode", json!({}));
    r.operations[0].enabled = false;
    let out = r
        .build(OpRegistry::builtin(), Profile::Workbench)
        .unwrap()
        .run(input, &RunLimits::default());
    assert_eq!(out.status, RunStatus::AllOff);
    assert_eq!(out.output, input);
    assert_eq!(out.steps[0].state, StepState::Off);
    assert!(r.all_off());

    // Off operations are skipped.
    let mut r = Recipe::new("x");
    r.operations = vec![
        RecipeOp::new("upper-case"),
        RecipeOp {
            enabled: false,
            ..RecipeOp::new("hex-encode")
        },
        RecipeOp::new("base64-encode"),
    ];
    let out = r
        .build(OpRegistry::builtin(), Profile::Workbench)
        .unwrap()
        .run(input, &RunLimits::default());
    assert_eq!(out.status, RunStatus::Ran);
    assert!(out.status.is_complete());
    assert_eq!(out.output, b"SEk=");
    assert_eq!(out.steps[1].state, StepState::Off);
    assert_eq!(
        out.steps[2].state,
        StepState::Ran {
            len: 4,
            warning: None
        }
    );

    // stop_after previews one operation.
    let limits = RunLimits {
        stop_after: Some(1),
        ..RunLimits::default()
    };
    let out = r
        .build(OpRegistry::builtin(), Profile::Workbench)
        .unwrap()
        .run(input, &limits);
    assert_eq!(out.output, b"HI");
    assert_eq!(out.steps[2].state, StepState::NotRun);
}

#[test]
fn failure_stops_the_run_and_keeps_the_failing_input() {
    let mut r = Recipe::new("x");
    r.operations = vec![
        RecipeOp::new("upper-case"),
        RecipeOp::new("hex-decode"),
        RecipeOp::new("md5"),
    ];
    let out = r
        .build(OpRegistry::builtin(), Profile::Workbench)
        .unwrap()
        .run(b"zz", &RunLimits::default());
    let RunStatus::Failed {
        position,
        title,
        error,
        ..
    } = &out.status
    else {
        panic!("{:?}", out.status);
    };
    assert_eq!((*position, &**title), (2, "Hex decode"));
    assert_eq!(error.to_string(), "invalid hex digit 0x5a at byte 0");
    assert_eq!(out.output, b"ZZ");
    assert!(matches!(out.steps[1].state, StepState::Failed(_)));
    assert_eq!(out.steps[2].state, StepState::NotRun);
}

#[test]
fn warnings_are_reported() {
    let out = single("find-replace", json!({}))
        .build(OpRegistry::builtin(), Profile::Workbench)
        .unwrap()
        .run(b"abc", &RunLimits::default());
    assert_eq!(out.status, RunStatus::Ran);
    assert_eq!(
        out.steps[0].state,
        StepState::Ran {
            len: 3,
            warning: Some(crate::ops::FIND_IS_EMPTY)
        }
    );
}

#[test]
fn output_cap_applies_to_every_step() {
    let mut r = Recipe::new("x");
    r.operations = vec![RecipeOp::new("hex-encode"), RecipeOp::new("md5")];
    let out = r
        .build(OpRegistry::builtin(), Profile::Workbench)
        .unwrap()
        .run(&[0u8; 600], &RunLimits::with_max_output(1000));
    assert_eq!(
        out.status,
        RunStatus::Failed {
            position: 1,
            title: "Hex encode".into(),
            branch: Vec::new(),
            error: OpError::OutputTooLarge { limit: 1000 }
        }
    );
}

#[test]
fn deadline_and_cancel() {
    let r = single("md5", json!({}));
    let built = r.build(OpRegistry::builtin(), Profile::Workbench).unwrap();
    let past = RunLimits {
        deadline: Some(Instant::now() - Duration::from_millis(1)),
        ..RunLimits::default()
    };
    assert_eq!(
        built.run(b"x", &past).status,
        RunStatus::TimedOut { position: 1 }
    );
    let flag = Arc::new(AtomicBool::new(true));
    let cancelled = RunLimits {
        cancel: Some(flag),
        ..RunLimits::default()
    };
    let out = built.run(b"x", &cancelled);
    assert_eq!(out.status, RunStatus::Cancelled { position: 1 });
    assert!(!out.status.is_complete());
    assert_eq!(out.output, b"x");
}

#[test]
fn build_op_and_titles() {
    assert!(build_op("md5", &json!({})).is_ok());
    assert_eq!(
        build_op("no-such-op", &json!({})).unwrap_err().to_string(),
        "step 1: unknown operation \"no-such-op\""
    );
    assert_eq!(RecipeOp::new("sha512").title(), "SHA-512");
    assert_eq!(RecipeOp::new("no-such-op").title(), "no-such-op");
}

// ---- library ----

#[test]
fn slugs() {
    assert_eq!(slug("jwt-payload"), "jwt-payload");
    assert_eq!(slug("  JWT  Payload!! v2 "), "jwt-payload-v2");
    assert_eq!(slug("ßé😀"), "recipe");
    assert_eq!(slug(""), "recipe");
    assert_eq!(slug("--a--b--"), "a-b");
    assert_eq!(slug("Résumé"), "r-sum");
    assert_eq!(slug("CON"), "con-recipe");
    assert_eq!(slug("lpt1"), "lpt1-recipe");
    assert_eq!(slug(&"ab-".repeat(40)).len(), 64);
    assert_eq!(slug(&format!("{}-b", "a".repeat(63))), "a".repeat(63));
    assert!(slug(&"a".repeat(200)).len() <= 64);
    assert_eq!(file_name_for("My recipe"), "my-recipe.toml");
}

#[test]
fn save_load_and_modes() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join(RECIPES_DIR);
    let r = jwt_recipe();
    let stamp = save(&dir, "jwt-payload.toml", &r, SaveMode::CreateNew).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| fs_mode(p) & 0o777;
        fn fs_mode(p: &Path) -> u32 {
            std::fs::metadata(p).unwrap().permissions().mode()
        }
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join("jwt-payload.toml")), 0o600);
    }
    let (loaded, stamp2) = load(&dir.join("jwt-payload.toml")).unwrap();
    assert_eq!(loaded, r);
    assert_eq!(stamp, stamp2);
    // Name taken.
    assert!(matches!(
        save(&dir, "jwt-payload.toml", &r, SaveMode::CreateNew),
        Err(LibraryError::Exists(_))
    ));
    assert_eq!(
        next_free_file_name(&dir, "jwt payload").as_deref(),
        Some("jwt-payload-2.toml")
    );
    // Replace with a matching stamp.
    let mut r2 = r.clone();
    r2.name = "renamed".into();
    let stamp3 = save(
        &dir,
        "jwt-payload.toml",
        &r2,
        SaveMode::Replace {
            expected: Some(stamp),
        },
    )
    .unwrap();
    // Changed on disk since: refused.
    assert!(matches!(
        save(
            &dir,
            "jwt-payload.toml",
            &r,
            SaveMode::Replace {
                expected: Some(stamp)
            }
        ),
        Err(LibraryError::ChangedOnDisk(_))
    ));
    // Forced replace.
    save(
        &dir,
        "jwt-payload.toml",
        &r,
        SaveMode::Replace { expected: None },
    )
    .unwrap();
    assert_ne!(stamp3, FileStamp::of(&r.to_toml()));
    // A removed file is recreated by Replace.
    std::fs::remove_file(dir.join("jwt-payload.toml")).unwrap();
    save(
        &dir,
        "jwt-payload.toml",
        &r,
        SaveMode::Replace {
            expected: Some(stamp3),
        },
    )
    .unwrap();
    // Bad names and invalid recipes are refused before writing.
    for bad in ["../x.toml", ".hidden.toml", "x.txt", "a/b.toml", ".toml"] {
        assert!(matches!(
            save(&dir, bad, &r, SaveMode::CreateNew),
            Err(LibraryError::BadFileName(_))
        ));
    }
    let mut invalid = r.clone();
    invalid.operations.push(RecipeOp::new("no-such-op"));
    assert!(matches!(
        save(&dir, "new.toml", &invalid, SaveMode::CreateNew),
        Err(LibraryError::Invalid(_))
    ));
    assert!(!dir.join("new.toml").exists());
}

#[cfg(unix)]
#[test]
fn symlinks_are_never_written_through() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("recipes");
    std::fs::create_dir(&dir).unwrap();
    let outside = tmp.path().join("outside.toml");
    std::fs::write(&outside, b"keep").unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("link.toml")).unwrap();
    let r = Recipe::new("x");
    assert!(matches!(
        save(&dir, "link.toml", &r, SaveMode::Replace { expected: None }),
        Err(LibraryError::Symlink(_))
    ));
    assert!(matches!(
        export(&dir.join("link.toml"), &r, true),
        Err(LibraryError::Symlink(_))
    ));
    assert_eq!(std::fs::read(&outside).unwrap(), b"keep");
    // A symlinked library folder is refused too.
    let linked = tmp.path().join("linked");
    std::os::unix::fs::symlink(&dir, &linked).unwrap();
    assert!(matches!(
        save(&linked, "a.toml", &r, SaveMode::CreateNew),
        Err(LibraryError::Symlink(_))
    ));
    assert!(matches!(scan(&linked), Err(LibraryError::Symlink(_))));
    assert!(matches!(
        load(&dir.join("link.toml")),
        Err(LibraryError::Symlink(_))
    ));
}

/// TX-T8: the Open picker's `key in file` mark and `N to fill in`.
#[test]
fn scan_says_which_files_hold_a_secret_and_what_is_left_to_fill() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("recipes");
    let mut keyed = Recipe::new("keyed");
    keyed
        .operations
        .push(RecipeOp::new("hmac").with_args(serde_json::json!({ "key": "6b" })));
    save(&dir, "keyed.toml", &keyed, SaveMode::CreateNew).unwrap();
    let mut open = Recipe::new("open");
    open.operations.push(RecipeOp::new("hmac"));
    save(&dir, "open.toml", &open, SaveMode::CreateNew).unwrap();
    let s = scan(&dir).unwrap();
    let keyed = s.entries[0].recipe.as_ref().unwrap();
    assert_eq!(
        (keyed.name.as_str(), keyed.secrets, keyed.to_fill),
        ("keyed", true, 0)
    );
    let open = s.entries[1].recipe.as_ref().unwrap();
    assert_eq!(
        (open.name.as_str(), open.secrets, open.to_fill),
        ("open", false, 1)
    );
}

#[test]
fn scan_lists_valid_and_unreadable_and_skips_the_rest() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("recipes");
    let missing = scan(&dir).unwrap();
    assert!(missing.missing);
    assert!(missing.entries.is_empty());
    std::fs::create_dir(&dir).unwrap();
    let mut b = Recipe::new("beta");
    b.operations.push(RecipeOp::new("md5"));
    save(&dir, "b.toml", &b, SaveMode::CreateNew).unwrap();
    save(&dir, "a.toml", &Recipe::new("Alpha"), SaveMode::CreateNew).unwrap();
    save(&dir, "a2.toml", &Recipe::new("alpha"), SaveMode::CreateNew).unwrap();
    std::fs::write(
        dir.join("old.toml"),
        b"id = \"o\"\n[[steps]]\nop = \"no-such-op\"\n",
    )
    .unwrap();
    std::fs::write(dir.join(".hidden.toml"), b"{}").unwrap();
    std::fs::write(dir.join("notes.txt"), b"x").unwrap();
    std::fs::create_dir(dir.join("sub.toml")).unwrap();
    std::fs::write(
        dir.join("sub.toml").join("c.toml"),
        Recipe::new("c").to_toml(),
    )
    .unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.join("b.toml"), dir.join("link.toml")).unwrap();
    let s = scan(&dir).unwrap();
    assert!(!s.missing);
    let names: Vec<(&str, &str)> = s
        .entries
        .iter()
        .map(|e| (e.display_name(), e.file_name.as_str()))
        .collect();
    assert_eq!(
        names,
        [
            ("Alpha", "a.toml"),
            ("alpha", "a2.toml"),
            ("beta", "b.toml"),
            ("old.toml", "old.toml")
        ]
    );
    assert_eq!(s.valid(), 3);
    assert_eq!(s.unreadable(), 1);
    assert_eq!(
        s.entries[2].recipe,
        Ok(RecipeSummary {
            name: "beta".into(),
            operations: 1,
            description: None,
            secrets: false,
            to_fill: 0,
        })
    );
    assert_eq!(
        s.entries[3].recipe,
        Err("step 1: unknown operation \"no-such-op\"".to_owned())
    );
    assert!(s.entries[0].modified.is_some());
}

#[test]
fn scan_caps_the_file_count() {
    let tmp = tempfile::tempdir().unwrap();
    for i in 0..(MAX_LIBRARY_FILES + 3) {
        std::fs::write(tmp.path().join(format!("r{i:04}.toml")), b"{}").unwrap();
    }
    let s = scan(tmp.path()).unwrap();
    assert_eq!(s.entries.len(), MAX_LIBRARY_FILES);
    assert_eq!(s.skipped, 3);
}

#[test]
fn import_and_export() {
    let tmp = tempfile::tempdir().unwrap();
    let r = jwt_recipe();
    let path = tmp.path().join("out.toml");
    export(&path, &r, false).unwrap();
    assert_eq!(import(&path).unwrap(), r);
    assert!(matches!(
        export(&path, &r, false),
        Err(LibraryError::Exists(_))
    ));
    export(&path, &r, true).unwrap();
    // Refusals.
    let none = tmp.path().join("x.toml");
    assert_eq!(
        import(&none).unwrap_err().to_string(),
        format!("no such file {}", none.display())
    );
    std::fs::write(&none, vec![b' '; MAX_RECIPE_BYTES + 1]).unwrap();
    assert_eq!(import(&none).unwrap_err(), LibraryError::TooLarge);
    std::fs::write(&none, b"id = \"x\"\n[[steps]\nop =").unwrap();
    assert!(import(&none)
        .unwrap_err()
        .to_string()
        .starts_with("not valid TOML:"));
    assert_eq!(import(tmp.path()).unwrap_err(), LibraryError::NotAFile);
    // A missing parent folder is an error, not created.
    assert!(matches!(
        export(&tmp.path().join("no/such/dir.toml"), &r, false),
        Err(LibraryError::Io(_))
    ));
}

// ---- properties ----

fn any_op() -> impl Strategy<Value = RecipeOp> {
    (
        prop::sample::select(
            // Operations that run as they are: no required argument to fill
            // in, and not key derivation or brute force (tested on their own).
            builtins()
                .filter(|s| s.group != crate::ops::OpGroup::Flow)
                .filter(|s| {
                    (s.build)(&json!({})).is_ok_and(|op| op.class() == crate::ops::OpClass::Plain)
                })
                .map(|s| s.id)
                .collect::<Vec<_>>(),
        ),
        any::<bool>(),
    )
        .prop_map(|(id, enabled)| RecipeOp {
            enabled,
            ..RecipeOp::new(id)
        })
}

fn any_recipe() -> impl Strategy<Value = Recipe> {
    (
        "[a-zA-Z0-9 ._-]{1,20}",
        prop::collection::vec(any_op(), 0..6),
    )
        .prop_map(|(name, ops)| {
            let mut r = Recipe::new(&name);
            if name.trim().is_empty() {
                r.name = "x".into();
            }
            r.operations = ops;
            r
        })
}

proptest! {
    #[test]
    fn serde_round_trip(r in any_recipe()) {
        let bytes = r.to_toml();
        prop_assert_eq!(Recipe::from_toml(&bytes).unwrap(), r.clone());
        prop_assert!(r.validate().is_ok());
    }

    #[test]
    fn arbitrary_bytes_never_panic(data in prop::collection::vec(any::<u8>(), 0..300)) {
        let _ = Recipe::from_toml(&data);
    }

    #[test]
    fn arbitrary_text_never_panics(text in "\\PC{0,200}", input in prop::collection::vec(any::<u8>(), 0..64)) {
        if let Ok(r) = Recipe::from_toml(text.as_bytes()) {
            // Whatever parses also validates, builds and runs.
            prop_assert!(r.validate().is_ok());
            let out = r.build(OpRegistry::builtin(), Profile::Workbench).unwrap().run(&input, &RunLimits::with_max_output(4096));
            prop_assert_eq!(out.steps.len(), r.operations.len());
        }
    }

    #[test]
    fn runs_never_panic_and_respect_the_cap(
        r in any_recipe(),
        input in prop::collection::vec(any::<u8>(), 0..128),
        cap in 0usize..512,
    ) {
        let built = r.build(OpRegistry::builtin(), Profile::Workbench).unwrap();
        let out = built.run(&input, &RunLimits::with_max_output(cap));
        prop_assert_eq!(out.steps.len(), r.operations.len());
        if matches!(out.status, RunStatus::Ran) {
            prop_assert!(out.output.len() <= cap);
        }
    }
}

/// TX-T8 `from_panels`: every Transmuter transform is a recipe step that
/// builds back to the same transform.
#[test]
fn every_transform_is_a_recipe_step_that_builds_back_to_it() {
    for t in crate::transmuter::Transform::CATALOG {
        let op = op_for_transform(*t).unwrap_or_else(|| panic!("no operation is {}", t.id()));
        let back = crate::ops::transmuter_transform(&op.op, &Value::Object(op.args.clone()));
        assert_eq!(back, Some(*t), "{} -> {op:?}", t.id());
    }
    let r = Recipe::from_chain(&[
        crate::transmuter::Transform::Base64Decode,
        crate::transmuter::Transform::HexEncode,
    ]);
    assert_eq!(r.name, UNTITLED);
    let ids: Vec<&str> = r.operations.iter().map(|o| o.op.as_str()).collect();
    assert_eq!(ids, ["base64-decode", "hex-encode"]);
    assert!(r.validate().is_ok());
}

/// CRASHFILES-7: a saved recipe loads again. Steps that are each within
/// their limits made a file over [`MAX_RECIPE_BYTES`].
#[test]
fn a_saved_recipe_is_never_too_large_to_load() {
    let tmp = tempfile::tempdir().unwrap();
    let step = RecipeOp {
        op: "find-replace".into(),
        args: json!({ "find": "a", "replace": "b".repeat(60 * 1024) })
            .as_object()
            .unwrap()
            .clone(),
        enabled: true,
    };
    let mut r = jwt_recipe();
    r.operations = vec![step; 20];
    r.validate().expect("every step is within its limits");
    if save(tmp.path(), "big.toml", &r, SaveMode::CreateNew).is_ok() {
        let back = load(&tmp.path().join("big.toml"));
        assert!(back.is_ok(), "saved, then: {}", back.unwrap_err());
    }
}
