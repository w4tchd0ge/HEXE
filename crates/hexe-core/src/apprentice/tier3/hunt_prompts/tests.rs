//! Tests for the hunt-prompt library (AT4): the bundled built-ins, the declared
//! check ids cross-checked against the real scanner checks, the pure composer,
//! the layered load with id shadowing, hostile-file robustness, the coverage-cell
//! enumerator, and the carried MIT notice.

use std::collections::BTreeSet;

use super::*;
use crate::insertion::{Context, HeaderClass};
use crate::scanner::load_builtin_checks;

/// The ten class ids and the special discipline id, as README documents them.
const CLASS_IDS: &[&str] = &[
    "injection",
    "access-control-and-logic",
    "web-protocol-and-auth",
    "client-side",
    "ai-and-llm",
    "protocols-rpc-and-messaging",
    "data-isolation",
    "resource-and-availability",
    "obvious-exposures",
    "source-only-classes",
];

/// The id set of the real bundled scanner checks a class may lean on.
fn real_check_ids() -> BTreeSet<String> {
    load_builtin_checks()
        .expect("built-in checks load")
        .iter()
        .map(|c| c.id().to_owned())
        .collect()
}

#[test]
fn all_ten_classes_and_core_discipline_load_as_builtins() {
    let lib = HuntPromptLibrary::builtin();
    // The core discipline is present, non-empty, titled, and observational.
    let core = lib.core_discipline();
    assert_eq!(core.id(), CORE_DISCIPLINE_ID);
    assert!(!core.body().trim().is_empty());
    assert!(
        core.title().to_lowercase().contains("discipline"),
        "{}",
        core.title()
    );
    assert_eq!(core.class(), ScanClass::Passive);
    assert_eq!(core.source(), PromptSource::Builtin);

    // Exactly the ten documented classes, each non-empty and titled.
    let ids: Vec<&str> = lib.classes().iter().map(|p| p.id()).collect();
    for id in CLASS_IDS {
        assert!(ids.contains(id), "missing class {id}: {ids:?}");
    }
    assert_eq!(lib.classes().len(), CLASS_IDS.len(), "{ids:?}");
    for p in lib.classes() {
        assert!(!p.body().trim().is_empty(), "{} is empty", p.id());
        assert!(!p.title().trim().is_empty(), "{} has no title", p.id());
        assert_eq!(p.source(), PromptSource::Builtin);
    }
}

#[test]
fn built_in_bodies_are_the_verbatim_bundled_files() {
    let lib = HuntPromptLibrary::builtin();
    // The composer and body accessors must carry the files byte-for-byte.
    assert_eq!(lib.core_discipline().body(), CORE_DISCIPLINE_SRC);
    assert_eq!(
        lib.class("injection").unwrap().body(),
        include_str!("prompts/injection.md")
    );
    assert_eq!(
        lib.class("source-only-classes").unwrap().body(),
        include_str!("prompts/source-only-classes.md")
    );
}

#[test]
fn declared_check_ids_name_real_bundled_checks() {
    let lib = HuntPromptLibrary::builtin();
    let real = real_check_ids();
    let mut total = 0usize;
    for p in lib.classes() {
        for id in p.checks() {
            assert!(
                real.contains(id),
                "class {} names unknown check `{id}`; real = {real:?}",
                p.id()
            );
            total += 1;
        }
    }
    // The aggregate is non-empty (the library actually references checks).
    assert!(total > 0, "no class named any check");

    // Every class but `source-only-classes` (which defers to source review)
    // names at least one check.
    for p in lib.classes() {
        if p.id() == "source-only-classes" {
            assert!(
                p.checks().is_empty(),
                "source-only unexpectedly named checks"
            );
        } else {
            assert!(!p.checks().is_empty(), "class {} named no checks", p.id());
        }
    }
}

#[test]
fn check_parsing_is_specific_and_deduped() {
    let lib = HuntPromptLibrary::builtin();
    // Injection names a known, ordered, de-duplicated spread.
    let injection = lib.class("injection").unwrap().checks();
    for want in [
        "reflected-input",
        "open-redirect",
        "path-traversal",
        "time-blind",
    ] {
        assert!(injection.contains(&want.to_owned()), "{injection:?}");
    }
    // No duplicates in any class.
    for p in lib.classes() {
        let mut seen = BTreeSet::new();
        for id in p.checks() {
            assert!(seen.insert(id), "duplicate check {id} in {}", p.id());
        }
    }
    // The protocols class mentions the `custom` insertion Context in backticks;
    // it is a Context label, not a check id, and must not be collected.
    let protocols = lib.class("protocols-rpc-and-messaging").unwrap().checks();
    assert!(!protocols.contains(&"custom".to_owned()), "{protocols:?}");
}

#[test]
fn hunt_task_prompt_prepends_core_discipline() {
    let lib = HuntPromptLibrary::builtin();
    let composed = lib.hunt_task_prompt("injection").expect("injection exists");
    let core = lib.core_discipline().body();
    let class = lib.class("injection").unwrap().body();
    // Core discipline first, then the class body, verbatim.
    assert!(composed.starts_with(core), "core not prepended");
    assert!(composed.ends_with(class), "class body not appended");
    assert_eq!(composed, format!("{core}\n\n{class}"));
    // An unknown class composes nothing.
    assert!(lib.hunt_task_prompt("no-such-class").is_none());
}

#[test]
fn classes_allowing_reflects_the_intrusive_gate() {
    let lib = HuntPromptLibrary::builtin();
    // No built-in class is intrinsically intrusive, so both postures enumerate
    // every class; the gate is a seam that honours an intrusive classification.
    assert_eq!(lib.classes_allowing(false).len(), lib.classes().len());
    assert_eq!(lib.classes_allowing(true).len(), lib.classes().len());
    for p in lib.classes() {
        assert!(!p.is_gated(), "{} is unexpectedly gated", p.id());
    }
}

#[test]
fn config_then_project_layers_shadow_by_id() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("config");
    let project = dir.path().join("project");
    std::fs::create_dir(&config).unwrap();
    std::fs::create_dir(&project).unwrap();

    // A user-level override of a built-in class, plus a brand-new class.
    std::fs::write(
        config.join("injection.md"),
        "# My injection sweep\n\ntext\n",
    )
    .unwrap();
    std::fs::write(config.join("my-extra.md"), "# Extra class\n\nbody\n").unwrap();
    // A project-level override of the user override.
    std::fs::write(
        project.join("injection.md"),
        "# Project injection\n\nproject body\n",
    )
    .unwrap();

    let mut lib = HuntPromptLibrary::builtin();
    let n_builtin = lib.classes().len();

    let r1 = lib.load_dir(&config, PromptSource::Config);
    assert_eq!(r1.shadowed, ["injection"]);
    assert_eq!(r1.loaded, ["injection", "my-extra"]);
    assert!(r1.errors.is_empty(), "{r1:?}");
    assert_eq!(lib.classes().len(), n_builtin + 1); // +my-extra, injection shadowed
    assert_eq!(
        lib.class("injection").unwrap().title(),
        "My injection sweep"
    );
    assert_eq!(
        lib.class("injection").unwrap().source(),
        PromptSource::Config
    );

    let r2 = lib.load_dir(&project, PromptSource::Project);
    assert_eq!(r2.shadowed, ["injection"]);
    assert_eq!(lib.class("injection").unwrap().title(), "Project injection");
    assert_eq!(
        lib.class("injection").unwrap().source(),
        PromptSource::Project
    );
    // A loaded class defaults to Active and parses no checks when none declared.
    assert_eq!(lib.class("my-extra").unwrap().class(), ScanClass::Active);
    assert!(lib.class("my-extra").unwrap().checks().is_empty());
}

#[test]
fn a_loaded_core_discipline_replaces_the_shared_one() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("_core-discipline.md"),
        "# My discipline\n\nmine\n",
    )
    .unwrap();
    let mut lib = HuntPromptLibrary::builtin();
    let before = lib.classes().len();
    let report = lib.load_dir(dir.path(), PromptSource::Project);
    assert_eq!(report.shadowed, [CORE_DISCIPLINE_ID]);
    // It replaced the discipline, not added a class.
    assert_eq!(lib.classes().len(), before);
    assert_eq!(lib.core_discipline().title(), "My discipline");
    // The composer now uses the replacement.
    let composed = lib.hunt_task_prompt("injection").unwrap();
    assert!(composed.starts_with("# My discipline"));
}

#[test]
fn hostile_prompt_files_are_skipped_without_panic() {
    let dir = tempfile::tempdir().unwrap();
    // Oversized: over the cap.
    let big = format!(
        "# Big\n\n{}",
        "a".repeat((MAX_PROMPT_FILE_BYTES as usize) + 10)
    );
    std::fs::write(dir.path().join("big.md"), big).unwrap();
    // Empty / whitespace only.
    std::fs::write(dir.path().join("empty.md"), "   \n\n").unwrap();
    // Not UTF-8.
    std::fs::write(dir.path().join("bytes.md"), [0xff, 0xfe, 0x00, 0x01]).unwrap();
    // A good one to prove the bad neighbours do not block it.
    std::fs::write(dir.path().join("good.md"), "# Good class\n\nbody\n").unwrap();
    // Not a prompt file: wrong extension and a hidden file.
    std::fs::write(dir.path().join("notes.txt"), "nope").unwrap();
    std::fs::write(dir.path().join(".hidden.md"), "# hidden\n").unwrap();

    let mut lib = HuntPromptLibrary::builtin();
    let report = lib.load_dir(dir.path(), PromptSource::Project);
    assert_eq!(report.loaded, ["good"], "{report:?}");
    let failed: BTreeSet<String> = report
        .errors
        .iter()
        .filter_map(|e| {
            e.path
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_owned)
        })
        .collect();
    assert_eq!(
        failed,
        ["big.md", "bytes.md", "empty.md"]
            .into_iter()
            .map(str::to_owned)
            .collect()
    );
    assert!(lib.class("good").is_some());
}

#[test]
fn a_missing_directory_is_an_empty_report() {
    let dir = tempfile::tempdir().unwrap();
    let mut lib = HuntPromptLibrary::builtin();
    let before = lib.clone();
    let report = lib.load_dir(&dir.path().join("nope"), PromptSource::Config);
    assert!(report.is_empty());
    assert_eq!(lib, before, "a missing dir changed the library");
}

#[cfg(unix)]
#[test]
fn a_prompt_file_linking_out_of_the_folder_is_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let outside = dir.path().join("secret.md");
    std::fs::write(&outside, "# secret\n\nsensitive\n").unwrap();
    let prompts = dir.path().join("prompts");
    std::fs::create_dir(&prompts).unwrap();
    std::os::unix::fs::symlink(&outside, prompts.join("evil.md")).unwrap();
    std::fs::write(prompts.join("ok.md"), "# ok\n\nbody\n").unwrap();

    let mut lib = HuntPromptLibrary::builtin();
    let report = lib.load_dir(&prompts, PromptSource::Project);
    assert_eq!(report.loaded, ["ok"], "{report:?}");
    assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
    assert!(report.errors[0].path.ends_with("evil.md"));
    assert!(
        report.errors[0]
            .message
            .contains("outside the prompts folder"),
        "{}",
        report.errors[0].message
    );
    // The secret contents never reached the library or the error message.
    assert!(!report.errors[0].message.contains("sensitive"));
    assert!(lib.class("secret").is_none());
}

#[test]
fn cells_for_is_the_bounded_cartesian_product() {
    let lib = HuntPromptLibrary::builtin();
    let nodes = ["host:1", "endpoint:2"];
    let contexts = vec![
        Context::ParamValue,
        Context::HeaderValue(HeaderClass::Custom),
    ];
    let classes = vec![
        lib.class("injection").unwrap(),
        lib.class("client-side").unwrap(),
    ];
    let cells = cells_for(&nodes, &contexts, &classes);
    assert_eq!(cells.len(), 2 * 2 * 2);
    // Node-major, then context, then class order.
    assert_eq!(cells[0].node, "host:1");
    assert_eq!(cells[0].context, Context::ParamValue);
    assert_eq!(cells[0].class, "injection");
    assert_eq!(cells[1].class, "client-side");
    assert_eq!(cells[2].context, Context::HeaderValue(HeaderClass::Custom));
    // Every class id in a cell is a real loaded class.
    for cell in &cells {
        assert!(lib.class(&cell.class).is_some());
    }
}

#[test]
fn cells_for_is_capped() {
    // A pathological node count cannot balloon memory.
    let lib = HuntPromptLibrary::builtin();
    let nodes: Vec<u32> = (0..(MAX_COVERAGE_CELLS as u32)).collect();
    let contexts = vec![Context::ParamValue, Context::CookieValue];
    let classes: Vec<&HuntPrompt> = lib.classes().iter().collect();
    let cells = cells_for(&nodes, &contexts, &classes);
    assert_eq!(cells.len(), MAX_COVERAGE_CELLS);
}

#[test]
fn cells_for_empties() {
    let lib = HuntPromptLibrary::builtin();
    let classes: Vec<&HuntPrompt> = lib.classes().iter().collect();
    assert!(cells_for::<&str>(&[], &[Context::ParamValue], &classes).is_empty());
    assert!(cells_for(&["n"], &[], &classes).is_empty());
    assert!(cells_for(&["n"], &[Context::ParamValue], &[]).is_empty());
}

#[test]
fn the_mit_notice_is_bundled_and_carried() {
    // The MIT notice file ships alongside the prompts and is reachable in code.
    assert!(LICENSE_MIT.contains("MIT License"), "{LICENSE_MIT}");
    assert!(LICENSE_MIT.contains("Cloudflare, Inc."));
    assert!(LICENSE_MIT.contains("without restriction"));
    // The attribution const names the source and port version.
    assert!(ATTRIBUTION.contains("security-audit-skill"));
    assert!(ATTRIBUTION.contains("Cloudflare"));
    assert_eq!(PORT_VERSION, "hunt-prompts/v1");
}
