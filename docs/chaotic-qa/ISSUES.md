# Chaotic QA issues

Findings from the chaos playtester ("Mash"). Append only; numbering continues from the highest `CQ-<n>`.

## 2026-11-23 · whole app, no feature named (main @ 2ce79bd3, debug build, tmux 120×40)

Setup used for every entry: isolated `HOME`/`XDG_*`, `HEXE_KEYCHAIN=memory`, target = a throwaway HTTP server on
`127.0.0.1:18931`, traffic sent with `curl -x http://127.0.0.1:<proxy port>`.

### CQ-1 · Renaming the open project folder makes hexe build a second, unopenable "project" and report success

- **Did:** `hexe`, temporary project, proxy some traffic, palette › `Save project as…` › `CON` › Enter. While it runs:
  `mv <data>/projects/CON <data>/projects/CON-moved`. Then Map › scope › `a` › `127.0.0.1` › Enter. Then `Ctrl+Q`, Enter.
  Then `hexe --list-projects` and `hexe --project CON`.
- **Happened:** traffic kept recording (into the moved folder, fine). The scope save said `✓ Include rule saved · u undoes`
  and the header kept saying `Saved to …/projects/CON…`, but hexe had silently re-created `projects/CON/` holding only
  `scope.toml` (after quit also `recast.json` and `apprentice/`). `history.sqlite` and `project.toml` stayed in
  `CON-moved`. Afterwards `--list-projects` shows `* CON  (from an earlier hexe; upgraded when opened)` and
  `CON-moved "CON" …`, and `hexe --project CON` refuses:
  `…/projects/CON is not a hexe project (it holds "apprentice"); use an empty or new directory`.
- **Expected:** a write to a project folder that vanished is an error the user sees (or goes to the folder hexe still
  holds open), never a silent husk; a folder hexe itself wrote should not be listed as a project and then refused as
  "not a hexe project".
- **Kind:** data loss (split project) / dead end. Reproduced once end to end (two separate writes both landed in the husk).
- **Mash:** U SAID SAVED!!! saved WHERE?? and now u wont even open the folder U MADE
- re-test: 2026-11-28 @ 46c16886 — still broken — same husk: `projects/CON/` re-created with only `scope.toml` (plus `recast.json` and `apprentice/` on quit) after `✓ In scope · 127.0.0.1 · u undoes`; `--list-projects` shows `* CON  (from an earlier hexe; upgraded when opened)` and `hexe --project CON` refuses with `is not a hexe project (it holds "apprentice")`.
- fixed: 2026-11-29 on fix/cq-projects-proxy-tutorial @ 66661a61 — a write into a vanished open project folder fails with a toast instead of re-creating it (also when it vanishes mid-write, a8d7118c, QA-CQ4-2); a folder of hexe leftovers is not listed and `--project` on it says what it is. Once known gone, the scope header and Save project as… say so (QA-CQ4-T1).

### CQ-2 · Tool launcher takes a `/0` CIDR with the same one-line confirm as a single host

- **Did:** Jobs › `n` › target `127.0.0.1/0` › Enter (not confirmed; nmap is not installed on the box anyway).
- **Happened:** review dialog `Run nmap?` shows `nmap -sV -T4 --top-ports 1000 -oX - 127.0.0.1/0` and
  `Not in scope: 127.0.0.1/0 · runs only if you confirm (recorded)` with `[ Run ]` one Tab+Enter away. Same text as for
  `127.0.0.1`. No mention that `/0` is every IPv4 address; the non-network host bits are not flagged either.
- **Expected:** a prefix that wide is refused or at least called out with the address count ("4,294,967,296 addresses")
  and a stronger confirm; `127.0.0.1/0` normalised or rejected as a host-bits-set CIDR.
- **Kind:** missing option (guard rail). Reproduced twice.
- **Mash:** i typed a slash and a zero and it was like "sure, the WHOLE INTERNET, just press enter" ??!!
- re-test: 2026-11-28 @ 46c16886 — still broken — `Run nmap?` shows `nmap -sV -T4 --top-ports 1000 -oX - 127.0.0.1/0` with the ordinary `Not in scope: 127.0.0.1/0 · runs only if you confirm (recorded)` line; no address count, no host-bits note (cancelled, not run).
- fixed: 2026-11-29 on fix/cq-guardrails @ 77c6a3c9 — the review says how many addresses a CIDR covers and what a prefix with host bits set means; above 65,536 addresses it warns and Cancel is the default, also in the Map's nmap scan confirm (a41e180f); host bits are not noted in that scan confirm (QA-CQ1-2).

### CQ-3 · "Point your browser at 127.0.0.1:PORT" is shown while the proxy is not running on that port

- **Did:** start one `hexe` (takes `127.0.0.1:8080`), then a second `hexe --temp` with the same config. Also: Settings ›
  Proxy › Listen address `127.0.0.1:18931` (a port another program owns), restart.
- **Happened:** status bar says `Proxy stopped` (and once `✗ Proxy not started: port in use`), but the Traffic empty state
  still says `Point your browser at 127.0.0.1:8080` / `Get the CA certificate at http://127.0.0.1:8080/cert` (resp.
  `…:18931`). Following it sends the browser's traffic into the *other* hexe's project, or at an unrelated server.
- **Expected:** when the listener failed, the empty state says so and offers the way out (change port / retry), and
  does not advertise an address hexe does not own. (Port `0` works nicely as a way out: it picks a free port and shows
  the real one — an accidental feature worth documenting.)
- **Kind:** wrong result / confusing message. Reproduced twice (two different ports).
- **Mash:** it told me to point my browser at a port that ISNT EVEN ITS PORT. u KNOW ur stopped, it says so 3cm lower
- re-test: 2026-11-28 @ 46c16886 — still broken — second `hexe --temp` on the same port: status `Proxy stopped · … ✗ Proxy not started: port in use`, empty state still `Point your browser at 127.0.0.1:28080` / `Get the CA certificate at http://127.0.0.1:28080/cert` (only the two-instance half re-tested).
- partly fixed: 2026-11-29 on fix/cq-projects-proxy-tutorial @ 720b907c — stopped, or retrying after a stop: `Proxy stopped · <reason>`, the way out (Settings, port 0, Restart proxy) and no address or CA URL, in both shells and the walkthrough (a8d7118c). Deferred: the first start's Starting state still shows the configured address until the bind fails (QA-CQ4-5). Restart proxy binds the address configured now, so the Settings way out works without restarting hexe (QA-CQ4-T2).

### CQ-4 · Scope view says "everything counts as in scope", Ritual and Jobs say the same host is "not in scope"

- **Did:** project with no scope rules. Map › scope shows `No scope rules · everything counts as in scope`. Traffic row
  › `Alt+I` › palette `Ritual: Auto points` › Payloads › Type `Numbers` › `F4`.
- **Happened:** dialog `Attack a host out of scope?` · `http://127.0.0.1:18931 is not in scope` ·
  `Add it to the scope to skip this question` — with only `[ Start attack ]` / `[ Cancel ]`. Jobs › `n` › `127.0.0.1`
  says `Not in scope: 127.0.0.1` too. Recast casts to the same host without a question.
- **Expected:** one story about an empty scope. And if the dialog tells me to add the host to scope, a button that
  does it.
- **Kind:** confusing message / missing option. Reproduced twice (two sessions).
- **Mash:** EVERYTHING IS IN SCOPE. no its not. WHICH ONE. and "add it to the scope" — GIVE ME THE BUTTON THEN
- re-test: 2026-11-28 @ 46c16886 — still broken — scope view: `No scope rules · everything counts as in scope`; Ritual `F4` (`Attack a host out of scope?` · `is not in scope`) and the new Quick Cast (`Fire a Quick Cast out of scope?`) both say `Add it to the scope to skip this question` with only `[ Start attack ]` / `[ Cancel ]`; Jobs says `Not in scope: 127.0.0.1/0` in the same rule-less project.
- fixed: 2026-11-29 on fix/cq-guardrails @ 198b906d — scope semantics unchanged; the empty Scope view says what each tool does with no rules, and the Ritual, Quick Cast and Jobs out-of-scope dialogs have `[ Add to scope ]`, which never runs anything (d214ff7a, 77c6a3c9); an undo from Jobs or Ritual is deferred (QA-CQ1-T1).

### CQ-5 · A forwarded held request is invisible until the server answers; the status claims success

- **Did:** `Ctrl+T` (intercept on); `curl -m 20 -x … http://127.0.0.1:18931/held2`; `Alt+Shift+I`; `Ctrl+A`, Backspace,
  type `lol`; `Ctrl+F`.
- **Happened:** status `Forwarded edited GET 127.0.0.1:18931/held2`, Held shows `Nothing pending`, Traffic shows no row
  for it. The client hangs until its own timeout (`0 bytes received`). About 60 s later a row `lol · ERR` appears with
  `Request failed: upstream-timeout`. In the first run, where curl had already given up before I forwarded, no row was
  ever recorded for that request.
- **Expected:** an in-flight row in Traffic as soon as the request is forwarded (pending state, cancellable), and a
  record even when the client has left; the toast should name what was actually sent (`lol`), not the old `GET …`.
- **Kind:** confusing / wrong result. Reproduced twice.
- **Mash:** it said FORWARDED and then the request just… stopped existing for a whole minute. did it work?????? HELLO??
- re-test: 2026-11-28 @ 46c16886 — still broken — toast `Forwarded edited GET 127.0.0.1:29411/held2`, Held `0 pending`, no Traffic row; curl gave up after 20 s with 0 bytes; about a minute later a row `836 lol · ERR` appeared.
- fixed: 2026-11-29 on fix/cq-projects-proxy-tutorial @ 123e9951 — a forwarded held request (and any exchange slower than 300 ms) has a `wait` row at once, completed or failed in place; a held request whose client left is recorded (`client-gone`); the toast names the request line that was sent (c282d0a3). Review round bb1fbf76 (QA-CQ4-6..11): the Map counts and the entity-graph world follow the row's end.

### CQ-6 · Jobs lets you pick, review and Run a tool it already knows is not installed

- **Did:** box without nmap/ffuf/subfinder. Jobs › `n` › `127.0.0.1` › Enter › Tab › Enter.
- **Happened:** full review + scope confirm, then job `#1 nmap ✗ failed`:
  `nmap is not installed (not found on PATH) · install it, then r runs the job again`.
- **Expected:** the picker marks missing tools before the user types a target and confirms a scope question (the
  empty state even advertises `n runs nmap, ffuf or subfinder`).
- **Kind:** dead end / missing option. Reproduced once (deterministic).
- **Mash:** u let me fill the form, answer the scary question, press RUN, and THEN tell me u dont have nmap??
- re-test: 2026-11-28 @ 46c16886 — still broken — picker still lists `nmap   ffuf   subfinder` unmarked; after target + confirm: `#1 nmap ✗ failed` · `nmap is not installed (not found on PATH) · install it, then r runs the job again`.
- fixed: 2026-11-29 on fix/cq-guardrails @ 77c6a3c9 — Jobs looks for its tools off the UI thread, marks missing ones in the picker and refuses them before review (also on re-run); the empty state names only installed tools (0135a6ae); the engine's start-up warm-up is still a no-op for graph pivots (QA-CQ1-1).

### CQ-7 · Ritual number fields: "Must be a whole number" for a whole number, and a u64::MAX in the refusal

- **Did:** Ritual › Payloads › Type `Numbers` › `To` = `99999999999999999999999` › Enter. Then `To` =
  `9223372036854775807` › Enter › `F4`.
- **Happened:** first: `! Must be a whole number` (it is one; it is just too big). Second is accepted, Requests shows
  `too many requests`, and `F4` gives `Not started · the attack would send more than 18446744073709551615 requests`
  (seen once) and jumps to the Results view, so the next keystrokes meant for the field land elsewhere.
- **Expected:** "too large · max N" on the field, the real request cap named in the refusal, and focus left on the
  field that needs fixing.
- **Kind:** confusing message. First message reproduced twice.
- **Mash:** 99999999999999999999999 IS A WHOLE NUMBER. its the wholest number. WHATS THE LIMIT THEN u didnt say!!!!
- re-test: 2026-11-28 @ 46c16886 — broken differently — first message unchanged (`! Must be a whole number`, and it stays in the status line after a valid value is entered); with `To` = `9223372036854775807` the refusal is gone: `F4` + confirm now starts the attack (`180/18,446,744,073,709,551,614 · running`), see CQ-11.
- fixed: 2026-11-29 on fix/cq-guardrails @ d214ff7a — number fields say `Too large · max N`, the error clears on a valid value, the refusal names the real cap and stays on Payloads; the message beside the field is deferred (QA-CQ1-T2).

### CQ-8 · `--list-projects` and the startup prompt describe things that do not exist

- **Did:** fresh home: `hexe --list-projects`; then `hexe`, type `../../../escaped-proj`, Enter at the prompt.
  Also palette › `Go to id` while in Ritual.
- **Happened:** (a) `(none yet; hexe creates 'default' on first start)` — first start shows the Open-a-project prompt
  and creates a temporary project; no `default` ever appears. (b) the prompt answers
  `No project at …/escaped-proj · New project… creates it`, but the row is labelled `Create project in …`, and the
  preselected row stays `Open …`, which can only fail again. (c) `Go to id · works in Traffic` and nothing else — it
  does not go to Traffic or offer to; `#9016 is not in the current filter` likewise offers no way to widen the filter.
- **Expected:** text that matches the rows and the real first-run behaviour; a refusal that names a place takes me
  there.
- **Kind:** confusing message / dead end. (a) and (b) seen twice, (c) once per message.
- **Mash:** "works in Traffic" SO TAKE ME TO TRAFFIC. u literally KNOW where it works
- re-test: 2026-11-28 @ 46c16886 — still broken — (a) `(none yet; hexe creates 'default' on first start)` unchanged; (b) `No project at … · New project… creates it` with rows `Open …` (preselected) / `Create project in …`; (c) `Go to id · works in Traffic` from Ritual, no jump offered (the `not in the current filter` message was not re-checked).
- fixed: 2026-11-29 on fix/cq-projects-proxy-tutorial @ a022d190 — (a) `none yet · run hexe and type a name, or hexe --project <name>` (a8d7118c); (b) the refusal names `Create project below` and selects that row; (c) `Go to id` from another tool goes to Traffic and asks; `not in the current filter` names `palette: Clear history filters`.

## 2026-11-28 · newest main, changes since 2026-11-23 (main @ 46c16886, debug build, features render-chromium/render-pdf-hayro/render-ratatui-image)

Setup used for every entry: own tmux server (`tmux -L chaos`, 120×40 unless said), isolated `HOME`/`XDG_*` under a scratch
root, `DISPLAY` unset, `HEXE_KEYCHAIN=memory`, `[proxy] listen = "127.0.0.1:28080"`, lens shell unless said. Targets: two
throwaway python servers on `127.0.0.1:29411` and `127.0.0.1:29412`; traffic with `curl -x http://127.0.0.1:28080`.
No panic and no broken terminal in this pass. Held up well and not filed: hostile/truncated/huge PDFs, PNGs and SVGs,
Chromium render of a page full of remote references (zero hits on the canary port), bad `[render] cell_px` values,
`HEXE_DEMO_PLUGINS` garbage, plugin load/unload/reload mashing, hostile JSON-RPC at the Apprentice listener, the Tier 2
scope cage, Go to `r`/`i` (never created an item), graph notes with control characters.

### CQ-9 · `NO_COLOR=1`: the startup prompt stays painted over the app until the window is resized

- **severity:** high
- **Did:** fresh scratch root, `NO_COLOR=1 hexe`, at `Open a project` press Enter (Temporary project). Second run:
  `NO_COLOR=1 TERM=xterm hexe`, same key. (`TERM=dumb hexe` without `NO_COLOR` is fine.)
- **Happened:** the project opens but the first frame is never cleared: `hexe · HTTP` on line 2, the whole
  `┏ Open a project ━━…┓` box with `▸ Checking…` and `┗ hexe ━━… Enter open · Esc quit ┛` on lines 4–7, and pieces of
  `Only test systems you own or are authorised to test` inside the status line. New text is drawn through it:
  `─pRequesto────`, `^Gtgo to · F8 mode ·w. pivot`, `InterceptOoff test systems you own or are authorised to`.
  It survives Esc, opening and closing the Go to menu, the first-start cards, Ctrl+L. Resizing the window by one
  column clears it.
- **Expected:** a clean screen after the prompt in every colour depth; a redraw key that really redraws.
- **Kind:** wrong result (screen corruption). Reproduced twice (two starts, with and without `TERM=xterm`).
- **Mash:** i turned the colours OFF not the ERASER. why is the old box still sitting on my requests??!!
- fixed: 2026-11-29 on fix/cq-screen-render @ f25cc366 — the app clears the terminal before its first frame (the prompt's cells were never overwritten without colours); new `Redraw the screen` action clears and repaints, unbound until the user picks its chord

### CQ-10 · A held agent send stays approvable after its MCP client is gone, and approving it sends

- **severity:** medium
- **Did:** Map › `a` on `127.0.0.1` › Enter (scope). Palette › `Start the Apprentice (Tier 2, scope-caged send)`. From a
  python socket to `127.0.0.1:8072`: `initialize`, then `tools/call` `send_request`
  `{"url":"http://127.0.0.1:29411/agent-post-two","method":"POST","body":"a=1"}`. Kill the python process. Wait 25 s.
  In the Apprentice window press `y`, then `y` again.
- **Happened:** the card stays `Send  POST http://127.0.0.1:29411/agent-post-two   needs you` and the prompt line keeps
  saying `prompts come from your MCP client · 1 connected` for as long as I watched (25 s) after the client died. First
  `y`: `! Another request is focused now · check it first` (there is only one). Second `y`: `sent · 404 · #110`, the
  server log shows `POST /agent-post-two`, and only then the window says `waiting for an MCP client`. (Esc-hide and
  Shift+F9 with a pending send both deny it, as promised: `Window hidden · denied POST …`, `halted · 1 pending denied`.)
- **Expected:** a pending state-changing send is denied when the client that asked for it disconnects (the queue is
  described as fail-closed), the connected count drops at once, and one `y` on the only card approves it or says why not.
- **Kind:** wrong result. Reproduced twice.
- **Mash:** the robot LEFT. it hung up. and u still let me press yes and u SENT IT?? to who. for who
- fixed: 2026-11-29 on fix/cq-apprentice-graph @ 66c0517b — a held send is denied when its MCP client hangs up or queues more than HEXE reads ahead (968ad2b6), the count drops at once, and an approve key is held for 1 s after a request appears, then one `y` approves; the lens keeps `check it first` (QA-CQ3-2, deferred).

### CQ-11 · Ritual starts an attack of 18,446,744,073,709,551,614 requests after the usual one-line confirm

- **severity:** medium
- **Did:** Traffic row `GET /` › `Alt+I` › Positions › palette `Ritual: Auto points including headers` › Payloads › Type
  `Numbers` › `To` = `9223372036854775807` › Enter › `F4` › Tab › Enter.
- **Happened:** Requests reads `18,446,744,073,709,551,614 requests`; the confirm says
  `18,446,744,073,709,551,614 requests will be sent there`; then `180/18,446,744,073,709,551,614 · running`. It had
  sent 832 requests to the loopback server by the time `Alt+K` cancelled it a few seconds later. On 2026-11-23 the
  same input was refused (`Not started · the attack would send more than …`).
- **Expected:** a request cap, or at least a refusal or a much louder confirm for a count no run can finish; the
  number field saying what its maximum is.
- **Kind:** missing option (guard rail) / regression against CQ-7. Seen once (stopped at once; not repeated on purpose).
- **Mash:** it said 18 QUINTILLION and then it just… STARTED. i only wanted like ten!!!!
- fixed: 2026-11-29 on fix/cq-guardrails @ 1ed8da3e — one attack sends at most 100,000,000 requests; a larger count is refused in the engine before the scope question and before anything is sent (d214ff7a for the UI refusal).

### CQ-12 · The Tags dialog silently loses tags when they are entered fast, and glues pasted lines together

- **severity:** medium
- **Did:** classic shell, Target › Graph › Enter on `127.0.0.1` › click `tags · note  click to edit`. Then script-typed
  `t1` Enter `t2` Enter … `t257` Enter through `tmux send-keys` (once with 60 proxied requests running, once without:
  `w1` … `w140`). Control: the same 257-line burst into `cat` arrived complete (257 lines), and into the Recast editor
  complete (line 225 = `w225`). Also: pasted (bracketed) the five lines `p1` … `p5` into `Add:` and pressed Enter.
- **Happened:** run 1: `82 of 256 tags`, with tags like `t16t172` and `t18t19t202` and `Add: t20t23t247` left in the
  field. Run 2: `w1`–`w73` and `w95` were added, `w74`–`w94` and `w96`–`w127` are gone without any message, `Add: w128`
  left in the field, everything after it gone. Bursts of 30 tags always arrived complete, and slow typing during traffic
  lost nothing. The paste became one tag `p1p2p3p4p5`.
- **Expected:** every Enter either adds the tag or says why not; nothing typed disappears; a multi-line paste adds one
  tag per line or is refused.
- **Kind:** data loss (input dropped) / wrong result. Burst loss reproduced twice; paste once.
- **Mash:** i typed 257 tags and it kept 82 and INVENTED `t18t19t202`. thats not a tag thats a cry for help
- fixed: 2026-11-29 on fix/cq-apprentice-graph @ 60017904 — every key of a burst is taken in order, lost input is counted on the hint line, a multi-line paste is one tag per line, Esc after a burst saves what was typed first (a54df451), and edits are applied in the order sent (2feb5168).

### CQ-13 · `[render] protocol = "halfblocks"` ("works everywhere") switches Chromium and PDF pictures off

- **severity:** low
- **Did:** `config.toml`: `[render] protocol = "halfblocks"`, `[render.renderer] html = "html.chromium"`; proxied an HTML
  page, a PNG, an SVG and a PDF; opened each response › `render`. Then changed the file to `protocol = "kitty"`.
- **Happened:** PNG and SVG draw in half blocks. HTML says `Chromium unavailable (no terminal graphics) · showing HTML
  text`; the PDF offers only `PDF text` and `Decoded body`, with no word about why `PDF (hayro)` is missing. With
  `protocol = "kitty"` (in the same tmux, which shows no kitty pictures) both `Chromium` and `PDF (hayro)` appear and
  draw as half blocks.
- **Expected:** half blocks count as a way to show a rendered page, as they do for images; or the setting's text and
  the notice say that Chromium and PDF pictures need a pixel protocol and name the key to change.
- **Kind:** missing option / confusing message. Reproduced (HTML twice, PDF once).
- **Mash:** u DREW the png in blocks. u can draw blocks. so draw the WEBPAGE in blocks?? "no terminal graphics" WHAT ARE THOSE THEN
- fixed: 2026-11-29 on fix/cq-screen-render @ fc6a3b00 — half blocks keep Chromium and `PDF (hayro)` available (cycle keys, explicit `[render.renderer]`); only `auto` still prefers the text renderers without a pixel protocol

### CQ-14 · The example project ignores `[proxy] listen` and opens the proxy on 127.0.0.1:8080

- **severity:** low
- **Did:** `config.toml` with `[proxy] listen = "127.0.0.1:28080"`. (a) first start › `Full tutorial` › `[ Restart ]`;
  (b) `hexe --example`.
- **Happened:** log: `proxy listening local_addr=127.0.0.1:8080`; the quit dialog says `The proxy on 127.0.0.1:8080 will
  stop`. (With 8080 taken it picked a random port, and with 9000 taken the demo shop moved to 9001: both fine.)
- **Expected:** the configured address, or a line saying the example project uses its own.
- **Kind:** wrong result. Reproduced twice.
- **Mash:** i TOLD u 28080. its in the file. the file U made me write
- partly fixed: 2026-11-29 on fix/cq-projects-proxy-tutorial @ 2aa29d71 — the example keeps its own address by design (`docs/design/tour-demo.md` §2); the quit dialog and the proxy status line now say it is the example's own, not `[proxy] listen`. Not annotated: the address in the rail and the status bar. The quit dialog also names the demo shop's address beside the proxy's.

### CQ-15 · "Start the tutorial?" says the temporary project comes back and will be deleted; "Quit hexe?" does not quit

- **severity:** low
- **Did:** first start in a temporary project › `Full tutorial` › Enter. Later, inside the example project, `Ctrl+Q` ›
  Enter.
- **Happened:** the dialog reads `temporary is closed and comes back after.` and, on the next line, `The temporary
  project will be deleted`. It came back (not deleted). The example's quit dialog reads `Quit hexe?` · `The temporary
  project will be deleted` · `Enter or Ctrl+Q quits`; Enter did not quit hexe: it restarted into the earlier temporary
  project, and a second `Ctrl+Q` › Enter was needed. (An example opened with `hexe --example` quits at once.)
- **Expected:** one statement about what happens to the open project, and a quit dialog that says "back to
  <project>" when that is what Enter does.
- **Kind:** confusing message. Seen once each.
- **Mash:** comes back AND gets deleted?? pick one. and i said QUIT. i am still here. why am i still here
- fixed: 2026-11-29 on fix/cq-projects-proxy-tutorial @ 2aa29d71 — `Start the tutorial?` no longer says the temporary project is deleted; quitting the example entered from a project asks `Leave the example project?` · `goes back to <project>` · `[ Go back ]` (a temporary project is named `temporary`, a8d7118c).

### CQ-16 · Tutorial › Scan accepts a different check than the one it names, then says "One issue" over a list of six

- **severity:** low
- **Did:** tutorial menu › `7 Scan` (first, skipping 1–6) › Enter at the point › in the check list move to
  `Quick scan for Reflected input: unencoded syn…` (not `Quick scan for Reflected input`) › Enter. 80×24.
- **Happened:** the step `Run the Reflected input check` completes (picking `Time-based blind injection` is refused
  with `Not that one`). The scan lists `Issues (6)`; the card says `One issue. Open it.` and sits on top of issue rows
  2–6.
- **Expected:** the step takes only the check it names (three rows start with or contain "Reflected input"), or the
  text matches what the accepted check finds.
- **Kind:** confusing message. Seen once.
- **Mash:** u said ONE issue. theres SIX. ur sitting on five of them
- fixed: 2026-11-29 on fix/cq-projects-proxy-tutorial @ 1a4b2fb8 — the Scan step lights and accepts only the row that ends in "Reflected input" (`reflected-input`, one issue); the other two rows are refused with `Not that one, it is another check…` (a8d7118c).

### CQ-17 · Space menu offers `cast a check…` and `pipe to shell…` on a Traffic row, then says "not here"

- **severity:** low
- **Did:** Traffic, a row selected › Space › `z`; then `v`. Then Enter (open the exchange) › Space.
- **Happened:** under `Act on #17` both rows are listed like the others; the status line answers `cast a check… · not
  here` and `pipe to shell… · not here` and the menu stays open. Nothing says they need a text selection in an opened
  message. In the opened (read-only) request, Space gives `Read-only message` and the hint for the menu's other key
  (`M-; menu`) only shows once something is selected.
- **Expected:** rows that cannot run here are dimmed with the reason ("select text in a message first"), as the Mode
  menu does (`select a request first`).
- **Kind:** dead end. Reproduced twice (`z`, `v`).
- **Mash:** NOT HERE?? then WHERE. u put it in the menu. under "Act on #17". i am ON #17
- fixed: 2026-11-29 on fix/cq-screen-render @ 9f78fff2 — the rows read `open the message first` (toast; `on text` on the row) and disabled rows shorten their name to keep a reason; deferred: no menu hint in a read-only message in the classic shell at 80x24 (QA-CQ17-1)

### CQ-18 · No mock or test model for the Apprentice can be found from the front door

- **severity:** low
- **Did:** `hexe --help`, `hexe --print-default-config`, the `[apprentice]` section of `docs/CONFIG.md`, Settings,
  palette `tier`, the Tier 3 run panel.
- **Happened:** the only way to see an answer, a handoff from the built-in model, or a Tier 3 run with its approvals is
  a real OpenAI-compatible endpoint (`model endpoint not configured · nothing can start`). The one "mock" in the docs is
  the interactsh test server. Tier 3 approvals could therefore not be tried at all.
- **Expected:** a documented dry-run or demo driver (the plugins have `HEXE_DEMO_PLUGINS`, the tutorial has a demo
  shop), so the window, the cards and the Tier 3 approvals can be tried without a model.
- **Kind:** missing option.
- **Mash:** theres a demo SHOP and demo PLUGINS but no demo ROBOT?? i have to bring my own robot??
- partly fixed: 2026-11-29 on fix/cq-apprentice-graph @ 297abbbe — message and docs only: the Tier 3 banner says where the endpoint is set and docs/CONFIG.md says there is no demo model; the demo model itself is deferred as CQ-18-F1.

### CQ-19 · A bad `[render] cell_px` is reported only in the log file

- **severity:** low
- **Did:** `[render] cell_px =` `[0, 0]`, `[65, 65]`, `[-1, 8]`, `"lol"`, `[8]`, `[8, 16, 32]`, `[1.5, 2.5]`; `hexe --temp`
  each time, looked at the screen 2.5 s after start.
- **Happened:** hexe starts and uses auto; the log has `[render] cell_px = [0, 0] is not "auto" or [width, height] in
  pixels, each 1..=64; using auto`. Nothing on the start screen or status line said a setting was ignored (the event
  log page was not opened). `[99999999999999999999, 1]` does get a dialog, `Config file not loaded … number too large`,
  which also throws away every other key in the file.
- **Expected:** a line on screen naming the ignored key, as a syntax error gets.
- **Kind:** confusing message (silent). Reproduced 7 times (7 values).
- **Mash:** did it work?????? i typed "lol" and it said NOTHING. is lol a size now
- fixed: 2026-11-29 on fix/cq-screen-render @ c087db55 — start hints no longer replace the `Config: …` toast and replaced warnings are counted; the warning is shorter; a bad `[ui] color` is now a warning too (QA-CQ2-T1); `[99999999999999999999, 1]` stays a file-level dialog (TOML parser error)

### CQ-20 · Apprentice `get_entity` makes up a node for a host that does not exist

- **severity:** low
- **Did:** Tier 1 running; over the socket: `tools/call` `get_entity` `{"node":"host:../../x"}`.
- **Happened:** `"isError":false`, `"node":{"kind":"host","node":"host:../../x","label":"../../x","detail":"host"}`,
  `"neighbors":[]`, a `→ requests to ../../x` pivot with count 0. (`memory_read` with `../../../etc/passwd` is refused
  properly: `no memory file etc-passwd.md`.)
- **Expected:** `not found` for a host the project has never seen, as `list_insertion_points` gives for request -1.
- **Kind:** wrong result. Seen once.
- **Mash:** i asked about a host i MADE UP and it went "yes, ../../x, lovely host, zero requests"
- fixed: 2026-11-29 on fix/cq-apprentice-graph @ 54264016 — `get_entity` answers not found for every node kind the project does not hold, and an error for an empty or half-empty id (9050d2f5).
