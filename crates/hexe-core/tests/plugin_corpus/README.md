# Plugin conformance corpus (PC1)

**Frozen. Never edit a file in this folder.** Add new files only, as new
corpus entries, each with its hash in `../plugin_corpus.rs`.

These are the plugins that loaded at plugin API 1.2, before Phase PC
(`docs/arch/plugin-contributions.md`) added anything:

- the seven shipped examples, byte for byte as `docs/examples/plugins/*.rhai`
  were then (`graph-risk.rhai` is the graph example);
- `demo-rhai.rhai` and `demo-rhai-http.rhai`: the sources of the two built-in
  Rhai demos (`hexe_core::plugin::demo::RHAI_DEMO_SOURCE`, `RHAI_HTTP_SOURCE`);
- `fixture.rs`: the traffic, selection, operation input and graph they are
  run against (data only).
- `limits.rhai`: not an example but a test-only plugin, written against 1.2,
  that asks for more than hexe allows, so that the refusals (views,
  operations, graph writes, the store), the caps and the cuts a script can
  reach are in a pin with their exact text.

Not covered: matchers (`Surface::Matcher`) are native-only and
`Surface::Register` is the host's own (a failed `register`), so no script
reaches them, and the native demo registers neither. A text pane over
256 KiB cannot be built by a script (Rhai's string limit applies to the
whole value), so that cut is not pinned either.

`../plugin_corpus.rs` holds the SHA-256 of every file here and fails on a
changed, missing or unlisted file. It loads each script as API 1.2 and
compares what it registers and how it answers with the pins in
`../plugin_corpus_pins/`; `crates/hexe-tui/src/tools/plugin_tab/corpus_pins.rs`
pins how the views are drawn.

The rule: every plugin here loads unchanged and behaves the same in every
later version of plugin API major 1. A change that needs a file or a pin
edited breaks a 1.2 plugin: stop, do not edit.

Two kinds of pin, two rules:

- The files here and the pins in `../plugin_corpus_pins/` are the hard
  freeze: no commit edits one, ever.
- The TUI snapshots (`corpus_pins.rs`) draw the plugin tab alone, without
  hexe's tab bar, rail or status line. They may change only in a commit
  whose one purpose is hexe's own look (a UI-overhaul package, or the
  WP-18 look items in a commit of their own), and only in frames, glyphs
  and spacing, never in a plugin's text, rows, order, actions or state. A
  commit that adds or changes a plugin API surface never changes one.
