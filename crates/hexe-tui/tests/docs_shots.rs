//! The hidden `hexe docs-shots` command renders a TUI scene headless: the
//! real app on the example project, drawn to a `TestBackend`, written as SVG.

#![allow(clippy::expect_used)] // test code: a spawn or I/O failure should fail the test loudly

use std::process::{Command, Stdio};

/// One small lens-shell scene: Traffic of the example project, one row
/// selected, a single shot at the end.
const SCENE: &str = r#"
[[scene]]
name = "traffic"
size = [100, 24]
steps = [
  { keys = "G" },
  { wait_for = "Traffic" },
]
"#;

#[test]
fn a_tui_scene_renders_headless_to_a_non_empty_svg() {
    let dir = tempfile::tempdir().expect("temp dir");
    let scenes = dir.path().join("scenes.toml");
    std::fs::write(&scenes, SCENE).expect("write scene file");
    let out = dir.path().join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_hexe"))
        .arg("docs-shots")
        .arg("--scenes")
        .arg(&scenes)
        .arg("--out")
        .arg(&out)
        .arg("--text")
        // The command pins HOME itself; this only keeps the caller's
        // config out of the way should it read anything before that.
        .env("HOME", dir.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("spawn hexe binary");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "docs-shots failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(stdout.contains("ok    traffic"), "stdout:\n{stdout}");

    let svg = std::fs::read_to_string(out.join("traffic.svg")).expect("traffic.svg written");
    assert!(
        svg.starts_with("<svg"),
        "not an SVG: {}",
        svg.chars().take(80).collect::<String>()
    );
    assert!(svg.trim_end().ends_with("</svg>"));
    assert!(
        svg.len() > 1000,
        "suspiciously small SVG ({} bytes)",
        svg.len()
    );

    // The screen is the lens shell over the example session: the context
    // line names the Traffic lens and the oldest row (#1, `GET /`) is listed.
    let text = std::fs::read_to_string(out.join("traffic.txt")).expect("traffic.txt written");
    assert!(!text.trim().is_empty());
    assert!(text.contains("Traffic"), "screen:\n{text}");
    assert!(text.contains("GET"), "screen:\n{text}");
}
