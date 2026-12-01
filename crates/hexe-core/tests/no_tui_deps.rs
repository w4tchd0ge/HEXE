//! Guards architecture rule 1: the engine crate never depends on terminal crates.

#[test]
fn core_manifest_has_no_terminal_dependencies() {
    let manifest = include_str!("../Cargo.toml");
    for forbidden in ["ratatui", "crossterm", "tui-textarea"] {
        assert!(
            !manifest.contains(forbidden),
            "hexe-core must not depend on `{forbidden}`"
        );
    }
}
