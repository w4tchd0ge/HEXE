# Playtest follow-up, December 2026: triage

Source: the playtest notes of 2026-12 (62 items, IDs A1–L5). Triage was done by
reading local `main` at `a79410f22`; nothing was built or run, and no code has
changed. Branch for the work: `fix/playtest-2026-12`.

Classes: **bug**, **default** (default change), **ux** (small UX fix),
**feature**, **design** (design first, proposal only). Size: S, M, L.

Status marks: `[ ]` open, `[~]` partly there already, `[x]` already there,
`[?]` blocked on a question to the user.

Paths are relative to `crates/`. `tui/` = `hexe-tui/src/`, `core/` =
`hexe-core/src/`.

## Things to know before reading the list

1. **A6: the compression was never in the build that was played.** The piece
   store (chunked pieces, zstd per piece, schema v9, background packer,
   vacuum) exists only on `feat/piece-store` (`5947e1d5e`), 32 commits that are
   not in `main`; `main` has moved 322 commits past its base. Checked:
   `git merge-base --is-ancestor feat/piece-store main` fails, `main`'s history
   module has no compression code, and the log of 2026-12-07 shows the history
   schema migrating to 8, never 9. Details under A6.
2. **Five items go against decisions written down earlier.** They need a "yes,
   reverse it" before any work: B7 (Content-Length fix was made opt-in on
   purpose), B2 (the browser design recommends refusing out of scope), C2
   ("HEXE never leaves the browser running"), C4 ("no plaintext or
   encrypted-file fallback" for secrets), L4 ("No telemetry").
3. **D3 cannot be done as written.** HEXE's TLS library (rustls) has no
   TLS 1.0, TLS 1.1 or SSLv3 and no legacy ciphers, and there is no other TLS
   library in the tree. The warning can ship; real support is a design item.
4. **Three items could not be matched to the code** and need a look in the
   real app first: A1 (no pending value exists in the form), A3 (there is no
   scroll bar widget; probably the lens minimap), E5 (scanner rows are already
   kept out of Traffic › proxy).

## A. Bugs

- [x] **A1 · bug · S · `77712e693`.** Credential form, change
  `Kind` (the field is called Kind, not Type), click `[ Save ]`.
  `tui/tools/target/creds.rs:369-381`, `target/mod.rs:2300-2329`,
  `target/render.rs:1896-1941`. The form has no pending value: a choice sets
  `form.kind` at once and Save builds from it. So the cause is not "commit on
  focus loss". Best guess: after the kind change a now-required field (for
  example a key file path) is empty, Save refuses, and the only sign is a hint
  and a focus move. First step: reproduce in the real app by mouse. Forms on the
  same model, to check together: Target Rule/Cred/Path/Args/Origins/Scan, Jobs
  run form, Findings transfer, Scanner rerun, cast form, scan params.
  **Not reproduced (`543be8588`, tests only, no fix).** The real form in the
  real app against a real engine, by mouse events: kind changed by mouse and by
  keyboard, Save clicked (focus on Kind and on a text field) and Enter, the add
  path, and Key file's refusal then save. The stored kind is right every time;
  a refusal already shows in `danger` and names the field. Needs the exact
  steps (which kinds, lens or classic shell, which keychain) to go further.
  Seen on the way, not changed: the first click on Kind only focuses it, the
  second steps it; and a kind change keeps the stored secret unchecked (a
  password kept as an "NTLM hash").
  **Fixed (QA-2906).** The kind itself was always saved (driven by mouse
  and keys in `543be8588`). The symptom the user had hit, confirmed
  2026-12-13, was the **kept secret**: after a kind change the stored
  secret stayed and was read as the new kind (a password as an NTLM hash,
  a token as a password). Now a changed kind never keeps it: the secret
  field is empty and says `Kind changed · enter the new <kind>`, Save is
  refused with that reason on the secret field until one is typed, going
  back to the stored kind keeps the stored secret, and a key file saved
  without a passphrase removes the old secret from the keychain. The store
  refuses a kind change without a secret on its own.

- [x] **A2 · bug (performance) · M · `41170b68a`.** `tui/app.rs:8454` (`is_motion`),
  `app.rs:8503-8519`, `tui/editor/handle.rs:704-750`. Only mouse `Moved`
  events are merged; every `Drag` event causes one full redraw before it is
  applied, and `drag_to` computes the editor geometry two or three times (with
  line numbers on, that builds a layout each time). Fix: merge queued drag
  events like moves, compute geometry once. Measure before and after.
- [?] **A3 · feature · M.** There is no scroll bar widget anywhere. What looks
  like one is the lens minimap (`tui/tools/proxy/lens_list.rs:847`,
  `tui/tools/target/surface_render.rs:784`): each cell is a click target that
  jumps, and a drag that starts there is dropped. Other scroll cues (`▲▼`,
  `n more above`) are text only. Question Q7.
- [x] **A4 · bug · S · `756c373e3`.** `tui/tools/ritual/form.rs:911` splits a paste on
  newlines only when no field edit is open; `+ Add item` reopens itself after
  every item (`ritual/mod.rs:1891-1894`), so the paste goes to the line input,
  which drops the newlines (`tui/tools/recast/input.rs:172-191`) and glues the
  lines into one item. Also only two payload types split at all.
- [x] **A5 · feature · M · `1863b0d86`.** Jobs output and results are a plain paragraph
  (`tui/tools/jobs/render.rs:622`); `jobs/mod.rs:1399` handles scrolling only.
  No selection, drag or copy. Route: reuse the Render view's selection
  (`render_view/select.rs`) or a read-only editor. Done together with F1.
  **Built:** the Render view's selection model (now over a `Lines` trait)
  runs over Output and Results: drag, double and triple click, Shift+arrows,
  `ctrl+a`, `ctrl+c` copies what is shown. Only the rows on screen are laid
  out per drag event. Not selectable: the Results head lines (import
  summary, count, parser error). `docs/ux/jobs.md`.
- [x] **A6 · investigation, then built (ST0.a piece store) · merged to `main` at `9c8ea63c`.** What `main`
  did when this was written (schema v8, `core/history/schema.rs:113-176`):
  - every request and response is stored whole and uncompressed in `blobs`,
    keyed by SHA-256, so only byte-identical messages are stored once;
  - every head is stored a second time in the trigram search index;
  - writes are batched (256 rows or 50 ms, `core/history/recorder.rs:91`),
    WAL, no vacuum: deleting rows never gives disk space back;
  - body search runs over every blob's wire bytes (`core/history/query.rs:374-386`),
    so text inside a gzip body is not found.

  Measurements (two QA databases on this machine; no real project of yours is
  here to measure, the `default` project is 840 KB):

  | database | file | rows | bodies stored | search-index text |
  |---|---|---|---|---|
  | QA proxy run | 89.0 MB | 41,483 | 0.95 MB | 9.3 MB |
  | playtest shop (mostly Ritual) | 26.5 MB | 3,300 | 10.9 MB | 0.75 MB |

  In the first one the search index, not the bodies, is most of the file. Search
  speed was not timed. If the branch build was what you ran after all, its known
  limits are: bodies already compressed on the wire stay as they are, packing
  runs in the background so the file is large until it finishes, the first
  upgrade keeps a full backup (double disk use), and gzip bodies are still not
  searchable. Question Q2.
  **Merged to `main` at `9c8ea63c`** (coordinator merge 66): the piece store.
  Real-app upgrade of a project: 5,547 rows, 0 hash mismatches;
  `history.sqlite` 75.4 MB → 29.5 MB; the upgrade took 4.3 s; `kill -9` at
  five points of the upgrade and during packing recovered every time.
  Filed QA-2931..2935. Open follow-ups: **QA-2932** (an old build on an
  upgraded project shows the refusal only in the log) and **QA-2935** (the
  upgrade needs about 2.8x free disk and does not say so).

## B. Default changes

- [x] **B1 · default · S.** `[proxy] upstream_tls_verify`, `true` in
  `tui/config/settings.rs:484`, `hexe-tui/assets/config.default.toml:167`, core
  default `core/net/tls.rs:49`. Applies at restart. Follow-ups: the Settings
  guard that confirms turning it off, the browser strip's "unverified" mark
  (would show always), tests in `config/tests.rs`, `tools/settings/tests*`,
  `docs/CONFIG.md:672,920`.
  **Review fix `b1bb53ad2`:** the browser strip's line is a muted `!` note
  under the default (it gives way before the address and the counts) and a
  `warn` segment only when the config itself says `false`.
  **Done in `ad9a0f1de`.** Off by default; an explicit `true` verifies. Core
  `UpstreamTls::default()` stays verifying (it is also the default of HEXE's
  own connections); the engine names the variant for the proxy setting. The
  guard asks when a write takes it from `true` to off (toggle, reset, undo),
  never when turning it on. The Settings `!` and the browser strip's
  `upstream certificates not verified` now show by default, on purpose.
- [x] **B2 · default · S.** `[browser] block_out_of_scope`, `true` in
  `settings.rs:943`, `config.default.toml:315`, `core/browser/mod.rs:137`. It
  affects only HEXE's browser, only once the scope has an include rule; it is
  not the Apprentice cage. `docs/design/managed-browser.md:227` recommends
  `true`. Question Q1.
  **Done in `d7d0658c8`** (Q1: yes, "optional opt in"). Off by default in the
  config and in the core default alike (the core type is only HEXE's
  browser's settings, so there is no second meaning to protect, unlike B1);
  an explicit `true` refuses as before. The opt-in is Settings › Browser ›
  Refuse out of scope (key and click, applies to a running browser at once).
  The launch dialog and the landing page say `allowed, not held` and name
  the switch. Refused whatever the key says, unchanged: the browser's own
  background traffic, HEXE's own ports, link-local and metadata addresses.
  ~~Open (QA-2904): with the key off an exclude rule no longer keeps the
  browser off a host either, as the key always covered both.~~ **Closed
  (user: yes, 2026-12-13):** a host an exclude rule names is refused in
  HEXE's browser whatever the key says, with its own block page.
  **Exclude rule in `23a09467b`:** `browser::policy::decide` checks the
  exclude rules before the key (`X-Hexe-Refused: excluded`).
- [x] **B3 · default · S.** Default sort is id ascending
  (`tui/tools/proxy/table.rs:299`, `core/history/query.rs:310`), no config key.
  A descending sort is already handled (follow sits at the top). The "select
  the newest row" rule (`docs/ux/shell.md:231`) needs a recheck. Question Q8.
  **Done in `b48a902c1`,** Proxy history (Traffic › `proxy`) only; the Logger
  keeps `#` ascending until Q8 is answered. The newest-row rule holds (the
  row is the top one). Fixed on the way: at the top, follow let a new row
  scroll the selected row out of view.
  **Review fix `956ac1d40`:** the lens list's header shows `#▼` under the
  default order, and the help overlay says which end is the newest.
  **Logger too (Q8) in `ae58ea7ec`:** Traffic › `all` opens newest first.
- [x] **B4 · unclear · M.** There is no "default browser" setting and no code
  that opens the system browser. `[browser]` has only `binary`, `profile`,
  `block_out_of_scope` and extra flags. The tutorial's last card
  `[ Set up my browser ]` leads to the walkthrough for your own browser, though
  `docs/ux/browser.md:114` says it should offer HEXE's; `browser.launch` has no
  key. Question Q5.
  **Done in `ff452cd0f` (Q5):** the last card and the first-start
  certificate/proxy steps offer HEXE's browser first and "set up my own
  browser" second, and say plainly when no browser is found. No chord is
  proposed in `docs/ux/keybindings.md` §3.11, so none was invented:
  `browser.launch` has a lettered navigation-menu row (`v`, provisional)
  and is listed there as an open chord.
- [x] **B5 · default · S.** `core/tools/subfinder.rs:105-112`. Today:
  `subfinder -d <domain> -oJ -silent`. The real flag is `-all` (one dash). It
  makes runs slower.
  **Done in `a29dbcfd7`:** `subfinder -d <domains> -all -oJ -silent`, shown in
  the reviewed command.
- [x] **B6 · ux · S.** `tui/project_picker.rs:79-87`, drawn at
  `tui/ui/overlay.rs:1521`. Today "Type a name, or a path for a folder
  elsewhere". Local date via the `time` crate (already used). Question Q9.
  **Done in `031516e84`,** as a hint only (Enter on the empty line is
  unchanged; Q9 stays open for "Enter creates it"). The old guidance is on
  the row under the line.
  **Enter creates it (Q9) in `be91b79be`:** Enter on the empty line creates
  the date-named project; when that name is taken, the next free
  `<date>-2`…`-99`, and the row says so. An existing project is never
  opened by the empty line.
- [x] **B7 · default · S · `f3849b47a`.** Recast `TabOptions::update_content_length`
  (`core/recast/tab.rs:115,127`) and Ritual `AttackOptions::update_content_length`
  (`core/ritual/runner.rs:127,154`) are both `false`, marked "opt-in" in the
  code. No config key. Question Q1.
  **Built (answer: yes):** both default to on; still a per-tab / per-attack
  switch by keyboard and mouse. A saved Recast tab keeps its stored value; a
  tab from a file with no such field loads with it off (loading never changes
  what a stored tab sends). No body and no length, `Transfer-Encoding` and
  HTTP/2 without a length are left alone. The title now marks the off state
  (`Request · length as written`). Recast groups follow the tab's option;
  scanner, send engine, Quick Cast and Apprentice are unchanged.
  **Review fix `ba762d65b`:** the pre-cast cue names the switch that keeps the
  length as written (its key, or the request menu's row while unbound);
  repeated `Content-Length` headers collapse into one (pinned by a test,
  and the cue says `→ one`); a head that names `Transfer-Encoding` in any
  spelling (`Transfer-Encoding : chunked`, a leading space, `_`, a control
  byte before the colon, no colon) is left alone everywhere the fix is
  used. Before this an unusual spelling was not recognised and the length
  was rewritten.
- [x] **B8 · default + ux · S–M.** The filter (`tui/tools/proxy/filter.rs:102`)
  is all off by default and lives for the session only. Its one hide switch,
  `static`, hides images, fonts, CSS, **scripts** and media. Known classes
  (`core/history/mod.rs:218-243`): Html, Json, Xml, Script, Css, Form,
  Multipart, Text, Image, Font, Media, Binary, Empty. Classes come from
  Content-Type and magic bytes, never the URL. Gaps: audio and video are one
  class, SVG counts as XML, source maps count as JSON or text, wasm as binary.
  Question Q3.
  **Done in `98e5a284d`** (Q3: list agreed, a config key). Proxy history
  (Traffic › `proxy`) opens hiding images (SVG included), audio and video,
  CSS, fonts and source maps; scripts stay. Model: a **new toggle beside
  `static`** (`history.filter.hide_list`, chip `assets` / `hide:assets`),
  so `static` still hides scripts for those who use it. The list is
  `[proxy] history_hide` (class names; `[]` hides nothing), Settings ›
  Proxy › History hides. Classes are read in the query from the row's kind,
  media type and URL (`.map` path ending), never from a body. The chip
  turns it off and on for the session (click, palette; no default chord:
  `keybindings.md` §3.11); `clear` turns it off with the rest; the count
  reads `N of M`. The Logger is unchanged.
  **Fix round after review (`956ac1d40`).** The captures showed `20 flows` and
  no chip because the capture harness built its Proxy without ever handing
  it a config (the list is applied in `config_applied`, which the app does
  for every tool at start) and its in-memory history ignored the query's
  hide set; the app itself was right. The harness now applies the built-in
  defaults, and a real-engine test starts with no config file. In the
  tutorial the list went off at chapter 2 because chapters restored with
  `history.filter.clear`; they now restore with the new
  `history.filter.reset`. Also: QA-2900 (go-to names the list), QA-2901
  (from 120 columns the list's last row says what is hidden; a crumb
  cannot fit the 62-cell list line), QA-2902 (live rows keep the exact
  path under the list alone), QA-2903 (live tip `assets-hidden`), and the
  source-map path ends at the first of `?` and `#` in SQL and in memory.

## C. Startup, exit, projects

- [x] **C1 · ux · M.** Today: an error toast "Proxy not started: port in use",
  a red status entry, and a hint to the palette action Restart proxy
  (`tui/engine/mod.rs:3098-3213`, `tui/ui/status_bar.rs:799`). Changing the
  port in Settings and restarting already works. Missing: the prompt itself,
  with a port field and `[ Use this port ]`.
  **Done in `c68b17b22`:** the dialog (`docs/ux/proxy-port.md`), port field
  prefilled with the next free port, `[ Use this port ]` default,
  `[ Keep stopped ]`, save to `[proxy] listen` ticked by default.
- [?] **C2 · design · L.** The browser is killed with HEXE on purpose
  (`core/browser/process.rs:93-141`, kill on drop, whole process group). The
  real blocker: the browser's only proxy is a listener inside the HEXE process
  on a random port, so a browser that outlives HEXE has no network. The quit
  dialog exists and can carry a checkbox. Needs a proposal (fixed port for the
  browser listener, reattach on next start, profile lock). Question Q1.
- [ ] **C3 · design · L.** Proposal only. Today a second instance is refused
  (`core/project/lock.rs`). Not in the database and owned by one process:
  Recast tabs, scope, canary, scan tasks log, OAST store, intercept queue,
  browser profile. Nothing tells one process about rows another wrote.
- [?] **C4 · design · L.** `core/creds/backend.rs:26` (trait), backends:
  keychain, unavailable, memory (tests). "No plaintext fallback and no
  encrypted-file fallback" is written in `core/creds/mod.rs:23-25`. Question Q1
  and a proposal (file format, permissions, whether a passphrase).

## D. TLS, scope and browser error pages

- [x] **D1 · ux · M · `c8b1d2123`, `618033cdf`.** `core/proxy/mod.rs:342-352` returns `text/plain`
  `hexe: {message}`; text from `core/net/tls_words.rs:126`. No HTML template
  in the proxy.
  **Done.** A navigation gets a page in parts: title `Secure connection to
  <host> failed`, the cause in one sentence, "What you can do" (`Settings ›
  Proxy › Verify upstream TLS`, applies after a restart and to every host),
  the raw error under "Technical details". Tools, curl and sub-resources
  keep `text/plain` with the same parts on separate lines; status codes and
  `X-Hexe-Error` are unchanged. The other proxy errors (connect, timeout,
  unusable answer, refused) use the same page.
- [x] **D2 · ux · M · `c8b1d2123`, `7e0624b13`.** `core/browser/policy.rs:427-465`, shared page helper at
  `:416` with no colours. D1 and D2 get one page builder. The core crate may not
  use the terminal library, so the theme is passed in as plain RGB values with a
  fallback for 16-colour themes, and follows a theme reload. The page also needs
  the "how to turn this off" text (Settings › Browser › Refuse out of scope).
  **Done.** One builder in core (`hexe_core::page`) for every page HEXE
  serves to a browser; colours are plain RGB behind a shared handle the TUI
  fills from the theme (16-colour and `none` themes: a built-in dark or
  light look) and sets again on a theme reload. The out-of-scope page names
  both ways out (Add to scope; turn off Refuse out of scope, applies at
  once); the refusals that always hold say so. HTML only for a request a
  person is looking at (`Sec-Fetch-Mode: navigate` / `Sec-Fetch-Dest:
  document`, else `Accept` naming `text/html`; never `CONNECT`). QA-2424
  closed.
- [~] **D3 · warning S (done, `bb60871bc`), support design/L (open).** `core/net/tls.rs:68-91`: TLS 1.2
  and 1.3 only, modern ciphers only. `tls_words.rs:79-100` puts "old protocol"
  and "no shared cipher" into one bucket with no hint. Can ship now: tell the
  two apart and say plainly that the server only speaks an old version. Cannot
  ship without a second TLS library: actually connecting. Question Q6.
  **Warning done; support still open.** Three classes, read from the TLS
  library's error value and the server's alert (never from message text):
  the server only offers a version older than TLS 1.2
  (`ServerDoesNotSupportTls12Or13`, alert `protocol_version`), no cipher
  suite in common (`NoCipherSuitesInCommon`, alert `insufficient_security`),
  and the rest (alert `handshake_failure`, which names no reason). The
  message, the page, the toast and the failed row say that HEXE cannot
  connect to servers limited to TLS 1.0, TLS 1.1 or SSLv3 today and that
  changing Verify upstream TLS does not help; no setting is promised.

## E. Traffic view and filtering

- [ ] **E1 · feature · M–L.** Nothing exists. Needs a short rule set for
  "duplicate" (proposal: same method + URL without query + status + body hash,
  with a switch per part, and a preset for static files).
- [ ] **E2 · feature · S–M.** No time or last-N filter. An index on the start
  time exists; last-N can reuse the Logger's hidden-id-range mechanism.
- [ ] **E3 · feature · M.** Classic shell: history on top, request│response
  below, resizable, orientation switch, saved in `[layout.proxy]`. Lens shell
  from 100 columns: list │ exchange side by side; under 100 a fixed bottom peek
  that cannot be resized. Recast: request │ response in both shells (a recorded
  user decision). Missing: a layout choice, "pair at the bottom" in the lens
  shell, a resizable peek.
- [x] **E4 · ux · S.** No compact count helper. Sites:
  `tui/shell/context_line.rs:515-520`, `shell/rail.rs:309-348`,
  `tools/proxy/render.rs:211,478-484`, `tools/logger/render.rs:903`. The asked
  format uses a decimal comma (`10,0k`); the rest of the app uses `,` as the
  thousands mark and `.` for decimals. Question Q10.
  **Done in `5f77a8440` (Q10):** `ui::compact_count`, `10.0k` with a dot,
  cut off and never rounded (99,999 is `99.9k`); the row's own number in a
  position and the `#` column stay exact.
- [?] **E5 · probably already true · S.** One store; rows carry a source tag.
  Traffic › proxy shows source `proxy` only; Traffic › all (the Logger) shows
  every source. Scanner probes are tagged `scanner`
  (`tui/engine/scanner.rs:1159-1170`), so they are in `all`, not in `proxy`.
  External tools pointed at the proxy port (ffuf, nuclei) are tagged `proxy`.
  The Logger has a `scanner` source chip, shown only while it is on. Question Q4.
- [ ] **E6 · feature · S–M.** Decoding exists (`core/http/decode/mod.rs:187`:
  chunked, gzip, deflate, br, zstd) but only as the body-only "Decoded body"
  renderer. Missing: a response view "head as sent + body decoded".
- [ ] **E7 · feature · M.** No save-to-file action anywhere. Needs a path
  prompt and the choices whole response / body as sent / body decoded.
- [x] **E8 · ux · S–M.** `tui/tools/proxy/filter.rs:351-470` (shared by Proxy,
  Logger, Target filters): Ctrl+A is "caret to start", Ctrl+Backspace/Delete do
  nothing. There are at least nine separate one-line inputs; the Recast one
  already has select-all and word delete. Proposal: one shared input, used by
  all nine.
  **Done in `290c0df8a`:** one `line_input::LineInput` behind every filter,
  query and target bar: Ctrl+Backspace/Ctrl+Delete delete a word, Ctrl+A
  selects all, Ctrl+Left/Right move by word.
- [ ] **E9 · design.** Today: substring search, status classes, `static`,
  `scope`, `params`, a `mime:` cycle; the Logger alone reads `host:`, `port:`,
  `path:`, `method:`, `status:`, `source:`, `scan:`. No NOT, OR, regex,
  quoting, time or size.
- [ ] **E10 · design, tied to A6.** Nothing on `main`. `feat/piece-store` has
  compaction.

## F. Jobs and scan results

- [x] **F1 · feature · M · `1863b0d86`.** ffuf run as a service action: hits are rows in
  Discovered URLs, with Send to Recast/Ritual. ffuf run from Jobs › Run a tool:
  plain text lines, no rows, no menu (`tui/tools/jobs/render.rs:914,1136-1176`).
  No Send to Recast on TLS rows, SMB rows or any Jobs result.
  **Built:** every Jobs result is a row (cursor, click, menu). A row that
  names a URL (ffuf hits; a TLS result as `https://host[:port]/`) opens in
  Recast (Enter, double click, Send to Recast) or Ritual as a preloaded tab,
  never sent, through the builder Target's discovered URLs use
  (`tools::target::plain_request`). Left open: SMB rows name no URL; the
  session-template picker is keyed by an asset host and is not offered for
  Jobs rows (ties in with F4).
- [ ] **F2 · feature · M.** No search in Jobs output or results. The Discovered
  URLs table and the Map tree have `/` filters.
- [ ] **F3 · feature · M.** Rerun repeats the stored command unchanged. Service
  ffuf is always `{origin}/FUZZ`; there is no `{path}` placeholder.
- [~] **F4 · feature · M–L.** Only nmap output is imported into the Map
  (`tui/tools/jobs/manager.rs:1013`). ffuf/sslscan/nxc results are filed under
  a service only when started from that service; Jobs-form ffuf and all
  subfinder results never reach the Map. Records carry a job id, but the card's
  job rows open the Jobs lens, not that job.

## G. ffuf

- [x] **G1 · bug · S · `ea104e323`.** `tui/ui/overlay.rs:1293-1338`,
  `tui/ui/quick_menu.rs:336`. On a selected button the shortcut letter is drawn
  in the accent colour on the accent background: invisible.
- [ ] **G2 · design · L.** Today: one free-text field per argument, a reset
  row, placeholders in a help line; arguments are free text checked by a
  denylist, not typed options (`tui/tools/target/args.rs`, `core/actions/edit_rules.rs`).

## H. nmap

- [ ] **H1 · feature · M.** Hosts are one flat list by address; hosts that are
  down are only counted (`tui/tools/target/services/mod.rs:81`).
- [~] **H2 · feature · S–M.** Target's "Scan with nmap…" already has four
  profiles (quick, all TCP ports, scripts + versions, UDP top 100). The Jobs
  form has none. The edit rules refuse script categories, so script sets must be
  profiles, not free edits.
- [ ] **H3 · feature · L.** nmap XML is parsed and imported once, when the job
  ends (`manager.rs:1987`). Needs an incremental parse of finished `<host>`
  elements.

## I. sslscan, subfinder, nxc

- [x] **I1 · ux · S–M.** The form lists nmap, ffuf, subfinder
  (`core/tools/registry.rs:25`); sslscan exists only as a service action.
  **Done in `69fdf5214`:** sslscan is in Run a tool (`host[:port]`, same
  scope check and confirmation, existing parser).
- [x] **I2 · ux · S.** Issues are already coloured by severity; Subject is
  shown; alternative names are parsed but never drawn
  (`tui/tools/target/services/render.rs:1236-1302`).
  **Done in `f082e3454`, lens shell in `176fd4725`:** the Map card of a service
  has one `TLS issue` row per issue in its severity colour and a
  `Certificate names N` section, subject first, one selectable row per
  name, `+N more` past twelve (the card now reads the newest TLS result;
  it read the oldest).
- [x] **I3 · feature · S–M.** No hosts-file action. The address is on the
  service's host. Copy action first; rows need to be selectable or get a menu.
  Automatic path: question Q11.
  **Done in `ffc7c8726`, lens shell in `176fd4725`:** copy only, HEXE runs
  nothing. A name row on the Map card has a menu (right click, the menu
  key, Enter): Copy hosts-file line, Copy command to add it, Copy name;
  the palette actions act on the selected row and, on first use, copy when
  the result has been read. Hostile names are refused, wildcards skipped.
- [ ] **I4 · feature · M.** Not there. Subfinder exists only in the Jobs form.
- [ ] **I5 · feature · L.** nxc actions list shares only. Crawling needs a new
  built-in action (the edit rules refuse modules) and a parser.

## J. Map

("Map" is the Map lens over the Target tool; data in `core/assets`.)

- [ ] **J1 · feature · M.** The asset store has no delete for hosts, services
  or URLs.
- [ ] **J2 · feature · M, after J1.** Only view filters exist (`hide:404`,
  `hide:static`, `/`).

## K. Recast, Ritual, editor, general UI

- [ ] **K1 · feature · S–M.** No change-method action exists.
- [x] **K2 · ux · S.** Exists per insertion point: ←/→ on a point row in
  Positions cycles the encoding (`tui/tools/ritual/mod.rs:1046`), named only in
  a footer hint; no mouse control, no per-attack switch.
  **Done in `4ef1bcd3e`:** each point row ends in `encode ‹ … ›` (click
  steps it) and an `Encode payloads` row sets every point at once.
- [x] **K3 · feature · S.** Ctrl+K is unbound in the editor; no delete-line
  action. Conflicts: the Cauldron spec reserves Ctrl+K, and on older terminals
  Ctrl+Shift+K (Fix Content-Length, Ritual cancel) arrives as Ctrl+K. Per your
  rule on default keys the action gets built and the chord goes into the
  provisional table for your keymap pass.
  **Done in `54cf6248a`:** `editor.delete_line` (whole line or every
  selected line, one undo step), in the menu and the palette, unbound.
- [x] **K4 · ux · S.** Tab falls through and moves focus
  (`tui/tools/settings/mod.rs:2108-2140`). Path completion already exists for
  Target's import prompt (`core/assets/batch.rs:425`) and can be reused.
  **Done in `cbdd5527b`:** Tab completes the wordlist path in Settings
  (off the UI thread, a clickable list of names); Shift+Tab leaves.
- [x] **K5 · already there; stronger cue is ux · S.** Classic: thick border in
  the focus colour, `▸`, accented title. Lens: thick top rule, `▸`, accented
  name. No background tint. Question Q12.
- [ ] **K6 · feature · M.** Menu entries have no icon field
  (`tui/menu.rs:63`). A glyph table with a plain-text fallback exists
  (`tui/shell/glyphs.rs`); icons go there.

## L. Larger features (proposals only)

- [ ] **L1.** The recipe editor exists as Transmuter's `recipe` view (a linear
  step list with fork/merge/jump steps, library, share strings). No node editor,
  no "automation" concept. An automation that sends traffic meets two rules:
  send-to-tool never sends by itself, and no unattended send.
- [ ] **L2.** Scripting today is Rhai (Lua and WASM were turned down). Planned
  and unbuilt: process plugins over stdio with a sandbox. That is the natural
  home for python3. A recipe run is defined as a pure function of recipe and
  input; a script step breaks that.
- [ ] **L3.** No recipe step runs a process. A pipe-to-shell verb exists
  (`core/pipe.rs`: bytes on stdin, timeout, bounded output, scrubbed
  environment). There is no notion of an imported or untrusted project and no
  project import at all; that marker has to be designed first.
- [?] **L4.** Nothing exists; `docs/BUILD_PROMPT.md:158` says "No telemetry".
  Question Q1.
- [ ] **L5.** Only log levels and two benches exist; no frame timing, no
  overlay.

## Proposed order

1. **Batch 1, bugs:** A2, A4, G1, A1 (after reproducing it), then A5 with F1.
2. **Batch 2, defaults:** B1, B3, B5, B6 now; B2, B7, B8, B4 after your answers.
3. **Batch 3, small UX:** D1+D2 (one page builder), D3 warning, E4, E8 (shared
   input), K2, K4, I1, I2, I3 copy action, C1, K3.
4. **Batch 4, features:** E2, E6, E7, K1, F2, F3, F4, I4, H1, H2, J1, J2, E1,
   E3, K6, A3, H3, I5.
5. **Proposals for approval:** C2, C3, C4, D3 support, E9, E10 (with A6), G2,
   L1–L5.

## Questions

- **Q1. Reversals.** Each of these undoes an earlier written decision. Yes or
  no per line: B7 Content-Length fix on by default · B2 browser no longer
  refuses out-of-scope hosts by default · C2 browser may outlive HEXE · C4
  secrets stored in the project without a keychain · L4 opt-in statistics
  (lifts "No telemetry").
- **Q2. A6.** What did you expect from the new storage: a smaller file, faster
  search, or faster writing? And should `feat/piece-store` be brought up to
  `main` and merged as the fix?
- **Q3. B8.** Proposed default hide list: images (SVG included), audio, video,
  CSS, fonts, source maps (`.map`). Scripts stay visible. Since classes come
  from Content-Type today, source maps need a URL-ending rule. Agree, and
  should the default be a config key?
- **Q4. E5.** In the current code "the logger" is Traffic › `all`; Traffic ›
  `proxy` already leaves scanner rows out. Which did you see: (a) scanner rows
  in `all`, and you want them out of there too; (b) rows of an external tool
  such as ffuf sent through the proxy port; (c) something else?
- **Q5. B4.** No browser setting exists to flip. Does "default browser" mean:
  the last tutorial card and the first-start steps offer HEXE's browser first,
  and `browser.launch` gets a key?
- **Q6. D3.** Ship the clear warning now and bring a proposal for real support
  of old versions (it needs a second TLS library, most likely OpenSSL)?
- **Q7. A3.** Is the scroll bar you tried to drag the narrow column on the
  right of the Traffic list and the Map tree? Should every scrolling list and
  pane get a real, draggable one?
- **Q8. B3.** Newest first in Traffic only, or in the Logger as well?
- **Q9. B6.** Is the date only a hint, or does Enter on an empty field create
  the project with that name?
- **Q10. E4.** Decimal comma (`10,0k`) as written, though the rest of the app
  writes `1,234` and `1.5`? Or `10.0k`?
- **Q11. I3.** Automatic `/etc/hosts` editing: the copy action ships first. For
  the automatic path the proposal would be: HEXE never runs as root; it shows
  the exact line and a ready `sudo tee -a` command to run yourself, and on
  Qubes-style setups where the browser lives elsewhere it only copies. Enough,
  or do you want HEXE to call `pkexec`/`sudo` itself?
- **Q12. K5.** A focus cue exists (thick rule, `▸`, accent title). Stronger
  how: a faint background tint on the focused pane, or dim the unfocused ones?

## Answers from the user (2026-12-12)

- **B7 (part of Q1): yes.** Content-Length is fixed per request by default in
  Recast and Ritual.
- **B2 (part of Q1): yes.** HEXE's browser does not refuse out-of-scope hosts
  by default; refusing is an opt-in in Settings.
- **Q3 (B8): agreed.** Hidden by default: images (SVG included), audio, video,
  CSS, fonts, source maps. Scripts stay visible.
- **Q2 (A6): yes**, bring `feat/piece-store` to `main`. This reverses the
  earlier "stays off main". Done as an integration branch handed to the branch
  coordinator; the scanner's passive history walk must read through the piece
  store's message assembly (it reads `blobs.bytes` directly on `main`).
- **Q4 (E5): not known.** No change for now; the real-app test records where
  scanner rows and external-tool rows show up.
- Still open: C2, C4, L4 (rest of Q1), Q5–Q12, and the exact steps for A1.

## Batch 1 status (2026-12-13)

Built, reviewed, fixed and played in the real app (lens shell, keyboard and
mouse): A2, A4, A5, B1, B2, B3, B5, B6, B7, B8, F1, G1. Gate on `8dc750b19`
(main `ff15182c` merged): names, fmt, clippy pass; 10,743 tests passed, 0
failed; capture check passes. Real-app test: pass with minor issues
(QA-2905..2910), commit `6dd7c5bce`.

- **A1: still not reproduced**, now also in the real app (all 12 kind pairs by
  mouse, keyboard path, add path). What does happen (QA-2906): a kind change
  keeps the old secret under the new kind, so a password is stored as an "NTLM
  hash". The first click on Kind only focuses it. Needs the user's exact steps,
  or a decision that QA-2906 is the bug.
- **E5: answered.** Scanner rows are tagged `Scanner` and appear only in
  Traffic › `all`, never in `proxy`. Recast and Ritual rows likewise. Rows of an
  external tool sent through the proxy port appear in both. The `all` view has
  no `scanner` source chip (QA-2910).
- Not tested in the real app: HEXE's browser strip and any real-browser
  behaviour (B1, B2: no display), real ffuf/subfinder/nmap (stand-ins used),
  Ritual's Content-Length effect on the wire, tutorial chapters 3–8 by mouse.
- Open follow-ups: QA-2904 (exclude rules with B2 off, user decision),
  QA-2905 bare-CR paste, QA-2907 tutorial step completes early, QA-2908 cue
  drops the switch name at 120 columns, QA-2909 cut-off text, F1 host pin
  (with F4), a one-time notice for B1 on upgrade.

## Answers from the user (2026-12-13)

Given directly: **A1** = the kept secret after a kind change is the bug
(QA-2906); **QA-2904** = excluded hosts are always refused in HEXE's browser.
Relayed by the branch coordinator ("do as suggested"):

- **Q5 (B4): yes.** The tutorial's last card and first start offer HEXE's
  browser first; `browser.launch` gets a key.
- **Q6 (D3):** the warning ships now; real support for old TLS versions is a
  short proposal only.
- **Q7 (A3): yes.** Every scrolling list and pane gets a real, draggable scroll
  bar.
- **Q8 (B3):** newest first in the Logger as well.
- **Q9 (B6):** Enter on an empty name field creates the project with the date
  name.
- **Q10 (E4):** `10.0k`, with a dot.
- **Q11 (I3):** HEXE never runs `sudo`/`pkexec`; it shows the line and a ready
  `sudo tee -a` command to copy; on split setups it only copies.
- **Q12 (K5):** dim the unfocused panes.
- Still open: C2, C4, L4 (rest of Q1).

## Batch 2 status

Built and merged on `fix/playtest-2026-12`, on top of `main` `9c8ea63c`
(the piece store, A6): **D1**, **D2** (one themed page builder for every
page HEXE serves to a browser, plain text for sub-resources and tools),
**D3 warning**, **A1** (QA-2906), **B2 exclude rule** (QA-2904), **B3**
Logger, **B6** Enter, **E4**, **B4**, **C1**, **E8**, **K2**, **K3**,
**K4**, **I1**, **I2**, **I3**. The integration pass (2026-12-13)
re-rendered the snapshots the lanes changed in each other's screens, moved
I2/I3 to the lens shell (`176fd4725`) and closed QA-2908 (`25c76a95c`: at 120 columns the
length cue reads `Length 3→17 · menu: Fix length`). Open: QA-2912 (not
reproduced from the code), QA-2913 (the Map card's SMB facts read the
oldest nxc result), QA-2932, QA-2935. Gate on `25c76a95c`
(`gate.sh --keep-going -- --no-fail-fast`): names, fmt, clippy ok; tests
10,994 passed, 0 failed, 67 ignored; `capture-ui.sh --check`: 359
unchanged.

**Review done (2026-12-13, QA and UX), one fix round applied:**

- **I3** (`ce304e394`, QA-2914): an all-names copy opens a preview first
  (every name, the IP, the names left out and why, Copy / Cancel by
  keyboard and mouse); a single name row still copies directly; `+N more`
  on the card unfolds. **QA-2913 closed** in the same commit (the SMB
  facts read the newest nxc result). The tree pane's focus now dims the
  card's selected name row. `docs/ux/target.md` points to `map.md` §21
  instead of a classic section (rule 11).
- **K2** (`8d07162bc`, QA-2915): the `Encode payloads` switch always says
  what is in effect; where a step would change nothing the row is drawn
  fixed with the reason. At 80×24 a point row keeps `enc ‹ … ›` and drops
  the kind first.
- **D1** (`0830793fc`): the TLS page reads `Verify upstream TLS is on in
  this project. To test this host anyway, turn it off in Settings › Proxy
  (HEXE ships with it off).`
- **B7** (`a154c2144`): the length cue and the menu row have one name,
  `Fix length` (`menu: Fix Content-Length` does not fit at 120 columns).
- **C1** (`357fbf086`): the status line keeps `Enter use · Esc keep
  stopped` at 80×24; the checkbox reads `Remember this port for next
  time`; `proxy-port.md` says why the buttons carry no letters.
- **E8** (`21e22b04c`): `docs/ux/line-input.md` (with tree schema and
  tutorial checklist); `KEYBINDINGS.md` says that a terminal whose
  Backspace sends Ctrl+H deletes a word.
- **K4 and notes** (`2cf0a5b8e`): the path hint reads `Tab completes,
  else moves on`; `shell.md` on `v HEXE's browser`; the last card in
  `docs/design/tutorial.md` and `tour-demo.md` as built since B4.

Four older tests followed the fixes in `6159891a7`. Gate on `6159891a7`
(`gate.sh --keep-going -- --no-fail-fast`): names, fmt, clippy ok; tests
11,003 passed, 0 failed, 67 ignored. `capture-ui.sh --check`: 4 captures
regenerated in the commit after it (the `Fix length` menu row at three
sizes, the Ritual point rows at 80×24), then 359 unchanged.

**Real-app test done (2026-12-13, `docs/qa/ISSUES.md` "Playtest batch 2
real-app test"): ship with follow-ups.** Its four small findings are
fixed, each with a regression test:

- **QA-2917** (`8066b5be8`, B6): in the startup picker the last row is
  New project's own `Create project <date>` row (one function for both
  pickers); Enter, a click or a double click creates the date-named
  project, `<date>-2` when taken.
- **QA-2916** (`221ee16e8`, K4): Tab or Shift+Tab out of a Settings
  inline input closes it as a click elsewhere does (saved if valid; a
  new wordlist is dropped and said so), then the focus moves.
- **QA-2918** (`652ea23d9`, captures `f19e9c016`): Recast's menu rows
  are `Fix Content-Length now` (the one-off) and `✓ Auto length  on` /
  `Auto length  off` (the switch); the cue at 120 columns reads `Length
  3→17 · menu: Auto length` (no cue at 80×24, the row is in the menu).
- **QA-2919** (`0036d9f3a`, I3): the all-names preview lists an address
  as left out (`address, not a name`), so its counts add up; the
  `Reading … · the copy follows` message goes when the result lands and
  when the preview closes.

Gate on `f19e9c016` (code as `652ea23d9`; `gate.sh --keep-going --
--no-fail-fast`): names, fmt, clippy ok; tests 11,008 passed, 0 failed,
67 ignored (a first run had one timing failure in
`engine::plugin_views::tests::a_refusal_is_said_without_being_asked`,
which passes alone and in the second run). `capture-ui.sh --check`: 6
captures regenerated (the Recast menu and the help overlay at three
sizes), then 359 unchanged.
Still open: QA-2912, QA-2920, QA-2936, QA-2937 (and QA-2932, QA-2935 of
the piece-store upgrade). Not tested in the real app: HEXE's browser
pages with a display (D2, B2, B4), a real `sslscan`, several severities
on the card.

## Batch 3 status (first part)

Built on `fix/playtest-2026-12` (review and real-app test still owed):
**B3** Logger (`ae58ea7ec`), **B6** Enter (`be91b79be`), **E4**
(`5f77a8440`), **B4** (`ff452cd0f`), **C1** (`c68b17b22`), and the minor QA
follow-ups QA-2905, 2907, 2909, 2910 (`30c5e990a`). **QA-2908** was only
partly fixed here (closed in the batch 2 integration pass, above);
**QA-2909 (b)** is filed as QA-2912.
