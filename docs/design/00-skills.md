# 00 — Design skills used for the HEXE UI overhaul

Date: 2026-11-27. Branch `design/ui-overhaul` (base: `main` `1140e381`).

## 1. What is installed

| Requested skill | Installed? | Where | Used? |
|---|---|---|---|
| `tui-design` (hyperb1iss/hyperskills) | yes, as `hyperskills-tui-design` | `~/.claude/skills/hyperskills-tui-design/` (SKILL.md + 3 references, MIT) | **yes** |
| `tui-design` (administrakt0r/pro-skills-repo-administraktor) | **no**. The skill named `tui-design` on this machine is a different one: **gfargo/tui-design-skill** (MIT), symlinked from `/home/user/tui-design-skill/plugins/tui-design/skills/tui-design` | `~/.claude/skills/tui-design/` | **yes**, as the substitute (it covers the same ground: mouse/keyboard parity, focus, modals, confirmation, padding/density) |
| `ratatui-tui` (blacktop/dotfiles) | **no** | — | its "5-dimension review" is applied from its dimension names only (architecture, terminal safety, styling, event handling, render performance); see §4 |
| `frontend-design` (Anthropic) | **no** | — | not used; its "intentional aesthetic direction" idea is already in `hexe-tui-design` §1 ("the one distinctive thing") |
| `design-better` (buildgreatproducts/builder-os) | **no** | — | not installed; the Laws of UX it names (Hick, Fitts, Miller, Proximity, Doherty, Peak-End) are applied as general principles (§3), no web/CSS/ARIA checks |
| `hexe-design` (project skill) | yes, as **`hexe-tui-design`** | `.claude/skills/hexe-tui-design/SKILL.md` (506 lines) | **yes, authoritative** |

Nothing was installed: installing a skill needs the network, and the brief says not to
install network-dependent things. Missing skills are recorded in `OPEN-QUESTIONS.md` (Q-00).

## 2. Safety review of the third-party skills

Read in full: both `SKILL.md` files; all of `hyperskills-tui-design/references/`
(`app-patterns.md`, `visual-catalog.md`, `evidence.md`); from gfargo's skill
`ecosystem-rust.md`, `visual-patterns.md`, `interaction-patterns.md`, and greps of all
other references plus `agents/openai.yaml`.

| Check | hyperskills-tui-design | gfargo tui-design |
|---|---|---|
| Bundled scripts or hooks inside the skill dir | none (Markdown + LICENSE) | none in the skill dir (Markdown + `agents/openai.yaml`, a 4-line display manifest). The upstream repo next to it has `scripts/*.py|sh` and `evals/` for the skill's own CI; the skill never tells the agent to run them, and they were not run |
| Instructions to run code, fetch URLs, change settings | none. URLs appear only as citations in `evidence.md` | none. Tool names (`npx react-devtools`, `pip install textual-dev`, `py-spy`) appear only as prose in other ecosystems' debugging sections |
| Instructions unrelated to design / prompt injection | none found | none found |
| Verdict | **safe, used** | **safe, used** |

## 3. What each skill contributes

### hexe-tui-design (project; wins every conflict)
The house style and the hard rules: restrained graphite workbench with **one orange
accent that means only "you are here / you can press this"**; witch flavour lives in
**names, not decoration**; semantic tokens only (`theme::Theme`, no colour literals);
exactly one focus cue; lens shell grid and width ladder (<100 / 100–149 / ≥150);
glyph vocabulary with plain fallbacks; performance budgets (key → next frame, render
< 4 ms at 200×60); `Action` as the only input path and mouse parity via the hit map;
everything restylable (`theme.toml`), rebindable (`keymap.toml`), hot-reloaded;
copy rules (toasts ≤ 44 cells, `{action.id}` placeholders, empty-state recipe);
snapshot tests via `testkit` at 80×24 / 200×60 plus `color = "none"`.

### hyperskills-tui-design
- Layout from the work (persistent multi-panel for list+detail; drill-down stack;
  editor/results for requests) — confirms the lens list │ exchange model.
- Input rules: text fields swallow mnemonic keys; modal routes input only to the modal
  and restores the prior focus; **destructive action shows exact target and
  consequence, confirmation proportional to reversibility**; mouse matches keyboard
  and capture can be disabled.
- "Durable errors need a retrievable location; a disappearing toast cannot be the only
  record" → event log (audit theme 3, GLOBAL-05).
- State and async table (stale results, selection by identity, coalescing).
- Capability policy: `NO_COLOR` before detection, 256/16 mapping keeps labels and focus,
  grapheme-aware truncation, untrusted strings escaped.
- Visual catalog: box-drawing families, block elements, status glyphs, tree and diff
  layouts (used for the glyph table in REDESIGN §2.5; Nerd Font icons **not** used).

### gfargo tui-design (substitute for administrakt0r)
- Two review reflexes used on every audited view: the **clutter audit** (border
  nesting depth, signals per state with a budget of one colour + one non-colour cue,
  always-on markers, chrome-to-data ratio) and the **floor pressure test** (80×24, 60
  columns, declared minimum).
- Discoverability four layers: footer hints → `?` help → leader/which-key → palette;
  "every action with a key is also a palette command" (HEXE already does this).
- Focus indicator strength order (border weight > selection visible > title marker >
  border colour > tint).
- Mouse: modes 1000+1002+1006, 1003 only for hover; off switch; document the
  selection bypass modifier; mouse never gates a required action.
- Confirmation in three levels (y/N, typed name, dual); default to No.
- Breakpoint ladder and "a pane below its minimum folds away instead of shrinking".
- States list: initial, loading, empty, partial, success, error, disconnected,
  too-small, stale.

### Laws of UX (design-better's principles, applied without the skill)
| Law | How it is used in this redesign |
|---|---|
| Hick | short, grouped menus; the Space menu shows ≤ 4 groups; pivot menu leads with the 3 most likely rows |
| Fitts | click targets ≥ 3 cells wide and the whole row/chip clickable; gutters get a 1-cell grab margin on each side |
| Miller | status-line hints capped at 5; context-line chips capped; help groups ≤ 9 rows before a sub-heading |
| Proximity | a pane's actions live on its own header rule / action bar, not in a far global bar |
| Doherty | the < 16 ms key → frame budget; anything slower shows `loading…` in the next frame |
| Peak-End | the end of a flow (cast done, scan done, finding saved) gets an explicit, retrievable outcome line |

## 4. ratatui / crossterm versions and where skill advice assumes otherwise

Workspace: **ratatui 0.30.2** (`ratatui-core 0.1.2`, `ratatui-widgets 0.3.2`),
**crossterm 0.29.0** (features `event-stream`, `use-dev-tty`), MSRV 1.88,
`insta 1.49`. Optional `ratatui-image 11.1` behind an off-by-default feature.

| Skill advice | Assumption | HEXE reality / resolution |
|---|---|---|
| gfargo: use `ratatui::run()` / `init()` / `restore()` | ratatui-managed lifecycle | HEXE owns a terminal guard (arch rule 6) that also pops kitty flags and mouse capture; keep it. The skill's warning that `restore()` leaves mouse capture/paste/kitty flags on is the reason the guard exists. |
| gfargo: `Rect::centered` (0.30.0+), `Block::shadow` (0.30.1+), `Fill` widget (0.30.1+) | 0.30.1+ | available in 0.30.2; the redesign may use `Rect::centered` for overlays. **No drop shadows** (house style: no ornament). |
| gfargo: `ratatui-textarea` / `tui-input` for text | 0.30 widget crates | HEXE uses its own editor (byte-exact spans; decisions.md "Editor") — no change. |
| gfargo: crossterm drops colour codes itself when `NO_COLOR` is set (0.29 `colored.rs`) | crossterm 0.29 | matches. HEXE resolves `[ui] color` / `NO_COLOR` before drawing; the redesign keeps one owner (theme depth) so the two layers never disagree. Checked in the audit (02-audit §Color). |
| gfargo: `available_color_count()` reads only `COLORTERM`/`TERM` | crossterm 0.29 | HEXE's `theme/detect.rs` already goes further (probe, config). No change. |
| hyperskills: version-agnostic ("use the project's versions") | — | none. |
| ratatui-tui (absent) 5-dimension review | unknown version | applied as dimension names only; every point is checked against 0.30 APIs in 02-audit §9. |

## 5. Conflicts between skills and how each is resolved

| # | Conflict | Resolution |
|---|---|---|
| C1 | hyperskills shows a neon personal palette as an example; the brief asks for a **witch-themed default palette**; hexe-tui-design forbids "purple gradients, runes, moons". | The witch theme shapes **palette naming and hue temperature only** (REDESIGN §2.2: a `nightshade` default = graphite with a faint violet cast, ember-orange accent, one accent rule unchanged). No decorative glyphs. Whether `nightshade` replaces today's graphite default is Q-01 in OPEN-QUESTIONS. |
| C2 | gfargo recommends a leader/which-key layer; project memory forbids invisible key sequences. | Leaders stay **visible menus** (Space menu, Go menu, Mode menu): one letter runs a *visible* row. No hidden multi-key sequences. |
| C3 | gfargo: palette on `Ctrl+P` (with an alternative); HEXE palette is `Ctrl+Shift+P` (VS Code). | Keep `Ctrl+Shift+P` + a non-kitty fallback; the redesign keymap (REDESIGN §3.1) adds no chord the user has not decided — new defaults go to the provisional table (user decision 2026-11-18). |
| C4 | gfargo sketches at a 60-column floor; hexe-tui-design designs for 80×24 with a 60×16 hard minimum. | Mockups at 120×40 and 80×24 (the brief), the 60-column fold rule stated per view, too-small below 60×16. |
| C5 | gfargo: "default to No" for every confirmation; HEXE dialogs make Cancel the default "where something is at risk" but the primary verb the default elsewhere. | Kept HEXE's rule and made it explicit per class (REDESIGN §2.6 Confirm): outbound/destructive → Cancel default; reversible local → verb default. |
| C6 | hyperskills/gfargo: offer a mouse-capture off switch and document the bypass. hexe-tui-design does not mention it. | Added to the redesign (REDESIGN §3.3): `[mouse] capture` toggle action + status hint; bypass modifier documented in help. |
| C7 | gfargo clutter audit wants "one colour + one non-colour cue" per state; HEXE severity badges use word + colour + (sometimes) row tint. | Badge word + colour only; no row tint (already the hexe rule). |
| C8 | Missing `frontend-design` would push a bolder aesthetic; hexe skill says the look is decided. | The project skill wins: the redesign is a **consolidation**, not a new look. |
