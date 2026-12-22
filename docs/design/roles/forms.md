# Roles group B: forms and dialogs

Design note, Phase 1 (vibe3, `vibe/roles-forms`, sweep items R3.1–R3.5,
R5.1). Status: **design accepted; Phase 2 in progress**. Paths are under
`crates/hexe-tui/src/`; line numbers are from main @ `a35b014e2` (path
lane landed), where every sweep item was re-checked; corrections are marked **(corrected)**.

## 0. What the path lane landed (verified on main @ a35b014e2)

`feat/role-owned-path-completion` landed on main (merge `8912e3a00`, tip
`a35b014e2`) with rule 12 ("behaviour belongs to the role"):

- `Field(Path)` offers `field.complete`, added only by
  `ui/roles/field::with_complete` (`field.rs:66`), resolved to
  `Action::FieldComplete` (agent `Never`); kit gains
  `ui/kit/form::PathComplete` (`form.rs:628`), the field's description
  carries the last completion note (`with_note`).
- `dispatch::ROLE_KEYS` (`dispatch.rs:119`): `(node action, keymap action
  it rides)` — today `[(field.complete, "focus.next")]`. `Tab`
  (`focus.next`) on a focused `Field(Path)` runs completion; `View::key`
  intercepts, `gesture` never runs a role-owned action on press
  (`dispatch.rs:512`), help lists the action with the rode key
  (`help.rs:390`). No new chord.
- Vocabulary test `testkit/capture/vocabulary.rs` walks the whole window
  tree of every capture scenario **and** of the forms with a path field
  no scenario opens: a path-named `TextInput`/`Field(Text)`, or a
  `Field(Path)` without `field.complete`, fails the build.
- The Jobs form's wordlist is a `Field(Path)` with `with_complete` +
  `with_note` (`jobs/tree.rs:624-641`); the focused field is marked
  `FOCUSED` so role keys reach it. **(corrected)** The lane **kept** the
  `mouse.jobs_tool`/`mouse.jobs_field` ids (`jobs/actions.rs:89-90`);
  replacing them is this group's work (R5.1), not the lane's.
- **(added)** QA-3069 (open, minor): Transmuter recipe Path arguments are
  `Field(Path)` built **without** `with_complete`
  (`transmuter/recipe/tree.rs:566`), and no capture scenario opens them,
  so the vocabulary test cannot see them. Our Transmuter port (step 2)
  fixes it: `with_complete` + a scenario that opens a Path argument.
  **(landed, d0770fd97)** — and more than the note planned: `with_complete`
  alone would have *regressed* Tab (the dispatcher turns Tab on a focused
  `Field(Path)` offering `field.complete` into `Action::FieldComplete`,
  which nothing answered). The fix therefore also wires the answer: form
  `PathComplete` state, `form_key` asking through `RecipeApi::complete_path`
  (EngineHandle → `assets().complete`), the `EngineNotice::Assets` arm, and
  the Help line showing what the last Tab found — Jobs' wordlist pattern.
  No built-in op declares a Path argument (only plugin ops can), so the
  vocabulary extra_state `transmuter/recipe-path-arg` injects a test op's
  registry (TX-T10's `set_ops` way) and drives the form open.
  Other `with_complete` users the lane added: Settings' wordlist path
  (`settings/tree.rs:382`), the Map's path prompts (`target/nodes.rs:417`),
  the save prompt (`shell/tree.rs:194`).

**Our work extends the same three mechanisms:** `ROLE_KEYS` entries,
role-owned node actions added in one place per role, and rules in the
existing vocabulary test.

## 1. Inventory (verified at 93e9761dd)

### 1.1 Dialog builds — 11, not 10 **(corrected)**

| # | Dialog | Tree built at | Controls / actions today | Keys today | Drawn by |
|---|---|---|---|---|---|
| 1 | Findings export/import | `tools/findings/tree.rs:953` | `Field(choice)`+`ListBoxOption`s, `CheckBox` group, `Field(bool)`="on", `Field(text)` — all one id `mouse.findings_transfer`; `Toolbar "Buttons"` `nav.confirm`/`nav.cancel`, buttons **not** focusable; ctx=`text_input` | hand: `findings/transfer.rs:384-396` | own render |
| 2 | Jobs "Run a tool" + "Edit command" | `tools/jobs/tree.rs:553`, `:249` | `Field(choice)`+`ListBoxOption`s `mouse.jobs_tool`, `Field(text)` `mouse.jobs_field`; wordlist now `Field(Path)` + `field.complete` (path lane, `jobs/tree.rs:624-641`); `Toolbar` `nav.confirm`/`nav.cancel`, not focusable; ctx=`text_input` | hand: `jobs/form.rs:271-348` (`handle`) | own render |
| 3 | Settings rule form | `tools/settings/rules_form.rs:147` | `Field`s all `mouse.proxy_rule_field`; `Field(bool)`="[x] on"; `Toolbar` real ids (`proxy.rule.save` primary, `proxy.rule.test`/`proxy.rule.delete` **secondary**, `nav.cancel`); buttons focusable; ctx=`settings` | hand: `settings/rules_ui.rs:638-746` | own render (`settings/render.rs:590`) |
| 4 | Recast group dialog | `tools/recast/group/form.rs:192` | every control one id `mouse.recast_group_dialog`; `Field(choice)` cycles ("Next mode"); 3 `Toolbar`s; Remove/Delete group `destructive`; focusable; ctx=`recast_group` | hand: `recast/group.rs:1223-1426` | **shared form role** (`recast/render.rs:108`) |
| 5 | Recast rename / method | `tools/recast/tree.rs:1075` | bare `TextInput` + `Paragraph`s + loose `Button`s `nav.confirm`/`nav.cancel`, focusable | keymap ctx | **shared dialog role** |
| 6 | Cast Settings Edit decoded / Transmute… | `tools/cast_settings/form.rs:82` | form-role dialog; ctx=`cast_settings` | keymap ctx + hand | **shared form role** (`recast/render.rs:116`) |
| 7 | Scanner rerun form | `tools/scanner/tree.rs:588` | `ComboBox`×3 `mouse.scanner_form_open`, `TextInput`/`CheckBox` `mouse.scanner_form_field`, loose `Button`s (**no toolbar**) `mouse.scanner_form_button`, **Cancel primary**; focusable; ctx=`text_input` | hand: `scanner/form.rs:789-797` | own render |
| 8 | Transmuter recipe save (+ picker, +1) | `tools/transmuter/recipe/tree.rs:734`, `:316`, `:833` | bare `TextInput`s + loose `Button`s `mouse.transmuter_recipe`, **Cancel primary**, not focusable; Dialog label "Dialog"; ctx=`text_input`/`transmuter_catalog` | hand: `transmuter/recipe/dialog.rs:211` | own render |
| 9 | Target modals (creds, remove, rule, scan, origins, path, args) | `tools/target/nodes.rs:394` | **bare `Dialog` frame node only — no children in the tree**; forms tree-invisible; the lane gave the Map's path prompts `Field(Path)` + `with_complete` (`nodes.rs:405-417`) | hand: `target/creds.rs:367-427`, `target/remove_form.rs:320-331`, + scope.rs | own render |
| 10 | Canary form dialog **(sweep missed it)** | `tools/canary/tree.rs:530` | `TextInput` + confirm/cancel `Button`s, **Cancel primary**; no snapshot opens it | keymap ctx | own render |
| 11 | App-level overlays, **not in the tree**: Quick Cast forms/ask, save prompt | `tools/quick_cast_form.rs`, `quick_cast_ask.rs`, `save_file.rs` | own `CastFormClick` hit regions; save prompt becomes shell `#prompt` `Field(Path)` on the path lane | hand: `quick_cast_form.rs:687-723` | `ui/cast_form.rs` |

The sweep's "10 Dialog trees, 5 builds" holds in spirit; the table is
what main actually has. "9 hand-written key handlers" **confirmed**
(8 in the listed files; the Settings rule form's lives in `rules_ui.rs`).

### 1.2 Choice pickers — 6 ways **(was 5)**

`Field(choice)`+`ListBoxOption`s under one shared mouse id (Findings,
Jobs); cycling `Field(choice)` "Next mode" (Recast group); `ComboBox`
dropdown `mouse.scanner_form_open` (Scanner); method `Button` menu
`recast.method_menu` "GET ▾"; radio `Button` rows `findings.status.*` /
`findings.severity.*`; `ListBox` catalog picker (Transmuter).

### 1.3 Toggles — 5 ways **(was 4)**

`CheckBox` (Findings filters, Scanner); `Button` value="off"
(`ritual.filter.*`); plain `Button` labelled with the action title
(`target.filter.*`); `Field(bool)` = "on" (Findings, Recast group) vs
"[x] on" (Settings rule form, kit `pieces`); `Button "Toggle"` under a
`ListItem` `mouse.settings_toggle` (Settings sections).

### 1.4 Destructive flag; 1.5 Esc **(both confirmed)**

Only Recast sets `ActionKind::Destructive` (`recast/tree.rs:379,492,866`,
`recast/group/form.rs:615,624`); `proxy.drop` is `secondary` (Held
snapshot `held__two_held`), `proxy.rule.delete` `secondary` (rule-form
snapshot); Cancel is `primary` in Scanner, Transmuter, Canary dialogs.
`nav.cancel`=esc global (`keymap.default.toml:118`), rebound
`oast.show_interactions`=esc (`:576`), `cast_settings.back`=esc (`:1357`);
every form also hand-matches `Key::Esc`.

### 1.6 Mouse-only button ids **(counts corrected)**

Verified at this main: Transmuter tree snapshots **77 mouse.\* of 77**
(exact); Settings **46 of 50** (exact); Recast **65 of 378** across all
snapshots — the task file's "Recast group dialog 92" is that dialog's
*total* action count; its mouse-only count is **34 of 92**
**(corrected)**. Findings 94 of 366 per sweep (not re-counted).

### 1.7 The shared role today

`ui/roles/form.rs` + `field.rs` are drawn **only by Recast** (group
dialog, Cast Settings dialogs); `ui/roles/dialog.rs` only by Recast
rename/method. `ui/kit/form.rs` (value widgets, the one validator) is
used by Settings, Transmuter recipe, Extensions, Recast template.

## 2. Target role design

**The form `Dialog` role owns, inside a `MODAL` subtree:** Tab order,
Enter/Esc, and the confirm/cancel toolbar. **`Field(kind)` owns:** what
Space and the arrows do, per kind. One behaviour per kind, everywhere.

**Interim terms (coordinator GO, until the user decides):** new field
actions get **no chords**; the arrows question (Right/Left vs Down/Up)
and cycle-vs-pick stay open — **each dialog keeps its current keys for
now**; **every old id stays as an alias** while its replacement rolls
out; new rules go into the **existing** vocabulary test, not a new one.

### 2.1 Role-owned keys (extends `dispatch::ROLE_KEYS`, no new chords)

| Key (rides) | Node action | On role | Meaning |
|---|---|---|---|
| `focus.next`/`focus.prev` (Tab/BackTab) | *existing keymap actions* | `Dialog` (MODAL) | move focus between `FOCUSABLE` descendants in tree order, wrapping; hand-rolled Tab matching dies |
| `nav.confirm` (Enter) | *existing* | `Dialog` | run the default button: the `Toolbar "Buttons"` child offering the **Primary** action |
| `nav.cancel` (Esc) | *existing* | `Dialog` | close, discarding (never auto-applies) |
| Space | `{field.toggle}` (new placeholder) | `Field(Bool)`, `CheckBox` | flip the value |
| Right/Left (or Down/Up — the user picks, §5) | `{field.step_next}`/`{field.step_prev}` (new) | `Field(Choice)`, `Field(Int)`, `Field(Float)` | step the value (kit `form::step`: clamped; choice wraps only if the look says so) |
| Enter/Space on a choice | `{field.pick}` (new placeholder) | `Field(Choice)` | open the option list (cycle vs pick is the user's call, §5) |

New ids are placeholders with **no default chord**; each rides an
existing key like `field.complete` rides `focus.next`. Added in one
place per role (`field::with_toggle`, `field::with_step`, …), resolved
in the lens's resolve table, agent `Never` unless the action only reads.

### 2.2 The confirm/cancel toolbar (one build)

A form `Dialog`'s last child is `Toolbar "Buttons"`; its `Button`s carry
real, bindable action ids. The Primary one is the default (Enter); a
`Destructive` button is **never** the default (rule 9: the scope gate
stays an explicit press). Drawn by `ui/roles/form.rs` `Look::Buttons`
today; the look (brackets, gap, focus underline) is unchanged.

### 2.3 Every button gets a real action id

`mouse.*` ids on buttons are replaced by per-purpose ids (`{view.verb}`
placeholders, e.g. `{scanner.rerun_run}`), resolved in the lens's table;
the mouse triggers the same action through the node gesture (rule 3), so
keyboard, palette and help reach every button; agents stay `Never` on
traffic/scope actions. One shared id per dialog (today's
`mouse.recast_group_dialog`) splits into one id per distinct action.

### 2.4 Where the code lives

- `ui/roles/form.rs` — dialog focus walk, default button, Enter/Esc
  (dispatch side: `dispatch.rs` `ROLE_KEYS` + `View::key`).
- `ui/roles/field.rs` — per-kind key behaviour, `with_*` action adders.
- `ui/kit/form.rs` — unchanged validator/step semantics the role reuses.
- `testkit/capture/vocabulary.rs` — new rules (§6).
- Lens tree builders keep supplying data + resolve tables only.

## 3. What moves and what gets deleted, per tool

| Tool | Moves to the role | Deleted |
|---|---|---|
| Findings | export/import keys, choice/toggle behaviour, button ids | `transfer.rs:384-396`, `mouse.findings_transfer` |
| Jobs | form keys (post-path-lane baseline), button ids | `jobs/form.rs:271-348`, `mouse.jobs_tool`/`mouse.jobs_field` |
| Settings | rule-form keys, toggle look, `proxy.rule.delete` → `Destructive` | `rules_ui.rs:638-746`, `mouse.proxy_rule_field`, `mouse.settings_toggle` |
| Recast | group-dialog per-action ids, choice step; rename/method already on roles | `recast/group.rs:1223-1426`, `mouse.recast_group_dialog` |
| Scanner | rerun-form keys, picker open/step, Cancel → secondary, toolbar build | `scanner/form.rs:789-797`, `mouse.scanner_form_*` |
| Transmuter | recipe-save keys, Cancel → secondary, button ids | `transmuter/recipe/dialog.rs:211`, `mouse.transmuter_recipe` (77 ids) |
| Target | modal children into the tree first, then keys | `creds.rs:367-427`, `remove_form.rs:320-331` |
| Canary | dialog keys, Cancel → secondary | (small) |
| Quick Cast / save prompt | blocked: overlays are not nodes yet (§4) | — |

## 4. Differences that stay, and why

- **Recast group dialog's item list**: shift+up/down reorder, Delete
  removes a member — domain gestures on a `List` inside the dialog, not
  form chrome; they stay as list actions.
- **Quick Cast configurator**: payload-kind-dependent fields and the live
  preview are domain content; only its Tab/Enter/Esc/choice cycling
  moves — and only once app-level overlays are in the tree (ST3: "overlays
  are not nodes yet"). **Blocked on that work.**
- **Target creds' secret field**: value never in the tree (set/unset
  only, §12); its legacy shift+Delete chord stays domain-specific.
- **Scanner rerun's `ComboBox` dropdowns**: the picker popup is domain
  overlay state; the field's open/step keys move to the role.
- **Findings export's disabled option** ("Filtered" with no filter):
  `DISABLED` state, stays.
- **Confirmation dialogs for traffic/scope actions keep their
  confirmation** (rule 9): the role never auto-confirms; a destructive
  button is never the Enter default.

## 5. Key changes a user would notice — **for the user to decide**

1. **Space on a choice**: cycle (Recast group) vs open an option list
   (Scanner) vs pick (Findings/Jobs). One behaviour everywhere; which.
2. **Arrows on a choice/int/float**: step (Settings, Recast group) vs
   move focus (Findings/Jobs, where Up/Down change fields). Which arrow
   steps, which moves focus.
3. **Tab reachability**: buttons become Tab-focusable in Findings, Jobs,
   Transmuter dialogs (not today); Tab order becomes tree order
   everywhere (Quick Cast's order changes).
4. **Enter's default button** per dialog (today Scanner/Transmuter/
   Canary have Cancel as primary — Enter cancels!). Proposed: the safe
   action is default; destructive never.
5. **Esc** stops being rebound (`oast.show_interactions`,
   `cast_settings.back` move to other chords — the user picks).
6. **Every button in the palette/help** with a live binding (hundreds of
   new rows; `mouse.*` ids disappear).
7. **Destructive look**: `proxy.drop`, `proxy.rule.delete`,
   `target.creds.delete`, `target.rule.remove`, `extensions.delete_store.*`,
   `ritual.cancel`, `ritual.clear_points` draw as destructive consistently.
8. **One toggle look**: "[x] on"/"[ ] off" (kit) vs "on"/"off"
   (Findings/Recast) — pick one; same for the choice look (▾ vs chips vs
   radio rows).

## 6. Port order and test plan

Order (simplest first, one view per commit):
1. Canary form dialog (tiny; adds its missing snapshot scenario)
2. Transmuter recipe save
3. Recast rename/method (role keys only; already on the dialog role)
4. Findings export/import
5. Jobs form (after the path lane lands; adjust note then)
6. Settings rule form
7. Recast group dialog + Cast Settings dialogs
8. Scanner rerun form (hardest picker)
9. Target modals (tree children first)
10. Quick Cast forms / save prompt — **only after overlays are nodes**

Test plan per port: a tree snapshot for the view's dialog scenario;
behaviour tests per role-owned action (dispatch tests in the path lane's
style: key → action on the focused node, press never runs a role-owned
action); rules extended in the **existing** vocabulary test with each role
behaviour (a
`Field(Choice)` without `{field.step_*}`, a `Field(Bool)` without
`{field.toggle}`, a modal `Dialog` without a `Toolbar "Buttons"`, a
button whose id starts `mouse.`) so drift fails the build; existing
tests and cell snapshots stay green (`.snap.new` files listed in the
report, left out of commits, INSTA_UPDATE stays blocked).