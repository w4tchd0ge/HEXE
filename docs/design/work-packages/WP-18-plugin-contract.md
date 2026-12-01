# WP-18 — Plugin tab contract (view API v2)

**Size:** L · **Depends on:** WP-03, WP-08 · **Wave:** 5

## Goal
A plugin tab looks and works like a built-in lens: HEXE draws all chrome, rows carry entities so
pivots and verbs work, panes declare empty states, actions declare consequences and outbound
targets, and style roles cover severity, status, scope and methods.

## REDESIGN sections
§5 (all) · §2.2 roles · §2.6 Context line, Outbound confirm · P1, P3, P4.

## Files likely touched
`crates/hexe-core/src/plugin/view.rs` (v2 types, `VIEW_API_VERSION = 2`, v1 compatibility),
`crates/hexe-core/src/plugin/` Rhai bridge bindings for the new fields, `tools/plugin_tab/**`
(render through the shared context line, `graph_node` from `entity`, empty states, footer from key
hints, actions via consequence), the built-in demo plugin (Hosts seen) updated to v2,
`docs/PLUGIN_VIEWS.md` ("Look like HEXE" section + checklist), `testkit/capture/wp_18.rs` (five
plugin states + the reference mockup).

## Must NOT touch
`crates/hexe-core/src/graph/**` (consume `NodeRef` resolution through WP-08's API), other tools.

## Tasks
1. v2 types (REDESIGN §5.3) with serde/Rhai, bounded like v1; v1 plugins load unchanged.
2. Host: shared context line (title chip `◇`, switcher, filter wired to `ViewEvent::Input`,
   count, status cells), header rules, status line hints (first 3 bound key hints + `Space more`),
   Space ▸ App group with actions.
3. Rows with `entity` resolve to graph nodes → pivot menu, `t`, send-to, marks.
4. Empty state per pane; fault/loading states unchanged copy but on the shared component.
5. Actions with `Sends` require a `target` and run through `OutboundPolicy`; `Destroys` get release
   buttons + confirm/undo; host-drawn only.
6. `EmitFinding` drafts appear in Findings with a `◇ plugin` origin chip.

## Acceptance criteria
Captures `plugin__{fault,loading,empty,populated,table}` at 80/120/200 and the §5.4 reference
mockup. Tests: v1 plugin still renders; a v2 row with `entity: Host` offers pivots; a `Sends`
action without target is refused at registration; `StyleRole::Severity(High)` renders like the
Findings badge. Gate green; `docs/PLUGIN_VIEWS.md` updated.

## Closes
A-393, A-394, A-395, A-396, A-397, A-398, A-640, A-641, A-642, A-643, A-644, A-645.

## Deviations
_(fill in when done)_
