//! Regression guard for QA-4: crossterm 0.29's mouse parser computes
//! `column - 1` / `row - 1` unchecked, so a report with a 0 coordinate
//! (`ESC [ < 0 ; 0 ; 0 M`) panicked the input task in debug builds. The
//! parser is private to crossterm, so the fix is a profile override; this
//! test fails if it is removed while we are still on an affected crossterm.
//! Verified end to end with the pty harness (`scripts/qa/pty_drive.py a3`).

#[test]
fn workspace_disables_overflow_checks_for_crossterm_in_dev() {
    let manifest = include_str!("../../../Cargo.toml");
    let lock = include_str!("../../../Cargo.lock");
    let affected = lock.contains("name = \"crossterm\"\nversion = \"0.29.");
    if !affected {
        return; // re-check QA-4 on the new version, then drop the override
    }
    let compact: String = manifest.split_whitespace().collect();
    assert!(
        compact.contains("[profile.dev.package.crossterm]overflow-checks=false"),
        "keep the QA-4 crossterm overflow-checks override in Cargo.toml"
    );
}
