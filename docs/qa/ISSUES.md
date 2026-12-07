# HEXE QA issues

Format: `### QA-<n>: title [status] severity`. Filed by qa-tester.

Older issues predate the rename to HEXE; their binary, env (`HEXE_*`),
crate and directory names were rewritten to the current `hexe` spelling.

### T2-B-1: graph-write (`record_asset`) deferred — needs a core AssetStore upsert   [deferred, not a bug]  severity: note (design)
Found: 2026-11-30 (T2 Lane B survey). The task asked whether to add a `graph_write` tool or finalize the declared-but-inert `record_asset`/`prove_goal`. Finding: the entity graph is a **derived view** (D0.2) — there is no graph table to write; "promotion" means writing into a backing store (history `hxhi` / findings `hxfi` / assets `hxas`). Finding promotion is already covered by the Tier-3 worker `write_fact`/`report_finding` (→ ExplorationStore; the operator binds the `hxfi` identity). Asset promotion is `record_asset`, still inert: finalizing it needs a **new programmatic host/service upsert on `AssetStore`** (today it only ingests via `import_file`/`import_bytes`/`import_spec`/`import_job_output` from nmap/ffuf/nxc output — there is no direct insert). `prove_goal` is likewise blocked: its gate (`tier3::gates::prove_goal`) exists but requires facts bound to **operator-accepted `hxfi` findings** (`ProofCandidate.finding_status`), a binding workflow the agent has no path to yet. Both are genuinely outside the tools seam (core store / workflow changes, cross-lane risk) and are left for a dedicated lane. For the Tier-2 agent, graph annotation remains covered by `add_note` (quarantined, operator-reviewed).

### QA-2513: AT9 run panel — allow always / approve all acted from a view that does not show the request   [fixed]  severity: major (consent)
Renumbered from QA-2442 when main was merged in (2026-11-27); commits before the merge name it QA-2442.
Found: 2026-11-27 (QA review of the AT9 fix round 4bbeefc9). `y`/`n` from a view other than Approvals only switch to it ("Read the request, then answer it"), but `shift+a` (allow always — a standing yes for the rest of the run) and the palette's approve-all acted from any view, so the stronger answer skipped the rule the weaker one keeps. Fixed in `apprentice_tier3_cmd`: both now only show the Approvals view when it is not on screen (deny all unchanged: it sends nothing). Regression test `tier3_app_tests::allow_always_and_approve_all_from_another_view_only_show_the_request` (engine-backed, parked request stays parked, origin hit count 0).
Load flakes re-checked in the same review (not regressions; base 404a1a1b fails them too): `tutorial_app::tests::snapshots_at_80x24` (a history row's `Time` column reads 103 ms instead of `0 ms` under load: base failed 2/5 load runs, tip 0/5) and `driver_glue::…::halt_and_pause_stop_the_observer` (`wait_for` 10 s deadline, "condition never held"; failed in other lanes' full gates on 11-23 and 11-26 without this diff; base driver_glue failed 1/15 under load, tip 0/15). Both want a sturdier test (QA follow-up).

### QA-2512: AT11 `run_tool` is unreachable from a real autonomous run (`Tier3Facade` does not forward it)   [open]  severity: major (function; fail-closed)
Renumbered from QA-2441 when main was merged in (2026-11-27); commits before the merge name it QA-2441.
Found: 2026-11-27 (AT9 fix round, the first time a run was started through the real Start path), base 404a1a1b. The orchestrator's worker runs over `tier3::planner::Tier3Facade<R>` (`run_worker(facade: &Tier3Facade<R>, …)`), whose `ApprenticeTools` impl forwards `send_request` and `run_check` to its inner facade but **not `run_tool`**, so the call lands on the trait default (`tools.rs`, `Err(ToolError::Unavailable(RUN_TOOL_DISABLED))`). Effect: in a real run a worker's `run_tool` is offered to the model (`worker_offer(Tier::Send)` lists it) and always answers "unavailable"; it never reaches `PolicyFacade::run_tool`, never parks an approval, never runs a tool. The AT11 engine tests call `PolicyFacade` / the inner facade directly and so pass. Fail-closed (no tool can run unconfirmed), but the worker's external-tool shell does not exist in practice and the Approvals view never shows a tool run from a live run. Reproduce: a scripted worker reply `run_tool {"action":…,"host":"127.0.0.1","port":445}` through `start_tier3` parks nothing (`apprentice::tier3_app_tests` parks a tool run on the run's policy directly for that reason). Suggested fix: forward `run_tool` in `Tier3Facade` for `Role::Worker` (as `send_request` is), log it as worker activity, and add a run-level test. **Not fixed in the AT9 round on purpose:** forwarding it switches on a target-touching capability that no live run has exercised yet, which wants its own review (AT11 owner).
Also seen in the same round, not fixed (out of the item): `ApprenticeApi::tier3_wake` (AT5 "wake the planner on new in-scope traffic") has no caller; the planner wakes on its sweep and on an injected goal only.

### QA-2511: AT5 orchestrator — a panicked worker leaks its in-flight pool slot   [open]  severity: minor (robustness)
Renumbered from QA-2440 when main was merged in (2026-11-27); commits before the merge name it QA-2440.
Found: 2026-11-23 (AT5 review), build b7294607. In `tier3/orchestrator.rs` the worker-join arm `Some(done) = workers.join_next() => { ... Err(_) => { dirty = true; continue; } }` handles a `JoinError` (worker task panic/abort) by continuing WITHOUT removing the worker from `inflight` — `JoinError` carries no `intent_id` (that lives in the lost `WorkerDone`). Effect: a panicked worker's intent stays in `inflight` and `IntentStatus::Claimed` for the rest of the run (kept heartbeated, never orphan-swept, never reclaim-retried), permanently consuming one of `MAX_WORKERS` pool slots. Not a safety/double-execution break and not a hang (the run still ends on the wall-clock deadline; `pending_intents`' `!inflight.contains_key` guard prevents any double-schedule), and `run_worker` is panic-safe by contract so it should not trigger — but it diverges from the planner-panic arm, which clears its handle. Suggested fix: catch the panic inside the spawned closure (return a `WorkerDone` with the known `intent_id` and a failed `WorkerRun`) so the join arm always learns which intent ended. Owner: Apprentice Tier-3 follow-up line.
Doc nit (same build): the `MAX_STEPS` comment calls it "the total number of caged sends a run makes (each worker is one one-shot intent execution)"; a worker may send across up to `worker_max_rounds` rounds, so the true per-run send ceiling is `max_steps × worker_max_rounds × calls/round` (still finite and bounded, each caged + confirm-gated). Reword the comment.

### QA-1: SIGTERM/SIGINT during first ~2s of startup kills the process and leaves the terminal broken   [fixed 193bae5, re-tested OK]  severity: major
Item: A2   Build: 2dc984d   Env: pty driven by Python (scripts/qa/pty_drive.py; tmux not installed), xterm-256color, 100x30, Linux
Steps: 1. Start `hexe` on a terminal that does not answer the kitty-keyboard query (pty harness, some ssh/multiplexer setups). 2. Within ~2s of launch send SIGTERM (or SIGINT) to the process.
Expected: clean quit, terminal restored.
Actual: process dies by signal (status 15 / 2). No restore sequences are emitted. Alt screen, mouse capture (1000/1002/1003/1006/1015), bracketed paste and focus reporting stay on, and the tty stays raw (icanon/echo off).
Cause: `TerminalGuard::new` enters raw mode and alt screen, then `supports_keyboard_enhancement()` (terminal.rs:98) blocks about 2s waiting for a reply. The tokio SIGTERM/ctrl_c handlers are only installed later in `event_loop` (app.rs:128-132). Measured: SigCgt gains the SIGTERM bit about 2.0s after exec, every run.
Side effects: startup shows a blank alt screen for 2s on such terminals, and the blocking query runs on the async runtime thread.
Suggested fix: install signal handlers before the guard, or make the guard's Drop run on signal. Run the capability query with a short timeout, or defer it.
After 3s of settling, SIGTERM and SIGINT both exit 0 with full restore (verified).

### QA-2: ctrl+c does nothing and there is no non-q quit hint   [wontfix: by design, ctrl+c will be copy, quit is ctrl+q]  severity: minor
Item: A2   Build: 2dc984d   Env: pty, 100x30
Steps: 1. Run hexe. 2. Press ctrl+c (0x03).
Expected: either quit or an explicit mention. The raw-mode key shows as "last event: Key(... Char('c') ...)", and the app keeps running.
Actual: ctrl+c is ignored. This may be intended, since the hint says `q`/`ctrl+q`. Filed for the spec owner to confirm. SIGINT from outside works.

### QA-3: "last event" shows raw Rust Debug output   [deferred to A4: placeholder screen is being replaced]  severity: minor
Item: A2   Build: 2dc984d   Env: pty, 100x30 and 20x8
Steps: 1. Move the mouse or press a key.
Actual: text like `Mouse(MouseEvent { kind: Moved, column: 11, row: 1` is shown. It overflows the 62-col box on one line and is clipped, so the position or modifiers are often cut off. At 20x8 the box clips the name line and the last event is not visible.
Expected: a compact summary, e.g. `mouse move (11,12)`. Cosmetic placeholder.

## A2 test summary (qa-tester)
Passed: centered box with name, version, quit hint, size and focus; q and ctrl+q exit 0 with full mode restore (alt screen off, mouse and paste and focus off, cursor shown, icanon/echo on); mouse click, scroll and move recorded; focus gained and lost recorded; paste recorded as byte count (11 B, 200 kB, and 5 MB sent in 2.4s with no hang); resize to 120x40, 80x24, 20x8, 6x3, 2x2, 1x1 and 300x80 with no panic and clean reflow; 30k rapid mixed key and mouse events with no hang; HEXE_TEST_PANIC=1 restores the terminal (exit 101) and the panic message is visible after leaving the alt screen; non-TTY stdout exits non-zero with a clear stderr message and no stdout bytes; SIGTERM/SIGINT after startup settles exit 0 with full restore.
Not testable: tmux is not installed, so real tmux/mouse-through-multiplexer was not exercised; a pty harness was used.
Blockers: none. QA-1 is major and should be fixed before A2 is ticked.

## A2 re-test at 193bae5 (qa-tester)
QA-1 verified fixed: SIGTERM and SIGINT at 0.05, 0.5, 0.95, 1.0, 1.05 and 2.0 s after launch (6 rounds each) always exit 0, restore the terminal (when the alt screen was entered, 1049l follows) and leave icanon/echo on.
HEXE_TEST_TASK_PANIC=1: exit code 1, all modes restored, panic text and "a background task panicked; hexe shut down" visible, tty sane.
Regression pass OK: q, ctrl+q, HEXE_TEST_PANIC (exit 101, restored), non-TTY, resize (see run below).
Harness note: an earlier apparent "no restore" on early SIGINT was a harness read race (stopping at the first EIO). The harness now reads leftovers after waitpid; 25 further trials showed no problem.
Verdict: no blockers; no new issues.

### QA-4: SGR mouse report with column or row 0 panics the input task (crossterm overflow)   [fixed, verified at 1cbd6a2]  severity: minor
Item: A3   Build: 32cf109   Env: pty, 100x30, Linux, debug build
Steps: 1. Start hexe. 2. Send `\x1b[<0;0;0M` (SGR mouse press at column 0, row 0). Any 0 coordinate does it.
Expected: the malformed report is ignored.
Actual: `thread '<unnamed>' panicked at crossterm-0.29.0/src/event/sys/unix/parse.rs:737:14: attempt to subtract with overflow`, then "Error: a background task panicked; hexe shut down", exit code 1. The terminal IS restored (1049l, mouse/paste/focus off, cursor shown, icanon/echo on). A release build wraps instead of panicking, so this is debug-only. Upstream bug (`u16::from(b.saturating_sub(32)) - 1` in the 1015/X10 path), and it would be reachable only from a broken terminal or a hostile paste of raw escape bytes into a non-bracketed stream. Could be worked around by pre-filtering input or by pinning/patching crossterm.
Harness: `pty_drive.py a3` (probe "col 0"). Columns 9999, 65535, 70000 and negative values are handled (clamped or ignored, no panic).

### QA-5: A stray UTF-8 lead byte (e.g. `\xc3`) swallows the next key, including ctrl+q   [fixed]  severity: minor
Item: A3   Build: 32cf109   Env: pty, 100x30, Linux
Steps: 1. Start hexe. 2. Send `\xc3`, then `\x11` (ctrl+q), once.
Expected: ctrl+q quits (or at worst the bad byte alone is dropped).
Actual: the first ctrl+q is eaten by crossterm's UTF-8 reassembly; the app is still running. A second ctrl+q quits. Observed with `\xc3`, `;;\xc3`, `\xe2\x82` (1 to 2 following keys lost). The app recovers and does not hang. Found by `pty_drive.py fuzz`.
Fix: root cause is crossterm's incremental parser clearing its whole buffer on an invalid UTF-8 byte, so the valid next byte goes with it. On unix the steady-state reader now reads raw tty bytes and decodes them itself (`terminal::decode`, a faithful port of crossterm's parser) instead of calling `crossterm::event::read`; a bad UTF-8 lead drops only that one byte and the rest re-parses, so `\xc3\x11` yields `Ctrl+Q`. Regression: `terminal::decode::tests::a_bad_utf8_lead_byte_drops_only_itself`.

### QA-6: Startup blocks about 2 s when the terminal does not answer the keyboard-enhancement query   [fixed]  severity: minor
Item: A3   Build: 32cf109   Env: pty without a terminal emulator behind it
Steps: 1. Run hexe in a terminal that does not reply to `CSI ? u` / `CSI c` (set `QA_NO_KBD_REPLY=1` in the harness; real examples are some serial consoles and dumb multiplexers).
Expected: the UI appears promptly, falling back to legacy key mode.
Actual: nothing is drawn for about 2.0 s (crossterm's query timeout) and the screen stays blank. It then works normally in legacy mode. The query runs before the first frame, on the startup path. Suggest drawing first, or querying with a shorter timeout.
Fix (A6): the first frame is drawn before any query; a probe thread reads the replies (1 s cap) and hands typed keys/clicks over as they arrive, so the UI is live from the first frame; replies after the cap are filtered out of input (`terminal/probe.rs` `LateReplies`). Regression: `pty_probe` `the_first_frame_and_typed_keys_come_before_the_probe_cap`, `a_reply_after_the_cap_rethemes_and_types_nothing`; fake-terminal unit tests in `terminal/probe.rs`.

### QA-7: Claimed "f5 -> send request" does not hold on the placeholder screen   [fixed, verified at 1cbd6a2]  severity: minor
Item: A3   Build: 32cf109   Env: pty, 100x30
Steps: 1. Press f5 (`\x1b[15~`) or ctrl+space (`\x00`, or kitty `\x1b[32;5u`) on the placeholder (context `global`).
Expected (per the A3 claim): "Send request".
Actual: "unbound key f5" / "unbound key ctrl+space". In `keymap/mod.rs` these two are bound only in the `repeater` context (inheriting from global, not the reverse), and the placeholder is always `global`, so they can't be exercised until a Repeater exists. Same for ctrl+t, ctrl+f, ctrl+d (proxy context) and ctrl+shift+. / alt+, (repeater): `ctrl+shift+.` is shown as "unbound key ctrl+>" (canonical form, per CLAUDE.md). Probably just a claim/spec wording issue; keymap lookup per context is covered by unit tests, but nothing end-to-end can show it yet. Re-check once A4+ gives a non-global context.

### QA-8: Absurd terminal sizes abort or stall hexe; abort leaves the terminal unrestored   [fixed]  severity: minor
Item: A3   Build: 32cf109   Env: pty, Linux
Steps: 1. Resize the pty to 65535x65535 (TIOCSWINSZ) and SIGWINCH. 2. Or 10000x10000.
Expected: the app clamps its buffers or at least restores the terminal.
Actual: at 65535x65535 the process dies with SIGABRT (wait status 6, presumably allocation failure for the ratatui buffer; no panic hook can catch an abort) with no restore sequences emitted and icanon/echo left off. At 10000x10000 it is alive but did not handle ctrl+q within 2.5 s (render of 100M cells). 500x500, 2000x2000 and 65535x200 are fine. Not a realistic terminal size; filed for completeness.
Fix: the abort is unrecoverable (a panic hook cannot catch SIGABRT), so it is prevented. `terminal::clamp::ClampedBackend` caps the size ratatui ever sees — and so ever allocates — at 1024 per side, and the `Resize` action clamps its stored geometry the same way, so an absurd report can no longer size a buffer or layout. On a sane terminal the cap never bites; on an absurd one the UI renders into the top-left and the app stays alive and fully restorable. Regression: `terminal::clamp::tests::absurd_sizes_are_clamped_sane_sizes_are_not`.

## A3 test summary (qa-tester)
Method: pty harness (`scripts/qa/pty_drive.py`, new scenarios `a3`, `clicks`, `quitbtn`, `rapidquit`, `tiny`, `fuzz`, plus a small screen emulator and an auto-reply to the kitty/DA1 startup query). tmux not installed.
Passed:
- ctrl+q (legacy `\x11` and kitty CSI-u) quits with exit 0 and a full terminal restore (alt screen, mouse, paste, focus, kitty flags popped, cursor, icanon/echo). Bare `q` shows "unbound key q" and the app keeps running. 500 rapid ctrl+q plus 50 mouse presses: exit 0, restored.
- `?`, `f1` (SS3 and CSI 11~) show "Keybinding help"; `alt+.` (ESC-prefixed and kitty) "Next tab"; `ctrl+p` (legacy and kitty) "Command palette"; `ctrl+shift+p` kitty "Command palette"; `alt+i` (both) "Send to Intruder"; kitty `ctrl+i` "Send to Intruder" while legacy Tab is "Focus next pane"; `ctrl+r` "Send to Repeater". Ctrl+space is decoded as such from both `\x00` and kitty. f5 and others: see QA-7.
- Paste: "paste (N bytes)" for 5, 0 (empty) and 8 (multibyte UTF-8) bytes.
- Mouse: click shows 0-based `click (x,y)`; right-click "right-click"; wheel up/down/left/right; drag shows `drag end (4,4) → (8,6)` (final state; intermediate `drag` frames are overwritten before capture); middle button is ignored. Double/triple click on the same cell at 0 to 0.36 s gaps; the cycle then restarts at click. Threshold in the pty is about 0.38 to 0.395 s, consistent with the 400 ms inclusive unit test plus pty latency (not exact 400 ms testable through a pty). Presses one cell apart (x or y) give a plain click, not a double. A drag resets the multi-click sequence.
- Quit button: click quits (exit 0, restored). After resizing 100x30 -> 140x40 -> 50x12 the button moves; clicking the old locations only records a click and does NOT quit. Clicking one cell below does not quit. Press on the button and release elsewhere: see run (no spurious quit observed before the final click).
- Malformed input: partial `ESC [`, garbage CSI with 35 parameters, lone ESC ("Cancel / close"), unknown/huge/surrogate CSI-u codepoints (ignored, no crash), CSI-u with modifier 0 / 65535 / release event, SGR mouse with column 9999, 65535, 70000, negative, a huge button number and a truncated report: no crash. Terminal sizes 6x3, 1x1, 2x40, 40x2, 0x0, 500x500, 2000x2000: fine.
- Panic and kill paths: the column-0 panic (QA-4) still restores the terminal.
Issues filed: QA-4, QA-5, QA-6, QA-7, QA-8 (all minor).
Blockers: none. Not exercised: real tmux or terminal emulator rendering, release build behaviour of QA-4.

## A3 re-test at 1cbd6a2 (qa-tester)
QA-4 verified fixed: column/row 0 SGR reports no longer kill the app. Minor leftover (cosmetic, not filed as a blocker): row 0 is wrapped rather than ignored, so `\x1b[<0;5;0M` shows `click (4,65535)`.
QA-7 verified fixed via debug `f2` chain cycling ([global] -> [global > repeater > editor] -> [global > proxy > list] -> [... > text_input]):
- Editor/Repeater: ctrl+space and f5 "Send request"; `?` "unbound key ?"; alt+. / alt+, "Next/Previous Repeater tab"; alt+right / alt+left "Next/Previous request in history".
- List/Proxy: ctrl+t "Toggle intercept", ctrl+f "Forward intercepted message", ctrl+d "Drop intercepted message", j/k "Move down/up"; `?` still opens shortcuts.
- TextInput/List/Proxy: j, k and `?` are unbound (typed); ctrl+t/f/d still work; esc "Cancel / close".
- global: ctrl+space, f5, ctrl+t, j are unbound; alt+m "Open context menu" in all chains.
- ctrl+q quits (exit 0, terminal fully restored) from every chain.
Regression: the `a3` malformed-input/mouse probe set runs to the end with no exit or panic, ctrl+q finally exits 0 with a restored tty; fuzz seed 4 (25 runs) clean; clicks/quit-button unchanged.
Still open: QA-5, QA-6, QA-8 (unchanged, all minor). No blockers.

### QA-9: Duplicate boolean flags (`--debug --debug`) are accepted   [fixed]  severity: minor
Item: A7   Build: 818a6dd   Env: Linux, no TTY
Steps: 1. `hexe --debug --debug </dev/null`.
Expected: exit 2 with usage (duplicate flags).
Actual: argument parsing succeeds (proceeds to "needs an interactive terminal", exit 1). Duplicate `--log-dir` is correctly rejected with exit 2.
Fix [QA-cli]: `cli::set_flag` rejects a repeated `--debug`/`--list-projects`/`--temp` with `ArgError::Duplicate`, matching the value flags (exit 2, usage). Test `cli::tests::duplicate_boolean_flags_are_rejected`.

### QA-10: `--debug` produces no extra log lines   [fixed]  severity: minor
Item: A7   Build: 818a6dd   Env: pty 100x30, Linux
Steps: 1. Run with `--log-dir D --debug`, press ctrl+q. 2. Compare with the run without `--debug`.
Expected: debug lines appear.
Actual: the only difference is `debug=true` in the startup line; no DEBUG-level lines (even with `?`, mouse click). `HEXE_LOG=trace` gives 8 lines total. May just be lack of instrumentation so far.
Fix [QA-cli]: it was lack of instrumentation (the directive `hexe=debug` is correct for the `hexe` binary crate). Added startup `tracing::debug!` lines (`main.rs`, `app.rs` first frame) so `--debug` visibly adds lines; test `logging::tests::debug_flag_enables_debug_lines` proves the filter built with `debug=true` lets a `hexe`-target debug line through and `false` does not.

### QA-11: No crash report when the log dir is unusable; task-panic final stderr line differs   [fixed]  severity: minor
Item: A7   Build: 818a6dd   Env: pty, Linux
Steps: 1. `HEXE_TEST_PANIC=1 hexe --log-dir <read-only dir | regular file | path too long>`. 2. `HEXE_TEST_TASK_PANIC=1 hexe --log-dir D`.
Expected: crash report still written somewhere (e.g. platform state dir or temp) and the last stderr line is `hexe: crash report written to <path>`.
Actual: 1. Terminal is restored and the panic message is shown, but no report and no "crash report" line (the startup warning says logging continues without a file). 2. Report is written, but the last stderr line is `Error: a background task panicked; hexe shut down (see message above)` (exit 1) after the crash-report line.
Fix [QA-cli]: (1) `logging::record_panic` falls back to `<temp>/hexe-crashes` when the resolved crash dir fails, so a report lands somewhere and its "crash report written to …" line prints (test `logging::tests::crash_report_falls_back_when_the_primary_dir_is_unusable`). (2) The background-panic path no longer prints the generic "a background task panicked" line to stderr (`main.rs`), so the task-panic path ends with the same crash-report line as the main-thread one (test `pty_lifecycle::background_task_panic_restores_then_exits_non_zero`).

## A7 test summary (qa-tester)
Harness: `scripts/qa/a7.py` (pty-based; tmux not installed).
Passed:
- `--help/-h/--version/-V` exit 0 without TTY; `--bogus`, stray arg, missing `--log-dir` value, duplicate `--log-dir` exit 2 with usage.
- Log in `D/hexe.YYYY-MM-DD.log`; startup lines have version, os/arch, TERM/COLORTERM/TERM_PROGRAM, kitty result; invalid `HEXE_LOG` falls back with a WARN; ctrl+q logs "hexe exiting", exit 0, no log text on the terminal (also with `--debug` + `HEXE_LOG=trace`, keys and mouse).
- Main-thread panic: terminal restored (alt screen, mouse, cursor), message visible, last stderr line is the crash-report line, report has message/location/thread/backtrace/version/OS/log path/last 50 log lines; panic also logged ERROR. Two quick panics give distinct files (`-1` suffix). Task panic: restored, report written, exit 1.
- No `--log-dir`: logs go to `$HOME/.local/state/hexe/logs` (HOME overridden).
- Read-only dir, file as dir, file/sub, over-long path/name: one warning before the alt screen, app runs, panic restores terminal. Non-existent nested path is created. SIGTERM: exit 0, "hexe exiting" logged. SIGKILL cannot restore (expected).
Not tested: disk-full (no practical way without privileges).
Issues: QA-9, QA-10, QA-11 (all minor). Blockers: none.

### QA-12: Wheel/mouse bursts are processed one redraw at a time; UI lags for seconds after a storm   [fixed]  severity: minor
Fix: the event loop already coalesces a wheel burst into one batch + one draw (`process_event`/`Batch`, `wheel_only_dirty`); added a regression test for the case the burst begins while the frame is already dirty (a toast up) — it still refreshes once, not per wheel. Test: `app::tests::a_wheel_burst_from_a_dirty_frame_refreshes_once` (with `a_3000_event_wheel_burst_ends_in_a_handful_of_redraws`).
Item: A4   Build: 67f74fd (debug build)   Env: pty 120x40, Linux, loaded machine
Steps: 1. In Proxy, send 3000 SGR wheel events (1500 up/down pairs) as fast as the pty accepts them. 2. Immediately send alt+3.
Expected: the burst is coalesced (scroll deltas summed, one draw) and alt+3 takes effect within a frame or two.
Actual: the app burns CPU for about 6-7 s (about 2 ms per event, ~270 CPU ticks in the first 2.8 s) and the alt+3 only lands after that backlog (measured 7.4 s). It never hangs or crashes and recovers fully. A real trackpad flick is far smaller, so minor; possibly just debug-build speed, but the empty panes have nothing to redraw, so coalescing wheel events in `process_event` would remove the cost.

### QA-13: Tab bar already scrolls at 120 columns; status-bar hints name keys that do nothing in some tools   [fixed]  severity: minor
Item: A4   Build: 67f74fd   Env: pty 120x40
Steps: 1. Start hexe at 120x40 (also 100). 2. Look at the tab bar, then switch to Dashboard (alt+1) and read the status bar.
Expected: claim says the bar scrolls below about 90 columns, so all 13 tabs at 120; hints only for things the tool can do.
Actual: 1. At 120 columns Extensions and Settings are hidden behind the `›` marker (all 13 fit only around 140-200 columns). 2. The Dashboard (and other filter-less tools) status bar offers `/ filter`. Cosmetic; `/` is not a feature there yet.

## A4 test summary (qa-tester, build 67f74fd, after the input wake-up fix ba6d946)
Harness: `scripts/qa/a4.py` (sections keys, mouse, palette, dialog, toasts, size, cfg, stress, idle) on top of `scripts/qa/pty_drive.py` (now takes `--log-dir/--config-dir` temp dirs, `Sess.quit()` = ctrl+q twice, non-blocking `storm()`); run with `HEXE_BIN=... python3 -u scripts/qa/a4.py [section]`. tmux is not installed.
Note: my first runs on the pre-fix binary showed the input freeze after the first key (second ctrl+t redrew only after the toast timer, 6 s without any response). I discarded those results, rebuilt at 67f74fd and re-ran everything; no freeze since. Not filed (already fixed).
Passed (keyboard and mouse):
- 13 tabs (all visible at 200 cols), starts on Proxy; each tool has two panes with empty-state text; Tab/Shift+Tab cycle panes in all 13 tools (also CSI-u shift+tab); per-tool focus restored on return; status bar shows tool, chain (`proxy > list`), listener, intercept state, hints.
- alt+1..9 (legacy and kitty), alt+shift+r (legacy and kitty), alt+./alt+, (next/prev tool; Repeater tab switch inside Repeater), ctrl+PgDn/PgUp with wrap; active tab scrolled into view at 80 cols; clicking a tab switches (also double-click); `‹`/`›` clickable (run previous/next tool, per docs/ux/shell.md); narrow widths 100/90/89/80/70/60 fine.
- ctrl+t toggles intercept on/off; j/k keep working.
- Palette: ctrl+p and kitty ctrl+shift+p open it, Esc closes, fuzzy filter, Enter runs, hover selects (row 9/12/16/20 verified by Enter), wheel moves selection by 3, click runs a row, Tab/Shift+Tab trapped, click outside closes without reaching the pane or tab bar underneath; unicode/emoji, 20k typed chars and a 100 KB paste stay alive; resize while open is fine.
- Quit dialog: ctrl+q opens it; Esc/n cancel; Enter/y/second ctrl+q quit with exit 0; Tab/Shift+Tab/Left/Right switch buttons; other keys swallowed; mouse fires on release inside the button, press then drag off then release does nothing, Cancel/Quit clicks work, backdrop clicks do not reach panes; resize and wheel with the dialog open are fine.
- Panes: wheel over a pane does not move focus, left click focuses, right click focuses and shows the context-menu toast. Toasts: ctrl+c "Nothing selected · Ctrl+Q quits" (does not quit), ctrl+r, alt+m, ? toasts; expire after a few seconds.
- Sizes: 59x15, 60x15 and 59x16 show "Terminal too small"; 60x16, 61x17, 80x24, 200x60 normal; 1x1, 6x3, 40x2, 2x40 survive (notice wraps mid-word at tiny widths); quit still works when too small.
- Config: keymap.toml edit rebinds (quit to ctrl+x worked, old ctrl+q dead, "Config reloaded" toast), broken TOML gives "Config not reloaded: file:line" and keeps old bindings, unknown id gives a warning toast, unbinding quit leaves it reachable from the palette, deleting the file restores defaults; broken config.toml at startup exits 1 with `config.toml:2:7`, nothing on the terminal before it.
- Abuse: 150 rapid tab switches with random resizes, mouse clicks and palette open/close; 500x "settings" typed fast; all alive and responsive. SIGTERM/SIGINT (also with the dialog open) exit 0 with all modes restored (read to EOF).
- Idle CPU: 0 utime ticks in 5 s, 0 voluntary context switches in 5 s idle, 2 in 8 s around a toast.
Re-checks: QA-5 unchanged (stray `\xc3` still eats the next key; ctrl+q now needs three presses: eaten, dialog, confirm); QA-6 unchanged (first frame after 2.1 s without a terminal reply); QA-8 unchanged (65535x65535 aborts with status 6, tty left raw; 10000x10000 stalls). All still minor.
Issues filed: QA-12, QA-13 (minor). Blockers: none.

### QA-14: Toast replaces the whole status-bar info section (listener, intercept hint, history count)   [fixed]  severity: minor
Item: B7/W1   Build: c62f528   Env: pty 140x30, Linux
Steps: 1. Proxy with some rows. 2. Delete a row (palette, Enter) or run Copy URL. 3. Read the status bar for the toast's lifetime (several seconds).
Expected: the "N in history" / listener / intercept-pending info stays visible, or the toast is shown elsewhere.
Actual: the bar becomes `Proxy | Intercept off ... Deleted 1 history item`; the count and listener vanish until the toast expires. A `N pending` indicator during a toast would be hidden too, which matters while intercept is on.

### QA-15: Response pane title formats large sizes as "5120K B"   [fixed]  severity: minor
Item: B7   Build: c62f528   Env: pty 140x40
Steps: 1. curl a 5 MB response through the proxy. 2. Select its row.
Expected: "5 MiB" or "5120 KiB".
Actual: title reads `Response . 200 . 5120K B . 89ms . truncated view: first 256 KiB` (unit is doubled and inconsistent with "KiB" in the same title). The truncation note itself is correct and the UI stays responsive.

### QA-16: Row context actions are palette-only; right-click on a row shows only a "No context" toast   [fixed]  severity: minor
Item: B7   Build: c62f528   Env: pty 140x30
Steps: 1. Right-click a history row. 2. Look for Copy URL / Copy as curl / Delete / Highlight / Comment.
Expected: a context menu (or at least documented palette-only access).
Actual: toast "No context". All row actions work via the palette (Copy URL, Copy as curl, comment, highlight, delete all verified, with the internal-clipboard toast). Ctrl+R shows the toast "Send to Repeater: not available yet" (Repeater tool is D1, not built), so Send to Repeater cannot be verified end to end.
Fix [QA-cli]: resolved by the later proxy row-menu work (QA-90/QA-33): `point_at` selects the row under the right-click and `history_menu` opens `row_menu` with the named actions. Added the end-to-end regression test `proxy::tests::qa16_right_click_unselected_row_menu_has_the_row_actions` (right-click an unselected row → its menu has Copy URL / Copy as curl / Comment / Delete / Highlight).

## B7 / W1 test summary (qa-tester, build c62f528)
Harness: `scripts/qa/b7.py` (sections live https select sort filter follow actions persist intercept abuse resize idle), `b7lib.py` (Env: temp config/data/log dirs, free-port proxy config, local origins), `b7_origin.py` (plain and TLS origin with /big /bin /evil /404 /500 /302). Run: `HEXE_BIN=target/debug/hexe python3 -u scripts/qa/b7.py [section...]`. Needs /tmp/b7/c.pem and k.pem (self-signed, `openssl req -x509 ... -subj /CN=localhost`) for the https section. Note: harness sets `upstream_tls_verify = false` for the self-signed origin.
Passed (keyboard and mouse): live rows with host/method/URL/status/length/MIME/title, status-bar and title counts; HTTPS through the MITM CA (row shows the TLS mark); j/k/arrows/PgUp/PgDn/Home/End, click, double-click (focuses Request), wheel over panes and table leaves selection alone; header-click sort and reverse, palette sort; `/` filter (debounce, Enter, Esc, Ctrl+U, "N of M" title, 30 hostile queries incl. quotes, `*`, NEAR, `%`, `_`, 5000 chars, no crash; matching is literal substring); chips by mouse (4xx, 5xx union, mime cycle, clear); follow mode, "N new" badge click jump, delete confirm / Esc cancel / follow continues after delete; comment, highlight, Copy URL, Copy as curl toasts; persistence across restart (rows, comment, id continuity); intercept (Ctrl+T, `1 pending`, Ctrl+F completes curl, Ctrl+D gives curl rc 52, oldest-first forward, toggling off releases, quit with pending exits 0 and restores the terminal); 2000 requests from 16 threads (count exactly right, UI responsive, max latency 0.12 s, idle CPU 0 ticks/5 s afterwards); 5 MB body (truncated-view note, nav responsive); binary body; hostile content (ESC/BEL/OSC 52/U+202E in title, headers, URL: shown escaped, no terminal-affecting bytes emitted); resize 60x16, 80x24, 200x60, 300x60, 59x15 and 20x8 (too-small notice), no overflow; idle CPU near zero with 300 and 2000+ rows. NUL in a request head is refused with a 400 (fine).
Not verifiable by the grid emulator: highlight colours. Length column is the whole response size (headers included), which is consistent but worth knowing.
Issues filed: QA-14, QA-15, QA-16 (all minor). Blockers: none.

### QA-17: Repeater tab new/close/rename/edit-target have no default key and no mouse path (only palette); documented chords are unbound   [fixed]  severity: major
Item: D-UI (Repeater tabs)   Build: 5521044   Env: pty 140x40, Linux (legacy keys; kitty reply flags 0)
Steps: 1. Alt+Shift+R, paste a request (opens tab 1). 2. Press Ctrl+N, Ctrl+W, Alt+W, F2, Ctrl+L, Alt+Shift+T (all listed in docs/ux/interaction.md section 3). 3. Middle-click, right-click and double-click a tab label.
Expected: new tab / close / rename / edit target / reopen closed tab as documented; some mouse route to close and rename (tab strip).
Actual: none of the six chords does anything (no toast either); middle/right/double click on a tab do nothing. Only `+` creates a tab and the target bar edits by click. Rename and Close work only through the palette ("Rename Repeater tab", "Close Repeater tab"); both then behave correctly (rename dialog, close-with-unsent-edits confirm, Esc keeps the tab). No "Reopen closed tab" action found.

### QA-18: Toast after Ctrl+R advertises `Ctrl+Shift+R`, which is Ctrl+R (send again) on legacy terminals   [fixed]  severity: minor
Item: D-UI / E4   Build: 5521044   Env: pty 140x40, no kitty keyboard reply
Steps: 1. Select a history row, press Ctrl+R. 2. Read the toast.
Expected (docs/ux/interaction.md): `Sent to Repeater #n · Alt+Shift+R shows it` (the legacy-safe alternate).
Actual: `Sent to Repeater #1 · Ctrl+Shift+R to go there`. Without the kitty protocol Ctrl+Shift+R is byte 0x12, i.e. Ctrl+R again, which opens another tab instead of switching. Alt+Shift+R itself works.

### QA-19: Failed Repeater send shows no reason in the Response pane; toast is truncated   [fixed]  severity: minor
Item: D4   Build: 5521044   Env: pty 140x40
Steps: 1. Paste a raw request whose Host is `127.0.0.1:<port>` of a plain-HTTP origin (target is guessed `https://`, with a transient "scheme guessed as https" toast). 2. F5.
Expected: error text in the Response pane (or a full message somewhere that persists).
Actual: Response title `✗ Failed . 3 ms`, empty body; the only reason is the status toast `Send failed . TLS handshake with 127.0.0.1 fail…` (cut off, expires). Related: the https guess for any non-443/8443 port with no scheme makes the first send of a pasted local request always fail; the user must edit the target.

### QA-20: Single-line inputs (rename dialog, target bar) lack Ctrl+U / Ctrl+A / word editing   [fixed]  severity: minor
Item: D-UI   Build: 5521044   Env: pty 140x40
Steps: 1. Palette, "Rename Repeater tab". 2. Press Ctrl+U or Ctrl+A, type a name.
Expected: line cleared / caret to start, as in the filter box.
Actual: ignored; new text is inserted into the old name (`GET /echoMy tab`). Only Backspace/Delete/Left/Right/Home/End/typing work, so replacing a long target means holding Backspace.

### QA-21: Ctrl+F / Ctrl+D outside Proxy do nothing visible while items are pending   [fixed]  severity: minor
Item: B3-UI   Build: 5521044   Env: pty 140x40
Steps: 1. Intercept on, park a curl, switch to Repeater (toast appears). 2. Press Ctrl+F or Ctrl+D (after the toast expired or not).
Expected (docs/ux/interaction.md): toast saying where to go (they must not forward/drop blindly).
Actual: nothing is forwarded or dropped (correct and safe), but no hint appears; status bar unchanged.

### QA-22: Repeater tab labels are identical for requests differing only in query   [fixed]  severity: minor
Item: D-UI   Build: 5521044   Env: pty 140x40
Steps: 1. Open 18 tabs for `/echo?i=0` ... `/echo?i=17`. 2. Read the tab strip.
Expected: distinguishable labels (or the query/host in the label).
Actual: every tab reads `N GET /echo`; the user must rename tabs by palette (see QA-17). Overflow itself works: `‹` and `›` markers appear, the active tab stays in view, `‹`/`›` click selects the previous/next tab.

## Intercept (B3 UI) + Repeater (D1-D5, E4) test summary (qa-tester, build 5521044, docs-only delta over 5c7e4f9)
Harness: `scripts/qa/b3d.py` (sections icp icp2 icp3 icp4 icp5 icp6 icpbig repeater repeater2 slow tabs big ext; run `HEXE_BIN=target/debug/hexe python3 -I scripts/qa/b3d.py <section>`), `b3d_editor.sh` (fake external editor), `b7_origin.py` extended with /echo /slow (5 s) /huge (10 MB) /resp /ka and `ORIGIN_LOG=file` request logging.
Passed (keyboard and mouse unless noted):
- Intercept: Ctrl+T on, 4 parked curls, sub-tab "Intercept N"; header edit then Ctrl+F and `[ Forward ]` button, origin received the edit; Ctrl+D and `[ Drop ]` (curl rc 52, origin never saw them); out-of-order forward by clicking a pending row; edits survive switching selection; Forward all via palette and button (all complete, intercept turns off, edits applied); `[ Intercept is on ]` and `[ Responses ]` buttons; response interception via palette, edited same-length body reached curl; framing warning (request and response, `Content-Length 13 != body 16 . connection will close`) and the mismatched connection is not reused (second request on a new connection, intact); toast `Request intercepted . Alt+Shift+I to view` with no auto-switch, Alt+Shift+I/H work; quit with pending shows "1 intercepted message will be dropped", exits 0; 5 MB parked body shows "too large to edit", forwarded intact; binary, UTF-16 and invalid-UTF-8 bodies forwarded byte-exact; 50 parked items (nav, resizes 60x16/200x60/15x59 including with quit dialog and palette open), forward-all of 50; `curl -m 1` clients that time out vanish from the queue with "Edits discarded . the client disconnected"; Forward/Drop spam on empty queue is harmless.
- Repeater: Ctrl+R from a history row opens a tab without sending (origin count unchanged); Alt+Shift+R goes there; F5 and Ctrl+Space (legacy and kitty encodings) send; request title `1/1`, `2/2`; Alt+Left/Right history and clamping; editing an old entry gives "forked from #1"; unsent-edit dot; `+` click; target bar click, edit, Enter, and error toasts for 11 hostile targets (no crash); rename and hostile names (ESC/OSC52/RLO/3000 chars/NUL/CJK: no raw escapes emitted); close with unsent edits asks, Esc keeps, Enter closes; curl paste into empty state opens a tab with target/body/headers, raw paste fills an empty editor; Esc, spinner click and palette cancel an in-flight `/slow` send; 20x F5 while sending gives "Already sending"; closing a tab while sending and late response are safe; 18 tabs overflow with `‹ ›`, resize reflow; 5 MB pasted curl command (2.6 s, UI responsive, sends), 10 MB response (shown, scroll responsive), 100x F5 spam, rename/close dialogs resized to 16x60, 60x200, 10x40; token-aware double-click in the Repeater editor (path segment, param name/value, cookie name/value, header name/value) and triple-click line.
Not testable: Ctrl+E external editor round trip, missing editor and non-zero exit (action toasts "not available yet": C4 not built; harness section `ext` skips and will exercise it once wired). Highlight colours are not visible to the grid emulator.
Issues filed: QA-17 (major), QA-18 to QA-22 (minor). Blockers: none.

### QA-23: Background-task panic: the process can exit before the panic message (and its log line / crash report) is written   [fixed]  severity: minor
Item: A2/A7   Build: 75cd104   Env: Rust pty harness (crates/hexe-tui/tests/support/pty.rs), TERM=dumb, 100x30, Linux, 4 concurrent runs
Steps: 1. Run `HEXE_TEST_TASK_PANIC=1 hexe` (a spawned tokio task panics after the first frame). 2. Repeat under load (`pty_lifecycle` test binary, 4 copies at once, 5 rounds).
Expected: terminal restored, then the panic message, then `Error: a background task panicked; hexe shut down (see message above)`; the log has the panic and `hexe exiting`.
Actual: in 2 of 20 runs the terminal is restored and the `Error: … (see message above)` line printed, but there is no panic message above it; the log ends at `engine stopped` with no panic line and no `hexe exiting` line.
Cause: the panic hook raises `PANICKED` and wakes the loop *before* it logs, writes the crash report and prints the message (terminal.rs `on_panic` then `record_panic`, `previous(info)`); the main thread sees the flag, shuts down and exits the process while the worker thread is still inside the hook.
Suggested fix: the hook sets a second "hook finished" flag/notify at its end; on the `background_panic()` path the main thread waits for it (bounded, e.g. 2 s) before returning. Regression test: `background_task_panic_message_is_never_lost` in crates/hexe-tui/tests/pty_lifecycle.rs (ignored until fixed).
Fix [QA-cli]: implemented as suggested — the hook calls `terminal::mark_hook_finished` at its end; the background-panic path awaits `terminal::panic_hook_finished` (2 s cap) before returning (`app::background_panic_flushed`). `background_task_panic_message_is_never_lost` is un-ignored and green; the flush-ordering logic is also covered in isolation by the terminal `restore_is_idempotent_and_panic_free` test (no test-process abort).

### QA-24: Filter field status bar shows only "Esc cancel"; "Enter apply" is missing   [fixed]  severity: minor
Item: B7   Build: e919174   Env: pty 140x40, Linux
Steps: 1. Proxy > HTTP history, press `/`. 2. Read the status bar hints.
Expected (docs/ux/proxy-history.md section 8): `Enter apply · Esc cancel`.
Actual: `Esc cancel · ^Q quit · ^Sh-P palette`. Enter does apply (keeps the filter), so only the hint is incomplete. The comment field and delete dialog hints were not affected.

## Re-test summary (qa-tester, build e919174): B7 history, intercept pane, Repeater, C4 external editor
Harness: `scripts/qa/b7new.py` (sel keys filt chips sizes load), `scripts/qa/b3d.py` new sections `icpnew` and `repnew` plus fixed `icp6`/`ext`/`repeater`; `b7_origin.py` gained /x.js and /x.css. `b7.py` sections sort/filter/follow/actions still encode the pre-rework behaviour (auto-select on new rows, Esc keeps filter, Enter confirms delete) and report stale FAILs; `b7new.py` supersedes them.
Fixed and re-verified: QA-14 (status bar keeps the count and `N pending` during toasts), QA-15 (`5 MiB`), QA-17 (Ctrl+N, Ctrl+W, Alt+W, Alt+Shift+T, F2, Ctrl+L, double-click rename, middle-click close), QA-18 (legacy terminal toast says Alt+Shift+R; a kitty-capable terminal says Ctrl+Shift+R, which is correct there), QA-19 (Response pane shows "Request failed / could not connect ... Connection refused"), QA-20 (Ctrl+A selects all and typing replaces it, Ctrl+U/K/W work in target bar and rename dialog), QA-21, QA-22.
Still open: QA-16 (right-click row now toasts "No menu yet · Ctrl+Shift+P lists actions" and does not select the row; palette access works), QA-24 (new, minor), QA-23 (not in scope here).
Passed, B7: first Up/k selects last row, first Down/j the first; new traffic never moves the selection (End then 4 new, click row 2 then 30 new); "N new" badge appears and its click selects the newest; g/G; h/H, c (Enter saves, Esc discards), s/S, Del (Esc and Enter cancel, Del+Del or y delete, mouse Delete and Cancel buttons), x; filter placeholder, live filter, Esc restores the opening text, Enter and blur (click on a row) keep it, Ctrl+U; chips hide:static and clear (appears only while a filter is active) and 4xx by mouse; UTC header; editor Ln/Col status in the pane borders; MiB title. Load: ~155 req/s for 30 s (4638 requests, limited by the Python origin, not hexe) sorted by Status: palette opens within 0.14 s worst case, selection stays on the same row, 0 CPU ticks per 5 s after traffic stops.
Passed, intercept: Ctrl+T from three other tools; coalesced "N requests intercepted" toast while in Repeater; Ctrl+F/Ctrl+D in Repeater and in HTTP history give "Forward is in Proxy · Alt+Shift+I goes there" / "Drop is in Proxy ..." and do nothing (curls stay parked); clicking `3 pending` in the status bar opens the Intercept view; Ctrl+F acts there; a button release after a state change (press Forward, Ctrl+F while held, release) is ignored; Forward all keeps intercept on and toasts "Forwarded N messages"; line numbers on; `•` edited marker in the list and "edited" in the title; border caveat "! Content-Length 5 ≠ body 12 · connection will close"; absolute-form GET inside a CONNECT tunnel shows "to https://localhost:<port>" in the info line.
Passed, Repeater: Ctrl+W/Alt+W with unsent edits ask with Cancel as default (Enter keeps; Ctrl+W again or Y/y closes); Alt+Shift+T reopens, stack of exactly 10 (11th: "No closed Repeater tab to reopen"); "draft (from k/n)" title; raw paste with Host :8080 guesses http, :9443 guesses https; failed sends show the reason; Esc on a slow send shows the "Cancelling…" frame, then "Cancelled".
Passed, C4: Ctrl+E round trip applied the edit and sent it; non-zero exit ("exited with 3 · changes discarded"), missing editor ("ed: not found · kept the built-in editor") and kill -9 of the editor ("killed by signal 9") all leave the app usable; alt screen and mouse modes are restored at exit and the tty is cooked.
Blockers: none.

### QA-25: Collaborator privacy dialog turns on by default: Enter, `y`, `Y` register; no 1 s input grace   [fixed]  severity: blocker
Item: K5/K7 (spec docs/ux/collaborator.md 12.2 "Answer safety R1")   Build: bf74892   Env: pty 140x40, Linux, mock server (scripts/qa/k5.py consent)
Steps: 1. Fresh `--data-dir`, `[collaborator] backend="interactsh"`, start hexe; the dialog `Turn on Collaborator?` opens over the Proxy tab. 2. Press Enter (or `y`, or `Y`) at once or after a few seconds. 3. Repeat, sending Enter within 100 ms of the dialog being drawn.
Expected: default button is `Keep it off` (Enter keeps it off); no letter accelerators (`y`/`n`); keys and clicks in the first 1 s after the dialog is drawn are discarded; key line `Tab, Enter turns it on · Esc keeps it off`.
Actual: the default is `[ Turn on ]` and the key line reads `Enter turns it on · Esc keeps it off`. Enter, `y` and `Y` each close the dialog and register with the server (mock registrations = 1; the operator learns the user's IP). An Enter sent right after the dialog appears also registers. `n`, Esc, Tab+Enter and the `[ Keep it off ]` click keep it off; stray `q`/space leave the dialog open. A stray Enter while typing in an editor therefore shares data with a third party.

### QA-26: Privacy dialog body is cut with an ellipsis   [fixed]  severity: minor
Item: K5/K7 (spec 12.2: "No line is ever cut with `…`")   Build: bf74892   Env: pty 140x40
Steps: 1. Start with a fresh project and an own-server `server_url` (`http://localhost:<port>`). 2. Read the dialog.
Expected: body word-wrapped, no `…`; the dialog grows a row instead.
Actual: the line `The server's operator sees every hit on your payloads: …` ends in `…`, so the sentence is cut (the rest of the sentence is lost).

### QA-27: "Start new client" (header button and palette) has no confirmation dialog   [fixed]  severity: major
Item: K5/K7 (spec 6.6, 10: "destructive dialog", default Cancel)   Build: bf74892   Env: pty 140x40, Linux
Steps: 1. Accept consent, quit. 2. Corrupt `<data>/projects/default/oast/client.json` (`{ not json`). 3. Start hexe, Alt+Shift+C: header shows `localhost:<port> ✗ stopped [ Start new client ]`. 4. Click `[ Start new client ]` (or run the palette action).
Expected: a confirmation dialog explaining that old payloads stop reporting, defaulting to Cancel; Enter cancels.
Actual: no dialog. The file is set aside as `client-<unix time>.json.bak` and a new client is registered immediately (mock registrations 1 -> 2), in one click. The old registration is never deregistered on the server (mock `clients` = 2). The stopped state itself (header text, button, no silent re-register at startup, 60x16/80x24/200x60 resizes) behaves as specified.

### QA-28: Alt+C hint shows "(unbound)" and Alt+C does not copy in Repeater/Intruder/Decoder without an editor focused   [fixed]  severity: minor
Item: K5/K6 (spec 7, 8)   Build: bf74892   Env: pty 140x40
Steps: 1. Collaborator on. 2. Click the Repeater (or Intruder, Decoder) tab label so no editor has focus, press Alt+C. 3. Go to Collaborator, click into the lower Interaction pane, look at the payload bar of an empty list.
Expected: Alt+C copies a payload from every tool (spec: "global copy"), or the toast names the working binding.
Actual: toast `Focus an editor to insert · (unbound) copies` and nothing is copied. In Logger/Tools/Settings Alt+C copies. With the focus in the Interaction (detail) pane the payload bar reads `none yet · (unbound) copies a new one`, although Alt+C is bound. The binding lookup for the hint uses the pane context instead of global.

### QA-29: Identical interactions are collapsed into one (hit count under-reports)   [fixed]  severity: minor
Item: K5   Build: bf74892   Env: mock server
Steps: 1. Queue three DNS hits on the mock with identical payload, remote address, timestamp and raw query. 2. Wait for a poll.
Expected: three rows (each delivery is an event), or a documented dedupe rule.
Actual: one row; a fourth identical hit later is also dropped. Real servers stamp interactions with sub-second times so collisions are unlikely, but two lookups from the same resolver within the timestamp resolution are silently merged. Distinct hits (different remote, type or time) are all kept.

### QA-30: Insecure-config markers disappear at 80 columns and below   [fixed]  severity: minor
Item: K7 (spec 12.1, 3.1)   Build: bf74892   Env: pty 80x24 and 60x16
Steps: 1. `server_url = "http://oast.invalid:9"`, `accept_invalid_certs = true`. 2. Open the tab and resize to 200x60, then 80x24, then 60x16.
Expected: the warning stays visible while the state word is, since it is the only reminder after the startup toast.
Actual: 200x60 shows `oast.invalid:9 ! plain http ! no cert check ✗ unreachable since 15:31:18 UTC [ Retry now ]`; at 80x24 and 60x16 only `✗ unreachable [ Retry ]` remains (server name and both markers dropped). Consistent with "markers follow the server name", but the user loses the warning on small terminals.

## Collaborator (K5-K7) test report (qa-tester, build bf74892)
Harness: `scripts/qa/k5.py` (sections consent copy tab status problems hostile persist resize live), `k5lib.py`, and `k5_mock.py`, a standalone python interactsh mock (register/poll/deregister, RSA-OAEP-SHA256 + AES-256-CTR, control endpoints `/_hit` `/_down` `/_stats`). The in-repo `MockInteractsh` is test-only (feature `test-support`, no standalone binary). Run: `HEXE_BIN=target/debug/hexe python3 -I scripts/qa/k5.py <section>`; `live` needs `K5_LIVE=https://oast.fun`.
Passed (keyboard and mouse): dialog before any registration (0 registrations while open), `n`/Esc/Tab+Enter/`[ Keep it off ]` keep it off for the session and it asks again after restart, mouse `[ Turn on ]` registers, `client.json` 0600, restart restores the same client without a dialog or new registration, also when the server is spelled `http://LOCALHOST:<port>/`; Alt+C from Proxy/Logger/Tools/Settings copies and the payload bar shows it, `[ Copy new ]`, Repeater editor insert at caret / replace selection / one-step Ctrl+Z / note "Repeater #n", read-only pane copies instead; Alt+Shift+C, F5 / `[ Poll now ]` / palette poll (3600 s interval), live hits within the poll interval, "N new" badge (click and G), selection never moves, p/x, dns/http chips and `clear`, P / Enter / Esc, strip clicks, double-click payload row, c note, n custom data (inline validation "Letters and digits only, up to 16"), Ctrl+C row copy, DNS raw query, HTTP Request/Response chips (Alt+Left/Right and click), NS minimisation line; status bar `OAST ✓ N` increments away from the tab, resets on entry, indicator click opens the tab, coalesced toast, no toast during the quit dialog; unreachable (since time, Retry now by mouse and F5, backoff <= 7 polls in 24 s at 1 s interval, recovery, killed server, dead port at first start, Alt+C "not ready"); stopped state; plain-http and no-cert markers, startup toast and log lines, no warning for loopback http; hostile hits (ESC, OSC 52, OSC 0, SGR, bidi, NUL, 3 MB request, 2 MB response, binary DNS, SMTP) emit no raw escapes and the toast carries no server text; hostile custom data and note are harmless; persistence (hits, payloads, custom data, payload bar, same client, no deregister on quit, 2 hits received while closed appear with the "while away" toast); resizes to 60x16, 80x24, 200x60 (plus 20x8, 3x3, 60x300) in every state without a crash and with the layout of spec 3.3 (80 cols hides `#` and `Note`).
Live (oast.fun, authorised): 1 registration; DNS (`getent hosts`) and HTTP (`curl`) both returned (43 interactions from resolvers), restart with `https://oast.fun` after `https://Oast.Fun/` showed no dialog. The client was deregistered with `/deregister` afterwards (`deregistration successful`).
Issues filed: QA-25 (blocker), QA-26, QA-28, QA-29, QA-30 (minor), QA-27 (major). Blockers: QA-25.

### QA-31: Ctrl+R toast names "Repeater #1" while the new tab is "Collab #<seq>"   [fixed]  severity: minor
Item: K5 (Ctrl+R on an HTTP interaction)   Build: f38aea7   Env: pty 140x40, Linux, mock server (scripts/qa/k5fix.py ctrlr)
Steps: 1. Collaborator on, one HTTP hit (interaction #2). 2. Select it, Ctrl+R.
Expected: the toast names the tab it opened.
Actual: status bar toast `Repeater #1 · Send adds a hit from you`; the Repeater tab strip shows `1 Collab #2`. The focus also stays on the Collaborator tab (consistent with Send-to). Cosmetic only; target (mock host:port), tab name and no-auto-send are correct.

## Collaborator fix-round re-test (qa-tester, build f38aea7)
Harness: new `scripts/qa/k5fix.py` (sections q25 q26 q27 q28 q29 q30 ctrlr menu; offline mock only; `first_dialog` spawns without the Sess 1.3 s init sleep so the grace can be timed). `k5.py consent` still reports one stale FAIL ("1 s grace": it expects the dialog to stay after Enter, which its Sess start-up sleep makes untestable; k5fix q25 supersedes it) and `k5.py copy` has toast-wording/OSC 52 emulator false FAILs (the copy text is "Copied new Collaborator payload"; the pty emulator prints the OSC 52 bytes into the status line).
Fixed and re-verified (keyboard and mouse): QA-25 (default Keep it off, Enter declines, y/Y/n/N inert, Enter and a Turn-on click inside the first second are swallowed and register nothing, after the grace Enter declines and a click on `[ Turn on ]` or Tab+Enter registers; key line `Tab, Enter turns it on · Esc keeps it off`; a burst `QQQQQ BBBB` + Enter typed as the dialog popped reached no editor; the dialog pops ~0.2 s after start so focus could not be placed in Repeater first, hence that exact scenario is covered only by the burst going nowhere). QA-26 (own-server and public variants at 60, 80, 200 columns: wrapped, no `…`). QA-27 (palette action and `[ Start new client ]` ask first: "Payloads you already used stop reporting / Interactions received so far are kept", `[ New client ] [ Cancel ]`; Enter and mouse Cancel keep the client (registrations 1, deregistrations 0); Y or a click on `[ New client ]` registers a new one and the mock shows the old one deregistered (regs 2, dereg 1, clients 1); the corrupt client.json path asks too, Enter cancels, y starts a new client). QA-28 (Alt+C copies in Repeater, Intruder, Decoder, Comparer, Target, Scanner, Dashboard, Extensions with no editor focused; no "(unbound)" in the toast or the payload bar). QA-29 (3 identical hits -> 3 rows, a later 4th -> 4, two with an identical fixed timestamp -> 6, F5 and a restart do not duplicate). QA-30 (80x24 shows `! http ! no cert`; 60x16 shows `! insecure`; https+no-cert shows `! insecure`/`! no cert` at every size).
New behaviour passed: Ctrl+R on an HTTP interaction adds a Repeater tab `Collab #<interaction seq>` whose target is `http://localhost:<mock port>`, request prefilled, empty response ("No response yet"), no request reaches the server (not auto-sent); on a DNS row the toast is "Only HTTP interactions go to Repeater". Only cosmetic QA-31.
Regression: k5.py tab, status, problems, hostile, persist, resize all green (133 checks). Context menu works in the Collaborator table: right-click on a row and Alt+M both open the menu (Copy payload, Show interactions, Copy new payload/as URL/with custom data, Poll now, Select newest, Clear filters, Show payloads).
Observation (not filed): the grace is stamped when the dialog opens, not on its first draw; measured visible grace was ~0.7-1.0 s in a debug build.
Blockers: none.

### QA-36: An explicit `[ui] color` does not win over a non-empty `NO_COLOR`   [fixed]  severity: minor
Item: A6 (docs/CONFIG.md `[ui] color`: "An explicit value wins over `NO_COLOR`")   Build: 3a7a646   Env: pty 120x40, Linux, TERM=xterm-256color
Steps: 1. `config.toml`: `[ui]` `color = "256"` (also `"truecolor"`, `"16"`, `256`). 2. Start with `NO_COLOR=1` in the environment. 3. Count SGR colour codes in the output (`scripts/qa/a6e.py color`).
Expected: 256-colour output (38;5;n / 48;5;n).
Actual: no colour codes at all (depth none). With `NO_COLOR=` (empty) the explicit value is honoured, so only the standard non-empty `NO_COLOR` case loses. Auto detection (`NO_COLOR` alone gives none, also with `COLORTERM=truecolor`) is correct.

### QA-32: 16-colour depth is emitted as `38;5;0..15` instead of the 3x/9x SGR codes   [fixed]  severity: minor
Item: A6 (colour depth)   Build: 3a7a646   Env: pty, TERM=linux and TERM=xterm without COLORTERM
Steps: 1. Start with `TERM=linux COLORTERM=` (or `[ui] color = 16`). 2. Inspect the SGR codes.
Expected: `30-37`, `90-97`, `40-47`, `100-107` (works on every 16-colour terminal and the Linux console).
Actual: 0 plain 3x/9x codes; 27 codes like `38;5;8;49`, `38;5;11;49` (indexed colours 0-15). The "no 256 support" terminals that select the 16 depth do not all understand `38;5`, so the depth label is right but the codes are not the lowest common denominator. Truecolor (38;2) and 256 (38;5 above 15) depths and `NO_COLOR` are correct.

### QA-33: Right-click in the read-only Request/Response pane of Proxy history opens the row menu, Alt+M opens the editor menu   [fixed]  severity: minor
Item: E3 (KEYBINDINGS.md: "Any message editor" gets the editor menu)   Build: 3a7a646   Env: pty 120x40
Steps: 1. Capture a request, select its row. 2. Right-click in the Request pane. 3. Escape, Tab to the Request pane (or click it), press Alt+M.
Expected: the same menu both ways (editor menu: Copy, Select all, Expand selection, ...), pointer or keyboard.
Actual: right click shows `Send to Repeater, Send to Intruder, Copy URL, Copy as curl command, Copy as HTTP request, Highlight, Comment…, Delete…` (the history row menu), so the mouse user has no Copy / Select all / Expand selection for the pane; Alt+M with the same pane focused shows `Send to Repeater, …, Cut, Copy, Paste, Select all, Expand selection, Convert selection, …`. With no row selected, the right click shows eight rows all disabled `no item selected`.

### QA-34: CONFIG.md says keys typed during the terminal probe are dropped; they are replayed   [fixed]  severity: minor (docs)
Item: A6   Build: 3a7a646   Env: pty
Steps: 1. Start with a terminal that never answers OSC 11 / kitty query. 2. Send `Ctrl+Q` 100 ms after start.
Expected (CONFIG.md "Startup probe"): "keys typed before that are dropped".
Actual: the key is replayed (the quit dialog opens), which is the better behaviour and what the A6 brief wants; the documentation is stale. First frame appears in 27-38 ms without answers (3 runs). Note: a key sent before the child has put the tty in raw mode (e.g. `Ctrl+Q` written immediately after fork) is swallowed by the tty's IXON, not by hexe.

### QA-35: Double-click on the last form-body value selects the trailing CRLF   [fixed 140bf7d]  severity: minor
Item: E1   Build: 3a7a646   Env: Repeater editor 200x40
Steps: 1. Repeater, body `k=v&n=%41%42\r\n` (a trailing line break after the form data, as many tools send). 2. Double-click on `%41` of the last value; Ctrl+C.
Expected: `%41%42`.
Actual: `%41%42\r\n` (the line break is part of the token, so a following Convert selection or injection point includes it). Note also: double-click on the port inside a `Host:` header selects `8080`, and on the host part `example.test` (not the whole header value); consistent with the absolute-form behaviour, but different from BUILD_PROMPT's "header value → whole value" (Alt+Up then gives the value).
Fix (140bf7d): the remaining case was a body without `Content-Type` (typed in Repeater): the body tokenizer sniffs it as a form and parsed it untrimmed, so the selectable last value kept `\r\n`. The sniffed path trims like the declared one; tests in core and through the editor double-click (no Content-Type, Content-Length only, declared).

## A6 + E1-E3 test report (qa-tester, build 3a7a646)
Harness: `scripts/qa/a6e.py` (sections probe color theme menus mouse tokens tokens2 clip editor convert surfaces collab resize). Run: `HEXE_BIN=target/debug/hexe python3 -I scripts/qa/a6e.py <section>`. Uses temp --log-dir/--config-dir/--data-dir, free loopback ports, local origins, and the K5 mock for the Collaborator table.
Passed A6: first frame 27-38 ms with a mute terminal (3 runs); ctrl+q replay (mute and answering terminal); OSC 11 light/dark (BEL and ST terminators, short rgb, `#rrggbb`) picks the light/dark theme; garbage and 100 KB OSC 11 replies survive; `COLORFGBG` fallback; truecolor/24bit/256/16/linux/NO_COLOR (empty too, with COLORTERM) give 38;2 / 38;5 / low / none; `color = none` keeps reverse/bold; TERM=dumb/empty start with no kitty query; SIGTERM at 20/300/800 ms and with a menu open restores alt screen, mouse modes and termios; theme.toml overrides, hot reload, bad colour at reload (`theme.toml:4:10`, toast, old theme kept), recovery, unknown tokens warn, 1 MiB+ refused (reload: toast, running; startup: refuses with the message), bad colour at startup refuses with `theme.toml:2:6`, directory/binary theme.toml refuse cleanly, `inherits` light/dark/ansi, NO_COLOR with theme.toml, 256 depth with hex theme.
Passed E3: row, header, editor, Repeater empty state, Repeater tab label, Intercept (Forward/Drop/Forward all + editor rows; Alt+M d drops at once as documented; forward from the menu), Collaborator table: right click, Alt+M, Shift+F10 (legacy `CSI 21;2~`), kitty Menu key; down/up/wrap/Home/End/Tab, mnemonics (several matches move, single match runs), Esc closes in under 150 ms, Alt+M again closes, hover never highlights, press highlights and release fires, drag-off cancels (menu stays open), click outside closes without acting, right click outside reopens, screen edges and four corners, resize to 60x16/80x24/200x60/20x6 with a menu, Delete dialog, quit dialog and palette open (menu stays inside the screen and keeps responding, or closes; no panic), submenus (Right/Left/Esc closes the submenu first), Highlight/Comment, Delete… confirm (Esc keeps, Enter keeps (default Cancel), click `[ Delete ]` deletes, press-drag-off release cancels), tab menu (Rename, Duplicate, Close, Close other, Reopen, New tab), 300-iteration right click/nav/Esc storm. Convert selection (URL-decode, Base64-decode, Base64-encode) is one undo step each and redo reapplies; invalid base64 is refused with a toast.
Passed E2: Copy URL / as curl / as HTTP request emit exactly one `ESC ] 52 ; c ; <base64> BEL`, decoded bytes equal the request; Ctrl+C / Ctrl+X / Ctrl+V / Ctrl+Z round trip; oversize cap toast `Copied to hexe only · too big for OSC 52` with no sequence sent; `backend = "internal"` toast `hexe clipboard only`, no OSC 52 at all, Ctrl+V pastes it; Cut on a binary selection refused (`Binary selection · Cut would lose its bytes`), Copy of it reports U+FFFD; hostile header (ESC ] 52 ; c ; ? BEL, CSI 2J, OSC 0, DCS) copies as base64 only, no raw control bytes or `pwn` outside the frame; no OSC 52 read (`;?`) and no OSC other than 52 and 11 in any session.
Passed E1 (request editor): host and port in an absolute-form line, path segments (also `%20`), param name/value, fragment, IPv6 host (selects `[::1]` with the brackets) and port, quoted cookie value (inner first, Alt+Up gives the quotes, then the whole cookie list), cookie name/value, header value, triple-click line, hostile text. (Response pane): status code, version, reason phrase `Not Found` (either word selects both), Set-Cookie name/value and attributes Path, Max-Age, HttpOnly, SameSite, Domain, Secure, quoted inner then quotes.
Issues filed: QA-36 (renumbered from a duplicate QA-31), QA-32, QA-33, QA-34, QA-35 (all minor). Blockers: none.

## G1 Target tab hands-on report (qa-tester, build a7407be)
Harness: `scripts/qa/g1d.py` (pty daemon, unix-socket commands) + `scripts/qa/g1c.py` (client) + `scripts/qa/g1_hosts.py` (N distinct loopback hosts through the proxy). Temp config/data/log dirs, local python http.server origins (v4 and `[::1]`), proxy on 127.0.0.1:18080.
Passed: tree builds live from curl traffic (several hosts/ports, IPv6, long host, upper-case host merged to lower-case, unicode and percent-encoded paths, `//` runs, query strings never create items and show as `users?`, hostile path bytes (ESC/OSC, bidi, invalid UTF-8) are escaped); expand/collapse by keys, arrow click and double click; `*`; filter `/` (case-insensitive, Enter keeps, Esc restores, `x` clears); `scope` chip toasts `No scope rules · every item stays` with no rule; Contents sort by header click (asc, desc, `#` reset), Enter focuses Request, Ctrl+R and Alt+I open preloaded tabs with toast; menus (right click) incl. disabled `Remove from scope…` with a reason; `a`/`e` toasts (all <= 44 cells), `Already in scope/excluded`, `u` undo + `Nothing to undo`; first-include dialog by Enter, `a`, `y`, button click, Esc, Cancel click; policy T1 (exclude-only: marks everywhere except the excluded item, history `scope` chip hides exactly the excluded rows, rule view says `None · everything not excluded is in scope` / `! All disabled …`); rule list add/edit (F2, Enter, double click)/toggle (Space, click `[x]`)/delete (asks, Enter keeps, Del Del removes, undo restores); form errors (empty host, `*` warning, bad host, bad port, bad path, bad regex) keep the form open with the right field; export (prefilled, 0600 file, second export `exists`), import (missing path, directory, /dev/zero, /dev/null, garbage TOML, binary, 1.5 MB file, permission denied, own export = `Nothing new to import`); scope.toml persists, garbage scope.toml is kept as `.bad` with a warning toast; history persists; layouts 60x16 / 79x24 / 80x16 (deck titles, hints) / 200x60 (side-by-side) / 20x8, 10x4, 1x1, 2x5 (too small message, no panic); 5000 distinct hosts: 5006-host tree, G/PgDn/filter/expand all respond within the harness poll (CPU 2% idle, RSS 69 MB); 1,200 random keys+clicks in two seeds, app alive, forms/dialogs recover; kill -9 leaves the tty in raw mode, which no process can prevent (SIGTERM/panic restore were covered by A3/A4).
Not testable black-box: intercept's in-scope condition (no UI to create an `in scope` intercept rule yet); Intruder agrees (asks to attack `127.0.0.1:18001` out of scope, as the tools policy says).
Observations (not filed): hosts sort as strings (127.10.5.5, 127.10.5.50, 127.10.6.x before 127.10.9); contents hint shows `^I Intruder`, which is Tab on a legacy terminal (Alt+I works); `Filter:` echo shows typed `API` as `api`? (the field displays the folded text).

### QA-60: `a` on an excluded item says "Already in scope"   [fixed b158c48]  severity: minor
Item: G1   Build: a7407be   Env: pty 120x40, Linux
Steps: 1. Site map, select `api`, `a` (confirm), then `e`. 2. `a` again.
Expected: the item is not in scope (the exclude wins); the toast should say so (for example `Excluded by a rule · remove it first`), or `a` should explain why nothing changes.
Actual: toast `Already in scope · 127.0.0.1:18001/api` while the row has no `●` mark and is greyed out.
Fix (b158c48): an item an enabled exclude takes out answers `a` with `Excluded by a rule · remove it first` (Info), nothing added; target.md §5.1/§5.2 updated.

### QA-61: Bad-regex form error carries no detail   [fixed b158c48]  severity: minor
Item: G1   Build: a7407be   Env: pty 120x40
Steps: 1. Scope view, `a`. 2. Host `re:(` (or Path `re:(`), Enter.
Expected: `Bad regex · {first useful line}` (spec T8), e.g. the unclosed group message.
Actual: `Bad regex · regex parse error:` (the first line of the regex crate error is only its header; the reason is on the following lines and is dropped).
Fix (b158c48): the form shows the parser's `error:` line, cleaned and cut to the form line: `Bad regex · unclosed group`.

### QA-62: "Remove from scope…" reason says "broader rule" when there is no include rule at all   [fixed b158c48]  severity: minor
Item: G1   Build: a7407be   Env: pty 120x40
Steps: 1. Scope has only an exclude rule (no include). 2. Site map, right click `dir`.
Expected: the disabled row says `no rule` (no rule adds this item).
Actual: `Remove from scope…   broader rule`, although nothing includes the item (it is in scope only through the "no include" policy).
Fix (b158c48): `broader rule` only when an enabled include rule takes the item in; an exclude-only scope gives `no rule` / `No rule adds this item`.

### QA-63: `Truncated at N items` is shown after one hostile request, far below the 200 000 bound   [fixed b158c48]  severity: minor
Item: G1   Build: a7407be   Env: pty 100x30, 5007 hosts
Steps: 1. Send through the proxy one request with 100 path levels (`/deep/deep/…`) and one with a 5000-byte path segment. 2. Look at the tree's bottom border.
Expected: either no note (the map is complete apart from the clipped item) or wording that names the cause (`Deep or long paths cut`).
Actual: `Truncated at 15107 items` for the whole map; a user reads it as "the map stopped growing at 15107 items" (the real item limit is 200 000), and it also hides the `No rules · all in scope` / legend note.
Fix (b158c48): the per-path bounds (64 levels, 1 KiB label) set the same flag as the map's budget (200 000 items, 32 MiB labels). Core now reports them apart (`SiteMap::is_clipped` vs `is_truncated`); one hostile path never marks the map full. The border keeps the legend first and adds `Long paths cut` / `Truncated at N items` (short `Paths cut` / `Map full`) only where it fits.

### QA-37: A mouse click during the 1 s grace of the out-of-scope dialog makes Esc inert for over 1.5 s   [fixed 6ac1e73]  severity: minor
Item: F5 (out-of-scope dialog)   Build: 7295b0b   Env: pty 140x40, Linux, TERM=xterm-256color, local origin (scripts/qa/f2.py esc5)
Steps: 1. Intruder tab with positions and a payload list, empty scope. 2. F4; as soon as the dialog is drawn click `[ Start attack ]` (or `[ Cancel ]`, or click it 3 times). 3. Wait 1.5 s. 4. Press Esc.
Expected: after the 1 s grace Esc closes the dialog ("Attack not started · nothing sent"), as after an Enter in the grace or with no input at all.
Actual: Esc does nothing at 1.5 s after the click (dialog stays, no toast, status line unchanged); it works again at 5 s. Nothing is sent in any case (0 requests reached the origin), so the scope check holds; but the safe exit is dead for an unknown extra time, and a second Esc closes it. Probably the grace is re-armed by a swallowed click. An Enter in the grace does not do this.
Fix (6ac1e73): the grace click set a `release_pending` latch that ate the next Confirm or Cancel, Esc included. The latch is gone: Esc cancels inside the grace too, and a press the grace swallows is dropped by the click tracker, so its release fires nothing.

## A6/E fix-round re-test + Intruder F1-F5 hands-on (qa-tester, build 7295b0b)
Harness: `scripts/qa/f2.py` (sections explore markers attack esc esc2 esc3 esc4 esc5 types run live results misc tiny repeater auto ram cap; uses the a6e.py pty prelude, temp config/data/log dirs, local `b7_origin.py` with `ORIGIN_LOG` to count what the origin really received). `scripts/qa/a6e.py` gained a `fixround` section (menu highlight in 16/none, OSC 52 toast, right-click on another pane with a menu open). Run: `HEXE_BIN=target/debug/hexe python3 -I scripts/qa/f2.py <section>`. Caution for `cap`: 300 000 requests grow the history DB to about 700 MB (about 2.3 KB per request) and fill a 1 GB `/tmp` tmpfs; set `TMPDIR` to a big disk.
Re-test, fixed and verified: QA-31 (Ctrl+R toast and tab both `Collab #2`), QA-32 (`TERM=xterm`/`linux` without `COLORTERM`: 27 plain `90;49`/`93;49` style codes, 0 `38;5`, 0 truecolor), QA-33 (right click in the Request pane: Send to Repeater/Intruder, Cut, Copy, ... the same menu as Alt+M), QA-34 (CONFIG.md now says keys typed before the answer are kept), QA-36 (`NO_COLOR=1` with `[ui] color = 256` gives 256 codes; empty `NO_COLOR` is ignored and gives truecolor). Still open: QA-35 (double-click on the last form-body value still selects `%41%42\r\n`).
Also verified: status-bar give-way at 60/80/100/120/160/200 columns drops `› Pane` first (gone at 120), then `N in history` (gone at 100), then the listener (gone at 80), the tool hints shrink last (`^P palette` always kept); menu highlight is reverse video in 16-colour and `NO_COLOR` modes (no truecolor/256 codes); first copy toast `Copied URL · via terminal (OSC 52)`, the second just `Copied URL`; right click on the Request pane while the row menu is open opens the pane's menu there; keys typed during the probe replay (ctrl+q) and first frame in 45-59 ms with a mute terminal; panic (HEXE_TEST_PANIC) restores alt screen, mouse modes, cursor, termios; SIGTERM at 0.5 s exits 0 restored (at 20 ms the process dies by SIGTERM before it entered the alt screen, nothing to restore); `a6e.py` sections menus 17/18, mouse 31/31, clip 22/22, tokens2 15/15 (the 4 `tokens` FAILs are stale harness expectations: reason phrase/status select the whole `404 Not Found`, IPv6 includes brackets, and QA-35).
Stale harness expectations (not product bugs, left in a6e.py): `probe` SIGTERM checks race the reaping; `color` expects `NO_COLOR=` (empty) to mean none, the fix round deliberately ignores it; `menus` "4 in history" is no longer on the status bar at 120 columns.
Intruder passed (keyboard and mouse): Alt+I from Proxy history (toast `Sent to Intruder #1 · Alt+4 shows it`, stays on Proxy, nothing sent) and from a Repeater tab with a token selected (`Intruder #1 · 1 § · Alt+4 shows it`, 1 §); Alt+A on a double-click token selection, on a mouse-drag selection, via the `[Add §]` button; overlapping range refused (`Not added · overlaps another §`, count unchanged); Alt+X (`Cleared 3 positions`); Alt+U marks path/query/cookie/body params and no headers (5 §); the palette entry `Intruder: Auto § including headers` adds `User-Agent`, `Accept` header positions (7 §), never `Host`, `Content-Length`, `Proxy-Connection`; attack type cycles by Enter, Left/Right and double-click (a single click does not, as specified); sniper 6 (2 § x 3), battering ram 3 (same payload in both positions, verified in the origin log), pitchfork 2, cluster bomb 6, each counted at the origin; no positions (`Add a § first`) and empty list (`Set 1: The list is empty`, jumps to Payloads) are refused without sending. Out-of-scope dialog: F4, F4 F4, Enter x4, `y Y s S space`, and a click on `[ Start attack ]` inside the grace sent nothing; letters, F4 and Ctrl+Enter after the grace do not start it; Enter on the default Cancel, Esc (`Attack not started · nothing sent`) and a click on Cancel send nothing; Tab then Enter after the grace starts it (15 requests for 5 § x 3). Results: `#` starts at 1, header click sorts and reverses, `s`/`S`, End/Home/PgDn/wheel, Enter focuses `▸ Response`, F4 on finished results asks `Replace 300 results?` and F4 F4 Enter Enter did not replace it, Esc keeps them. Live: 2 000 payloads x 5 § = 10 000 requests; Alt+P pauses (origin stalls), Esc says `Attack running · Alt+K cancels`, Alt+P resumes, Pause and Cancel buttons by mouse (cancelled at 5 336/10 000, origin stops), resize 60x15 / 20x8 / 140x40 mid-attack, Alt+X Clear § mid-attack: attack unaffected. Limits: 3 § x 100 000 payloads = 300 000 requests finished, table `Results 200,000` with `not kept`, End selects row 200004, alive. Binary payloads (NUL, ESC[31m, RLO, 5 000-byte line, UTF-8, `%00%0d%0a`, space): attack ran to the end, nothing leaked to the terminal. Tiny terminals 60x15, 20x8, 3x3, 300x40: alive, `Terminal too small` notice below 60x16 (a design minimum), start-attack at 20x8 alive.
Wordlist file payload (Type Right, File Enter, path): `✓ Regular file, 12 bytes · streamed`, 4 words x 5 § = 20 requests at the origin. Not tested: 50 MB responses.
Issues filed: QA-37 (minor). Blockers: none.

### QA-64: Pasting non-UTF-8 bytes into the Decoder Input turns them into U+FFFD   [fixed]  severity: minor
Item: G2   Build: 5d1c572   Env: pty harness (scripts/qa/g2big.py), 80x24, Linux
Steps: 1. Alt+7, focus the Input. 2. Bracketed-paste `ESC]0;x BEL ... 0xFF 0xFE 0x9B ...` (raw invalid UTF-8 bytes).
Expected: the Input holds the exact bytes and shows them as `\xff\xfe\x9b` (spec section 1: non-UTF-8 as `\xNN`; raw bytes are authoritative).
Actual: ESC/BEL/NUL/bidi/ZWSP render escaped (`\x1b`, `\x07`, `\u{202e}`, `\u{200b}`), but 0xFF/0xFE/0x9B arrive as U+FFFD (the paste event is decoded lossily by the terminal layer), so the Input shows `�` and its Hex view shows `ef bf bd`. Binary reaches the Decoder only via transforms (e.g. Base64 decode, which shows `\xff\xfe` correctly). Likely a crossterm paste limitation; consider documenting it or accepting `Hex decode` as the way to enter binary.
Fix [QA-cli]: `Event::Paste` must carry a `String`, but hexe decodes bracketed paste itself (`terminal::decode`), so the decoder now stashes the raw bytes of a non-UTF-8 paste (keyed by its exact lossy string) in `terminal::raw_paste`; the byte-exact editor's paste handler recovers them so the Transmuter keeps the bytes (shown as `\xNN`). Text fields are unaffected. Tests: `editor::tests::a_non_utf8_paste_keeps_its_raw_bytes_qa64` (end to end through the decoder) and `terminal::raw_paste::tests`. Note: on non-unix (crossterm's own reader) the bytes are already lost upstream, so this covers the unix path.

### QA-65: `--list-projects` prints project directory names raw (terminal escape injection)   [fixed a013a95]  severity: major
Item: V0   Build: ee36912   Env: pty xterm-256color, 120x40, Linux
Steps: 1. Create `<data>/projects/<name>` where the name contains ESC `]0;PWNED` BEL and U+202E, with a valid `project.toml` inside (a folder from a shared or imported engagement). 2. Run `hexe --list-projects`. (Repro: `scripts/qa/v0_inj.py`.)
Expected: hidden characters are shown as `·`, as the picker and toasts do; the output is safe to print to a terminal.
Actual: stdout contains the raw ESC `]0;PWNED` BEL and U+202E, so a terminal's title is rewritten and the line is bidi-reordered (OSC 52 clipboard writes would work the same way). The manifest `name` is sanitized (`n ]0;PWN2 ·ame` in the picker), the directory name is not.

### QA-66: terminal title (OSC 2) and `[ui] set_title` are not implemented   [fixed a013a95]  severity: minor
Item: V0 (docs/ux/projects.md §7, request 16)   Build: ee36912   Env: pty 100x30
Steps: 1. `hexe --project acme` in a pty. 2. Inspect the escape stream at start and exit. (`scripts/qa/v0_misc.py`)
Expected: `ESC ] 2 ; acme · hexe`, `CSI 22;2t` on start and `CSI 23;2t` on exit and before a restart. `[ui] set_title = false` turns it off. The spec calls this the one place the name is "always" visible, and it is what the user has at 80x24.
Actual: no OSC 2 and no push/pop is emitted; `grep set_title crates/` finds nothing and CONFIG.md does not list the key. At 80x24 and between 95 and 130 columns the project name is therefore not visible anywhere except the `?` header (see QA-68).

### QA-67: lock lost between the picker check and the restart drops the user to the shell   [fixed a013a95]  severity: minor
Item: V0   Build: ee36912   Env: pty 120x30
Steps: 1. Open hexe on `acme`, palette > Open project > `beta`, Enter (the Switch dialog opens, beta is free). 2. Start another hexe on `beta`. 3. Press Enter in the first one. (`scripts/qa/v0_race.py`)
Expected: the failed restart names the way back (spec §2 and request 12: `hexe --project acme`), or the lock is re-checked before shutting down, so the session is not lost.
Actual: the first hexe shuts down (terminal restored correctly, exit 1) and prints only `hexe: project …/beta is open in another hexe (pid N); close it or pick another project with --project`. The previous project is not named, and the session (intercepts and attacks are dropped) is gone for a race the user did not cause.

### QA-68: status-bar `◆ name` is non-monotonic in width, and absent at 100-130 columns   [fixed a013a95]  severity: minor
Item: V0 / J1 (projects.md §7)   Build: ee36912   Env: pty, Dashboard, Proxy and Repeater panes
Steps: 1. Open a project, go to Dashboard. 2. Resize to 90, 95, 100, 105, 110, 135 columns. (`scripts/qa/v0_w.py`, `v0_w2.py`)
Expected: the name is shown in the tab bar at wide sizes, else in the status bar, and a user does not lose it just because the window grew.
Actual: Dashboard: shown at 90 and 95 (`Dashboard › Tasks │ Intercept off │ ◆ acme … ^Q quit`), gone at 100 (the status bar switches to the long `127.0.0.1:18937 · Intercept off · 0 in history` form), back at 105 and 110. On the Proxy pane it is missing at 100, 110 and 130. So there are sizes where the name is in neither bar. `^Q quit` also disappears at 100-130. This follows the "leftover room only" rule, but combined with QA-66 nothing always shows the name.

### QA-69: inline refusal rows and picker path column cut the useful part   [fixed a013a95]  severity: minor
Item: V0 (projects.md §8)   Build: ee36912   Env: pty 150x40
Steps: 1. Palette > Open project. 2. Pick a locked project, a missing path, and a folder with a newer manifest. (`scripts/qa/v0_pick.py`)
Expected: paths in refusals are cut from the left but keep a useful tail; the pid in the lock message is never cut.
Actual: the lock row reads `locked1 is open in another hexe · pid 2581…` (pid cut although the box has ~60 free cells); the missing path reads `No project at …ist · New project… creates it` (3 characters of the path kept); the newer-manifest row is cut from the right (`/home/user/HEXE/.c… needs a newer hexe`); list rows show `name  /long/path/…` cut from the right, so the distinguishing tail of the path is hidden. The refusal text seems limited to 44 cells (the toast limit) although the picker row has more room.

## J1 hands-on (help overlay, palette, status bar), build b35c2f7

### QA-80: Help bottom border lands on the Request/Response pane bottom border (Proxy, row selected)   [fixed]  severity: minor
Item: J1   Build: b35c2f7   Env: pty harness (scripts/qa/j1h.py), 120x40 and 130x45, Linux
Steps: 1. Open a project with history, Alt+2, press `j` so a row is selected (the Request/Response viewers fill). 2. Press `?`.
Expected: shell.md section 7.2 ("Bottom border"): the help ends one row higher when its last row would be a pane border.
Actual: the help bottom border is drawn on the viewers' bottom border row: `└─ Ln 1, C┗ ↓ 178 more ━━━…━┛· ascii ─┘` (row 38 of 40; row 43 of 45 at 130x45). It does not happen with an empty history, nor for the palette in any state tested. Also, in Comparer and Logger at 120x40+ the help's top border sits on the panes' top border row (`┌ Item 1 ──┏ Keyboard shortcuts ━━`), a lesser variant.

### QA-81: Palette at 60x16 covers the tab bar and the status bar   [fixed]  severity: minor
Item: J1   Build: b35c2f7   Env: pty harness (scripts/qa/j1f.py), 60x16, Linux
Steps: 1. Resize to 60x16. 2. Alt+2, then `Ctrl+P`.
Expected: shell.md section 7: anchored at body row 2, so the tab bar and the status bar stay visible, as they do for the help at the same size (its status bar shows `Esc close · ^P palette`).
Actual: the palette's top border is on screen row 1 (it overwrites the tab bar except two cells at each edge) and its bottom border is on the last row (it replaces the status bar). At 80x24, 120x40 and 200x60 the anchor and status bar are right. 59x15 and smaller are full-screen by design.

### QA-82: Config warnings echo hostile chord text: invisible characters are dropped, combining marks pass through   [fixed]  severity: minor
Item: J1   Build: b35c2f7   Env: pty harness (scripts/qa/j1n.py, j1o.py), 200x30, Linux
Steps: 1. `keymap.toml` with `"app.quit" = ["ctrl+<U+200B>q"]` (or `"history.comment" = "ctrl+<U+202E>k"`, or `"c"` plus 10 U+0301). 2. Start hexe, Alt+2.
Expected: the warning names the bad chord so the user can find it, e.g. with the invisible characters escaped (`ctrl+\u{200b}q`), like the project name (`a·evil·txt`) and the palette labels do.
Actual: the status-bar warning reads ``bad chord `ctrl+q` for `app.quit` ... unknown key `q` `` (the zero-width/bidi characters are silently removed, so a valid-looking chord is called invalid and the user cannot see why). Combining marks are not removed: the warning contains the `ć́́́́́́́́́` pile. Nothing crashed and the rest of the keymap still applied; garbage, wrong-typed and 6.8 MB files are refused with a clear message (`file is larger than 1024 KiB`, `stream did not contain valid UTF-8`).

### QA-83: Help terminal note says "Keys in brackets under a row" but the notes are `↳` lines   [fixed ac1f390]  severity: minor
Item: J1   Build: b35c2f7   Env: pty harness (scripts/qa/j1m.py), 100x60, Linux
Steps: 1. Alt+3, F1, scroll to the `Terminal` group.
Expected: the note matches what the overlay shows (`↳ Alt+. Ctrl+. (in Repeater: Next Repeater tab)`; docs/KEYBINDINGS.md says `↳`).
Actual: `Keys in brackets under a row do something else in this pane`. There are no brackets under the rows; the keys are on `↳` lines. Suggest: `Keys after ↳ under a row do something else in this pane`.

### QA-90: Row menus built on a fresh right-click show "Send to Comparer (request/response)" as `loading` and never refresh   [fixed 379b9de]  severity: major
Item: H3   Build: b0ca120   Env: pty harness (scripts/qa/h3e.py, h3f.py), 120x40, xterm-256color, Linux
Steps: 1. Proxy history with several rows (curl through the proxy to a local origin). 2. Right-click a row that is not the selected one (Proxy history; same for Intruder results and Target contents rows). 3. Wait 1.5 s with the menu open, then click *Send to Comparer (request)*.
Expected: spec 2/7: the entries are enabled once the row's record has loaded; the menu (or the click) should pick up the record that arrives a few ms later.
Actual: the menu is built at the moment of the click that also selects the row, so both entries read `loading` (disabled) for as long as the menu is open (checked after 1.5 s). Clicking one only toasts `Send to Comparer (request): loading`. Opening the menu a second time on the same row (or selecting first, then right-clicking) shows them enabled. So the first right-click on any unselected row can never send to Comparer. Also happens with 1 MiB rows (a second send needed retries in h3h.py).

### QA-91: Item lists keep a stale scroll offset when items are sent while the Comparer tab is not on screen   [fixed 379b9de]  severity: minor
Item: H3   Build: b0ca120   Env: pty harness (scripts/qa/h3e.py), 120x40, Linux
Steps: 1. Fresh session. From Proxy history send five requests to Comparer through the row menu (never visiting Comparer). 2. Alt+8.
Expected: both lists show every item, oldest first (spec 1), i.e. #1..#5 from the top.
Actual: Item 1 shows `#4, #5` and Item 2 shows only `#5` on the first row, with ten empty rows below; #1-#3 are scrolled out of view (the follow-the-pick offset was computed while the viewport height was unknown/tiny and never re-clamped when the list got room). Title says `Item 1 · #4`. `g` (or `k`) brings them back. Four sends gave the same (`#3` first in list 1, `#4` first in list 2).

### QA-92: Intruder result "Send to Comparer" label is 0-based while the table is 1-based   [fixed 379b9de]  severity: minor
Item: H3   Build: b0ca120   Env: pty harness (scripts/qa/h3f.py), 120x40, Linux
Steps: 1. Run a 6-request attack. 2. Right-click result row `1` > *Send to Comparer (request)*; row `2` > *(response)*. 3. Alt+8.
Expected: label names the row the user clicked, e.g. `Intruder #1 · 1 request`, `Intruder #1 · 2 response`.
Actual: `Intruder #1 · 0 request` and `Intruder #1 · 1 response` (tools/intruder/mod.rs compare_source uses `selected_row().index`, zero-based, instead of the displayed number).

### QA-93: Diff panes keep showing evicted items; no message when the 50-item cap drops a compared item   [fixed 379b9de]  severity: minor
Item: H3   Build: b0ca120   Env: pty harness (scripts/qa/h3j.py), 80x24, Linux
Steps: 1. Paste two items, Alt+W (diff shown, `Item 1 diff · #1 · 66 B`). 2. Paste 55 more items.
Expected: the cap drops the oldest items (spec: 50 kept); a comparison of items that no longer exist is cleared (like Remove item) or at least marked stale.
Actual: lists correctly hold #8..#57, but both diff panes still show the comparison of #1 and #2 and the bar still reads `2/2 Modified`, though neither item exists any more. Steps (`Alt+→`) still work on the dead comparison. Also: *Remove Comparer item* run from the palette while a diff pane has focus only toasts `Pick an item in a list first`.

### QA-94: A running word diff of two 1 MiB random bodies cannot be cancelled and takes 7-12 s of CPU   [fixed 379b9de]  severity: minor
Item: H3   Build: b0ca120   Env: pty harness (scripts/qa/h3h.py), 120x40, Linux, debug build
Steps: 1. Send two different 1 MiB random binary responses (history rows) to Comparer. 2. Alt+W, then hold/repeat Alt+W 50 times; or Alt+B.
Expected: bounded, cancellable work: a superseded job should stop, since only the latest answer is shown.
Actual: UI stays responsive (Tab answers in 0.08 s, `Comparing…` shown, one blocking job at a time, RSS 47-150 MiB, Ctrl+Q exits in 1.1 s, SIGTERM in 0.7 s). But Words on the random pair took 12 s and Bytes 7.5 s; with 50 extra Alt+W presses the process used 21 CPU-seconds over 22 s wall (the running job is not abandoned when superseded, then the latest runs from scratch). Debug build only; a release build was not measured.

### QA-100: Logger row menu: Decoder/Comparer items stay `loading` on a right-click of an unselected row   [fixed 379b9de, test 9583161]  severity: minor
Item: G3   Build: ec83d8b   Env: pty harness (scripts/qa/g3l.py), 120x40, Linux
Steps: 1. Logger with rows, selection on another row. 2. Right-click a different (unselected) row. 3. Wait 3 s.
Expected: the send items show their normal state once the row is selected (QA-90, being fixed).
Actual: `Send to Decoder`, `Send to Comparer (request)` and `(response)` show `loading` and stay so for at least 3 s (3 occurrences on screen). Clicking them still works (sent 111 B to Decoder, Comparer #1/#2). After a left click selecting the row first, the menu is normal (0 `loading`). Same root cause as QA-90, reproduces in the Logger.

### QA-101: Resume toast is cut at 80 columns (G3 fold #15 not done)   [fixed 9583161]  severity: minor
Item: G3   Build: ec83d8b   Env: pty harness (scripts/qa/g3s.py), 80x24, Linux
Steps: 1. Logger, `p`, send one request through the proxy, `p`.
Expected: `Logging resumed · N left out · Show cleared and paused requests` (63 cells, per docs/ux/logger.md §10 #15).
Actual: `Logging resumed · 1 request left out · Show cleared an…` at 80 columns (still 89 cells long; at 110 columns it ends `brings them…`). The part the user needs (the way back) is the part cut.

### QA-102: Status bar `N in history` counts every tool; Proxy HTTP history is proxy-only   [fixed]  severity: minor
Item: G3 (Proxy history §1)   Build: ec83d8b   Env: pty harness (scripts/qa/g3t.py), 110x30, Linux
Steps: 1. Proxy 6 requests, send some to Repeater/Intruder. 2. Open Proxy › HTTP history.
Expected: the numbers agree, or the bar says what it counts.
Actual: the table title reads `HTTP history · 6` while the status bar reads `Proxy │ … · 9 in history` (also `4 in history` beside `HTTP history · 3` after one Repeater send). A user sees two different totals in the same tab.

### QA-103: Filter field squeezed to ~9 cells at 60x16 when many chips are on; typed text unreadable   [fixed]  severity: minor
Item: G3   Build: ec83d8b   Env: pty harness (scripts/qa/g3r.py), 60x16, Linux
Steps: 1. Logger, turn on proxy, repeater, intruder, 2xx 3xx 4xx 5xx (all stay visible as specified). 2. Resize to 60x16. 3. `/` and type `abc`.
Expected: the user can read what they type; or the field keeps a minimum (spec: field >= 18 cells).
Actual: the field is `Filter: t` then `Filter: c` (only the last typed character visible, 1-2 cells of text); the empty field reads `/ filter…`. Spec rule "a chip that is on never drops" and the 18-cell minimum collide; the on chips win. Accept as a trade-off or let the field scroll/ellipsize the text from the left, or drop the status-chip labels to a single `on` marker.

### QA-104: Palette over the Logger labels history actions `Proxy:`   [fixed]  severity: minor
Item: G3   Build: ec83d8b   Env: pty harness (scripts/qa/g3f.py, g3g.py), 110x30, Linux
Steps: 1. Logger tab. 2. `Ctrl+P`, type `history filter` or `mime`.
Expected: Logger-active palette lists the shared table actions under `Logger` (or `History`), as it does for `Logger: Toggle log filter: …`.
Actual: `Proxy: Toggle history filter: hide static assets`, `Proxy: Cycle history MIME filter`, `Proxy: Sort history by MIME`, `Proxy: Clear history filters` while the Logger is the active tool. They work and show the Logger chips, but the category says Proxy.

### QA-110: Unreachable server with no registered client: form promises payloads mint, Start is refused   [fixed f53b3e1]  severity: minor
Item: K6 (intruder.md §6.1)   Build: b91f42d   Env: pty harness (scripts/qa/k6d.py, k6e.py), 140x40, Linux
Steps: 1. Config points at a server that is down at startup (or never answered), Collaborator agreed to. 2. Intruder, one §, Type `Collaborator payloads`, Count 4. 3. F4 (or `▶ Start`).
Expected: spec §6.1 "An unreachable server only warns (`⚠ Server unreachable · hits arrive once it is back`): payloads still mint". The attack runs.
Actual: the form shows only the warning, and Start is rejected by the engine: view jumps to Results with `Not started` / `Collaborator client not registered yet`, tab marked `✗`, nothing sent; the toast is cut in the status bar (`Collaborator client not regis…`). Once the server is back (about 8 s) F4 works. Same with a token-protected server and no token (401 shows as `unreachable`). The block is by design in `engine/intruder.rs` (`collab_minter`: no client yet), but the form's warn text and the Problems list do not say it, and the refusal is a late, mismatched surprise. Show a danger/problem line `Collaborator client not registered yet · waiting for the server` in the form and under Requests, and keep Start from switching view.

### QA-111: Collaborator tab lists only the newest 500 payloads; older Intruder payloads lose their note, and the counts understate   [fixed f53b3e1]  severity: major
Item: K6 (intruder.md §6.1 payload notes, §8.1 persistence) / K5 payload list   Build: b91f42d   Env: pty harness (scripts/qa/k6n.py 3000, k6o.py), 140x40, Linux
Steps: 1. Intruder attack with Collaborator payloads, Count 1200 (also 3000 and 180,000 reached by cancelling). Origin calls back for request 3 and 4 only (early payloads), 2 s after sending. 2. Collaborator tab.
Expected: every minted payload is listed and every interaction shows `Intruder #1 · request n` in Note; `Payloads 1200`.
Actual: tab strip `Payloads 500`, empty state `500 payloads waiting` (3000 minted; 177 after a 49-request cancel is right, 500 after 180,292 requests is wrong). The two interactions (payloads from requests 2 and 3, outside the newest 500) show an empty Note column and no `Intruder #1 · request n` in the detail row. The Intruder column and the `i` jump are right (they use the store). Cause: store page `DEFAULT_PAGE = 500` in `oast/store.rs` loaded by the tab. The payload cap is silent: no `newest 500 of 3000`.

### QA-112: Collaborator Count accepts 0 (attack "finishes" 0/0) and billions (4,294,967,296 requests) without a problem line   [fixed f53b3e1]  severity: minor
Item: K6 (intruder.md §6, §6.1)   Build: b91f42d   Env: pty harness (scripts/qa/k6m.py, k6u.py), 140x40, Linux
Steps: 1. Type Collaborator payloads. 2. Count `0`, then F4. 3. Count `4294967296` (and `1000000`).
Expected: like `The list is empty`, a problem under Requests for 0 (`Set 1: Count must be at least 1`), and a sanity ceiling or warning for absurd counts.
Actual: Count 0: `0 requests`, no problem line, F4 switches to Results and reports `0/0 finished` / `Attack #1 finished`; nothing sent. Null payloads behave the same, so this is shared, but Collaborator mints and records a payload per request, so an accidental `4294967296` (header shows `4,294,967,296 requests`) fills the payload store until cancelled (about 180,000 payloads/minute in the closed-port run, RSS 42 MB to 223 MB at 180k rows; cancel works). Non-numbers, negatives and values above u64 are rejected with `! Count must be a whole number`.

### QA-120: CONNECT tunnel to a server-first protocol (banner/greeting before the client speaks) never delivers the greeting   [fixed 5b8da54]  severity: major
Item: B5 (non-WebSocket tunnels stay raw)   Build: a997161   Env: pty harness (scripts/qa/b5g.py, b5h.py), 120x40, Linux
Steps: 1. Origin that writes `SSH-2.0-QAServer_1.0\r\n` immediately on accept (same shape as SMTP/FTP/POP3/IMAP/MySQL greetings). 2. Client sends `CONNECT 127.0.0.1:<port>`, gets `200`, then only reads.
Expected: the banner arrives at once; the tunnel is raw.
Actual: nothing arrives for 40 s+ (b5h.py), with WS interception on or off. As soon as the client sends a byte (`SSH-2.0-client\r\n`) the banner and the reply arrive. Redis `SET k v` and IRC `NICK x` (client-first) work. Cause: `proxy/mod.rs`, CONNECT is answered 200 and then "the first client byte is peeked" before the upstream is dialled/relayed, so a protocol where the server speaks first (and clients wait for it) deadlocks. OpenSSH itself sends first, so SSH works, but greeting-first protocols hang. Suggest a short peek timeout (e.g. 250 ms) then fall back to a raw tunnel.
Fix: `proxy/session.rs` `open_tunnel`. The client gets 150 ms alone (TLS/HTTP clients send at once, so HTTPS never dials a throwaway connection). Then the upstream is dialled and whichever side speaks first decides: a server byte means raw, with buffered bytes relayed first. Client bytes are sniffed as before. Out-of-scope CONNECTs dial and relay at once. Tests: `connect_server_first_greeting_reaches_a_silent_client`, `connect_slow_client_first_is_still_sniffed`.

### QA-121: WebSockets history view silently loses a contiguous block of rows during a frame flood   [fixed 5b8da54]  severity: minor
Item: B5 (history mirror)   Build: a997161   Env: pty harness (scripts/qa/b5j.py, b5k.py), 120x40, Linux
Steps: 1. Server sends 100,000 one-byte text frames to one client through the proxy (about 9 s). 2. When done, wait 6 s, press `G`, page up through the whole 5000-row window collecting the `#` ids.
Expected: the newest 5000 ids, contiguous (or a visible `N skipped` marker).
Actual: the window spans ids 94851..100003 but holds only 5000 rows: 153 contiguous ids are missing (e.g. #99983 is followed by #100000 on screen) with no marker; the title just says `newest 5000`. Other checks in the flood were fine: UI keystrokes stayed responsive, RSS 41 -> 61 MB, all 100,000 frames reached the client. For about 2 s after the flood the table still showed #95002 (view catching up).
Fix: not the pruning or the table window. `WsAdded` notices (fanout) and `WsPage` replies (direct) travel apart. When notices were dropped, a Resync re-query ran. Notices for rows newer than that page's snapshot could arrive before the page, and the page then replaced the mirror and lost them. The view now keeps arrivals seen while a query is in flight and appends them to the page. Test: `rows_announced_while_a_query_is_in_flight_survive_its_page`.

### QA-122: Idle server that sent Close but keeps TCP open pins the relay indefinitely (note)   [fixed 5b8da54]  severity: minor
Item: B5 (linger/idle)   Build: a997161   Env: pty harness (scripts/qa/b5m.py), Linux
Steps: 1. Raw origin completes the handshake, sends a Close(1000) frame and keeps the socket open (`/closekeep`). 2. Client reads the Close and stays silent.
Expected: ends within `idle_timeout` (60 s), as for a TCP hang-up.
Actual: still open after 150 s (the linger timer in `proxy/ws.rs` starts only when a side EOFs). TCP FIN from the server (`/fin`) ends the relay at once, and a server Close followed by FIN closes at once. Only a non-compliant server hits this; filed for visibility, wontfix is reasonable.
Fix: a Close relayed in either direction starts the linger. The relay ends after `idle_timeout` with no message moving; traffic still flowing re-arms the timer until a side EOFs. Test: `relay_ends_when_a_close_is_never_followed_by_eof`.

### QA-130: Right-clicking an unselected row in Proxy HTTP history, Logger or Intruder results opens a menu without Create finding / Add as evidence   [fixed 96bd3d8]  severity: major
Item: V3 (Create finding from this, context menus)   Build: f4994fa   Env: pty harness (scripts/qa/v2c.py, v2l.py, v2qq.py), 120x40, Linux
Steps: 1. Proxy > HTTP history with two rows, none selected (or Logger with two rows, or an Intruder Results table). 2. Right-click a row that is not the selected one.
Expected: the row menu offers Send to Repeater ... then `Create finding from this  Alt+F` and `Add as evidence to…` (spec findings.md §7).
Actual: the menu has Send to Repeater / Intruder / Comparer, Copy as..., Highlight, Comment, Delete only (Proxy history also lacks Send to Decoder, which the selected-row menu has). Pressing Esc, left-clicking the row, then right-clicking it again shows both rows. Alt+F works. Cause (reading `app.rs`): `open_menu` inserts the V3 rows, but `refresh_menu` (H3 QA-90, runs when the row record loads after the right press that selected the row) rebuilds the menu from `context_menu()` and `Menu::refresh` replaces the entries without the insert. Request/response pane menus are unaffected. This is the normal mouse path ("right-click a request in any tool"), and the empty-state copy teaches it.
Fix: `open_menu` and `refresh_menu` now build through one `build_menu` (the tool's menu plus the app's Create finding / Add as evidence rows), so the rebuild when the record lands keeps them, enabled, at the same place (QA-90 behaviour kept: position, highlight and submenu survive). The Decoder gap was the Proxy row menu itself, not an app insertion: it now has Send to Decoder (the whole request, as in the Logger). Tests: `a_row_menu_opened_while_loading_enables_its_items_when_the_record_lands` (Proxy, Logger) and `a_result_menu_opened_while_loading_keeps_the_finding_rows` (Intruder).

### QA-131: Duplicate hints are unbounded (up to 20 rows) and push Title/Status out of the Detail viewport   [fixed 96bd3d8]  severity: minor
Item: V2/V3 (duplicate hint, spec findings.md §7 "a hit adds the `Possible duplicate` row")   Build: f4994fa   Env: pty harness (scripts/qa/v2n.py, v2m.py), 120x40 and 80x24, Linux
Steps: 1. Create 40 findings from the same history row (Alt+F x40). 2. Open Findings; select F-40.
Expected: one non-blocking hint (or a short capped list with `+N more`).
Actual: F-40 shows 20 `Notice  Possible duplicate of F-n (similar title, 100 %)` rows (F-1..F-20, oldest first, the closest/newest are not the ones shown), the Detail pane opens on a Notice, and Title, Status and Severity are `↓ 13 more` below the fold (at 80x24 the whole viewport is Notices). With 2,000 findings the same cap applies (F-2000 lists F-1..F-20). Re-creating from the same exchange is the common case.
Fix: at most three duplicate rows, then a `+ n more possible duplicates` link row (`Enter list`; a click lists them all in a centred menu, choosing one goes there; Del dismisses all). Hints of equal strength now come newest first from the store. Tests: `many_duplicate_hints_are_capped_with_a_list` (80x24: Title, Status and Severity in view), `duplicate_hints_are_capped_with_a_more_row`, core `duplicate_hints`.

### QA-132: Findings list row keeps the old title after a Conflict reload   [fixed 96bd3d8]  severity: minor
Item: V2 (spec §11 Concurrency)   Build: f4994fa   Env: pty harness (scripts/qa/v2cc.py), 120x40, Linux
Steps: 1. Open F-1. 2. From outside (sqlite3 on `findings.sqlite`) set `version = version + 1, title = 'CHANGED-BY-OTHER'`. 3. In the app change the severity with `Right`.
Expected: warning and reload everywhere.
Actual: warning is right (`F-1 changed elsewhere · edit again`, Detail reloaded to `CHANGED-BY-OTHER`, nothing overwritten), but the list row still reads `GET /p/x` (and the old severity) until another save refreshes it. A later Esc on unsaved Markdown saved it on top of the reloaded finding, as the spec intends.
Fix: a reload of the open finding (the conflict path has no store event) and every save patch its list row (title, status, severity, CVSS, host, tags, version). Test: `a_conflict_reloads_and_never_overwrites`.

### QA-133: External-editor round trip of a Findings Markdown field reports HTTP wording   [fixed 96bd3d8]  severity: minor
Item: V2 (Ctrl+E in Description, spec §6)   Build: f4994fa   Env: pty harness (scripts/qa/v2t.py, ED=append), 120x40, Linux
Steps: 1. `[editors] default = "$EDITOR"`, EDITOR a script that appends a line. 2. Findings > Description > type text > Ctrl+E.
Expected: `Applied edit from <editor>` (it is Markdown text; there is no head).
Actual: warn toast `! Applied edit from v2_ed.sh · head now has LF line endings`. The result is correct; missing editor (`✗ editor: not found · kept the built-in editor`), exit 3, kill -9 and deleted file (`changes discarded`) are all handled and the typed text stays; a 3 MB result is applied then refused on save (`Not saved · description is too large`).
Fix: a round trip from a Text-mode editor (Findings Markdown, Decoder) is plain text: no head checks and no HTTP notes; the editor's final newline is dropped silently. Toast: `Applied edit from <editor>`. Tests: `plain_text_round_trips_use_plain_wording`, `external_edit_of_markdown_is_plain_text`.

### QA-134: Status bar for an open inline field does not offer Enter   [fixed 96bd3d8]  severity: minor
Item: V2 (spec §9 "Findings › Detail, field open: Enter save · Esc cancel")   Build: f4994fa   Env: pty harness (scripts/qa/v2s.py), 120x40, Linux
Steps: 1. Findings > Detail > Title (Enter, or double-click) or + add asset / reference / Tags (Enter). 2. Read the status bar.
Expected: `Enter save · Esc cancel` (list filter: `Enter apply · Esc cancel`).
Actual: `Esc cancel · ^Q quit · ^Sh-P palette` in the field and in the `/` filter. The only key that commits is not named.
Fix: field hints name the key the field reads itself (`Hint::typed`; Enter is typed into the field, so the text-entry rule hid its binding): `Enter save · Esc cancel`, `Enter apply · Esc cancel`. Also applied to the Proxy, WebSockets and Logger filters and comments and the Collaborator fields. Test: `open_fields_name_enter_in_the_status_bar` (also clicks the hint).

### QA-135: A tag made only of a hidden or bidi character is accepted   [fixed 96bd3d8]  severity: minor
Item: V2 (Tags, hostile input)   Build: f4994fa   Env: pty harness (scripts/qa/v2s.py), 120x40, Linux
Steps: 1. Tags > Enter > type `auth, sqli xss ,,  Aß ` followed by U+202E > Enter.
Expected: refused or dropped like the empty `,,` items.
Actual: saved; the row reads `Aß auth sqli xss ·`, a tag whose only content is U+202E drawn as `·` (it is stored raw, so it exports/filters as an invisible tag). Display is neutralised, nothing spoofs the terminal; ESC/OSC and 1 MB pastes into the title and Markdown fields were safe (no control byte reached the host terminal, titles over the cap give `Not saved · title is too large`).
Fix: a tag holding a hidden or bidi character is refused (`Not saved · tags need visible characters`, the field stays open); the core validator refuses it too, and whitespace-only tags (Unicode spaces included) are dropped. Tests: `an_invisible_tag_is_refused`, `hidden_and_bidi_tags_are_refused`, core `validation_refuses_over_cap_and_malformed`.

### QA-136: Create finding is refused outright for an oversized URL or exchange; no truncating fallback   [fixed 96bd3d8]  severity: minor
Item: V3 (sources)   Build: f4994fa   Env: pty harness (scripts/qa/v2z.py, v2ee.py), 120x40, Linux
Steps: 1. Proxy a request with a 60 KB path, or a 50 MB response (or upload). 2. Select the row, Alt+F.
Expected: a finding with the evidence truncated and marked, or a path to record it.
Actual: toasts `Not created · asset url is too large (60026…` / `response is too large (524289…` / `request is too large (5242900…`. Honest and safe (RSS stays at 121 MB after a 50 MB round trip; nothing created), but the tester cannot file the finding at all, and I found no way to produce truncated evidence to check its marking.
Fix: the 32 MiB blob cap now cuts rather than refuses evidence pinned from a tool (`NewEvidence::capped`, for history rows and byte sources): the message is pinned as its first 32 MiB with its truncated flag set, and highlights past the cut are dropped; imports still refuse. The viewer title reads `Response · truncated` (the evidence row already said `truncated`). An asset URL over the 8 KiB line cap is cut with `…`. Tests: `capped_exchanges_are_cut_and_marked`, `oversized_exchanges_are_pinned_truncated_and_marked`, `an_oversized_url_is_cut_not_refused`.

### QA-137: Clamped menu at 80x24 covers the status bar and ends on a blank row above the overflow cue   [fixed 0210100]  severity: minor
Item: V3/J1 (menu overflow cue, spec §7, §14 #14)   Build: f4994fa   Env: pty harness (scripts/qa/v2g.py), 80x24, Linux
Steps: 1. 80x24, Proxy > Intercept with a held request, right-click in the editor.
Expected: `▾ 3 more` in the bottom border; the status bar's `Enter run · Esc close` still readable; the last visible row is an item.
Actual: the cue works (a click on `▾ 3 more` pages to `▴ 2 above`, a click there pages back, selection lands on an enabled row each time, and the menu reaches Line wrap / Line numbers). But the menu's bottom border is drawn on row 24, over the status bar (`Proxy › Menu │ Inte┗━━ ▾ 3 more ┛ · ^Sh-P palette`; the run/close hints are hidden), and the first page ends with an empty row (row 23) between `Copy as HTTP request` and the border. A menu with trailing disabled rows (§14 #14) could not be produced from any tool at this size, so that case is untested.
Fix: menus are placed above the status bar row, and a page that would end on a separator above the `▾ n more` cue is one row shorter, so the cue sits right under an item. Tests: `snapshot_intercept_editor_menu_overflow_80x24` (status bar readable, the row above the cue is an item), `a_cut_page_shrinks_to_its_last_item`, `menus_stay_above_the_status_bar`.

### QA-138: A probe reply that arrives after the 1 s probe cap is typed into the focused input   [fixed]  severity: minor
Item: R2 (graphics probe, spec §5)   Build: 3937ad3   Env: pty harness (scripts/qa/r2i.py late), 120x40, Linux
Steps: 1. Start hexe in a pty that does not answer at first. 2. Press `/` (history filter) and type. 3. About 1.2 s after start, the terminal answers `ESC _ G i=31;OK ESC \` (kitty graphics reply) plus the cell-size and DA1 CSI replies, as a slow SSH link would.
Expected: late replies are dropped (the spec says no probe replies leak into input).
Actual: the filter box reads `typedduringstartupGi=31;OK`. The CSI replies are swallowed by the key parser, but the APC (`ESC _ G ... ESC \`) is not, so its body is typed. Replies inside the cap (r2i.py fast) and a terminal that never answers (r2i.py ignore) are clean, and the typed text is kept. The log then says `protocol="halfblocks"`.
Fix: same class as QA-250. `LateReplies` already drops a late OSC/APC reply, but its 200 ms hold timed out between the reply's bytes on a slow link, flushing the partial body as keystrokes. The hold now restarts on each byte that still fits the reply (`terminal::probe::LateReplies::push`), so the 200 ms bounds the gap *between* a reply's bytes, not the whole reply; a reply dribbling in over a slow SSH link is held until it finishes. The ported steady-state decoder also drops DA1/cursor/kbd-flags replies outright. Regression: `terminal::probe::tests::a_late_reply_trickling_slower_than_one_hold_is_still_dropped` (covers the APC case too).

### QA-139: Render config warnings are cut off before the reason   [fixed]  severity: minor
Item: R2 (Settings, `[render] no_sandbox` / `javascript`)   Build: 3937ad3   Env: pty harness (scripts/qa/r2g.py, r2h.py), 100x30 / 200x40, Linux
Steps: 1. Add `[render]` with `no_sandbox = true` and `javascript = true`, or `[render.renderer] html = "bogus"`, to the running app's config.toml. 2. Read the status-bar toast.
Expected: a warning that says the key cannot be configured and is ignored.
Actual: nothing changes (correct), and the toast is `! Config: <absolute config path>: `render.no_sandbox` ignored: the render sandbox, JavaScript and network …`. The path comes first, so the reason is cut at 100 and 120 columns, and at 200 columns with this worktree's long path. With a short path (~35 cells) at 120 columns the reason is partly visible. The Settings tab only says "Nothing to edit here yet", so the full text can be read only in the log.
Expected fix: put the key and reason first (`render.no_sandbox cannot be configured · ignored`), then the path, or show the file name only.

### QA-140: Save renderer as default toasts mislead in this build   [fixed]  severity: minor
Item: R2 (palette: Save renderer as default for <kind>)   Build: 3937ad3   Env: pty harness (scripts/qa/r2f.py), 120x40, Linux
Steps: 1. Proxy history, select an HTML row, Alt+R (Render). 2. Palette > "Save renderer as default for HTML". 3. Alt+N. 4. Alt+R back to Raw, then the palette entry again.
Expected: refusals that say what to do; "Show a rendered response first" when Raw is shown.
Actual: 2. `Already the HTML default · Alt+N picks another`. 3. `Only Decoded body can show HTML here`, so the advice in 2 cannot be followed. Only one renderer (`body`) exists in R2, so `quick` is never set and the save can never succeed. The write path (comments kept, 0600, symlink written through, dangling link refused, malformed file refused) is not reachable from the UI and could not be tested black-box; only the unit tests cover it. 4. In Raw the toast is still `Already the HTML default`, not the "show a rendered response first" refusal, because the cached Ready state is kept.
Expected fix: say `Decoded body is the only renderer in this build` and give the Raw case its own refusal.

### QA-141: Hex dump rows wrap mid-row in narrow Render panes   [fixed]  severity: minor
Fix: the hex view marks its `StyledText` `tabular`; the Render view draws a tabular body line on exactly one screen row (clipped to the pane, never word-wrapped) and scrolling/selection count it as one row (`line_rows`/`visible_rows`/`select::rows_of` take a `tabular` flag; notices above the body still wrap). Tests: `render::text::tests::binary_is_hex` (flag), `render_view::tests::tabular_hex_rows_do_not_wrap`. The declared-charset UTF-16 observation is QA-390.
Item: R2 (decoded-body renderer, binary)   Build: 3937ad3   Env: pty harness (scripts/qa/r2c.py, r2k.py), 120x40 (60-cell panes) and 80x24, Linux
Steps: 1. Proxy a binary response (`application/octet-stream`, image/png, or a gzip body that fails to decode as text). 2. Select it, Alt+R.
Expected: a readable hex view (offset, 16 bytes, ASCII column) or a horizontal scroll.
Actual: each 16-byte row is ~77 cells and soft-wraps at the pane width, so every row becomes two: `00000000  00 01 ... 0e` then `0f  |................|`. The ASCII column is separated from its bytes, and the dump is hard to read at 120x40 (58-cell panes) and worse at 80x24. Raw mode's hex view (horizontal scroll) is fine. UTF-16 bodies with `charset=utf-16` and a BOM also show as hex (observation: the declared charset is not used).

### QA-151: Closing the terminal (SIGHUP) leaves every running job process alive   [fixed 61efa0d]  severity: blocker
Item: S4 (cancel / quit: "nothing survives")   Build: b29122b   Env: pty harness (scripts/qa/s4n.py), 100x30, Linux
Steps: 1. Start a job whose fake `nmap` spawns a grandchild, a `setsid` child and a child that ignores SIGTERM (scripts/qa/s4lib.py `TREE`). 2. With the job running, send SIGHUP to hexe, or close the pty (what closing the terminal window does).
Expected: hexe exits and stops the whole job tree (as it does for SIGTERM, SIGINT, `Del`, timeout and Ctrl+Q, all of which pass).
Actual: hexe dies with status "killed by SIGHUP" (default action; no handler) and all six job processes (main script, grandchild, `setsid` child, `setsid -f` child, the TERM-ignoring loop, the daemon) keep running forever, orphaned. Also true for `kill -9` of hexe itself (INFO, cannot be handled; a pdeathsig or a watchdog would narrow it).
Expected fix: handle SIGHUP like SIGTERM (cancel jobs, restore the terminal, exit); consider treating a pty EOF/EIO on stdin the same way.
Fix: SIGHUP is handled like SIGTERM (`app::Signals`): the orderly, bounded shutdown cancels every job (process group, then the token sweep) and stores it cancelled; a pty that goes away sends hexe that SIGHUP, and a failed write to the dead terminal no longer turns the exit into a panic. Limit (documented in the runner and CONFIG.md): if hexe is killed outright (`kill -9`/crash), running jobs survive; SIGHUP/SIGTERM/SIGINT/Ctrl+Q all clean up. Killing leaders with hexe (PR_SET_PDEATHSIG) is a pending user decision (checklist follow-up S4+). Tests: `pty_jobs::sighup_stops_every_job_process_and_stores_it_cancelled` (grandchild, `setsid` child and TERM-ignoring child all gone, row `cancelled`), `pty_jobs::sigterm_stops_every_job_process_and_stores_it_cancelled`; `jobs::a_job_leader_dies_when_hexe_is_killed` is `#[ignore]` until that decision.
Re-test (8990fff, scripts/qa/s4fix_a.py): SIGTERM, SIGINT, SIGHUP, pty closed and Ctrl+Q each leave none of the 6 job processes (main, grandchild, setsid, setsid -f, TERM-ignoring loop, daemon) alive and store the job `cancelled`. `kill -9` of hexe still orphans jobs: documented in docs/CONFIG.md and the runner; deferred by decision, not a blocker. VERIFIED.

### QA-152: Secrets recognised in a job command are stored and logged in clear   [fixed 61efa0d]  severity: blocker
Item: S4 (secrets: `-H "Authorization: Bearer X"` must not be stored)   Build: b29122b   Env: pty harness (scripts/qa/s4h.py), 120x36, Linux
Steps: 1. Add `[[actions]]` with `args = ["-H", "Authorization: Bearer X", "{scheme}://{host}:{port}/"]`, tool = a fake on PATH. 2. Import nmap_multi.xml in Target > Services, Run the action on 80/tcp (Enter). 3. Quit hexe; inspect `<project>/assets.sqlite` table `jobs` and the log file.
Expected: the secret is not stored: the stored command shows `«cred:<label>»` or the job keeps none (docs/CONFIG.md "Storage": "secrets replaced by `«cred:<label>»`"), and the log has no secret.
Actual: the `spec` column is NULL (not kept for re-run: correct) but `argv_redacted` and `display_command` hold `Authorization: Bearer X` in clear, the Output pane's `$` line shows it after a restart, and the INFO log line `service action queued ... command=... -H 'Authorization: Bearer X' ...` contains it. `looks_secret` only decides "do not keep for re-run"; nothing redacts the text that is stored.
Reach: needs a secret in an `[[actions]]`/`[tools.*]` argument (the Run-a-tool form has no extra-args field), so it is a config-authored secret, but the project file and logs are the shareable artifacts.
Expected fix: redact heuristically detected secret arguments in `argv_redacted`, `display_command` and the log (keep them visible in the confirm dialog only).
Fix: every stored or logged form applies the `looks_secret` heuristic as a mask (`jobs::redact_spec`): `argv_redacted` and `display_command` show `Authorization: «redacted»` (header name, flag and URL kept; URL passwords, `password=`/`token=` values, the value after `--password`, secret-named env values), the inline values (4+ chars) are added to the job's redactions so output lines, the raw output, results and errors are scrubbed too, and the `service action queued` / scope-override log lines use the masked command. Only the run confirmation shows the command unmasked (`JobRequest::confirm_command`). Tests: `jobs::inline_credentials_never_reach_the_database_file` (canary grepped in the DB file bytes, WAL included), `model::inline_secrets_are_masked_in_every_stored_form`, `actions::prepared_secrets_are_masked_outside_the_confirmation`, `run::the_logged_command_masks_inline_secrets`.
Re-test (8990fff, scripts/qa/s4fix_b.py): action with `-H 'Authorization: Bearer CANARY123' --password CANARY456 http://bob:CANARY789@...`. Canaries appear only in the confirm dialog. assets.sqlite (+wal), log and state dirs: no hit; stored `display_command`/`argv_redacted` show `Authorization: «redacted»`, `--password '«redacted»'`, `bob:«redacted»@`. Jobs panel, Output pane and post-restart screens show no canary. VERIFIED.

### QA-153: Service-action confirm does not flag retargeting arguments; "Don't ask again" is offered   [fixed e7bc8ee]  severity: major
Item: S4 / S3 seam (design §5/§7: retargeting args are never plainly in scope)   Build: b29122b   Env: pty harness (scripts/qa/s4h.py), 120x36, Linux
Steps: 1. `[[actions]]` ffuf with `-x http://127.0.0.1:8080 -H "Host: evil.test"` in `args`, target host in scope. 2. Target > Services > 80/tcp > Run > that action. 3. Compare with Tools > select the resulting job > `r`.
Expected: both paths show `Also points the run elsewhere: ...` and `In scope: ... hexe cannot check where those arguments go`, destructive style, Cancel default.
Actual: first run (Target path): plain `Run qa: retargeting ffuf?` with Run default, Enter queues it, and a `[ ] Don't ask again for this action in this project` box is offered (ticking it would skip even that dialog for the exact command shape). `r` on the same job in Tools gives the correct retarget warning. The job ran with `-x` and `Host:` unflagged.
Judgement: the arguments come from the user's own config, so I rated major, not blocker; if retarget arguments count as a scope bypass, escalate.
Expected fix: run the retargeting check in the service-action confirm too, and never offer "don't ask again" when it fires.
Fix: `PreparedAction` runs `tools::retargeting_args` on the action's argv (`retargets()`); any hit makes the run need the same explicit scope override as an out-of-scope target (`needs_scope_override`), so "Don't ask again" is never offered and a trusted entry never skips it, and the job runs under `NeedsConfirmation` with the override recorded (`run_decision`). The Target › Services confirm is the destructive one (Cancel default, no letters) with `Also points the run elsewhere: …` and `In scope: … · hexe cannot check where those arguments go · runs only if you confirm (recorded)`. Tests: `actions::retargeting_arguments_need_an_override_like_out_of_scope`, `run::retargeting_arguments_get_the_destructive_confirm` (+ snapshot `run_retargeting_confirm`).
Re-test (8990fff, s4fix_b.py): Services > 80/tcp > Run > action with `-x`/`-H Host:` on an in-scope host (mouse path): destructive confirm with `Also points the run elsewhere` and `In scope ... hexe cannot check where those arguments go`, no `Don't ask again`; Enter (Cancel default) does not run it. VERIFIED.

### QA-154: At 20x8 the Run confirmation hides the command but still runs on Enter   [fixed 61efa0d]  severity: major
Item: S4 (exact-command confirm, sizes)   Build: b29122b   Env: pty harness (scripts/qa/s4o.py, s4q.py), 20x8, Linux
Steps: 1. Jobs tab at 20x8 (shows "Terminal too small"). 2. Press `n`, type `10.0.0.7`, Enter (blind), or open the dialog at a larger size and shrink the window.
Expected: below the minimum size nothing can be confirmed (the too-small screen only), or the dialog still shows the whole command.
Actual: the `Run nmap?` dialog is drawn over the too-small screen with `… (cut to fit` in place of the command; the key line and button row overlap (`[ Run ]uns[ Canc`). A second Enter queued and ran the job (argv logged), so a command that was never visible ran. 60x16 and up are fine (full command, verdict, keys and buttons shown; the `my  lists` double space is kept; hostile bytes are escaped).
Expected fix: while the terminal is below the minimum, do not accept Run (Enter ignored, or auto-cancel), or reserve rows for the command.
Fix: the Jobs confirm, the S3 Run confirm and the scope-override confirm are `Dialog::review` dialogs: `ui::overlay::dialog_fits` mirrors the dialog layout, and when the command, a paragraph (the scope line) or the buttons/key line cannot be shown in full (or the terminal is below 60x16) the dialog draws `Terminal too small to review this command` with only `[ Cancel ]`, and only Esc/Cancel answers it. The size is taken from the resize event itself, so an Enter queued right behind a shrink is judged against the new size. Tests: `run::a_too_small_confirm_cannot_be_confirmed` (+ snapshot `run_confirm_too_small_20x8`), `jobs::the_jobs_confirm_cannot_run_below_the_size_that_shows_it`, `app::a_review_dialog_is_judged_against_the_size_of_the_resize` (0960a6a).
Re-test (8990fff, s4fix_b.py): at 20x8 the Run confirm shows `Terminal too small to review this command` with only [ Cancel ]; Enter never runs. Shrinking to 20x8 with a confirm open, Enter, then growing back: nothing ran and the dialog was still pending. VERIFIED.

### QA-155: A job that fails before starting gives no reason in the Output tab   [fixed 61efa0d]  severity: minor
Item: S4 (failure messages)   Build: b29122b   Env: pty harness (scripts/qa/s4s.py), 100x30, Linux
Steps: 1. `[jobs] temp_dir = "/nonexistent/zzz"`. 2. Run any tool.
Expected: like the missing-tool case, the Output pane says why and what to do.
Actual: toast `! Job #1 nmap failed`, Output tab says `No output`; the reason is only on the Results tab (`cannot create the job directory: No such file or directory (os error 2) at path "/nonexistent/zzz/hexe-job-..."`), still with the raw `(os error 2)`.
Fix: a job directory that cannot be created writes `Could not create the job directory in <dir>: No such file or directory · check [jobs] temp_dir` to the Output tab (and the transcript); the stored error is `cannot create the job directory: No such file or directory`, without `(os error N)` or the path tail. Test: `jobs::a_job_dir_failure_explains_itself_in_the_output`.
Re-test: Output tab says `Could not create the job directory in /nonexistent/zzz: No such file or directory · check [jobs] temp_dir`; stored error has no `(os error N)`. VERIFIED.

### QA-156: stdout and stderr lines are shown out of order   [fixed 61efa0d]  severity: minor
Item: S4 (live output)   Build: b29122b   Env: pty harness (scripts/qa/s4d.py), 100x30, Linux
Steps: 1. Fake tool prints `A...`, then `err line` on stderr, then `bad: ...` on stdout, in that order.
Expected: lines in the order printed.
Actual: `A...`, `bad: ...`, `err line` (also `to stderr` shown before `Starting fake nmap` in s4a.py). The two pipes are read by separate tasks, so interleaving depends on scheduling. Misleading for tools that print an error and then context.
Fix (limit documented): each stream keeps its order and lines are interleaved by arrival; lines a tool writes to both pipes at the same instant (or buffers on stdout, as C stdio does on a pipe) have no order a reader of two pipes can recover. Documented in `tools::runner` and CONFIG.md. Test: `jobs::output_streams_keep_their_order_and_interleave_by_arrival`.
Re-test: each stream keeps its order; lines written at the same instant to both pipes interleave by arrival (err1 before out1 seen), as documented. VERIFIED (limit accepted).

### QA-157: Hostile characters in an action label are replaced by `·` in toasts and menus, not escaped   [fixed 61efa0d]  severity: minor
Item: S4 / S3 (untrusted text in toasts)   Build: b29122b   Env: pty harness (scripts/qa/s4p.py), 120x36, Linux
Steps: 1. `[[actions]] label = "evil‮​x"` (control characters are rejected by config validation; bidi and zero-width are not). 2. Run it from Services. 3. Compare the toast with the Jobs table.
Expected: the escape model everywhere (`evil\u{202e}\u{200b}x`), as docs/ux/jobs.md §9.3 request 6 asks for toasts.
Actual: the Jobs table and Output header escape correctly, but the toast (`Queued evil··x`), the Run submenu (`evil··x · 1`) and the confirm title (`Run evil··x?`) show `·` for each hidden character. No raw escape reaches the terminal (control-byte count 0), so display-only.
Fix: action and job labels go through `ui::escape::escaped_text` (not `columns::clean`) in the `Run ▸` rows, the confirm titles, the queued toast, the info dialog title and the cancel dialog, so `evil\u{202e}\u{200b}x` shows as in the Jobs table. Tests: `run::hostile_labels_are_escaped_not_dotted`, `jobs::the_confirm_shows_secrets_escapes_labels_and_needs_review`.
Re-test: toast, submenu, confirm title and jobs table show `evil\u{202e}\u{200b}x`; no raw control bytes. VERIFIED.

### QA-158: `r` on a secret job re-runs it in-session, but refuses after a restart; no way to retype   [fixed 61efa0d]  severity: minor
Item: S4 (secrets, re-run)   Build: b29122b   Env: pty harness (scripts/qa/s4h.py, s4i.py), 120x36, Linux
Steps: 1. Run the QA-152 action. 2. In Tools, select that job, press `r`. 3. Quit, reopen, `r` on the same job.
Expected: the row menu's `Run job again…` is disabled (`command not kept`) and `r` asks to retype, as the spec says for jobs with secrets.
Actual: in the same session `r` opens `Run … again?` with the full command (kept in memory). After a restart the menu item is disabled and `r` toasts `Not run again · job #3 cannot be re-run: its command was not kept`; nothing offers to retype the command (no prefilled form).
Fix: `r` on a job whose command was not kept opens *Run a tool* with the job's tool (when it is one of the form's) and target filled in, and a note above the fields: `Job #N held a secret, so its command was not kept · retype what it needs. It ran as: <masked command>` (for action jobs: `run its action again from Target › Services`). In-session re-runs are unchanged. Tests: `jobs::a_job_without_its_command_offers_to_retype_it`, snapshot `retype_form_80x24`.
Re-test: after restart `r` on the secret job opens the prefilled Run a tool form with the `held a secret ... It ran as: <masked command>` note. VERIFIED.

### QA-142: "Add host to scope" marks a named host `●` in scope, yet its own tool runs ask for an out-of-scope override   [fixed, L5]  severity: minor
Item: S3 (scope verbs vs Run ▸)   Build: 3c9a452   Env: pty harness (scripts/qa/s23h.py), 120x40, Linux
Steps: 1. Import a scan with host 192.0.2.42 named `a.example.test` (user). 2. Select the host, `a`, Enter (rule written: `host = "192.0.2.42"` only). 3. Select 80/tcp, Run ▸ ffuf: common paths.
Expected: either `a` also covers the validated user name (spec 15.7 says "its validated names" only for hosts without an address) or the detail pane says the name is not covered.
Actual: host shows `● in scope`, but the run opens "Out of scope · run ffuf?" because `a.example.test` is not in scope. Safe, but every run on a named host needs the override after `a`, which looks like a bug to the user.
Fix (L5): one rule for the detail and Run: a host's scope reading (`Scope` field, `scope` chip) covers its addresses and the name tools target (`hexe_core::actions::target_name`, what `{host}`/`{origin}` substitute). `a` adds that name with the addresses when it is a user-given or scan name (never a PTR or certificate name; an excluded address still refuses); otherwise the detail reads `<name> not in scope · tools target it, so runs ask`. Tests: `target::tests::l5::add_host_to_scope_covers_the_name_tools_target`, `target::tests::s2::the_scope_chip_uses_the_tools_reading_of_scope`, `target::tests::s3::an_excluded_host_is_not_included_and_names_only_hosts_skip_ptr`.
Revised (L3/L5 review M1, user decision): tools keep targeting PTR and certificate names; `a` on such a host asks `Also put <name> in scope?` (`[ Add both ]` / `[ Address only ]`), and the detail adds `· a adds it`. Tests: `target::tests::l3l5_review::a_on_a_ptr_named_host_asks_and_add_both_takes_the_name_in`, `…::a_on_a_certificate_named_host_can_add_the_address_only`.

### QA-143: A PTR-sourced (valid-LDH) name becomes {host} for tool argv   [by design, L3/L5; residual open question flagged QA-tools]  severity: minor
Item: S3 (threat model, hostname steering)   Build: 3c9a452   Env: pty harness (scripts/qa/s23d.py), Linux
Steps: 1. Import host 192.0.2.41 whose only name is a PTR `ptr.example.test`. 2. Run ▸ swaks: banner and EHLO, or ffuf.
Expected: per target.md 15.5 PTR names are attacker-controlled; the IP (or a confirmation naming that the name is PTR-only) should be used.
Actual: the confirm shows `swaks --server ptr.example.test` (ffuf URL likewise). The scope check on the name still forces the override dialog, so no bypass was found, but the tool will resolve an attacker-supplied name. Docs/CONFIG.md says the PTR name is last in rank, so this is by design; filed for a decision.
Resolution (QA-tools): the documented L3/L5 decision (CLAUDE.md: `{host}` = the host's best validated name "user, scan, certificate, PTR") is already implemented and tested — a PTR name is a valid `{host}` (`actions::prepare::target_name`, `actions::tests::qa` uses a PTR name as the target in canonical form), scope is never bypassed (the confirm forces the override dialog), and `a` on a PTR/cert-named host asks `Also put <name> in scope?` with `From a PTR record · unverified · tools target it` (`target::tests::l3l5_review`). No code change: the behavior follows the decision. **Open question flagged, not decided here (no new policy invented):** for a generic `{host}` tool such as swaks the name (once in scope) is passed to the tool, which resolves the attacker-controlled PTR name at run time; only the L7 Recast/ffuf-replay path pins the scanned IP with the name in Host/SNI. Whether all `{host}` tools should likewise be pinned to the scanned address is a design decision for the user.

### QA-144: Run ▸ does not detect a configured wordlist whose file does not exist   [fixed, L3]  severity: minor
Item: S3 (disabled rows)   Build: 3c9a452   Env: pty harness (scripts/qa/s23q.py), Linux
Steps: 1. `[wordlists] common = "<dir>/nope.txt"` (file absent). 2. Open Run ▸ on an HTTP service.
Expected: row disabled with a reason (missing wordlist file).
Actual: row enabled and the confirm shows the nonexistent path; ffuf would fail at run time.
Fix (L3): whenever the rows are asked for, the engine checks every `[wordlists]` path off the UI thread (`hexe_core::actions::wordlists::check`: absolute, UTF-8, an existing regular file). A missing file or a directory disables the row (`no wordlist`) with the reason (``wordlist `common`: it is a directory, not a file``), and its dialog offers the list found on the system or `Choose file…` to replace the entry. Tests: `actions::wordlists::tests::detection_and_checks_only_look_at_the_file_system`, `actions::tests::wordlist_problems_block_and_a_run_may_pick_another_list`, `target::tests::l3::a_missing_file_or_a_directory_disables_the_row`, `engine::actions_tests::rows_notice_tools_installed_and_wordlists_fixed_later`.

### QA-145: Tool installed after launch is not noticed when the menu is reopened on the same service   [fixed, L3/L5]  severity: major (raised from minor, launch audit 95e88adf)
Item: S3 (disabled rows, hot enable)   Build: 3c9a452   Env: pty harness (scripts/qa/s23r.py), Linux
Steps: 1. Start without ffuf on PATH; open Run ▸ (row `not installed`). 2. Add ffuf to PATH dir. 3. Reopen Run ▸ on the same service (also after 6 s).
Expected (docs/CONFIG.md): "looked for again whenever the rows are asked for".
Actual: still `not installed` until another service is selected or the config reloads.
Re-test 95e88adf (launch audit, scripts/qa/L18.py, 80x24): STILL REPRODUCES, and it is worse than first filed: the `ffuf is not installed` dialog itself says `Install it, then open this menu again`, a first-time user does exactly that (also waited 7 s) and the row still says `not installed`. Raised to major because it sits on the first-run path.
Fix: opening the service menu (`M-M`, right click, the palette's `Run action on service…`) asks for the rows again (`ToolView::menu_opening` → `RunRows::refresh`), keeping the held rows on screen until the answer replaces them, one request at a time. The engine re-probes a missing tool once its 2 s `MISSING_TTL` has passed (a burst of opens probes once). Tests: `target::tests::l3::reopening_the_menu_asks_for_the_rows_again`, `engine::actions_tests::rows_notice_tools_installed_and_wordlists_fixed_later`.

### QA-146: Queued toast says `Job queued · M-Sh-J shows it`, not the spec text   [fixed]  severity: minor
Item: S3 (queueing)   Build: 3c9a452   Env: pty harness (scripts/qa/s23f.py), 120x40, Linux
Steps: 1. Approve any Run ▸ action. 2. Read the toast. 3. Press Alt+Shift+J.
Expected (target.md 15.7): `Started <label> · Tools tab` / chord named as Alt+Shift+J.
Actual: `Job queued · M-Sh-J shows it`. The chord does work and the job appears in Tools with the output. Cosmetic: `M-Sh-J` is cryptic and the label is missing.

### QA-159: ICO whose embedded PNG is RGB (not RGBA) fails to render   [fixed]  severity: minor
Fix: when the `image` crate's ICO decoder rejects an entry ("The PNG is not in RGBA format!"), hexe extracts the largest PNG-compressed directory entry (`image::ico_png_entry`, offsets bounds-checked) and decodes it directly as PNG under the same caps — PNG decoding promotes RGB to opaque RGBA. A non-PNG ICO keeps its original error. Test: `render::image::tests::ico_with_an_embedded_rgb_png_renders`.
Item: R3 (decoders)   Build: 8290301   Env: pty harness (scripts/qa/r3d.py ok.ico), 120x40, Linux
Steps: 1. Serve an `.ico` made by Pillow from an RGB image (one 16x16 PNG-compressed entry). 2. Proxy › HTTP history, select it, `Alt+R`.
Expected: the icon is drawn, or the failure is a clean fallback with a short reason.
Actual: falls back with `⚠ Image failed: image is corrupt or cut short: Format error decoding Ico: The PNG is not in RGBA format! · showing Decoded…` and a hex dump. RGBA and BMP-style ICOs (fixture `rgba.ico`, multi-size ICO) render. No crash, so this is a decoder-coverage gap in the `image` crate. The message is wrong (the file is not corrupt) and is clipped at 3 rows, which loses `showing Decoded body`.

### QA-160: Valid SVGs with a DOCTYPE entity list or a UTF-16 encoding get a misleading "bytes look like something else" note   [fixed]  severity: minor
Fix: (a) the classifier's doctype scan skips an internal subset `[ … ]` (`classify::doctype_end`) so the root `<svg>` after an entity list still decides — no entity is expanded; (b) `classify_with_charset` recognises UTF-16 markup through a UTF-16 BOM or a declared UTF-16 charset (ASCII-skeleton prefix only; magic bytes still win, so a raster image is never relabelled), and the SVG rasteriser decodes a UTF-16-BOM body (`svg::decode_svg_text`). The entity bomb / XXE SVGs now reach the SVG renderer and are refused with the SVG reason (`SvgError::Entities`), guard intact. Tests: `classify::tests::{doctype_entity_subset_still_finds_the_root,utf16_markup_is_classified_with_its_charset}`, `svg::tests::utf16_svg_rasterises_and_keeps_the_entity_guard`.
Item: R3 (SVG, classification)   Build: 8290301   Env: pty harness (scripts/qa/r3g.py doctype_ent.svg odd_utf16.svg entity_bomb.svg xxe.svg), 120x40, Linux
Steps: 1. Serve `image/svg+xml` bodies: (a) `<?xml ...?><!DOCTYPE svg [<!ENTITY ns_svg "...">]><svg ...>` (Illustrator and old Inkscape output has such lists), (b) the same SVG encoded as UTF-16 with BOM, (c) the entity bomb and an XXE (`SYSTEM "file:///etc/passwd"`). 2. Select, `Alt+R`.
Expected: the hostile ones (c) are refused (they are), with the SVG reason (`SVG failed: … refuses entities` and the source shown), and the benign ones (a, b) render or fail with the same SVG-specific reason.
Actual: all four land in `Other · Decoded body` with `⚠ Content-Type says image/svg+xml; the bytes look like something else`. Safe: no entity was expanded, no file read, no stall (checked with an origin log). But the user is told the server lied, when the document is an SVG hexe declines. Plain `<!DOCTYPE svg PUBLIC …>` without `[ ]` renders fine.

### QA-161: Picture in a very short Response pane shows only the header row, with no picture, footer or hint   [fixed]  severity: minor
Fix: when the picture area is too short to hold a footer and any picture (one row left), the Render view draws a one-line hint on that row (`draw::short_pane_hint`): the picture's own size, then — while it fits — `too short here · {render.toggle} for raw` (whole parts dropped, never cut). Test: `render_view::tests::a_short_pane_hints_instead_of_a_blank_picture`.
Item: R3 (render.md §7, UX review request 8, "too small to draw")   Build: 8290301   Env: pty harness (scripts/qa/r3k.py), 60x16, sixel and halfblocks, Linux
Steps: 1. Proxy › HTTP history, a 640x480 PNG, `Alt+R`. 2. Resize the terminal to 60x16 (the minimum).
Expected: a note such as `640 × 480 px · too small here · Alt+R shows the raw response` (the fold in the UX review), or at least the footer.
Actual: the Response pane (2 inner rows) shows `Image · Image ▸` and a blank row. Nothing says there is a picture or why it is not drawn. It recovers when the window grows. Known gap (request 8 is a fold), filed so it is tracked.

### QA-162: SVG with `width="1e9"` or `100000` reports an absurd "own size" in the footer   [fixed]  severity: minor
Fix: the SVG's reported own-size (`PixelPage::source`) is clamped to `svg::MAX_REPORTED_SIDE` (the image render limit, 16384 px); the raster itself was already fitted to `SVG_RASTER_SIDE`. Test: `svg::tests::huge_declared_size_is_clamped_in_the_footer`.
Item: R3 (footer)   Build: 8290301   Env: pty harness (scripts/qa/r3g.py hugesize.svg hugesize2.svg), Linux
Steps: 1. Serve an SVG `width="1e9" height="1e9" viewBox="0 0 200 100"`. 2. `Alt+R`.
Expected: no stall, picture fitted. (Passes: instant, 78 MB RSS.)
Actual: the footer reads `SVG · 1000000000 × 1000000000 px · builtin · halfblocks ▸` (the declared size, 57 cells, so the right edge is exactly filled). Harmless and truthful, but a width/height over the 16384 px render limit could be shown as `huge` or capped. Cosmetic.

## V5 / V4 hands-on (build 71a532d, pty harness scripts/qa/v5*.py, 80x24 / 60x16 / 100-220 wide, Linux)

Passed without issue: Markdown / Markdown folder / JSON export (All, Filtered, Selected, status chips, Evidence off, Redact), 0600 files and 0700 folders, redaction of Authorization / Cookie / X-Api-Key / Set-Cookie (incl. folded continuation line) in both Markdown forms, hostile-text escaping (no raw HTML, links, images, fake headings; stored fences re-emitted and closed; mermaid fence loses its language; bidi / ZWSP / ESC bytes shown as escapes), Replace confirms (file and folder; Esc and Enter keep the old file; `y` replaces), symlinked file / dangling link / link as export folder / link inside the folder (all refused, nothing written, target untouched), symlinked parent followed, missing parents created 0700, unwritable dir, path is directory / fifo / /dev/null / `/`, over-long name, round-trip export -> import -> export byte-equal (modulo exported_at), re-import refused with "nothing changed" (count unchanged), renumbering of huge / taken `F-n`, evidence-off JSON refusal, 31 MiB blob import/export (RSS <= 120 MB, UI stayed responsive), 283 MB file and 100000-deep nesting refused, merge (copy, repeat = "already has", Cancel-default delete confirm, Del/Y deletes), dismiss pair / `+ n more` / links by mouse, dismissal persisted across kill -9 and restart, palette "Dismiss notice or duplicate hint" off a hint row leaves pairs alone, resize mid-dialog down to 3x10 and up to 200x60 (no panic, terminal fine), every chip / box / path / button by mouse, hover on chips and links.

### QA-163: Import error for a bad blob shows only `blob <64 hex>:` and the reason is cut off   [fixed]  severity: minor
Item: V5 (import errors)   Build: 71a532d   Env: pty harness scripts/qa/v5d.py + v5w.py, 80x24, 60x16 and 220x30, Linux
Steps: 1. Import a hexe.findings/v1 file whose blob bytes do not match the hash (or a blob not referenced by any evidence, or one larger than 32 MiB). 2. Read the dialog.
Expected: the reason (`bytes do not match the hash`, `not referenced by any evidence`, `too large`) is readable, at least at 80x24.
Actual: `Not imported · blob` + `937395ef…c35:…` -- the 64-hex key fills the second line and the two-line cap truncates the reason with `…`, at every width tried (even 220). The user cannot tell tampering from an oversize blob. The 32 MiB per-blob cap is also not in docs/FINDINGS.md (only the 256 MiB document cap is).
Fix: a bad blob is named by its first 12 hex digits, then the reason (`Not imported · blob 937395ef0c1a… does not match its hash`, `… is not used by any evidence`, `… is over 32 MiB`, `… is not base64`, `… is not a SHA-256 key`); the 32 MiB per-blob cap is in docs/FINDINGS.md. Tests: `findings::json::tests::blob_errors_lead_with_a_short_key_then_the_reason`, `findings::tests::blob_import_errors_read_in_full_at_60x16` (+ snapshot `findings_import_error_blob_60x16`).

### QA-164: Import "data error at line N column M" names no field or reason   [fixed in 8f1b24b5]  severity: minor
Item: V5 (import errors)   Build: 71a532d   Env: pty harness scripts/qa/v5d.py, 80x24, Linux
Steps: 1. Import a file with `"severity": "ultra"` (or `"origin": {"kind": "manual"}`, or a file saved with a UTF-8 BOM). 2. Read the error.
Expected: which field / value is wrong (as for `finding 0: invalid reference URL: ...`).
Actual: `Not imported · not a findings document (data error at line 56 column 4)` -- the position is the end of the object, so it does not even point at the field; a BOM gives `syntax error at line 1`. Hand-edited or older exports are hard to fix.

### QA-165: `~user/...` is not expanded and relative export paths silently land in hexe's launch directory   [fixed]  severity: minor
Item: V5 (Path row)   Build: 71a532d   Env: pty harness scripts/qa/v5h.py, Linux
Steps: 1. Export Markdown with Path `~root/x.md`, then with Path `rel.md`. 2. Look in the directory hexe was started from.
Expected: `~user` expanded or refused; a relative path resolved visibly (or refused) as the dialog says "~ is your home".
Actual: both exports succeed; a literal directory `~root/` (0700) and `rel.md` are created in the launch cwd. The toast only echoes the typed path, so the user cannot tell where the report went (and a repo checkout can end up with a stray report containing evidence).
Fix: the typed path is resolved before it is sent (`~`/`~/` expanded, a relative path made absolute against the launch directory with `std::path::absolute`), so the toast, the errors and the Replace confirm show where the file really is (`~/…` under home); `~name/` is refused in the dialog (`~root/ is not supported · use ~/ or a full path`), and with a relative path typed the Path help reads `Relative to <launch dir> · ~ is your home`. Test: `findings::tests::export_paths_are_absolute_and_tilde_user_is_refused`.

### QA-166: Replace confirm cuts the path from the right, so the file name is lost   [fixed]  severity: minor
Item: V5 (Replace confirm)   Build: 71a532d   Env: pty harness scripts/qa/v5c.py / v5e.py, 120x40, long home path
Steps: 1. Export to a path that exists, with a long absolute home directory.
Expected: like the error lines (docs/FINDINGS.md: "a long path cut from the left so the reason stays"), the tail of the path (the file / folder) stays visible.
Actual: `/home/user/.../agent-a04c1ef` / `05510d9…` -- the dialog title names the file, but the body path ends in `…` after the middle of the directory chain.
Fix: the Replace confirm (file and folder) shows the path with `~` and cuts it from the left to 60 cells, so the file or folder name stays. Test: `findings::tests::the_replace_confirm_keeps_the_file_name`.

### QA-167: OS error wording in export / import dialogs is raw   [fixed in 8f1b24b5]  severity: minor
Item: V5 (errors)   Build: 71a532d   Env: pty harness scripts/qa/v5d.py + v5h.py, 80x24, 60x16
Steps: 1. Import `/nonexistent/x.json`. 2. Export into a read-only directory.
Expected: plain text such as `no such file` / `permission denied`.
Actual: `/nonexistent/x.json: entity not found` (Rust ErrorKind text) and `~/ro/x.md: Permission denied (os error 13)` / `File name too long (os error 36)`. Wrapped at 60x16 the `(os error 13)` splits across lines. Cosmetic.

### QA-168: V4 wording: `+ 1 more possible duplicates`, `1 asset go with it`, truncated menu label   [fixed]  severity: minor
Item: V4 (hints / merge)   Build: 71a532d   Env: pty harness scripts/qa/v5o.py, v5s.py, 120x30 and 200x40
Steps: 1. Make 5 similar findings, select the newest (hints show 3 + `+ 1 more`). 2. Press `m` on a hint and read the delete confirm. 3. Right-click the Title row of Detail.
Expected: `+ 1 more possible duplicate`; `1 asset goes with it`; a full menu label.
Actual: `+ 1 more possible duplicates`; delete confirm reads `Only evidence was copied · 1 asset go with it`; off a duplicate row the menu shows `Merge evidence into d…  select a possible duplicate` (label cut to make room for the reason).
Fix: `+ 1 more possible duplicate` in the singular; `goes with it` for one singular item (`its text`, `1 tag`, `CVSS`), `go` otherwise; off a duplicate row the disabled menu item is `Merge evidence…` (`select a possible duplicate`). Tests: `findings::tests::duplicate_wording_singular_and_short_menu_label`, the corrected `lost_on_delete` assertions.

### QA-169: Imported findings get no duplicate hints (not even on selection)   [fixed]  severity: minor
Item: V4 (hints) x V5 (import)   Build: 71a532d   Env: pty harness scripts/qa/v5l.py, 120x30
Steps: 1. Import a file holding three near-identical findings (titles differ by one word, same host and parameter). 2. Select each.
Expected (question for the spec owner): some hint after importing near-duplicates, since a hand-over file is where duplicates arise; or documented as "hints only on create and edit".
Actual: no `Possible duplicate` rows until one of them is edited; after a restart hints are also gone until an edit (dismissals do persist: verified after kill -9).
Fix: opening a finding in Detail sends the same `DuplicateProbe` as an edit, after the same 400 ms debounce (arrowing through the list probes only where it stops; a cached list shows meanwhile); an import drops every cached hint and the open finding asks again, a delete drops the deleted id's. UX §15 updated. Test: `findings::tests::opening_a_finding_asks_for_duplicates` (fresh tool, no edit). The import summary (`2 look like duplicates`) stays a fold (§17 request 25).

### QA-170: Cancelling the undo guard drops the undo entry; the next Ctrl+Z says "config.toml changed meanwhile"   [fixed]  severity: minor
Item: J5 (Ctrl+Z, §5.4 guards)   Build: 400ccf1   Env: pty harness scripts/qa/j5i.py U, 80x24, Linux
Steps: 1. Mouse › Hover highlight off (A). 2. Proxy › Verify upstream TLS: Space, confirm the guard (B, `false`). 3. `Del` on it (C, reset, no guard). 4. `Ctrl+Z` (undo C): the "Stop verifying" guard opens; `Esc` cancels. 5. `Ctrl+Z` again.
Expected: the cancelled undo stays on the stack (the next `Ctrl+Z` asks again), or at least the next undo reaches A.
Actual: the entry was popped when the guard opened. The second `Ctrl+Z` pops B, whose `expect` (`false`) no longer holds, and toasts `! Not saved · config.toml changed meanwhile` although nobody touched the file. A is unreachable by one more press; the user cannot tell why.
Fix: an undo whose guard opens keeps its entry with the question; Cancel puts it back on the stack (the next `Ctrl+Z` asks again), so no stale `expect` is reached. Test: `settings::tests::qa::undo_onto_an_unsafe_value_asks_again` (extended: cancel, ask again, confirm).

### QA-171: Ctrl+Z after `Del` on an unknown key does nothing and says nothing   [fixed]  severity: minor
Item: J5 (unknown keys, undo)   Build: 400ccf1   Env: pty harness scripts/qa/j5i.py Q3, 80x24
Steps: 1. Config with `[mouse] bogus = 1 # x`. 2. Settings › Mouse, select the `bogus  ! unknown key` row, `Del` (toast `Reset bogus · ^Z undoes`). 3. `Ctrl+Z` (also a second time).
Expected: the key comes back, or a toast says why not (re-adding an unknown key adds a loader warning, which the dry-run refuses).
Actual: no toast at all (not `Undid …`, not `Nothing to undo`, not `Not saved …`), file unchanged. The reset toast promised `^Z undoes`.
Fix: an undo the dry run refuses toasts why (`Not undone · bogus is an unknown key`; for a known key the loader's message) and is dropped, since it can never apply to the file as it is, so the next `Ctrl+Z` reaches the change before it. Test: `settings::tests::undoing_the_reset_of_an_unknown_key_says_why_not`.

### QA-172: A read-only (0444) config.toml, or a symlink to one, is rewritten without a word   [fixed]  severity: minor
Item: J5 (write path: permissions, symlink)   Build: 400ccf1   Env: pty harness scripts/qa/j5i.py C3, Linux
Steps: 1. `chmod 444 config.toml` (also: `config.toml` -> a symlink to a 0444 file). 2. Settings › Mouse › Hover highlight: Space.
Expected: `Not saved · permission denied` and the pane's `· read-only (permission denied)` state, as for a read-only `--config-dir` (that case works: scripts/qa/j5i.py C4). `chmod -w` is how a user locks a config.
Actual: `Saved Hover highlight · ^Z undoes`; the content is replaced by the atomic rename (mode stays 0444, so the lock looks intact afterwards). Undo also rewrites it.
Fix: the write refuses a target without write permission (also behind a symlink) before the atomic rename: `Not saved · config.toml is read-only`, and the pane title reads `· read-only`. Render's *Save as default* takes the same path. Tests: `config::edit::tests::a_read_only_file_or_a_link_to_one_is_not_rewritten`, `settings::tests::a_read_only_file_titles_the_pane_read_only`.

### QA-173: Typing into a Settings text field costs ~70 ms per key, so a 200-character burst takes ~5 s to show   [fixed]  severity: minor
Fix: each keystroke ran the whole-config loader dry run (`live_check` → `check_candidate_file`). The typed character always showed at once; only the inline validation did the costly run. It is now debounced (`LIVE_DEBOUNCE` 150 ms, via the existing `deadline`/`on_tick` timer), so a 200-key burst does at most one dry run when typing settles. Tests: `settings::tests::typing_defers_the_loader_dry_run` (asserts zero dry runs during the burst, one after), existing live-validation tests tick first.
Item: J5 (text input, live loader message)   Build: 400ccf1 (debug build, 2.3 GB box)   Env: pty harness scripts/qa/j5g.py, Collaborator › Server URL, 80x24
Steps: 1. Open the Server URL editor. 2. Send 40 characters in one write, then 200.
Expected: characters appear at once (a bracketed paste of 1000 does: 0.3 s).
Actual: 40 chars took 2.95 s to appear, 200 chars 4.8 s (and a 14-character burst was still empty after 0.8 s). It reads like one full loader dry-run per keystroke; debug build only measured, so please confirm in release. Keys typed fast (key repeat, a terminal without bracketed paste, `xdotool`) lag behind the user.

### QA-174: Settings saves Collaborator server URLs the client will reject; the loader does not catch them   [fixed]  severity: minor
Item: J5 ("same validation as load") x K-series   Build: 400ccf1   Env: pty harness scripts/qa/j5g.py
Steps: 1. Collaborator backend `interactsh`. 2. Set Server URL to `ftp://x`, or to `http://evil.com\@127.0.0.1`.
Expected: refused with the loader's message, or at least a warning.
Actual: `Saved · applies on next start` for both; at the next start OAST is off (`bad [collaborator] config`: scheme must be http or https / credentials not allowed). Note the second one also slips past the plain-http guard (it reads the host as 127.0.0.1) while the client rejects it, so there is no bypass, only a saved-but-dead value.
Fix: `hexe_core::oast::interactsh::server_url_problem` is the client's own `Endpoint::parse`; the loader turns a refused `[collaborator] server_url` into a warning, so Settings' dry run (live and on Enter) refuses `ftp://x` and `http://evil.com\@127.0.0.1` inline with the client's reason. Tests: `oast::interactsh::tests::server_url_problem_is_the_clients_check`, `settings::tests::collaborator_server_urls_use_the_clients_check`.

### QA-175: Service says `● in scope`, the run confirm says `localhost is not in scope`   [fixed]  severity: minor
Item: S5 (scope gate) x S3 (Run ▸)   Build: 400ccf1   Env: pty harness scripts/qa/s5c.py (first version), 120x40
Steps: 1. Scope has `127.0.0.1` only. 2. Import an nmap scan whose host is `127.0.0.1` with hostname `localhost` (user). 3. Select an HTTP service (detail: `Scope ● in scope`), Run ▸ ffuf. 4. Same service: Replay (after Run anyway) -> `Nothing to replay · 5 not in scope`.
Expected: the service badge and the actions agree, or the confirm says why (`the action targets the name localhost`).
Actual: the badge uses the IP, actions and replay use the best name, so a service marked in scope asks `Out of scope · run ffuf`, and its stored URLs are all out of scope. Correct by the rules, confusing on screen.
Fix (the confirm says why; the gate is unchanged): when the address is in scope but the name the action targets is not, the scope-override confirm reads `app.test is not in scope. The action targets that name; only 192.0.2.10 is in scope. …`. The gate itself still checks the name on its own: a validated name never inherits its scanned address's verdict, since the tool resolves it again at run time (core test `scope_gate_checks_ip_and_hostname`). Test: `run::tests::an_out_of_scope_name_on_an_in_scope_address_says_which`.

### QA-176: Invalid or capped ffuf hits vanish without a count   [fixed in c0e0bdb1]  severity: minor
Item: S5 (URLs row, hostile output)   Build: 400ccf1   Env: pty harness scripts/qa/s5k.py weird / n12000, 120x40
Steps: 1. Fake ffuf reports 16 entries: ESC/RTL/NUL in paths, a 100 KB path, userinfo URLs, `javascript:`, `//evil`, `http://LOCALHOST:port/UP`, bad status. 2. Or 12 000 plain hits.
Expected: the URLs row/detail says how many were dropped (`2 of 16 kept`, `10 000 cap`), like the confirm does for the 500 cap.
Actual: `URLs (2)` / `URLs (10000)` with no hint. The hostile ones are dropped safely (no raw control byte reached the terminal: `ctl 0`, no OSC 52 / title in the output), but a legitimate upper-case host is dropped the same way, and the list is sorted as text (`/p0 /p1 /p10 /p100`).

### QA-177: Status bar `N in history` counts ffuf replay rows while Proxy › HTTP history is empty   [fixed in L12]  severity: minor
Item: S5 (replay into Logger)   Build: 400ccf1   Env: pty harness scripts/qa/s5n.py, 120x40
Steps: 1. Replay 4 ffuf hits. 2. Read the status bar (`4 in history`), then open Proxy › HTTP history.
Expected: the counter matches the list it sits next to, or says `4 logged`.
Actual: the bar says `4 in history`, Proxy shows `No traffic yet` (the rows are tool:ffuf in Logger only). The confirm and the URLs hint carefully say "Logger" to avoid exactly this mix-up.
Fix (L12): the status-bar count is the whole store (every tool's rows), so it now says `N logged`, not `N in history` — it names the Logger it matches, not Proxy history (`ui::status_bar`). Tests updated (`ui::tests`, `engine::tests`).

### QA-178: Stored job command for a `secret_env` action shows `NXC_SECRET='«redacted»'`, not `«cred:<label>»`   [fixed]  severity: minor
Item: S6 (stored argv/display)   Build: cf362e4   Env: pty harness scripts/qa/s6q.py, 200x60, Linux, HEXE_KEYCHAIN=memory
Steps: 1. Credential `alice-pw`; action with `secret_env = "NXC_SECRET"`. 2. Run via Run > `nxc: env login with` > alice-pw. 3. Compare the run dialog with Tools > Jobs > Output.
Expected: dialog and stored command both show `NXC_SECRET='«cred:alice-pw»'` (target.md section 16, docs/CONFIG.md "shown and stored as").
Actual: dialog shows `«cred:alice-pw»`; the stored command line shows `NXC_SECRET='«redacted»'` (the generic redactor wins). Secret not leaked; the label is lost and the two views disagree.
Fix (S7): the stored argv and display command mask inline secrets as before, but keep the credential arguments and the `secret_env` variable as `«cred:<label>»` / `«cred-file:<label>»` (`JobRequest::shown_redacted_spec`), so the Jobs output and the run dialog agree. Test: `jobs::manager` `secret_env_is_stored_with_its_label`.

### QA-179: Pasted CR/LF in the secret field are silently dropped, so the stored secret differs from what was pasted   [fixed]  severity: minor
Item: S6 (form validation)   Build: cf362e4   Env: pty harness scripts/qa/s6c.py / s6d.py, 80x24
Steps: 1. Add credential, paste `pw\r\nzz` (bracketed paste) into Password. 2. Save.
Expected: refusal naming the field ("secrets may not contain line breaks"), or at least a toast that line breaks were removed.
Actual: field shows 4 bullets, saves without a word; the stored secret is `pwzz`. A multi-line paste (e.g. a key body) becomes a wrong secret with no hint. (The over-2048 paste is refused clearly: "longer than 2048 characters . not pasted".)
Fix (S7): a paste into the secret field that holds a line break (or another control character) is refused with `password may not contain line breaks · not pasted` and nothing is inserted. A stored secret with a line break is also refused for `{creds.file}` delivery at submit (tools read the file line by line). Tests: `target::tests::s7::qa179_a_pasted_line_break_is_refused`, core `s7_smb::a_multi_line_secret_is_refused_for_file_delivery`.

### QA-180: A secret that a tool prints with every byte percent-encoded is not scrubbed from output   [fixed]  severity: minor
Item: S6 (scrubbing)   Build: cf362e4   Env: pty harness scripts/qa/s6q.py, fake nxc echoing forms of the secret
Steps: 1. Secret `CaNaRy-Zx9-s3cr3t`. 2. Fake tool prints it raw, base64, hex, `alice:secret` base64, in a URL (all scrubbed to `«cred:...»`) and as `%43%61%4e%61%52%79%2d...`.
Expected: docs/CONFIG.md lists "percent-encoded (`%XX` either case)" forms as scrubbed.
Actual: the all-bytes `%XX` form appears in clear in the job Output (and so in stored raw output). Only reserved-character encoding seems covered. Either extend the scrubber or narrow the doc sentence.
Fix (S7): the scrub list also holds the every-byte `%XX` form in both cases (CONFIG.md says so). Tests: `creds::deliver` `scrub_covers_fully_percent_encoded_secrets`, core `s7_smb::a_stored_password_goes_through_a_file_and_is_scrubbed`.

### QA-181: Delete credential dialog body is truncated and touches the border   [fixed]  severity: minor
Item: S6 (list dialogs)   Build: cf362e4   Env: pty harness, 80x24 and 110x30
Steps: 1. Select a credential, press Del.
Expected: the "Its secret is removed from the OS keychain. Actions that ..." sentence wraps inside the dialog padding.
Actual: one line `┃Its secret is removed from the OS keychain. Actions tha…┃`, ellipsised and flush against both borders; the second half of the sentence is never readable.
Fix (S7): the Delete credential dialog's message is paragraphs, word-wrapped inside the padding. Test: `target::tests::s6::fixes::qa181_delete_dialog_wraps`.

### QA-182: Shift+Delete on a selected secret deletes it instead of refusing; empty-state shows `(unbound) checks again` behind a form   [fixed]  severity: minor
Item: S6 (secret field, unavailable state)   Build: cf362e4   Env: pty harness scripts/qa/s6f.py / s6i.py
Steps: 1. In the form, type a secret, Ctrl+A, Shift+Delete (legacy cut). 2. Separately: keychain unavailable (`HEXE_KEYCHAIN=none`), open Edit on a row, read the list behind the form.
Expected: 1. cut is refused with "Secrets are never copied" and the secret stays. 2. the hint reads `r checks again`.
Actual: 1. the whole secret is erased (nothing reaches the clipboard, so no leak, but it is data loss on a cut chord). 2. the empty-state line renders `(unbound) checks again` while the modal is open (binding looked up in the modal's context).
Fix (S7): 1. Shift+Delete (legacy cut) and Ctrl+Insert (legacy copy) in the secret field are refused like Ctrl+X/Ctrl+C (`Secrets are never copied`), the secret stays. 2. The Credentials list behind a form draws its teaching lines with the list's own key chain (`r checks again`). Tests: `target::tests::s7::qa182_shift_delete_does_not_erase_the_secret`, `target::tests::s6::fixes::qa182_teaching_lines_name_the_list_key_behind_a_form`.

### QA-183: An SMB run truncated by the nxc-text parser's line cap is silently dropped, with no indication anywhere   [fixed, S7 follow-up]  severity: minor
Item: S7 (nxc-text parsing, truncation)   Build: 679c8cd   Env: pty harness scripts/qa/s7c.py huge, 130x40, HEXE_KEYCHAIN=memory, fake nxc
Steps: 1. Run an SMB action (e.g. "nxc: SMB signing check") against a fake nxc that prints 400 000 filler `SMB <ip> <port> <name> [*] filler...` lines before the real host-info banner line. 2. The job finishes (exit 0, "done", `Output` tab shows the real banner in the last lines kept). 3. Look at the Service detail pane.
Expected: either the banner (seen by the parser before its 200 000-line cap) is kept, or the service detail shows some "(cut)" / "results truncated" hint the way the shares list already does (`N listed (list cut)`, `crates/hexe-tui/src/tools/target/services/render.rs` shares-list case) so the user knows a real result exists further down the raw output than the parser read.
Actual: `parse_nxc_smb_with` (`crates/hexe-core/src/tools/nxc.rs`) sets `SmbResult::truncated = true` once the 200 000-line cap (`NxcLimits::max_lines`) is hit, but that endpoint-level `truncated` flag is never read anywhere: `SmbResult::is_empty()` (`crates/hexe-core/src/assets/smb.rs:119`) does not consider it, so a truncated-and-otherwise-empty result is treated as empty and dropped before it ever reaches a `SmbRecord`/`SmbSummary`. No "SMB ·" block appears in the Service detail at all, the Run row shows success, and there is no toast, no "(cut)" marker, nothing distinguishing this from "nxc printed nothing useful" — the only way to notice is to scroll the raw `Output` tab yourself. A heavily verbose real `nxc` run (e.g. `-v`/debug chatter before its summary line) could hit this silently. Not a blocker: raw output is always kept and correct, and the common built-in actions' own output is far under 200 000 lines.
Fix (S7 follow-up): `SmbResult::is_empty()` is false for a cut result, so a run the line cap stopped before its banner is kept and filed; `SmbSummary::cut` holds the newest cut run and the Service detail draws `Output  (cut) · job #N hit a parser cap · its raw output is in Jobs` (warn) inside the SMB block, Jobs › Results ends the line with `(cut)`. Tests: `tools::nxc::tests::qa183_a_result_cut_before_its_banner_is_kept`, `assets::smb::tests::a_cut_run_is_not_empty`, `target::tests::s7_ux::qa183_a_cut_run_is_shown_not_dropped`, `tools::jobs::render::tests::smb_result_line_uses_the_session_words`.


## Launch-readiness audit: nmap and ffuf, end to end (build 95e88adf, pty harness scripts/qa/L*.py, fakes on PATH only)

### QA-184: Import errors lose the reason: the one-line dialog/status text is cut with `…` at every terminal size   [fixed in c0e0bdb1]  severity: major
Item: S2 (nmap import, error wording)   Build: 95e88adf   Env: pty harness scripts/qa/L4.py, 80x24 and 200x24, Linux
Steps: 1. Target › Services, `i`, import a scan that was cut short (nmap killed: file stops before `</nmaprun>`), a missing path, or a 400 MB file. 2. Read the dialog and the status bar.
Expected: the reason and what to do (the common case is an interrupted scan: "scan file ends early, re-run nmap or use -oG").
Actual: dialog line is fixed at ~62 cells: `Cannot parse nmap output: malformed XML at byte 2564: syn…`, `Cannot parse nmap output: unexpected end of document; not…`, `No file at /home/user/.../qa/fx/nonexistent.xml` with the tail cut, `Scan file is too large (419431857 bytes; the limit is 268…`. The status bar repeats it cut at `cannot parse nmap output…`. At 200 columns the dialog is the same width, so the full text is shown nowhere. Sizes are raw bytes, not MiB.
Fix idea: wrap the error in the dialog (2-3 lines), cut paths from the left, say `scan looks unfinished (file ends early)` for EOF/unexpected-end, show MiB.

### QA-185: A scan run from hexe (Tools › Run a tool › nmap) never reaches Target › Services   [fixed in c0e0bdb1]  severity: major
Item: S2/S4 (nmap run, results)   Build: 95e88adf   Env: pty harness scripts/qa/L15.py, 80x24, fake nmap on PATH printing real.xml for `-oX -`
Steps: 1. Alt+Shift+J, `n`, nmap, target 127.0.0.1, Review, Run. 2. Job ends `✓ done`, Results show 6 results (host/port rows). 3. Go to Target › Services.
Expected: a one-step way to put the result in Services (button/auto-import/`Add to Services`), or at least a hint.
Actual: Services still says `No scanned hosts yet · Import an nmap scan · i`. docs/CONFIG.md confirms ("results show in the job and are not merged into the services"). The only workaround is to re-run `nmap -oX file` outside hexe and import it. Also: the job Output pane is the raw XML (no human nmap output because `-oX -` replaces it), the Results rows drop `tunnel=ssl` (`443/tcp  http nginx`, Services shows `ssl/http`), and the form offers no ports/scripts/-Pn/-p- (fixed `-sV -T4 --top-ports 1000`).

### QA-186: Discovered ffuf URLs are inert text: no per-URL selection or action, and they never reach the Site map   [fixed, L6]  severity: major
Item: S5 (URLs row, result to request)   Build: 95e88adf   Env: pty harness scripts/qa/L9.py + L23.py, 80x24
Steps: 1. Run ffuf from a service; select `URLs · 3`; Tab into the detail. 2. Down/Enter/left-click/double-click/right-click on `/robots.txt`. 3. Replay through hexe, then `Show in Site map` on the service.
Expected: each hit selectable (Enter = send to Recast, Ctrl+I = Intruder, copy URL, add to scope/finding).
Actual: nothing happens on any key or click; right-click opens the SERVICE menu (its `Copy URL` copies the service root, `Send example request` sends `GET /`). The only ways from a hit to a request are (a) Replay (all hits, to Logger as tool:ffuf, then select in Logger and Ctrl+R: that works and gives `GET /admin`, `Host: localhost:PORT`, http) or (b) retyping. `Show in Site map` after the replay says `Not in the site map yet · browse it first`, so found paths do not appear in the tree either.
Fix (L6): `Enter` on `URLs · N` opens the discovered-URL table (target.md §15.23): per-URL selection by keys and mouse, `Enter`/`Ctrl+R`/double click to Recast (`Action::SendUrlToRecast`), `Ctrl+I` to Ritual, a row menu with Copy URL, Show in Site map, Create finding from this, Replay selected…; filter, chips, grouping, sorts, marks. Found URLs are `◌` "not requested" site-map nodes, so Show in Site map works per URL before any replay. Tests: `tools/target/tests/l6.rs` (`the_row_menu_copies_sends_to_ritual_and_creates_a_finding`, `show_in_site_map_adds_a_not_requested_node`, `keys_and_mouse_in_the_app`), core `discovered_paths_are_nodes_without_requests_until_one_is_requested`.

### QA-187: ffuf progress is invisible while the job runs, and the finished Output is full of `\x0d\x1b[2K` escapes   [fixed, L2]  severity: major
Item: S4/S5 (progress in Jobs)   Build: 95e88adf   Env: pty harness scripts/qa/L14.py, 80x24; fake ffuf printing its banner and `\033[2K:: Progress: [i/4614] ...\r` once a second
Steps: 1. Run ffuf: common paths. 2. Alt+Shift+J, watch Output for 10 s. 3. Cancel (Del, y) or let it finish; read Output.
Expected: a live progress line (carriage return overwrites the line, ANSI stripped), or a progress count in the table.
Actual: while running the Output stays at the banner (`running · 7 lines` at 7 s and at 9 s: the progress has no newline so it is never flushed as a line); Duration is the only sign of life. When it ends the whole run arrives as one wrapped blob: `Duration: [0:00:05] :: Errors: 0 ::\x0d\x1b[2K:: Progress: [6/4614] :: Job [`... Cancel itself works (`■ cancelled`, output kept, `r` re-runs).
Fix: the runner treats `\r` as a carriage return (`tools::term::LineBuf`: only the last redraw that shows something is kept, so the pending line stays one redraw long) and hands an unfinished redrawn line over as `ToolEvent::StdoutLive`/`StderrLive`. The job manager strips CSI sequences from shown lines (`tools::term::strip_csi`; OSC and other control bytes stay for the escape model), parses ffuf's `:: Progress: [x/y] :: … req/sec :: Duration: [..] :: Errors: n ::` tolerantly (`jobs::parse_progress`; another format is just the line) and announces `JobEvent::Live` at most every 250 ms. The Jobs row shows `● 412/4614` (and `38 req/s · 0:12 · ETA 1:51` after the target when there is room), the Output header the whole progress, and Output ends with the line being redrawn. The raw capture a parser reads is unchanged. Tests: core `ffuf_progress_streams_live_and_output_is_clean`, `trailing_carriage_returns_leave_the_last_redraw`, `other_redrawn_lines_are_live_without_progress`, `carriage_returns_redraw_the_line_and_capture_stays_raw`; TUI `ffuf_progress_shows_in_the_row_and_the_output` (snapshots `jobs_progress` 80x24/200x60), `an_unknown_progress_format_shows_the_last_line`.

### QA-188: A finished or failed job is announced only while the Tools tab is open   [fixed, L2]  severity: major
Item: S4 (feedback)   Build: 95e88adf   Env: pty harness scripts/qa/L27.py, 100x24
Steps: 1. On Target › Services run ffuf (fake takes 12 s). 2. Stay on Target; poll the status bar every 250 ms for 17 s.
Expected: `Job #1 ffuf done · 3 URLs` / `failed (exit 2)` wherever you are.
Actual: only `Job queued · M-Sh-J shows it` (QA-146 wording) and then nothing; on the Tools tab the same run toasts `Job #1 nmap done · 6 results`. A failed or cancelled run (exit 2, unparseable JSON, no output file) is silent from Target; the only trace is the URLs count never appearing.
Fix: the Jobs panel (which gets every job notice whichever tab is shown) toasts every job that ends, not only those it submitted (`tools/jobs/notify.rs`): `ffuf: common paths done · 37 URLs`, `… failed (exit 2)`, `… cancelled`, `… done · no output file` / `output not readable` (warn), with ` · M-Sh-J shows it` when it fits the 44-cell budget; otherwise the tool's name keeps the key (`ffuf done · 37 URLs · M-Sh-J shows it`, new `AppRequest::ToastFit`). No key on the Tools tab. Ends within 2 s of each other share one summary toast (`5 jobs done`, `Jobs: 5 done · 1 failed`). The queued toast falls back to the tool's name the same way (`Queued ffuf · M-Sh-J shows it`, UX should-fix 11). Tests: `a_job_end_is_told_on_any_tab`, `on_the_tools_tab_the_end_toast_has_no_key`, `many_jobs_ending_together_share_one_toast`, `a_run_without_readable_output_says_so`, `the_hand_off_toast_fits_and_names_jobs_show`, `toast::first_fit_prefers_a_shorter_name_with_the_key`.

### QA-189: First run of ffuf needs hand-editing config.toml: no wordlist picker, Settings › Wordlists is read-only, nothing is auto-detected   [fixed, L3; arguments: L5]  severity: major
Item: S3/J5 (wordlist choice)   Build: 95e88adf   Env: pty harness scripts/qa/L19.py + L20.py, 80x24
Steps: 1. Fresh config (no `[wordlists]`). 2. Run ▸ ffuf: both rows say `no wordlist`; Enter opens `needs a wordlist ... Add this under [wordlists] in <path>/config.toml: common = "/path/to/common.txt"` with [Copy line]. 3. Settings › Wordlists.
Expected: a pentester's first ffuf run works in a few keystrokes (pick a file, or find /usr/share/seclists, /usr/share/wordlists/dirb/common.txt).
Actual: the page is `Wordlists · [wordlists] · read-only`, `Edit [wordlists] in config.toml`; docs/ux/settings.md promises `+ add wordlist`. The user must open an editor, find the config path, type a path, save, and the dialog does not mention Settings. Only the two fixed names (`common`, `raft-small-directories`) exist; a run cannot pick another list, extensions (`-e`), match/filter flags (`-mc`, `-fs`), a cookie/header or a rate limit; the confirm is yes/no only (no edit of the command).
Fix (L5, arguments): every run confirm has `[ Edit command… ]` (`e`), an argument-list editor (one field per argv element, no shell), checked with `ActionDef::with_args` and prepared again through every check (retargeting arguments and typed hosts scope-checked), remembered per project in `[settings.actions.edited]`; the built-in ffuf rows ship `-ac -t 40 -rate 100`. Tests: `target::tests::l5::*`, `target::args::tests::*`, `actions::tests::l5::an_edited_command_is_checked_like_the_definition`, `actions::edits::tests::*`.
Fix (L3): the `needs a wordlist` dialog offers `[ Use this list ]` with the first SecLists/dirb file found (existence checks only, off the UI thread), written as `[wordlists] <name>` through the J5 writer, and `[ Choose file… ]` (`c`, a path prompt checked off the UI thread); its garbled `in the config directory/config.toml` is gone and it points at Settings › Wordlists. Settings › Wordlists is editable (rows with `✓`/`! not found`, Enter edits, Del removes, `+ add wordlist`, `used by …`). With several usable lists the run confirm offers `[ Wordlist… ]` (`w`). Editing the arguments before a run is L5. Tests: `target::tests::l3::*`, `settings::tests::wordlists::*`, `dialog::tests::extra_buttons_are_reachable_by_keys_and_mouse_and_never_confirm`.

### QA-190: Imports silently skip what they cannot represent and still say `Imported`   [fixed in c0e0bdb1]  severity: minor
Item: S2 (nmap import, odd inputs)   Build: 95e88adf   Env: pty harness scripts/qa/L2.py, 80x24
Steps: Import (a) a scan with only down hosts or no hosts, (b) a host with no `<address>` or an address `not an ip`, (c) ports `99999` / `abc`, (d) a link-local host `fe80::1%eth0` with a MAC address.
Expected: `Imported · nothing changed · 0 hosts up in this scan` / `2 hosts skipped (no address)`.
Actual: (a)(b) `✓ Imported ... · nothing changed` (and an Imports entry `nothing changed`), (c) `Imported · 1 new host · 5 new services` with 2 of 7 ports gone, (d) the fe80 host is dropped (`1 new host · 1 new service` for a 2-host file). A scan that found nothing looks the same as re-importing the same data. Re-import of an identical file is correctly `Already imported · real.xml` (does not say `same contents`).

### QA-191: Wrong-format files get misleading errors   [fixed in c0e0bdb1]  severity: minor
Item: S2 (import, error wording)   Build: 95e88adf   Env: pty harness scripts/qa/L4.py
Steps: Import (a) nmap normal output (`-oN` / `.nmap`), (b) a UTF-16 XML (PowerShell `>` redirect), (c) a plain text file.
Actual: (a) `Cannot parse gnmap output: line 2: not a grepable nmap line` (it was never gnmap), (b)(c) `Not an nmap XML or grepable (-oG) file` for a file that is valid XML in another encoding.
Expected: (a) `This is nmap's normal output (-oN); hexe reads -oX or -oG`, (b) `UTF-16 text: save as UTF-8 or use -oX`.

### QA-192: The "exact command" shown before and after a run contains a literal `'{output_file}'`, and the host differs from the one the screens show   [fixed, L5]  severity: minor
Item: S3/S4 (command confirm, Jobs)   Build: 95e88adf   Env: pty harness scripts/qa/L7.py + L10.py, 80x24
Steps: 1. Run ▸ ffuf on `127.0.0.1:PORT` (host named `localhost`). 2. Read the confirm, then the job's Output header and the Jobs table.
Actual: confirm and job record: `$ .../ffuf -u http://localhost:PORT/FUZZ -w ... -o '{output_file}' -noninteractive` (the placeholder is shown, not the 0700 job path), the table's Target column says `127.0.0.1:PORT`, the service detail `URL http://127.0.0.1:PORT/`, Recast gets `Target https://127.0.0.1:8443` with `Host: localhost:8443`. Three spellings of one target in four places (QA-142/143 family).
Fix (L5): the confirm shows `{output_file}` as `<[jobs] temp_dir or $TMPDIR>/hexe-job-XXXXXX/output` (the real path but for the random part, which only exists once the job starts) with the note `hexe-job-XXXXXX: the job's private folder, made when it starts`; the job record keeps the placeholder (the directory is gone after the run). One spelling of the target: the name tools target (`target_name`: the best-ranked name when it validates), else the address, in the command (`{origin}` drops the default port: `-u https://www.example/FUZZ`), the confirm lead and the Jobs Target column (`www.example:443/tcp`), the service detail `URL` and Send example request to Recast (target `https://www.example`, `Host: www.example`). Tests: `actions::tests::l5::builtin_ffuf_targets_the_origin_with_calibration_rate_and_threads`, `actions::example::tests::names_ipv6_and_hostile_values`, `target::tests::l5::the_confirm_shows_the_output_path_the_origin_and_edit_command`, `target::tests::s5::example_request_opens_a_recast_tab_and_sends_nothing`.
Revised (L3/L5 review, user decision): Send example request to Recast connects to the scanned, scope-checked address (an IP literal target), with the name only in `Host`/SNI, so the name is never resolved at send time (`s5_actions::the_example_request_is_pinned_and_never_resolves_the_name`). The `$TMPDIR` fallback is shown unquoted.

### QA-193: The import toast compacts to `Imported · 10000 new`   [fixed in c0e0bdb1]  severity: minor
Item: S2 (toast)   Build: 95e88adf   Env: pty harness scripts/qa/L6.py, 80x24 and 200x24
Steps: Import a 5000-host scan.
Actual: `✓ Imported · 10000 new` at 80 and at 200 columns (new what? hosts+services summed). Small imports read `1 new host · 7 new services`.

### QA-194: Services polish at 80x24: TLS flag on a filtered port, CPE wraps mid-token, filter text cut to `Filter: zzzznom…`, Jobs/Findings stub rows   [parts 1,2,3,5 fixed in L12; part 4 open]  severity: minor
Item: S2/S5 (readability)   Build: 95e88adf   Env: pty harness scripts/qa/L1.py + L16.py + L8.py, 80x24
Actual: (1) `8443/tcp filtered https-alt ⚑` carries the TLS flag although the port was never probed (name guess). (2) Service detail wraps `cpe:/a:openbsd:opens` / `sh:9.6p1` mid-token. (3) With the chips on, the filter field shows `Filter: zzzznom…` (QA-103 family). (4) Expanding a service shows `Job runs · see Tools` and `Findings · see Findings`; both detail panes say `Not listed here yet · see Tools` and Enter does nothing, so after a run the user cannot see which job produced the URLs. (5) Logger has chips `proxy recast intruder` but none for the `ffuf` rows a replay writes.
Fix (L12): (1) `text::shows_tls` only flags a probed TLS service — an nmap `ssl` tunnel always, a name-only guess (`https`, `ssl/…`) only on an `open` port; a `filtered`/`closed` port no longer shows `⚑`. (2) `hang_wrap` breaks after a `:`/`/` when no space fits, so a CPE wraps at a token boundary. (3) the filter field shows a leading `…` when scrolled off the left. (5) a `ffuf` source chip (always-shown, `tool:ffuf`) is in the Logger filter. Tests: `services::text::tls_flag_shows_only_for_probed_tls`, `services::render::a_cpe_wraps_at_a_delimiter_not_mid_token`, logger snapshots + `chips_name_their_source_term`, services snapshots. (4) **Still open**: making the `Job runs`/`Findings` stub rows working links needs a per-service filter in the Jobs and Findings tools (larger surgery); left for a follow-up.

### QA-195: Context menu is drawn on top of the "Terminal too small" screen at 20x8   [fixed in L12]  severity: minor
Item: S3 (resize)   Build: 95e88adf   Env: pty harness scripts/qa/L25.py
Steps: Open the service menu (Alt+M), shrink to 20x8.
Actual: the menu (`▾ 13 more`) stays drawn over the too-small notice; at 60x16 the menu covers the tab bar (QA-81). No crash at 20x8, 3x10, 1x1 or 300x80; the layout recovers at 80x24.
Fix (L12): below the minimum size the Menu (and Palette/Help browsers) are no longer drawn over the "terminal too small" notice (a Dialog still shows, it may need an answer); the menu returns when the terminal grows back. `ui::render`; test `ui::tests::a_menu_is_hidden_over_the_too_small_notice`.

### Re-test summary (launch audit, 95e88adf)
QA-142 still reproduces (detail `Scope ● in scope`, Run asks `localhost is not in scope`; the confirm now explains it, QA-168). QA-143 by design. QA-144 reproduces (missing file and a directory as wordlist both give a normal confirm). QA-145 reproduces (raised to major). QA-164 reproduces (format string unchanged in findings/json.rs). QA-167 reproduces (`/nonexistent/x.json: entity not found`). QA-176 reproduces (`URLs (2)` for 16 hits, no count). QA-177 reproduces (`3 in history` with Proxy `No traffic yet`; Logger holds the rows). QA-146 reproduces (`Job queued · M-Sh-J shows it`).

### QA-196: Narrow Recast border drops the `M-K` key when the byte counts are long (position is not shortened first)   [fixed]  severity: minor
Item: C5 (narrow length caveats)   Build: b6f3612d   Env: tmux, 80x24 side by side (request pane 39 cols) and 140x40 with a 50 MiB body, Linux
Steps: 1. Recast, paste `POST /wrong HTTP/1.1` / `Host: …` / `Content-Length: 3` / body `hello=world`, at 80x24. 2. Read the request pane's bottom border. 3. Also: open a 50 MiB body request (Content-Length 52428800), type one byte at the end, 140x40.
Expected: editor.md §11 #3: the key goes last; the position is shortened before a keyed caveat is truncated, so `! Length 3≠11 · M-K` shows.
Actual: 1. `┗━ 5:12 · 77/77 B ━ ! Length 3≠11 · … ━┛` (key cut). 3. `205332:492 · 52429012/52429012 B ━ ! Length 52428800≠52428801 ·…` (key cut; Alt+K still works but the border no longer says so). The Missing case (`! No length · M-K`) is fine at 80x24.

### QA-197: HTTP/2 request without Content-Length gets one added on cast with no border/notice, and the editor rewrites `HTTP/2` to `HTTP/1.1`   [fixed, QA-tools]  severity: minor
Item: C5 (HTTP/2 request line, switch on)   Build: b6f3612d   Env: tmux 140x40, local capture server
Steps: 1. Recast tab, paste `POST /h2 HTTP/2` / `Host: 127.0.0.1:18081` / blank / `hello=world`. 2. Enable "Fix Content-Length on cast (this tab)". 3. Ctrl+Space.
Expected: per editor.md §11 #6 no missing-length warning for H2 is fine, but the cast should not silently change the request: either the switch leaves H2 alone or the border says `Content-Length: 11 added on cast` first.
Actual: no border text before the cast; the wire got `POST /h2 HTTP/1.1` with `Content-Length: 11` and the editor now shows `HTTP/1.1` and the new header (visible only afterwards). The same happens with the switch off for the request line (engine downgrade), so only the added header is C5-specific. With the switch off and Alt+K the header is added too (that one is explicit and fine).
Fix (QA-tools): `prepare_request` now leaves a framed request (HTTP/2/3) alone when the fix-on-cast switch is on — the switch only ever acts on what the editor also flags (`shown_mismatch` hides a missing length for H2), so no `Content-Length` is injected into an H2 request without warning. The wire downgrade of an `HTTP/2` request sent over HTTP/1.1 is now recorded on the history item (`HistoryItem::downgraded_h2`, set in the engine from the written version vs the wire protocol) and the request pane border says `sent as HTTP/1.1 · server did not offer h2` rather than letting the version change look silent. Tests: `recast::tests::the_length_switch_leaves_a_framed_request_alone`, TUI `a_wire_downgrade_from_h2_is_annotated_in_the_border`.

### QA-198: Job-output credential redaction is defeated by any non-CSI control sequence or character inside the secret (OSC, DCS, `ESC (B`, NUL, BS, C1, ZWSP, bidi)   [fixed, verified; residual 8-bit C1 and ESC cases are QA-206]  severity: major
Item: L2 (hostile/secret output; S6 redaction)   Build: 6d1287af   Env: PTY harness (scripts/qa/L2_h.py), 100x40, Linux, `HEXE_KEYCHAIN=memory`, fake `nxc` only, 127.0.0.1
Steps: 1. Store credential `alice-pw` (secret `CaNaRy-Zx9-s3cr3t`). 2. Target > Services > 445 > Run > `nxc: file login` with a fake nxc that reads the `{creds.file}` and prints the secret with one control sequence in the middle, e.g. `printf '%s\033]0;x\007%s\n' "${SEC:0:3}" "${SEC:3}"` (same for `\033Pq\033\\`, `\033(B`, `\000`, `\010`, U+009B, U+200B, U+202E). 3. Open the job's Output; then decompress `jobs.output` / `jobs.transcript` in `<project>/assets.sqlite` with `zstd -dc`.
Expected: the secret is masked as `«cred:alice-pw»` on screen and in stored output and raw output, as it is for the same secret split by a CSI colour code (`CaNa\033[31mRy..`), split mid-line across two writes, or followed by `\r` + `ESC[2K`, which all mask correctly.
Actual: screen shows `osc: CaN\x1b]0;x\x07aRy-Zx9-s3cr3t`, `nul: CaNa\x00Ry-Zx9-s3cr3t`, `bs: CaNa\x08Ry-Zx9-s3cr3t`, `charset: CaNa\x1b(BRy-Zx9-s3cr3t`, `c1: CaNa\u{9b}mRy-Zx9-s3cr3t`, `dcs: ...`, `zw: CaNa\u{200b}Ry-Zx9-s3cr3t`, `bidi: CaNa\u{202e}Ry-Zx9-s3cr3t`: the whole secret minus one escape. The decompressed stored `output` and `transcript` blobs (and so the raw capture) hold it verbatim (`CaN\x1b]0;x\x07aRy-Zx9-s3cr3t`). The matcher seems to run on text with only CSI removed; it should match on the same text that is shown/stored (skip every control/format character before matching, or mask what the display would hide). Secret pieces printed on separate lines or from the other stream (`tail: Ry-Zx9`) are partial substrings and not claimed here. No leak seen through argv, the command line (`-p '«cred-file:alice-pw»'`), or the pty stream for the plain, colour-split and progress-split cases.
Fix: one matcher for every stored and shown form (`jobs::redact`, behind `redact_str`/`redact_bytes`/`redact_cut_tail`, so raw output, transcript, shown lines and live lines alike). Secrets are matched on the bytes as written and on a normalised view without every escape sequence (CSI, OSC, DCS, APC, PM, SOS, two-byte `ESC` forms, and their C1 spellings), C0/C1 controls and Unicode format characters (Cf: ZWSP, ZWJ, bidi marks, BOM, …); a view match maps back to the raw span from the secret's first byte to its last, and the whole span (what sat in between too) is replaced; overlapping matches merge. The cut-tail rule works on the view too. Linear: one pass for the view (an unterminated string sequence keeps its body in the view and is never rescanned), KMP per secret. Tests: proptest `secrets_never_survive_anything_inserted` (any escapes/controls/format characters between any characters of a secret, whole and cut), `qa_198_splits_are_masked`, integration `a_secret_split_by_any_control_is_masked_everywhere` (raw output, transcript, shown and live lines).

## L1 / L4 hands-on (build 1bc8721d, scripts/qa/L14_*.py, fake nmap/ffuf only, 127.0.0.1, 80x24 and 200x60)

Re-test of QA-184, 185, 190, 191, 193, 176, 164, 167: all hold. 184 (full wrapped reason, kept muted while the path is edited, shared with the scope import), 185 (Tools-form nmap and NSE action jobs fill Services; NSE scripts merged, `tunnel=ssl` kept, `⚑ TLS`), 190 (`1 host skipped (zoned link-local IPv6 …)`, `2 ports skipped …`, toast `Imported +1 host +1 service · 3 skipped`), 191 (ffuf JSON / UTF-32 / empty / binary / `-oN` with and without hosts / cut XML all get their own advice; UTF-16 imports), 193 (`+5000 hosts · +5000 services`), 176 (`Last run kept 2 of 16 hits · 10 invalid · 4 for another host`, URLs natural-sorted `/a2` before `/a10`), 164 (enum and missing-field errors name the field; see QA-202 for what still does not), 167 (`No such file · …`, `Permission denied · …`). L1: one end toast per job on and off the Tools tab, `Jobs: 3 done · 1 not imported` (Warn) in a burst, the outcome head in Jobs › Results survives a restart, `[ Show in Services ]` by click and Enter at both sizes selects the import's hosts; a -9 killed nmap, an empty stdout, binary, ffuf JSON and a non-zero exit give failed / not-imported rows and no panic. A kill -9 of hexe during a 41 MB import leaves an empty, healthy project. Canary secrets (`pass=`, `smbpass=`, `creds.global=`) never reached the screen, Imports, the job command, the stored XML or any file under the data/log dirs (sqlite cells and zstd blobs decoded, scripts/qa/L14_scan.py), except the cases in QA-200 and QA-201.

### QA-199: Jobs › Results import head breaks words mid-word, repeats the reason, and the outcome falls off small panes   [fixed in 7d3ce33a]  severity: minor
Item: L1 (Jobs › Results head)   Build: 1bc8721d   Env: pty harness scripts/qa/L14_c.py / L14_m.py / L14_l.py, 80x24, 70x18, 60x16, Linux
Steps: 1. Tools > run nmap (fake) whose XML is cut off (or whose output is `-oN` text / ffuf JSON). 2. Select the job, open Results.
Expected: `Not imported · <full reason>` word-wrapped (docs/ux/target.md §15.22), shown once.
Actual: the reason appears twice: first the parser's `could not parse the output: cannot parse nmap output: the scan file ends ear/ly …` (3 rows, wrapped at the cell, `ear`/`ly`, `finishe`/`d`), then `Not imported · …` also cut mid-word (`finishe`/`d?`). At 70x18 the pane holds 6 lines so `Not imported …` is cut at its first line; at 60x16 it is not visible at all (only the parser line is), and the Results pane does not say it scrolls.
Fix: Jobs › Results puts the import outcome first, word-wrapped (breaks at spaces, then after a `/` in an over-long path, a hard break only for a single token without one; `jobs::render::word_rows`), then the button, then `No results`. A refused import's reason is said once: the parser's `could not parse the output: …` error is not repeated under it. On a short pane the outcome keeps its first line and the detail is cut with `…` (`cut_rows`), leaving rows for the button and the results head. Tests: `a_refused_import_head_reads_once_wrapped_at_words` (80x24, 70x18, 60x16; snapshots `jobs_results_refused_import_80x24`/`_60x16`), `word_rows_break_at_spaces_then_slashes`; `jobs_results_l1_*` snapshots updated for the new order.

### QA-200: NSE `--script-args` masking is a key deny-list: `pwd=` and `authpass=` values are stored and shown   [fixed in 7d3ce33a]  severity: minor
Item: L1/L4 (secrets, 6daf0f92)   Build: 1bc8721d   Env: pty harness scripts/qa/L14_f.py, 80x24
Steps: 1. Import (Target › Services › `i`) an nmap XML whose `args="nmap --script-args 'user=root,pwd=QAKn' 127.0.0.1"` (also `'http-aspnet-debug.path=/x,authpass=QAKr'`). 2. Look at the host's Imports list; read `imports.nmap_args` in `<project>/assets.sqlite`.
Expected: credential-looking values masked.
Actual: `nmap --script-args 'user=root,pwd=QAKn' 127.0.0.1` and `…authpass=QAKr'` are kept verbatim (visible in Imports and in the database). Masked correctly in the same run: `pass`, `passwd`, `password`, `smbpass`, `smbpassword`, `smbhash`, `snmpcommunity`, `creds.*`, `ldap.password`, `mssql.password`, `ssh.pass`, `wp-brute.pass`, `token`/`apikey`/`api_key`/`auth`, quoted and `{a=…}` forms, `--script-args=…`. A deny-list will always miss names; consider also masking every value whose key contains `pw`/`pass`/`auth`/`key`/`secret`/`cred`, or storing only keys.
Fix: `jobs::model::nse_secret_key` masks the value of every script argument whose name contains `pass`, `pwd`, `pw`, `secret`, `token`, `key`, `hash`, `cred`, `auth`, `community`, `cookie`, `session` or `bearer` (case-insensitive, any prefix), plus the whole name parts `pin`/`psk`/`otp`/`ntlm`. A fragment deny-list was chosen over an allow-list (justified in the doc comment): nmap has well over a thousand argument names, and an allow-list would mask most of what makes a stored command readable (`http-enum.basepath`, `dns-brute.domain`, `userdb`, …); the fragments cover every credential-bearing argument in the NSE docs. The real leak was quoting: `'user=root,pwd=QAKn'` (shell quotes, as in an XML report's `args`) was read as one pair with the key `'user`. Lists in shell quotes are now read inside them, a quote before a pair's `=` is shell quoting, `{…}` tables under a harmless key are searched too (`smb={user=a,pass=b}`), and a joined command line (`redact_command_line`) reads every word after `--script-args` as list text (nmap does not quote, so `'user=a, pwd=b'` splits into words). Applies to the job command, display command, `imports.nmap_args`, the stored XML's `args` (via the job's scrubbed secrets) and the Imports list. `jobs/redact.rs` is untouched. Tests: `nse_script_args_mask_every_credential_like_key` (`pwd`, `authpass`, `http-form-brute.passvar`, split words, tables, `cookie`/`session`/`bearer`), proptest `nse_secret_values_never_survive` (random prefixes/suffixes/case around every fragment, quoted or not, `=`-form or not, spaced lists), `file_import_masks_quoted_and_unlisted_secret_keys` (the QA XML).

### QA-201: The run-confirm "This exact command runs" shows NSE script-args secrets in clear while the job shows them masked   [fixed, L3/L5 review]  severity: minor
Item: L1 (secrets) / S3 confirm   Build: 1bc8721d   Env: pty harness scripts/qa/L14_e.py, 80x24
Steps: 1. Config `[[actions]]` with `--script-args user=admin,pass=CanaryS3cret9x,…` and `output = "nmap-xml"`. 2. Target › Services › menu › Run › that action.
Expected: consistent masking, or a deliberate note: the job (Tools) shows `pass=«redacted»`.
Actual: the confirm dialog prints `pass=CanaryS3cret9x,smbpass=…,creds.global=admin:…G` verbatim (screen capture / shoulder-surf). It is the user's own template, so this may be intended (it is "the exact command"); if so, say it in the dialog or mask and offer `Edit command…` for the real text. Everything after the run (job pane, Results, Imports, queue toast, disk) is masked.
Fix (`2c22862d`): the confirm's command is built from the jobs' own `redact_spec` (`PreparedAction::display_command_with_output`), so NSE `--script-args` secrets read `«redacted»` there as in the job, under the note `secrets shown as «redacted» · they still go to the tool`; a stored credential's `«cred:…»` marker is kept. The masking rules themselves are unchanged (QA-200's lane). Tests: `target::tests::l3l5_review::the_confirm_masks_script_arg_secrets`, `target::run::tests::the_logged_command_masks_inline_secrets`.

### QA-202: Findings import type errors do not name the field, and the valid-values list is cut with `…`   [fixed in 7d3ce33a]  severity: minor
Item: L4 (QA-164 follow-up)   Build: 1bc8721d   Env: pty harness scripts/qa/L14_i.py, 80x24 and 200x60
Steps: 1. Import a findings JSON with `"title": null`, `"seq": "one"`, `"version": -1` or `"references": [{"kind":"cwe","id":"x"}]`. 2. Import one with `"severity": "ultra"`.
Expected: `finding 0: finding.title: …` like the enum and missing-field cases (QA-164); the whole `expected one of …` list.
Actual: `finding 0: invalid type: null, expected a string`, `… string "one", expected u32`, `… integer "-1", expected u64`, `… string "x", expected u32`: no field. The severity error is `unknown variant "ultra", expected one of "none", "info", "low", "medium", "high",…` (`"critical"` lost), the origin and status ones end in `, …` too; the dialog does not grow at 200x60. Large documents (> 8 MiB, here 16 MiB with a bad `severity` in finding 2) give serde's bare `unknown variant "ultra", …` with no finding or field (accepted by the L4 fix notes, listed for completeness). A BOM is skipped, a 16 MiB valid document is read.
Fix: `findings::json::path_of_error` names the field for type errors: every value in the failing finding that serde would describe as the message does (`null`, `string "one"`, `integer `-1``, `map`, …) is a candidate, and the culprit is the one that, replaced by a value of another kind, gives `invalid type: <that kind>, expected <the same thing>` (prefix bisection does not work: the flattened draft fields are decoded after the other fields' missing-field checks). No new dependency; within the existing 8 MiB locate cap. `clean_reason` caps what the document said (120 chars) but keeps serde's `expected …` list whole (up to 600), and the Import dialog grows by as many rows as the error needs while there is room (`transfer::error_lines_max`). Tests: `type_errors_name_the_field_and_list_every_value` (`finding.title`, `finding.seq`, `finding.version`, `finding.references[0].id`, `evidence`, `finding.assets[0].port`; full severity list; long value still capped), TUI `a_long_import_reason_grows_the_dialog` (80x24 and 200x60, snapshot `findings_import_error_long_80x24`).

### QA-203: ffuf end toast counts `6 URLs` while 2 are filed (2 of 16 hits kept)   [fixed in 7d3ce33a]  severity: minor
Item: L1/L4 (QA-176 follow-up)   Build: 1bc8721d   Env: pty harness scripts/qa/L14_j.py, 100x40
Steps: 1. Fake ffuf reports 2 hits on the service's host, 4 on `evil.example`, 10 invalid URLs. 2. Run it from the service.
Expected: toast agrees with the URLs row (`2 URLs`, or `2 of 16 URLs`).
Actual: `✓ ffuf done · 6 URLs` (valid URLs, including the 4 for another host) while the service says `URLs · 2` and `Last run kept 2 of 16 hits · 10 invalid · 4 for another host`.
Fix: `AssetStore::finish_job` returns the run's `UrlTally`, the job manager keeps it on the job (`JobSummary::urls`, also read back from the `urls_*` columns), and the end toast counts what was kept, as the service's URLs row does: `ffuf done · 2 URLs · 4 elsewhere` when it fits (e.g. on the Tools tab), else `ffuf done · 2 URLs · M-Sh-J shows it`. Tests: TUI `the_ffuf_end_toast_counts_what_was_kept`; core `l1_nmap_jobs` ffuf test checks the live and stored summary carry the tally.

### QA-204: Imports list shows an NSE job's absolute binary path first, cutting off its arguments   [fixed in 7d3ce33a]  severity: minor
Item: L1 (Imports command line)   Build: 1bc8721d   Env: pty harness scripts/qa/L14_e.py, 80x24
Steps: 1. Run a service action (nmap NSE) as a job. 2. Look at the host's Imports.
Expected: `nmap -Pn -sV -p … --script-args 'user=admin,pass=«redacted»…` like the Tools-form jobs (`nmap -sV -T4 --top-ports 10…`).
Actual: `job #1 nmap` line 3 is `/home/user/HEXE/.claude/wor…`: the resolved binary path eats the one visible line. (Same list for Tools-form jobs shows `nmap -sV -T4 …`.)
Fix: an nmap job's import records `JobRequest::import_command()` (the display command with the program as its file name), so Imports shows `nmap -Pn -sV … --script-args '…pass=«redacted»…'` like Tools-form jobs; the job's own command keeps the full path. Test: `import_command_names_the_program`.

### QA-205: A binary file that starts with NUL + a control byte is called "Not an nmap scan file", not "not a text file"   [fixed in 7d3ce33a]  severity: minor
Item: L4 (sniff)   Build: 1bc8721d   Env: pty harness scripts/qa/L14_d.py
Steps: 1. Import a binary whose first bytes are `00 01 02 03 …` (e.g. a TrueType font, `00 01 00 00`). 2. Read the refusal.
Expected: `This is not a text file · …` as for ELF / PNG / gzip / random bytes (all correct).
Actual: `Not an nmap scan file · hexe reads nmap XML (-oX) or grepable (-oG) output`: `text_encoding` takes `00 01` for UTF-16BE, the decoded text has few controls. Reason is still true; wording only.
### QA-206: Credential redaction still bypassed by a raw 8-bit C1 byte (0x9B) or a lone ESC inside the secret   [fixed, verified]  severity: major
Item: L2 (QA-198 re-check, S6 redaction)   Build: 48951b86   Env: PTY harness (scripts/qa/L2_k.py + L2_k_tool.py), 100x60, Linux, `HEXE_KEYCHAIN=memory`, fake `nxc` only, 127.0.0.1
Steps: 1. Store credential `alice-pw` (`CaNaRy-Zx9-s3cr3t`). 2. Run `nxc: file login` with a fake nxc (scripts/qa/L2_k_tool.py) that prints the secret split by (a) the raw single byte 0x9B followed by `31m` (8-bit CSI, not UTF-8), (b) a lone `ESC` byte. Split at offsets 1, 4, 9, 14, and across two writes. 3. Read the Output pane; decompress the job's `output` and `transcript` blobs (`python3 -I scripts/qa/L2_k_inspect.py`).
Expected: masked as `«cred:alice-pw»` like the other 38 separators (OSC BEL/ST, DCS, APC, PM, SOS, `ESC(B`, NUL, BS, CR, DEL, UTF-8 C1 CSI/OSC/NEL, ZWSP/ZWJ/ZWNJ/BOM/LRM/RLO/LRI/SHY/WJ, CSI colours, combinations; whole, split across reads, mid-progress, between every character, 10k repeats), which all mask correctly.
Actual: stored `output`, `transcript` (and so the screen) hold `pre CaNa\x9b31mRy-Zx9-s3cr3t post` and `pre CaNa\x1bRy-Zx9-s3cr3t post` (and `C\x9b31maNaRy-...`): every character of the secret except the swallowed one is readable (for lone ESC the matcher treats `ESC R` as a two-byte sequence and drops the secret's own next character, so no match). Cause: `jobs/redact.rs` `view()` keeps bytes >= 0x80 that are not valid UTF-8 (`char_at` returns None) instead of treating 0x80..0x9F as C1, and `after_esc` consumes any 0x30..0x7E byte after ESC. Suggested fix: also match with raw 0x80..0x9F treated as C1 (0x9B/0x90/0x98/0x9D/0x9E/0x9F as introducers), and try the lone-ESC reading (strip only the ESC) as an additional normalised view.
Not affected: everything else; 10k-line repeat clean; 20 MB ordinary and 20 MB with a CSI-split secret each finish in ~23-25 s job time in a debug build (pre-fix build 29 s for 20 MB), so no slowdown.
Fix: `jobs/redact.rs` no longer commits to one reading of the output. Each secret is found by a small NFA over units (ASCII byte, UTF-8 character, or one invalid byte) that may skip separators between the secret's characters: every escape sequence (CSI, OSC, DCS, APC, PM, SOS, `ESC` two-byte and intermediate forms, also with a UTF-8 or raw 8-bit C1 introducer: 0x9B CSI, 0x9D OSC, 0x90 DCS, 0x98 SOS, 0x9E PM, 0x9F APC, same terminators), C0/C1 controls (raw 8-bit ones too), `DEL`, Cf format characters, bytes that are not UTF-8, and the U+FFFD that stands for one in lossily decoded lines. An `ESC` or introducer is followed both as a sequence and as a lone byte, and any sequence may end early, so `CaNa\x1bRy…` and `CaNa\x9b31mRy…` match. States are keyed by (bytes matched, mode) with the earliest start kept: linear, at most 5 × (secret length + 1) alive. The cut-tail rule uses the same NFA (a match in progress of 3+ bytes at the end). Tests: proptest `secrets_never_survive_anything_inserted` (separators now include lone ESC, ESC + any printable, every raw 8-bit C1 byte and introducer, invalid UTF-8, U+FFFD; the masked output must be exactly prefix + mask + suffix), `qa_198_and_206_splits_are_masked`, `long_output_is_linear`, integration `a_secret_split_by_any_control_is_masked_everywhere` (raw 0x9B, 0x9B 31m and lone ESC added).

### QA-207: Job-output redaction after dd881390 makes a 20 MB output about 3x slower to finish (debug build)   [fixed]  severity: minor
Fix: the QA-206 NFA stepped over every output byte. Added a plain-text fast path to `jobs::redact::scan`: when the only live state is the base one (no match in progress), `memchr` skips straight to the secret's first byte — the skipped bytes can only feed the `k == 0` state, which ignores separators, so this never changes what is matched. Coverage unchanged (QA-198/206 suite `qa_198_and_206_splits_are_masked` and the splice proptest still pass). Test: `jobs::redact::tests::plain_output_skips_the_nfa` asserts the NFA steps over a count tied to the first byte's occurrences, not the output length (bounded-work, no wall-clock threshold).
Item: L2 (QA-206 re-check)   Build: e68b366e   Env: PTY harness (scripts/qa/L2_k.py, BIG=20mb), 120x40, Linux debug build, loaded box (load ~7), fake `nxc` only
Steps: 1. Store a credential. 2. Run a fake nxc that prints 20 MB of ordinary lines with no secret in them (`BIG=20mb python3 scripts/qa/L2_k.py`). 3. Compare the job Duration with the build before dd881390 (same tool, same box, run twice each).
Expected: no noticeable change for output that contains no secret.
Actual: Duration 26 s before the fix (both runs), 56 s after (both runs); about 13 s of that is the fixed prefix of the test, so the 20 MB part goes from roughly 13 s to roughly 43 s. Output stays correct and the UI stays responsive; the job just takes longer to finish. Release-build timing not measured. Likely the normalised view is now built for every chunk even when no control or non-ASCII byte is present (a fast path for plain ASCII with no ESC/control bytes would avoid it).

### QA-208: Undoing a wordlist removal in Settings re-adds the entry at the end of `[wordlists]` and drops its inline comment   [fixed]  severity: minor
Fix: undo of a removal re-set only the value (`EditOp::Set(Raw)`), which `config::edit::apply` appends at the table's end with no comment. Added `EditOp::Restore` + `config::edit::restore_of`, captured at removal time from the text as it was: the removed key's own line (value + trailing comment) and its neighbour keys. Undo now splices the verbatim line back before its former next key (else after the previous one, else under the header). The dry run and `verify` still judge the value, so the verbatim line can never add another key; the guard still fires on undo onto an unsafe value. Test: `settings::tests::wordlists::undo_of_a_removal_restores_its_place_and_comment`.
Item: L3 (Settings › Wordlists, comments kept)   Build: 5ad36442   Env: pty harness scripts/qa/L35_c.py, 80x24, Linux
Steps: 1. `config.toml` with `[wordlists]`, a `# the main list` line above `common = "…"  # inline`, then three more entries. 2. Settings › Wordlists, focus the list (Enter), Down to `common`, Del. 3. Ctrl+Z.
Expected: the line comes back where it was with its trailing comment (Settings writes are span-level and keep comments).
Actual: Del removes the line cleanly (the `# the main list` line stays). Ctrl+Z writes `common = "…"` as the last line of the table (`missing`, `adir`, `raft-small-directories`, then `common`) and the `# inline` comment is gone. Editing the path in place keeps `# inline`; only the undo of a removal loses it.

### QA-209: Scope chip hint line is cut off at 80x24: `1 host: address in scope, not the name …`   [fixed]  severity: minor
Item: QA-142 (scope of a named host)   Build: 5ad36442   Env: pty harness scripts/qa/L35_f.py ptr, 80x24
Steps: 1. Import a scan whose host has a PTR name (`ptr.qa.invalid`), scope holds only `127.0.0.1`; press `a`, then `o` (Address only). 2. Click the `scope` chip.
Expected: the count line says why the host is hidden, in full (docs/CONFIG.md: the list "says how many hosts it hides for that reason").
Actual: the list is empty (`No matching hosts`, `1 host hidden by the filter`) and the reason is the last row of the pane, `1 host: address in scope, not the name …`, truncated with `…`; the cause (tools target the name, so runs ask; `a` adds it) is not readable at 80 columns.

### QA-210: A remembered edited command that the rules refuse (hand-edited or shared `project.toml`) is dropped with only a log line   [fixed, QA-tools]  severity: minor
Item: L5 (edit command, hostile project.toml)   Build: 5ad36442   Env: pty harness scripts/qa/L35_h.py, 80x24
Steps: 1. Make an accepted edit (`-mc 200`) to `ffuf: common paths`, quit. 2. In `<project>/project.toml` replace `args` of `[settings.actions.edited."http.ffuf.common"]` with each of: `-input-cmd …` (without `-o`), `-u http://evil.test/FUZZ …`, `-w /etc/passwd -o /tmp/x`. 3. Reopen the project, Run ▸ ffuf.
Expected: not used (safe), and the tester is told the project's edit was ignored.
Actual: safe: in all cases the confirm shows the action's own command, nothing is written to /tmp and no hostile argument reaches ffuf (a broken manifest is set aside as `project.toml.bad`). The only notice is a log-file line (`the project's edited command is refused; using the action's own … error=…`); the confirm has no `Edited command` line and no hint, so someone who shared an edit or hand-edited a file sees a normal confirm and cannot tell their edit was refused.
Fix (QA-tools): `ActionsSlot::saved_args` now returns the refusal reason alongside the (dropped) args; `prepare_with` carries it back as `ActionsReply::Prepared { edit_refused }`, and the Run handler shows a `Saved command edit ignored · <reason>` warning toast while the action still runs its own command. Batch runs (L10) keep ignoring a refused edit without a per-service toast. Tests: engine `a_hostile_edit_in_a_shared_manifest_is_not_used` (asserts the reason is surfaced), TUI `target::tests::s3::a_refused_remembered_edit_is_surfaced`.

### QA-211: ffuf replay checks only the host against the scope: path, port and scheme rules are ignored   [fixed, L6 QA]  severity: major
Item: S5/L6 (Replay hits, Replay selected…)   Build: d8d7788f   Env: unit + local echo server
Steps: 1. Scope: include `www.example/api`, exclude `www.example/api/logout` (or include `host` on port 443 only). 2. ffuf files `/api/users`, `/api/logout`, `/admin`, and `http://host:8080/`. 3. Replay hits (or mark them and Replay selected…).
Expected: only `/api/users` is requested; the excluded and not-included URLs are skipped and counted.
Actual: `plan_replay` and the re-check before each request asked `TargetPolicy::check(host)`; `Scope::host_status` ignores every rule with a path, so `/api/logout` and `/admin` (and other ports) were requested — the confirm said `Replay 4 … through hexe?` with no skip line.
Fix: `TargetPolicy::check_url` (default: the host check; `Scope`/`SharedScope`: a host-wide exclude still wins, else the new `Scope::url_status` — `Excluded` if any exclude matches the URL, `InScope` if `is_in_scope`, else `OutOfScope`), used by `plan_replay` and before each request in `replay`. Tests: core `actions::replay::tests::plan_applies_path_and_port_rules`, `tests/s5_actions.rs::replay_rechecks_path_rules_before_each_request`, TUI `target::tests::l6::replay_selected_goes_through_the_scope_gate`.

### QA-212: URL table head counts duplicate hits as kept; the table and the tree show fewer rows   [fixed, QA-tools]  severity: minor
Item: L6   Build: 93725588   Env: pty harness, 120x40, Linux (scripts/qa/L6_a.py)
Steps: 1. Fake ffuf returns 2 500 hits of which 250 are the same URL (/api/logout) and 250 invalid. 2. Open the service's URLs table.
Expected: the head's kept count matches the rows (and the tree's `URLs · N`).
Actual: head reads `URLs · 2 250 of 2 501 kept`, tree reads `URLs · 2001`, the table holds 2 001 rows (filter `logout` gives 1). At 10 000 hits: `9 000 of 10 002 kept` vs `URLs · 8001`. The merged duplicates are not mentioned anywhere.
Fix (QA-tools): `results::link` (the job → service path behind `finish_job`/`UrlTally`) now counts a URL as kept only the first time a run files it, with a `seen` set, matching the ffuf-import path (`store/ffuf.rs`, which already deduped). A duplicate still updates its row but is not a second kept hit, so `UrlTally::kept` equals the rows and the tree's `URLs · N`. Test: `tests/l1_nmap_jobs.rs::ffuf_duplicate_hits_are_counted_once`.

### QA-213: Detail "Marked" line points at "Replay selected…" but the row menu item is "Replay N marked…"   [fixed]  severity: minor
Item: L6   Build: 93725588   Env: 120x40
Steps: 1. Mark rows with Space. 2. Read the detail's `Marked 7 URLs · Replay selected… in the menu`. 3. Right-click a row.
Expected: the hint names the item that exists.
Actual: the menu item reads `Replay 7 marked…`.

### QA-214: Send to Ritual writes Host: localhost:PORT while Send to Recast writes Host: 127.0.0.1:PORT for the same URL   [fixed, QA-tools]  severity: minor
Item: L6   Build: 93725588   Env: 120x40
Steps: 1. Service 127.0.0.1 named localhost, ffuf hit /api/x6.json. 2. Ctrl+R, then Ctrl+I (kitty ESC[105;5u) on the row. 3. Compare the two tabs.
Expected: both templates use the same Host.
Actual: Recast target/Host 127.0.0.1:PORT; Ritual target http://127.0.0.1:PORT but Host: localhost:PORT. The detail pane shows http://localhost:PORT/... for the same row.
Fix (QA-tools): `Target::url_request` (Send to Ritual) now builds the request through the same L7 `UrlSpot::for_url` that Send to Recast uses — `Host` names the URL's authority and the connection pins the host's scanned address — instead of reusing the example request (which put the host's name in `Host`). The two tabs now agree. Test: `target::tests::l6::ritual_uses_the_same_host_spelling_as_recast`.

### QA-215: Discovered nodes in the Site map sort lexically, the URL table sorts naturally   [fixed, QA-tools]  severity: minor
Item: L6   Build: 93725588   Env: 120x40
Steps: 1. Show in Site map on /api/x6.json among x16, x26 ... x526, x56.
Expected: the same natural order as the URL table (x6, x16, x26 ...).
Actual: x526, x536 ... x56, x566 ... x6 (lexical).
Fix (QA-tools): `SiteMap` children are now kept in natural order (`key_cmp` = bare flag, then `assets::natural_cmp`) via the binary-search insertion in `find_child`, so siblings sort `x6`, `x16`, `x26`, … like the URL table. Test: `sitemap::tests::siblings_sort_in_natural_order`.

L6 hands-on notes (no defect): QA-211 holds. Path-excluded and path-outside-include URLs were never requested, with and without session (confirm: `3 selected, Skipped: 2 not in scope, 2 excluded`). Session cookies and Authorization went only to the replayed service's own origin. A 5 000-row mark caps the replay at 500. Resizes to 10x5, 20x8 and 200x60, and 10 000 hits, stayed alive. A path include is a plain prefix (/apix matches /api). Scripts: scripts/qa/L6_*.py. s5lib.py now sets `[startup] walkthrough_seen = true` (J3).
### QA-216: A bracketed paste during the startup probe is parsed for replies: a pasted OSC 11 re-themes, a pasted DA1 ends the probe and turns the real replies into keystrokes   [fixed, A6 QA]  severity: major
Item: A6 (non-blocking probes)   Build: 1f817258   Env: unit (fake terminal) + proptest
Steps: 1. Start hexe in a terminal that answers slowly (or with `HEXE_TEST_PROBE_CAP_MS=20000` and a silent pty). 2. Within the probe window paste text containing `ESC ] 11 ; rgb:ffff/ffff/ffff ESC \` and/or `ESC [ ? 62 c` (e.g. captured terminal output).
Expected: one `Paste` event with the text as pasted; the probe keeps waiting for the terminal's own replies.
Actual: `ReplyParser::feed` scanned the paste body for escape sequences like any other input: the OSC 11 was taken as the background reply (theme switched, bytes cut out of the paste); a DA1 inside the paste ended the probe as "answered", so the late-reply filter stayed unarmed and the terminal's real OSC 11 reply then reached crossterm as `Alt+]`, `1`, `1`, `;`, `r`, `g`, `b`, … keystrokes.
Fix: the parser keeps a paste body opaque up to `ESC [ 201 ~` (terminator split across reads held back; always appended even past the typed cap so an oversized paste still ends). Tests: `terminal::probe::tests::a_paste_during_the_probe_is_never_parsed_for_replies`, `an_oversized_paste_still_ends`, proptest `props::keys_and_replies_separate_at_any_split`.

### QA-217: `Esc` then a key, typed apart during the startup probe, arrives as `Alt+key`   [fixed, A6 QA]  severity: minor
Item: A6   Build: 1f817258   Env: unit (fake terminal)
Steps: During the probe (first second, longer on a terminal that never answers DA1) press `Esc`, wait, press `j`.
Expected: `Esc`, then `j` (as crossterm reads it after the probe).
Actual: the lone `Esc` was held as a possible reply start until the next byte, then the two were decoded together as `Alt+j`; the `Esc` was lost.
Fix: a read slice (100 ms) of silence hands a waiting lone `Esc` over as the Esc key (`ReplyParser::quiet`; never inside a paste). Test: `terminal::probe::tests::esc_then_a_key_typed_apart_is_not_alt`.

### QA-218: Ctrl+Z after an Alt+T template pick restores the request but not the `Template:` row or the toast   [fixed, QA batch]  severity: minor
Fixed: `TabTemplate` now carries the exact request bytes the template built (`built`), set in both the Open and Rebuild reply paths. The L7 notice row only claims the template while the live editor bytes still match (`TabTemplate::matches`); any edit — including `Ctrl+Z` undoing the template application — diverges and the row reads `Request edited · no longer the template · M-T re-pick` (`template::diverged_fit`, chosen at render time from the live editor bytes). An `Undo`/`Redo` on the request editor also replaces the stale `Template changed · Ctrl+Z undoes it` toast via `Recast::reconcile_template` (`Request reverted · no longer the template shown`, or `Template re-applied …` when the bytes land back on the template). Regression test `recast::tests::undo_of_a_template_pick_restores_the_notice_and_toast`.
Item: L7   Build: 93725588 (+ main)   Env: hexe in pty, 80x24 and 200x60, Linux
Steps: 1. Proxy `GET /good` with Cookie and Authorization through hexe to a local app; ffuf hit on it; Send to Recast (Ctrl+R). 2. Alt+T (or click the Template row), pick `Plain GET (no session)` (or another history row). 3. Ctrl+Z. Scripts: `scripts/qa/L7_f.py`, `L7_b.py`.
Expected: the request is back and the row names the template that built it again (`Template: #1 GET /good · Cookie, Authorization carried`), or the row stops claiming a source.
Actual: the request text is reverted (Cookie/Authorization back), but the row still reads `Template: plain GET (no session)` (or `#1 GET /good` while the request holds #6's cookie), and the toast `Template changed · Ctrl+Z undoes it` stays after the undo. The row misdescribes what would be sent. Nothing is sent automatically, so minor.
Deferred (QA-batch, 2026-11-10): disproportionate for this lane. A correct fix couples the recast template state to the editor's undo stack — `TabTemplate` would need to carry the built request bytes (set in several creation paths: Open, Rebuild, the ffuf fallback) and the notice-row render would hide or restamp itself when the bytes diverge, without losing the `Alt+T change template` affordance, and the "Template changed" toast would have to be cleared from the recast tool across the engine/TUI boundary. Left `[open]` so the rest of the small-terminal/stale-text batch could land; the other 19 issues in the batch are fixed.

### L7 hands-on result (no other findings)
Passed at 80x24, 200x60 (and 60x16 / 70x24 / 20x8 resize with the tab open): Enter, Ctrl+R and double-click send the hit to a tab, nothing sent until Ctrl+Space; the row keeps `carried` and `M-T change` at every width; Cookie, Authorization and custom headers carried; Content-Length, body, If-*, Range, Connection and Connection-named headers dropped; a URL on a name connects to the scanned address with the name in Host; a row recorded under the address whose Host names the name is offered; Alt+T tags `Cookie` / `Auth` / `Cookie, Auth`, `Plain GET`, mouse pick, empty-history toast. Leaks all refused (spoofed Host, other port, https vs http, tunnelled other-Host request, two Host headers in either order); a same-Host tunnelled request is a legitimate same-origin row. ffuf fallback: `Authorization` and `X-Api-Key` masked as `«redacted»` in argv were never carried; `X-Token` and `-b` were. Replay confirm wording and tick follow `url_template`; the server saw cookies only with the tick; path-excluded URLs never sent; Stop worked (no requests after). `url_template = "plain"` through Settings (applies at once, written to config.toml) and config.
### QA-230: Windows tab double-quotes the CA path for PowerShell: `$(…)`, `$var`, backticks expand, typographic quotes end the string   [fixed, J3 QA]  severity: major
Item: J3 (walkthrough step 2, Windows tab)   Build: e19695d5   Env: unit (`onboarding::tests`)
Steps: 1. CA file at a path such as `C:\Users\a b\$(calc)\hexe-ca-cert.pem` (or with `’`). 2. Step 2 › Windows › Copy commands, paste into PowerShell.
Expected: the path is a literal; nothing in it runs.
Actual: `win_quote` wrapped it in double quotes, where PowerShell runs `$(calc)`, expands `$x` and backtick escapes, and reads `“ ”` as quotes; the same string fed the cmd.exe line, where `%VAR%` expands even in quotes. Only reachable on a Windows build (other OSes name the downloaded `hexe-ca.pem`).
Fix: `ps_quote` (single quotes, `' ‘ ’ ‚ ‛` doubled); `cmd_quote` returns `None` for `%`, `!`, `"` and the cmd line is left out. Test: `windows_paths_are_single_quoted_for_powershell`.

### QA-231: POSIX quoting breaks in fish for a path with `\`; control characters in the CA path reach the copied commands   [fixed, J3 QA]  severity: minor
Item: J3 (step 2, every POSIX tab)   Build: e19695d5   Env: unit, real `sh`/`bash`
Actual: `'…'` with `\` inside: fish reads `\'` inside single quotes, so a path ending in `\` leaves the quote open and swallows the rest of the line. A CA path with ESC (e.g. `\e[201~`, end of bracketed paste) was copied as is: the line editor acts on it before any quoting counts. A relative path starting with `-` would be read as an option.
Fix: `sh_quote` keeps `'` and `\` outside quoted runs (no empty `''` either, zsh `RC_QUOTES`); a path with control characters is never put on a command line (the tab names `hexe-ca.pem`); `-…` gets `./`. Tests: `hostile_paths_round_trip_through_real_shells`, `unfit_ca_paths_are_not_put_on_a_command_line`.

### QA-232: Chromium command: unquoted `[::1]:port` (zsh "no matches found") and a shared `/tmp/hexe-chromium` profile   [fixed, J3 QA]  severity: minor
Item: J3 (step 3)   Build: e19695d5
Actual: with an IPv6 listener, `--proxy-server=[::1]:9090` is a glob (zsh, macOS' default shell, refuses the command); `--user-data-dir=/tmp/hexe-chromium` is a predictable path another local user can create first (pre-seeded profile).
Fix: address through `sh_quote`; profile `"$HOME/.cache/hexe-chromium"`. Test: `the_chromium_command_quotes_the_address_and_keeps_the_profile_private`.

### QA-233: macOS undo leaves the certificate in the login keychain; Debian undo names no path   [fixed, J3 QA]  severity: minor
Item: J3 (step 2)   Build: e19695d5
Actual: `security remove-trusted-cert` removes the trust setting only; the cert stays in the keychain. Debian's "delete the .crt" did not say which file.
Fix: notes now say to delete it from the login keychain, and `sudo rm /usr/local/share/ca-certificates/hexe-ca.crt`. The NSS (`certutil -D -n 'hexe CA' -d …`) and Windows (`Remove-Item` by the file's thumbprint) undo lines followed in the J3 review-fix round.

### QA-234: `render::html::tests::any_bytes_are_safe` fails when proptest draws width 0   [fixed, R4 QA]  severity: minor
Item: R4 (seen in the J3 review-fix gate)   Build: main 311015b6   Env: `cargo test --workspace`, Linux
Steps: run `cargo test -p hexe-core --lib render::html::tests::any_bytes_are_safe` a few times (64 cases over `width in 0u16..500`, so about one run in eight draws 0).
Expected: `html_text` at width 0 returns text (or the test excludes 0).
Actual: `Err(Failed("HTML text failed: Output width not wide enough."))`, minimal input `body = [], width = 0`. Passes on rerun; flaky gate. Not touched in J3.
Fix: `html_text` clamps the width like `RenderInput::text_width` (shared `render::text_width`: 0 → the default 100, else 20..=400), so no caller width errors; real panes of 1–5 columns already reached it clamped to 20. Test: `any_width_lays_out` (0, 1, 2, 5, 19, 401, `u16::MAX` over plain, table and deeply nested pages).

### QA-240: `html.text`: a 120 KB table of `rowspan` cells takes 28 s (20 000 of them: out of memory)   [fixed, R4 QA]  severity: major
Item: R4   Build: 311015b6   Env: unit (release), Linux
Steps: lay out `<table><tr>` + `<td rowspan=65534>y` × 5 000 + `<tr><td>x` × 5 000.
Expected: bounded like the other caps (well under the 10 s render timeout).
Actual: 28.5 s on one blocking-pool thread (html2text materialises a placeholder cell in every row a `rowspan` covers: cells × rows); with 20 000 of each it ran for minutes and was killed. The render timeout does not stop it (html2text cannot be cancelled), so each resize or retry starts another. Also html2text panics in its column remap (`lib.rs:688`; contained, but the whole page fails) on `colspan=0` and on any `rowspan` reaching past the table's last row next to a `colspan` (`<tr><td colspan=2>a<td rowspan=3>b`), which is common on real pages.
Fix: the DOM pruning normalises `colspan`/`rowspan` (leading digits, 1..=1000 / 1..=65534, 0 and junk → 1), ends a `rowspan` with its row group as browsers do (no row: 1), and charges `span - 1` to a page budget (`MAX_HTML_SPANS` = 100 000); past it a cell is laid out unspanned, with a muted note. The 5 000 × 5 000 page now takes 0.27 s, 20 000 × 20 000 1.3 s (release). Tests: `rowspan_and_colspan_bombs_are_bounded`, `span_values_follow_the_html_standard_and_the_budget`, proptest `tables_with_spans_lay_out`.

### QA-270: walkthrough buttons overlap below 60x16 (40x10: `[ ◂ Bac[ Copy commands ]`; 20x8: only Copy shows)   [fixed]  severity: minor
Item: J3   Build: e99c5d38   Env: tmux, 40x10 and 20x8, Linux
Steps: 1. Fresh config, start hexe, press Enter on step 1. 2. Look at the button row of step 2 at 40x10 (or resize from 80x24).
Expected: the primary button and Back stay legible (or the buttons stack/drop Copy).
Actual: `[ Copy commands ]` is drawn over `[ ◂ Back ]`; at 20x8 `[ Next ▸ ]` and Back are gone, so mouse users cannot advance (keys still work). The bottom border hint is cropped on both sides. No panic; terminal fine.

### J3 hands-on result (build e99c5d38; QA-270 only)
Passed at 80x24 and 200x60 (plus 120x30, 60x15, 40x10, 20x8 resizes): shows with `[startup] mode = "temporary"`, skipped for `--temp`; steps 2-4 unreachable (keys 1-4, strip click) before acknowledging; Esc before ack toasts "ask again" and shows again on restart; ack (Enter or click) writes `walkthrough_seen = true` under [startup] with every comment kept; reopen from palette and from the Help "Getting started" row (click); Tab/c/chip clicks/Back/strip/outside click (inert) OK. All six tabs: per-tab caution right, undo lines present, Copy (key and button) sends exactly the shown commands via OSC 52 (Windows copies only the PowerShell import, not the cmd.exe alternative). POSIX quoting with a CA dir containing a space, `'`, `$(id)`, backticks, `$(touch PWNED)`, trailing backslash and unicode, run through sh, dash, bash (zsh/fish/pwsh absent): path byte-exact, nothing executed (scripts/qa/J3_quote.py). Step 3: address, `http://hexe/cert`, "or use the file from step 2", Copy proxy address. Step 4: waiting + "Nothing yet?" hint, "first request seen" after a curl via the proxy, "a client refused hexe's certificate 2 times" after an untrusted https curl. Windows quoting inspected by eye only (the tab names hexe-ca.pem on Linux).
### QA-250: A late OSC 11 reply that trickles in slower than the 200 ms hold is typed into the focused field   [fixed]  severity: minor
Item: A6 (non-blocking probes)   Build: 311015b6   Env: python pty fake terminal, TERM=xterm-256color, 100x30, Linux
Steps: 1. Start hexe on a terminal that never answers; wait past the 1 s cap. 2. Open the palette (`Ctrl+P`). 3. Send `ESC ] 11 ; rgb:ffff/ffff/ffff ESC \` in three writes 150 ms apart (`scripts/qa/A6_18.py`).
Expected: the whole late reply is dropped (and the theme switches), or at worst nothing reaches the UI.
Actual: the hold (LATE_HOLD, 200 ms) runs out between the pieces; the held keys reach the palette as text (query shows `11;rgb:ffff/ff`) and the theme does not switch. One byte every 10 ms (270 ms in all) also loses the re-theme (the `Alt+]` closed the palette). A reply in one write, or in pieces under ~80 ms apart, is handled correctly (with or without DA1/kitty/graphics replies, split 3 ways at 20 and 80 ms: re-themed, nothing typed). Only slow, jittery links can split a 27-byte reply like that; the documented bound ("at most 200 ms") makes this a known trade-off, so minor.
Fix: `LateReplies::push` now restarts the 200 ms hold on every byte that still fits the reply, so the hold bounds the gap *between* a reply's bytes rather than the whole reply. A reply split into writes 150 ms apart (or one byte every 10 ms) is held until it completes and then dropped, re-theming correctly; a genuine `Alt+]` the user typed is still released after one 200 ms quiet span. Regression: `terminal::probe::tests::a_late_reply_trickling_slower_than_one_hold_is_still_dropped`.

### QA-251: About 2500-5000 queued plain keystrokes make hexe deaf for minutes (also with TERM=dumb, so no probe)   [fixed]  severity: major
Item: A6 (found while flooding the probe; very likely not A6, please triage)   Build: 311015b6 (debug)   Env: python pty and real tmux 3.5a, 120x30, Linux
Steps: 1. Start hexe with `TERM=dumb` (no probe at all) or any TERM after the probe ended. 2. Write 5000 `z` bytes at once to the tty (or `tmux paste-buffer` of 5000 `z`). 3. Wait, then press `Ctrl+Q` (and again after the 1 s dialog grace). `A6TERM=dumb W=150 scripts/qa/A6_14.py 5000 1.6`, `scripts/qa/A6_11.sh 5000 45`.
Expected: the keys are ignored (z is unbound) in well under a second; `Ctrl+Q` opens the quit dialog.
Actual: no quit dialog and no exit after 45 s in tmux, 150 s in the pty script; the main thread sits in `futex_wait` at 0 % CPU (a hang, not slowness). 1000 keys are fine. A flood that arrives during the probe is fine (the probe caps what it replays, 4096 bytes), so A6 itself does not show it. Not baselined on a pre-A6 binary (no second build made); the TERM=dumb repro suggests it predates A6 (event-loop batching: `Batch`/`held`/`coalesce_motion`).
Root cause (fixed): not hexe's batching and no channel deadlock. crossterm 0.29's default (mio) input source registers the tty edge-triggered and reads at most one 1 KiB buffer per readiness edge, returning on the first event it parses. Whatever a burst left in the kernel past those 1 KiB raised no new edge, so `EventStream`'s reader thread sat in `epoll_wait` (the `hexe` thread in `do_epoll_wait`, main parked in `futex_wait`) until *more* input arrived; each later key let only one more KiB through, so `Ctrl+Q` stayed behind the backlog (confirmed: single extra bytes written after the hang each released ~1 KiB, eight of them let `^Q` through). Fix: crossterm's `use-dev-tty` source (level-triggered `poll(2)`), read on a dedicated `hexe-input` thread (`terminal::reader::InputReader`) with crossterm's blocking `poll`/`read` into a bounded channel the UI only polls (that source answers a zero-timeout poll without its parsed buffer, so `EventStream` would have cost one frame per key). Backpressure is on the reader thread; dropping the reader (external editor, startup hand-over) interrupts it, waits at most 250 ms, and carries unhandled events over to the next reader, so no typed key is lost. Regression: `tests/pty_input_flood.rs` (10 000 keys then `Ctrl+Q` → dialog in < 1 s; fails on the old source), unit tests in `terminal/reader.rs`.

A6 hands-on notes (no defect): first frame 57-81 ms with a never-answering, a fast and a 0.5 s-slow terminal (also in tmux). While the probe runs: typing, `Ctrl+P`, `?`, Esc then `?`, Ctrl+Q dialog and quit, 50x `^P abc Esc` bursts all work; a bracketed paste containing `ESC]11;rgb:1234/5678/9abc ESC\` and `ESC[?62c` arrives whole (QA-216 holds), a 10 KB paste arrives, an unterminated 20 KB paste for 3 s then `ESC[201~` is fine. Late replies after the cap (OSC 11 ST/BEL, kitty `_G`, `CSI ? 0 u`, DA1, all together, palette open): nothing typed; a late white OSC 11 re-themes to light. Hostile floods of 400 KB (random bytes, unterminated OSC/CSI/APC, ESC runs, plain text, unterminated paste): RSS flat at 60-63 MB, no crash. Real tmux 3.5a with `allow-passthrough` on and off (global and pane): option dumps (-g, -s, -w, -p) identical before and after. The `Ctrl+Z` byte is inert; external SIGTSTP/SIGCONT during the probe leaves hexe running and responsive. Quit during the probe restores alt screen, mouse, paste, cursor, echo/icanon. Scripts: `scripts/qa/A6_*`.

### QA-260: Keymap editor can take the last key from Quit and the command palette (keyboard lockout)   [fixed, J2 QA]  severity: major
Item: J2   Build: f6276d9b   Env: unit (testkit, real writer and loader)
Steps: 1. Settings › Keymap, Global, `app.help`, `Enter`, press `Ctrl+Q`. 2. `[ Bind, unbind it ]`. (Or: `app.quit`, `Del`; `app.palette`, select `Ctrl+P`, `Del`.)
Expected: a way back always exists by keyboard.
Actual: `"app.quit" = []` was written (the J2 test even asserted it); removing `Ctrl+P` left only `Ctrl+Shift+P`, which a legacy terminal cannot send. With both gone a keyboard user can neither quit nor reach the palette/Settings (raw mode: no SIGINT); only the mouse (tab bar › Settings) could repair it.
Fix (rule): a keymap write may not leave Quit or Open command palette without a Global key that needs no kitty protocol (`keys::essential`, `keys::stranded`; a file that already lacks one is not judged again). The review dims the button with `✗ Quit hexe needs a key` / `… needs a key without kitty`; `Del` toasts `Not saved · …`. Tests: `tests::keymap::the_last_key_of_quit_or_the_palette_cannot_be_removed_regression`, snapshot `keymap_conflict_80x24`, proptest `keys::tests::undo_and_redo_of_random_rebinds_are_exact`.

### QA-261: Undo of a keymap change to a multi-line array writes `["f9",` and is refused   [fixed, J2 QA]  severity: major
Item: J2 (J5 writer)   Build: f6276d9b   Env: unit
Steps: 1. keymap.toml has `"recast.cast" = [\n  "f9", # nine\n  "f8",\n]`. 2. Add `F12` in Settings › Keymap. 3. `Ctrl+Z`.
Expected: the entry back to F9, F8.
Actual: the undo's `Raw` value is cut to its first line (`["f9",`), the candidate does not parse, the undo is refused and lost. Same for any multi-line value in config.toml.
Fix: `EditValue::Raw` puts a multi-line raw that is one TOML value (array, inline table) on one line (`one_line_value`); anything else keeps the first-line rule. Tests: `config::edit::qa_tests::a_multi_line_raw_value_is_restored_on_one_line_regression`, `tests::keymap::undo_restores_a_multi_line_entry_regression`, the proptest (start files with multi-line arrays, CRLF, BOM, inline and dotted tables, `[repeater]`/`[collaborator]`).

### QA-262: The binding a keymap write unbinds is not conflict-checked: an outside edit of it is overwritten   [fixed, J2 QA]  severity: major
Item: J2   Build: f6276d9b   Env: unit
Steps: 1. Review `Ctrl+T` for `app.help` (offers `Bind, unbind it`). 2. Outside hexe, set `"proxy.intercept_toggle" = ["ctrl+t", "f7"]`. 3. Click `[ Bind, unbind it ]` before the watcher reloads.
Expected: `Not saved · keymap.toml changed meanwhile`, file untouched.
Actual: only the main key's `expect` was checked; `"proxy.intercept_toggle" = []` overwrote the user's `f7`. Same for the old spelling removed in a migration and for undo.
Fix: `SettingsEdit.also_expect` (path, key, raw) checked by `edit::write` like `expect`; Settings fills it from each `Also.before`. Tests: `config::edit::qa_tests::the_other_keys_of_a_write_are_conflict_checked_regression`, `tests::keymap::an_outside_edit_of_the_unbound_entry_refuses_the_write_regression`.

### QA-263: A second keymap change before the reload is computed from the old keymap and puts a removed key back   [fixed, J2 QA]  severity: minor
Item: J2   Build: f6276d9b   Env: unit
Steps: `"recast.cast" = ["f9", "f8", "f7"]`; select F8; `Del`, `Del` quickly (key repeat).
Expected: F8 then F9 removed, or the second press refused.
Actual: the second write was built from the stale keymap (F9, F8, F7; chip 0 = F9) and wrote `["f8", "f7"]`: F8 came back.
Fix: keymap writes and captures wait while a keymap write or any reload is on its way (`keymap_busy`; toast `Saving the last change · try again`). Test: `tests::keymap::a_change_before_the_last_is_reloaded_waits_regression`.

### QA-264: A resize does not end the key capture   [fixed, J2 QA]  severity: minor
Item: J2   Build: f6276d9b   Env: unit
Steps: `Enter` on an action (capture waits), resize the terminal.
Expected: like Esc, focus loss and a paste: the raw read ends.
Actual: the capture stayed raw across the resize (focus loss and paste already ended it).
Fix: `AppState` hands a `Resize` to Settings while it captures. Test: `tests::keymap::a_paste_focus_loss_or_resize_ends_the_capture_regression` (paste, focus loss, resize; nothing written).

### QA-265: Undo of a first keymap change leaves an empty `[global]` header   [fixed]  severity: trivial
Item: J2   Build: f6276d9b   Env: unit
Steps: keymap.toml without `[global]`; bind a Global key; `Ctrl+Z`.
Expected: the file byte-identical to before.
Actual: `\n[global]\n` stays (loads the same; settings.md §11.1.1 open question). The rest of the undo is exact on the keymap and its warnings (proptest).

### QA-266: Without bracketed paste a pasted `x⏎` during capture binds `x`   [fixed, J2 review fixes]  severity: minor
Item: J2   Build: f6276d9b   Env: code review
Steps: a terminal that does not support bracketed paste; capture waits; paste `x` followed by a newline.
Expected: nothing bound without a deliberate confirm.
Actual (by reading `keys_ui::capture_action`): `x` is captured, the review opens with `Bind` as the default, and the pasted CR arrives as `Enter` (Confirm) and binds it. Bracketed paste (on by default) is safe (QA-264 test). Suggest: ignore Confirm for ~300 ms after the review opens (as QA-25's grace).
Fix: the review step must be confirmed deliberately instead of a timer: for a key that types (`keys::typed`: characters, Space, Enter, Tab, editing keys) the default button is `Cancel`, so the pasted Enter cancels; binding takes `←`/a click on `Bind`. Test: `tests::keymap::a_pasted_letter_and_newline_bind_nothing_regression`, `keys::tests::typed_keys_are_the_ones_paste_can_deliver`.

### QA-300: `render::html::tests::any_bytes_are_safe` fails on some random inputs   [duplicate of QA-234]  severity: minor
Item: R4   Build: main 851b349c (seen while gating L8)   Env: unit (proptest)
Steps: `cargo test -p hexe-core --lib render::html::tests::any_bytes_are_safe` a few times.
Expected: always green.
Actual: about 1 run in 3 fails with `HTML text failed: Output width not wide enough.` (html2text refuses narrow widths for some bodies with a small `width`). `html_text` should fall back (wider width or plain text) instead of erroring. Not touched by L8.
### QA-290: Closing the terminal (SIGHUP) ends in a panic, exit 101, from ratatui's `Terminal` drop   [fixed]  severity: minor
Item: A2/QA-151 follow-up (found while checking QA-251's hang-up path)   Build: QA-251 branch (debug)   Env: python pty, Linux
Steps: 1. Start hexe in a pty (`TERM=dumb`). 2. Close the pty master.
Expected: "SIGHUP: the terminal went away; shutting down", clean exit.
Actual: the shutdown runs (log shows the SIGHUP line, proxy and engine stopped), then `panic: failed printing to stderr: Input/output error (os error 5)` from `<Terminal<CrosstermBackend<..>> as Drop>::drop` in `app::run` (ratatui `eprintln!`s when showing the cursor fails on the dead tty), exit status 101 and a crash file. Not caused by QA-251 (same path on the old input source). Fix idea: show the cursor ourselves and `mem::forget`/drop the backend without ratatui's `Drop` printing, or skip the cursor restore after a hang-up.
## J2 hands-on (Settings › Keymap), build 851b349c

Real binary in tmux at 80x24 / 200x60 (plus 60x15, 20x8 too-small screen), keyboard and mouse, throwaway `--config-dir` with `walkthrough_seen = true` and a CRLF `keymap.toml` with comments and an old `[repeater]` section. Scripts: `scripts/qa/J2_lib.py`, `J2_start.py`, `J2_k.sh`, `J2_race.py`. Passed: rebind / Del / reset / `+ add` / Ctrl+Z (live in help, palette, status hints, dispatch; comments and CRLF kept; old section migrated), conflict default is never "Bind, unbind it", cross-context shadow warning (wrapped), QA-260 lockout (Quit, palette, kitty-only remainder, "Bind, unbind it" taking Ctrl+P), capture cancelled by Esc / click / resize / paste / focus loss, typed `x` + Enter binds nothing (default `Cancel`), Ctrl+Q bindable, `/alt-only` + note, `+N` chips, full title in the detail line, outside edit kept on save (QA-262), broken file and read-only file/dir refused clearly, mouse (click, double click, `+ add`, `‹` `›`, row menu, Bind button). No blocker.

### QA-330: Selection jumps to the next row after the first bind of an action read from a legacy `[repeater]` entry   [fixed]  severity: minor
Item: J2   Build: 851b349c   Env: tmux 200x60 and 80x24, Linux
Steps: 1. keymap.toml with `[repeater] "repeater.send" = "f9"`. 2. Settings › Keymap › Recast, select Cast request. 3. Enter, F8, Enter.
Expected: Cast request stays selected (as for Focus next pane, which follows its row to "Bound here").
Actual: after the reload the selection sits on "Next request in history". An immediate second Enter would then change the wrong action. Later binds of other rows keep the selection.
Fix [QA-cli]: `Settings::set_config` captured the kept selection *after* replacing the config, so the migrated entry's two deprecation-warning rows vanished and `self.row` pointed at a neighbour before `keys_config_changed` read it. The selection is now captured against the old config (`keep_key_selection`) before `self.config` changes and passed in. Test `settings::tests::keymap::a_bind_that_migrates_a_legacy_entry_keeps_the_row_selected`.

### QA-331: Ctrl+Z refuses to undo a bind that migrated a legacy `[repeater]` entry   [fixed]  severity: minor
Item: J2   Build: 851b349c   Env: tmux 80x24, Linux
Steps: 1. keymap.toml as in QA-330. 2. Bind Cast request to F8 (file now has `[recast] "recast.cast" = "f8"`, the `[repeater]` entry removed). 3. Ctrl+Z.
Expected: the file returns to the old text, or a clear reason.
Actual: toast `Not undone · recast.cast is an unknown key`; file unchanged, the undo stack is not usable for this change. (Undo of binds on non-legacy entries works, also across leaving and re-entering Settings.)
Fix [QA-cli]: the undo tried to restore the legacy `[repeater] repeater.send` line verbatim, which re-introduced the deprecation warning the dry run then rejected. `Settings::undo_last` now folds a legacy also-restore of the same action into the canonical entry (`canonical_keymap_key`), so the undo sets `[recast] recast.cast` back to its old value and never writes the legacy name. The binding returns to what it was, warning-free. Test `settings::tests::keymap::undo_of_a_bind_that_migrated_a_legacy_entry_restores_the_binding`.

### QA-332: Refusal toasts are cut at 80 columns, hiding the reason   [fixed]  severity: minor
Item: J2   Build: 851b349c   Env: tmux 80x24
Steps: Remove Ctrl+P from Open command palette while only Ctrl+Shift+P remains (or "Bind, unbind it" Ctrl+P onto Quit).
Expected: the "needs a key without kitty" reason readable.
Actual: status bar shows `! Not saved · Open command palette needs a key witho…` / `needs a ke…`; the explanation (kitty) is cut, and no other place shows it.

### QA-333: Keymap parse error text runs two sentences together   [fixed]  severity: trivial
Item: J2   Build: 851b349c   Env: tmux 80x24
Steps: append a duplicate `[recast]` table to keymap.toml outside hexe; open Settings › Keymap.
Expected: `invalid table header: duplicate key ...`.
Actual: `invalid table headerduplicate key `recast` in document root` (the TOML library's newline is dropped when the message is flattened).
### QA-310: a path-only (or port-only) include rule puts every host, `0.0.0.0/0` and `::/0` in tool scope   [fixed, L9 review fixes]  severity: major
Item: L9 (scope gate, pre-existing in `Scope::norm_host_status`/`range_status`; also the Tools form and L5 actions)   Build: main 01875194   Env: unit probe, Linux
Steps: 1. Scope: include `app.test`, include a path-only rule (any host, path `/app`). 2. Scan with nmap…, type `0.0.0.0/0` (or `8.8.8.8`, `evil.example`, `::/0`), Enter.
Expected: those hosts are out of scope (the rule names no host; the scan form itself skips it as "names no host", and scope/mod.rs says "a host is in scope when an include rule names it"), so the confirm is the recorded-override one.
Actual: `prepare_scan` gives `Decision::Allowed` for all four; the confirm reads `In scope: 0.0.0.0/0` with `Enter runs it`. `HostMatcher::Any` includes count as covering `(0, u128::MAX)` in `range_status` and match every host in `norm_host_status`, whatever their path/port limits. A bare `*` include meaning "everything" is tested on purpose (review_tests), so the fix is a scope-semantics decision: suggested, an `Any`-host include counts for tools only when it is host-wide (no path/port/protocol limit). Not fixed in the L9 review (shared gate, needs a decision).

### QA-311: Scan with nmap's default target needs a scope override when an exclude is limited to a port   [fixed]  severity: minor
Item: L9   Build: main 01875194   Env: unit test, Linux
Steps: include `10.0.0.0/24` and `app.test`, exclude `10.0.0.5:22` and `app.test:22`; open Scan with nmap….
Expected: the default target passes the gate as is (module docs: "every target passes the scope gate").
Actual: both were the default target; the confirm was the destructive override (`Not in scope: …`), and confirming it scans the excluded port. Fix: `scope_targets` skips any target whose status is not in scope as `an exclude limits its ports` (`SkipReason::Limited`); regression `scope_targets_skip_targets_a_port_limited_exclude_meets`.

### QA-312: no size warning for huge typed ranges (`0.0.0.0/0`, `10.0.0.0/8`, `::/0`)   [fixed, L9 review fixes]  severity: minor
Item: L9   Build: main 01875194
Out of scope they get the recorded-override confirm (Cancel default), which is the gate working; but in scope (an include of `10.0.0.0/8`, or QA-310) a 16M-address `-p- -sV` run is one Enter away and the confirm never says how many addresses it covers. Suggest an `N addresses` line (warn above e.g. 65 536) in the scan confirm.

### QA-313: port- or protocol-limited include rules give whole-host scans   [fixed, L9 review fixes: a confirm warning]  severity: minor
Item: L9 (tool scope is host-level by design, scope/mod.rs)   Build: main 01875194
Include `10.0.0.1:443`: the default target is `10.0.0.1` and `All TCP ports` scans 65 535 ports with `In scope` and no override. Either skip such rules in `scope_targets` (`limited to ports`) or say so on the source line; the gate itself is a design question shared with the Tools form.

### QA-314: IPv4 CIDR prefixes above 32 (`10.0.0.1/33`) pass target validation   [fixed, L9 review fixes]  severity: trivial
Item: L9 / tools::target   Build: main 01875194
`host_of` accepts any prefix ≤ 128 for an IPv4 address; scope treats `10.0.0.1/33` as a name with a prefix (out of scope, override confirm), nmap then fails with "Illegal netmask". Refuse it in the form instead.

### QA-320: `html.text` draws no form controls   [fixed, R4 UX review]  severity: major
Item: R4   Build: 8f14c768   Env: UX review (docs/ux/render.md §10)
Expected: forms visible in text mode: method, action, field names, hidden values (reconnaissance).
Actual: `Email Password Sign in`; inputs, hidden fields and the form target were invisible.
Fix: `render::html::forms::annotate_forms` writes a `form POST /session` row and `[input: email]`, `[password: password]`, `[hidden: csrf=7f3a9c]`, `[button: Sign in]` labels (also checkbox/radio/file/select/textarea) between private-use markers before parsing; drawn in `TextStyle::Form` (muted italic). Runs after the shield, so escapes in values stay escapes and a page's own marker characters are stand-ins. Tests: `review_tests::forms_are_shown_with_their_fields`, `marker_characters_in_a_page_are_escapes`, `forms::tests::*`, snapshots.

### QA-321: the Raw/Render renderer switch (Alt+N) is not discoverable; Alt-only   [fixed, R4 UX review]  severity: major
Item: R4   Build: 8f14c768   Env: UX review
Expected: header and status bar name the switch; a non-Alt default.
Actual: `HTML · HTML text ▸` only; `render.cycle` bound to `alt+n` only.
Fix: header row `HTML · HTML text ▸ · Alt+N source` (live label, next renderer's short name); status bar `Alt+R raw · Alt+N renderer` while a Render view has focus (Proxy, Recast, Oracle); `render.cycle` = `["alt+n", "f6"]`, palette title "Cycle renderer (this response)". Tests: `html_r4::cycle_renderer_is_discoverable`, snapshots.

### QA-322: truncation only said in the last row   [fixed, R4 UX review]  severity: minor
Fix: `StyledText::cut` (`256 KiB of 1.2 MiB`) for HTML text, HTML source and the decoded body; the header row adds `· truncated · …`. Tests: `review_tests::cut_output_carries_a_hint`, `html_r4::truncated_output_is_flagged_in_the_header`.

### QA-323: link targets look like body text; no way to reach or copy one   [fixed, R4 UX review]  severity: minor
Fix: the link list is muted under `── Links (shown, never followed) ──`; the Render menu offers `Go to link [n] target` / `Copy link [n] target` for the link at the caret (`RenderCmd::GoToLink` / `CopyLink`; nothing is followed). Tests: `review_tests::the_link_list_is_muted_under_a_heading`, `html_r4::links_at_the_caret_can_be_reached_and_copied`.

### QA-324: an escape in a table cell shifts the column rule   [fixed, R4 UX review]  severity: minor
Fix: each stand-in is followed by fillers up to its escape's width, so html2text lays the escape out at its drawn width; fillers are dropped when drawing. Test: `review_tests::escapes_keep_table_rules_straight`.

### QA-325: nested lists should be indented   [fixed, R4 UX review]  severity: minor
Fix: html2text already indents nested levels (2 cells); pinned by `review_tests::nested_lists_are_indented`.

### QA-326: combining marks are always escaped in HTML text   [fixed, R4 UX review]  severity: minor
Fix: up to `MAX_COMBINING` (2) combining marks after a visible base character are drawn (`http::display::is_combining_mark`); more, or one without a base, are escapes. HTML source keeps the editor's model. Test: `review_tests::combining_marks_and_nul`.

### QA-327: NUL shows as `�`   [fixed, R4 UX review]  severity: minor
Fix: `&#0;` and a raw NUL show as `\u{0}` (the standard's U+FFFD replacement is skipped for display). Test: `review_tests::combining_marks_and_nul`.
Fix (QA-251 review): `terminal::release_backend` drops the ratatui `Terminal` after showing the cursor itself and leaks it when that write fails (no `eprintln!`), used by `app::run` and the startup hand-over; on SIGHUP (app and startup prompt) `terminal::detach_stderr_after_hangup` points fd 2 at `/dev/null`, so nothing later on the shutdown path can panic on the dead terminal. Whichever hexe notices first (SIGHUP: exit 0; a failed write: exit 1, error only in the log), the orderly shutdown runs and no crash report is written. Regression: `tests/pty_hangup.rs` (new `PtyRun::hang_up` closes every master fd; failed with the panic before the fix).

### QA-360: A partial escape sequence read just before the reader stops leaves `hexe-input` blocked in `read(2)`; it then steals the external editor's first keys   [fixed]  severity: minor
Item: QA-251 review (pre-existing: the old mio source blocked the same way, and `EventStream`'s drop did not wait at all)   Build: QA-251 merge + review fixes (debug)   Env: python pty, Linux
Steps: 1. Recast tab with a request, `[editors] recast = "$EDITOR"`, an editor that reads the tty (`dd bs=256 count=1`). 2. Write `Ctrl+E` and, in a separate write right after (< 1 ms), `ESC [`. 3. When the editor starts, type `abc`.
Expected: the editor reads `abc` (or `ESC [abc`); hexe gets nothing while the editor runs.
Actual: log `terminal input thread still running after stop`, the editor reads nothing; `abc` went to the `hexe-input` thread (into the carry-over, delivered to hexe after the editor). Cause: crossterm's tty source, after `poll` says readable, loops on `read(2)` until a whole event parses; stdin is blocking, so a lone `ESC [` (or half a UTF-8 char) blocks the read with crossterm's reader lock held, and the stop's wake pipe cannot reach it. The drop waits its 250 ms and lets the editor start anyway. If nothing is typed in the editor, the next `InputReader::spawn` (its `EventStream::new` takes the same lock) blocks the UI thread until a key arrives. Not reachable by hand (the partial must arrive within ~1 ms of `Ctrl+E`/`Enter` on the startup prompt); a split escape sequence on a slow link resolves itself when the rest arrives. Unit test `drop_with_a_stuck_read_is_bounded_and_keeps_the_late_event` pins the 250 ms bound and the carry-over. Fix ideas: read the tty ourselves (own `poll`/non-blocking `read` on a fresh `/dev/tty` description with `O_NONBLOCK`, so stdout's flags are untouched) and feed crossterm's parser only complete reads, or bound `spawn` with `try_lock`-like behaviour (not offered by crossterm).
Fix: on unix the reader now reads the tty itself (`terminal::reader::Tty`) — one `poll(2)` then one `read`, never a loop — and decodes with `terminal::decode`, so a partial escape sequence is kept in the decoder's buffer and the read never blocks; a stop is noticed within one 100 ms slice, so the thread is never stuck and the external editor keeps its own first keys. SIGWINCH is turned into `Event::Resize` by the same reader (a self-pipe), so dropping crossterm's reader loses no resize events. Regression: `terminal::decode::tests::a_partial_sequence_waits_for_its_rest`, and `tests/pty_startup.rs`/`tests/pty_probe.rs` exercise the real reader and its hand-overs.

### QA-361: Keys read by the startup prompt's reader but not handled are replayed after the keys the A6 probe captured, i.e. out of order   [fixed]  severity: minor
Item: QA-251 review / A6 (pre-existing: crossterm's own buffer behaved the same with `EventStream`)   Build: QA-251 merge + review fixes (debug)   Env: Rust pty harness, `TERM=xterm-256color`, `HEXE_TEST_PROBE_CAP_MS=1500`, `[startup] mode = "prompt"`
Steps: 1. Startup prompt shown. 2. Write `Enter Ctrl+P a b` in one write, then `c d` 30 ms later (while the app's probe owns stdin).
Expected: the palette opens with `abcd` (keys in the order typed).
Actual: (racy, seen 1 in 2) the palette shows `ab`: `c d` came through the probe (`ProbeEvent::Typed`) and were handled first, in the Proxy tab; `Ctrl+P a b`, read by the startup reader and moved to the carry-over when it stopped, are yielded only once the app's `InputReader` starts after the probe. Fix idea: drain the carry-over (`terminal::reader`) at the start of `app::event_loop`, before any probe event, or hand it to the probe's replay first.
Fix: `app::event_loop` now drains the shared carry-over (`terminal::reader::take_carry`) and replays those events right after the first frame, before the probe can capture anything, so keys the startup prompt read keep the order they were typed in. Regression: `terminal::reader::tests::take_carry_drains_unhandled_events_in_order`.


## L9 hands-on (Scan with nmap…), build 97048c3b

Verdict: no blocker, no major. Scripts: `scripts/qa/L9_lib.py`, `L9_a.py` … `L9_k.py` (fake nmap only; 127.0.0.1 and documentation addresses). Passed: entry points (`n`, palette, empty-state button, no-selection menu), prefill and "N left out" reasons (80x24 and 200x60), no-include message, Tab focus cue, profile names and argv, rescan submenu (IPv4, IPv6-only, name-only host; `not installed` rows), QA-310 (path-only `/app`: `0.0.0.0/0`, `::/0`, `8.8.8.8`, hostname, `127.0.0.1` all "Not in scope" in the scan form, the Tools form and a service action; bare `*` covers everything), QA-312 large-scan warning, QA-313 port note, QA-314 (`/33`, `::/129` refused), refusals of leading `-`, `-iL`, ranges, `*`, `;`, `$()`, short forms, mixed families, excluded target and CIDR with an excluded address, run imports into Services with one end toast and the Results head, failed UDP without root imports nothing, kill -9 of nmap (`failed (sig 9)`), rapid n/Esc/Tab, resize to 60x15, 20x8, 300x80 with the form open.

### QA-370: empty-state hints read `(unbound)` behind the open scan form   [fixed, QA-tools]  severity: minor
Item: L9   Build: 97048c3b   Env: pty, 300x80, Linux
Steps: 1. Target › Services, no hosts. 2. Press `n` at 300x80 (background visible beside the form).
Expected: the empty state keeps `Scan with nmap · n` / `Import scan… · i`.
Actual: `Scan with nmap · (unbound)` and `Import scan… · (unbound)` while the form is open (the lookup uses the modal's context). Back to `· n` after Esc. Script: `L9_g.py`, `L9_h.py` (ROWS=80 COLS=300).
Fix (QA-tools): `render_tree` and the Services detail pane derive their empty-state/filter-bar hints from the view's own `base_chain(SVC_TREE/SVC_DETAIL)` rather than `pane_chain`, which reports the modal's context while a form is open (the Credentials pane already did this). The Services empty state itself became buttons (L1/L4), so its literal `· (unbound)` text was already gone; the same root cause also made the filter bar's `/ filter…` hint read blank behind every Target modal — now fixed (7 snapshots updated: the hint behind the import/wordlist/origin/completion/scan/edit prompts shows `/`). Test: `target::tests::l9::the_empty_state_behind_the_form_keeps_the_view_bindings`.

### QA-371: a long pasted target list is cut silently and then reported as an invalid target   [fixed, QA-tools]  severity: minor
Item: L9   Build: 97048c3b   Env: pty, 80x24
Steps: 1. `n`. 2. Paste 20 000 space-separated IPv4 addresses (`L9_k.py`). 3. Enter.
Expected: a clear "target list too long" message (or all of it kept).
Actual: the field keeps only a prefix; the cut lands mid-address and the form says `Invalid target "10": numeric host must be a dotted-quad IPv4 address`. No crash.
Fix (QA-tools): `recast::input::LineInput` now tracks when a paste/type is cut at `MAX_INPUT_CHARS` (`truncated()`, cleared the moment the text shrinks). `review_scan` checks it first and shows `the target list is too long · it is cut at N characters, so scan fewer hosts at a time` instead of validating the cut-off token. Tests: `recast::input::tests::an_overlong_paste_is_flagged_as_truncated`, `target::tests::l9::an_overlong_pasted_target_list_is_reported_not_mis_validated`.

### QA-372: wrong reason for an out-of-range CIDR prefix on IPv6 and for a negative prefix   [fixed, QA-tools]  severity: minor
Item: L9 (QA-314)   Build: 97048c3b   Env: pty, 80x24
Steps: 1. `n`, type `::1/129` (or `10.0.0.0/-1`), Enter.
Expected: `an IPv6 CIDR prefix is at most 128` (IPv4 `/33` already says `at most 32`).
Actual: refused, but `only a numeric CIDR prefix may follow '/'`, which misleads for `/129`. Script: `L9_c.py`.
Fix (QA-tools): `tools::target::host_of` normalises the address first, then checks the prefix against the family: an empty prefix says `a CIDR prefix is required after '/'`, a negative one `a CIDR prefix must not be negative`, a non-numeric one keeps `only a numeric CIDR prefix may follow '/'`, and an in-range digit string over the max gives `an IPv4/IPv6 CIDR prefix is at most 32/128`. Test: `tools::target::tests::cidr_prefix_reasons_are_family_specific`.

### QA-373: the "N left out" line loses its last reasons at 80 columns   [fixed]  severity: minor
Item: L9   Build: 97048c3b   Env: pty, 80x24
Steps: 1. Scope with 3 skipped includes (`*.corp.test`, `198.51.100.0/30` with an excluded address, `app.test` with a port-limited exclude). 2. `n`.
Expected: all three reasons visible (the "an exclude limits its ports" reason is the QA-311 one).
Actual: two rows only; the third is `app.tes…`, so its reason is cut. At 200x60 all three show. Script: `L9_a.py`.
Duplicate: the same html2text width failure as QA-234; the R4 fix round handles it there (L8 review).

### QA-350: ffuf imports stored secrets from the command line in clear   [fixed, L8 review]  severity: major
Item: L8   Build: main 0f27a10b   Env: unit + project DB canary scan
Steps: import an ffuf JSON whose `commandline` holds `-H X-Session-Token: S`, `-H Authorization: Bearer -S` (a token starting with `-`), `-H=Proxy-Authorization: Basic S` / `-b=sid=S` (Go's inline `-flag=value`), `-H 'X-Api-Key: S'` (quoted name), `-d user=a&pass=S`, `-u http://a/?key=S`.
Expected: no secret in the Imports row (target.md §15.27: "never stored in clear").
Actual: all seven reached `imports.nmap_args` in the project DB; only `SECRET_HEADERS` names, `-b <space> value` and URL passwords were masked, and any word starting with `-` closed a value.
Fix: `redact_ffuf_command_line` regroups by ffuf's own flag list (`-H=`/`--H` too; other `-words` stay in the value), masks `-H` values whose name is a credential's (shared list + the nmap fragments `auth/token/key/secret/pass/session/cookie/…`, quotes ignored), `-b`/`-cookie` whole (inline too), `-d` bodies by key (JSON/XML whole when a credential word appears), credential query keys in URLs, then the jobs masking. Tests: `tools::ffuf::tests::ffuf_command_lines_never_keep_a_secret`, `hostile_ffuf_command_lines_never_panic` (proptest), `assets::tests_l8::no_ffuf_secret_reaches_the_database` (scans the DB file and WAL for a canary; fails on 0f27a10b).

### QA-351: Jobs mask only six header names in a stored command   [fixed, L8 fix round]  severity: minor
Item: S4 (seen in L8 review)   Build: main 0f27a10b   Env: code review
Steps: run an action/tool whose argv holds `-H "X-Session-Token: S"` or `-H "Private-Token: S"`.
Expected: masked like `Authorization`.
Actual: `jobs::redact_spec` masks a `Name: value` argument only for `SECRET_HEADERS` (authorization, proxy-authorization, cookie, x-api-key, api-key, x-auth-token); the job row and display command keep other credential headers. The ffuf import now uses the nmap-style name fragments (QA-350); the job masking should do the same for header-shaped arguments.
Fix: one rule, `redact::secret_header_name` (the six names, or an HTTP-token name holding a credential fragment), used by `jobs::looks_secret`/`redact_spec` and the ffuf masking. Tests: `redact::tests::secret_header_names`, canary scan `tests/jobs.rs::credential_like_headers_never_reach_the_database_file`.

### QA-352: Asking about a batch's ffuf origins is quadratic   [fixed, L8 review]  severity: minor
Item: L8   Build: main 0f27a10b   Env: unit
Steps: `Import scan…` with `~/ffuf/*.json` over 8–64 reports of 10 000 distinct origins each.
Expected: the question in about a second.
Actual: origins were merged across files by a linear search (cloning both keys per compare): 2 files took 6.9 s in a debug build; 64 would take hours of a blocking thread with the prompt on `Working…`.
Fix: merged through a `HashMap` index. Test: `assets::tests_l8::a_batchs_many_origins_merge_in_linear_time` (8 × 10 000 origins, 2.5 s).

### QA-353: A huge ffuf `commandline` is copied ~5× while masked   [fixed, L8 review]  severity: minor
Item: L8   Build: main 0f27a10b   Env: code review
Steps: an ffuf JSON within the 256 MiB import cap whose `commandline` is ~250 MiB.
Expected: only the stored head (4 KiB) is worked on.
Actual: the whole string was split, regrouped, copied into a `CommandSpec`, masked and joined before the 4 KiB cut: over 1 GB peak on a 7 GB box.
Fix: `redact_ffuf_command_line` reads at most `MAX_COMMAND_LINE` (64 KiB), cut at a word boundary *before* masking (a word cut short could lose what marks it secret, e.g. a URL's `@`). Test: `tools::ffuf::tests::huge_command_lines_are_cut_before_masking`.

### QA-354: "Add as service" says nothing about scope   [fixed, L8 fix round]  severity: minor (UX)
Item: L8   Build: main 0f27a10b   Env: code review
Steps: import an ffuf report with hits on an origin the scope excludes (or does not include); the origin dialog asks.
Expected: the dialog says `out of scope` / `excluded by scope` for that origin. Adding a record sends nothing, so a warning, not a refusal, fits; actions on it stay scope-gated.
Actual: `Add: host x, service 443/tcp https (ffuf import)` with no scope hint; the new host lands in Services like any other.
Also noted for ux-engineer (not bugs): (a) the de-dup makes a Skip final for that file; re-adding a skipped origin needs the file changed or the service added by hand. Acceptable if the Skip line says so (it reads "counted on the import"). (b) "Create finding" on an imported URL is refused (`no job run to cite`): no data loss, a finding can still be written by hand; a follow-up, not a blocker.
Fix: the dialog adds `! <host> is out of scope · adding it changes no scope; tools still ask`; the checklist marks rows `· out of scope` / `· excluded` with a warn line. Never refused. (a) is answered by "Import again" (UX §15.28 #4). Tests: `origins::tests::origins_out_of_scope_are_marked`, `tests::l8::an_origin_out_of_scope_is_marked_not_refused`.

## R4 hands-on (HTML text / source), build 97048c3b

Real binary in a pty, 80x24 and 200x60, proxying a local python origin (`scripts/qa/R4_origin.py`, `R4_*.py`). Pages: login+CSRF, article (nested lists, tables), error, hostile (ESC, OSC 52, C1 raw and as entities, bidi, ZWSP, NUL, fake form row), windows-1252, `<meta>` charset, UTF-16 BOM, ISO-2022-JP, rowspan/colspan bomb (~500 KB), 5000-deep divs, 600-deep lists, 4.6 MiB page, over-limit 5.2 MiB page. Passed: pty stream strict UTF-8 with no OSC, stray C0, bidi or zero-width characters and no payload escape (`R4_l.py`, both sizes); Alt+N and F6 cycle text, source and decoded body (Proxy and Recast); right-click menu `Go to link [n] target` / `Copy link [n] target` copies the target as shown (javascript: and external URLs too) and the origin log shows no link fetched; forms `form POST /session`, `[hidden: csrf=7f3a9c]`, `[password: …]`; the fake form row in text is plain, real rows muted italic; charset rows correct for 1252 / meta 1251 / ISO-2022-JP / UTF-8 BOM; bombs, deep nesting, and 4.6 MiB (4.6 s first render, spinner, UI stays at ~70 ms, truncation hint in the subtitle and end row) bounded; resize reflows at ~0.37 s; 60x15 / 20x8 show the too-small screen.

### QA-390: UTF-16 HTML never renders as HTML text (shown as hex "Other")   [fixed]  severity: minor
Fix: the render pipeline now classifies the decoded body with `classify_with_charset`, consulting the `Content-Type` charset (and a UTF-16 BOM) so UTF-16 HTML classifies as HTML before the binary/NUL sniff, and the HTML renderer's existing `charset::detect`/`decode` reads it (BOM, then Content-Type, incl. the no-BOM `charset=utf-16le` case). Magic bytes still decide first, so a relabelled image is not affected. Tests: `classify::tests::utf16_markup_is_classified_with_its_charset`; existing `render::html` UTF-16 decode tests.
Item: R4   Build: 97048c3b   Env: pty 120x30, Linux
Steps: 1. Serve `Content-Type: text/html` with a UTF-16LE BOM body (`/utf16`), or `text/html; charset=utf-16` with BOM (`/utf16h`), or `charset=utf-16le` without BOM (`/utf16nobom`). 2. Proxy history, select, Alt+R.
Expected: charset detection (BOM, then Content-Type) decodes it, as for ISO-2022-JP, and HTML text / source work (docs/ux/render.md §9).
Actual: classified "Other · Decoded body" with `⚠ Content-Type says text/html; the bytes look like something else` and a hex dump; Alt+N says "Only Decoded body can show other here". The binary sniff (NULs) runs before charset detection, so the BOM / declared charset is never consulted. Safe, but UTF-16 pages cannot be read in Render.

### QA-391: table row misaligned when a cell holds a third combining mark (escaped)   [fixed]  severity: minor
Fix: `shield` now tracks the base character and combining-mark count exactly as the renderer does, and swaps a mark the renderer would escape (past `MAX_COMBINING`, or with no base) for a stand-in padded with fillers to the escape's width — so html2text lays the table/wrapping out for the width actually drawn, keeping column rules straight. Tests: `html::shield::tests::overflowing_combining_marks_are_padded`, `html::review_tests::escaped_combining_marks_keep_table_rules_straight`.
Item: R4 (QA-324 / QA-326 follow-up)   Build: 97048c3b   Env: pty 160x40
Steps: 1. Serve `<table border=1><tr><td>e U+0301 U+0302 U+0303 x</td><td>b</td></tr><tr><td>\x1bzz</td><td>c</td></tr><tr><td>plain</td><td>dd</td></tr></table>` (`/marks2`). 2. Render, HTML text.
Expected: every `│` and rule on the same column; the cell is padded by displayed width.
Actual: the rule is 8 cells wide and the other rows put `│` at +8, but the first row ends its cell 15 cells in (`e..\u{303}x      │b`, `│` at col 98 vs `┬` at col 91). Cells that carry marks/escapes are padded as if the marks counted. Cosmetic; also seen with `/marks` (no border) where the columns drift.
## L8 hands-on (ffuf JSON import, Import scan…) — build 6207e48d

Verified OK: sniffing (-oN advice, other JSON, empty, truncated, UTF-16 LE/BE), Tab completion (`+22 more · type to narrow`, none, dir), globs, `-oA` batch with one summary toast, wildcard-in-directory refusal, known-service filing (also by validated name), one-origin dialog hides the prompt, checklist keys and mouse (rows, label, `[ Add N ]`), `R`/click `[ Import again ]` re-asks origins, nmap "Already imported" stays a toast, 5000 origins (cap 32), hostile hosts (ANSI, RLO, IDN, overlong, userinfo), 60 MB / 136k-hit file (10000 cap, RSS 91 MB), 100000-deep JSON, mashed input, resize to 10x4 and back with a dialog open. Secrets: every canary in the ffuf `commandline` (Bearer, `-H=Proxy-Authorization:`, X-Session-Token, Private-Token, X-Api-Key, `--H`, single-quoted, `-b`, `-d pass=`, `?key=`, URL passwords, secrets past the 64 KiB cut, `config.headers`) is absent from the screen, Imports list, project DBs, WAL and decompressed zstd blobs (scripts/qa/L8_scan.py), except QA-400/401 below. QA-351 (X-Session-Token / Private-Token / X-Api-Key in a job argv) is fixed.

### QA-400: job command masking misses `-b`, `-d` and `-H=Name: value`, which the import masks   [fixed, verified at 0b3d6981]  severity: major
Item: L8 (QA-351 retest)   Build: 6207e48d   Env: pty, 120x40 and 80x24, Linux
Steps: 1. Add `[[actions]]` (tool "ffuf", output ffuf-json, wordlist common) with args containing `"-b","sid=CANARY_COOKIE_ff66","-d","user=a&pass=CANARY_PASS_gg77","-H=Proxy-Authorization: Basic CANARY_PROXYAUTH_bb22"` next to `"-H","X-Session-Token: …"`. 2. Run it on a service (fake ffuf in PATH). 3. Look at the run confirm, Tools > Output, then grep assets.sqlite (`jobs` table). Script: scripts/qa/L8_d.py then scripts/qa/L8_scan.py.
Expected: same masking as the ffuf import (`-b` whole, `-d` by key, `-H=` joined header by name); nothing in clear.
Actual: `-H 'X-Session-Token: «redacted»'` is masked, but the confirm, the Output header and `jobs` contain `-H=Proxy-Authorization: Basic CANARY_PROXYAUTH_bb22 -b sid=CANARY_COOKIE_ff66 -d user=a&pass=CANARY_PASS_gg77` in clear.
Fix: one argument masking for jobs and the import (`jobs::secret_ranges_with` → `flag_secret_ranges`): every tool's joined `-X=value`/`--flag=value` reads as its value; for ffuf (program file name `ffuf`) `-b`/`-cookie` whole, `-d`/`-data*` by key (JSON/XML whole), URL query keys, headers by name. It feeds `redact_spec`, `inline_redactions` (Output scrubbing), `looks_secret`, so the display command, import command (Imports list), stored argv, Output and DB all mask; `redact_ffuf_command_line` regroups the words and masks with the same routine. Test: `tests/jobs.rs::joined_and_ffuf_style_secrets_are_masked_everywhere` (canary across every form and the DB file).

### QA-401: import leaves a backslash-quoted header name unmasked   [fixed, verified at 0b3d6981]  severity: minor
Item: L8   Build: 6207e48d   Env: pty, 80x24
Steps: import an ffuf JSON whose commandline is `ffuf -w /x -H "\"X-Auth-Token\": CANARY_QUOTEDHDR_ee55"` (also `\"Authorization\": …`). Script: scripts/qa/L8_c.py (cases Q2, Q4).
Expected: masked like `-H '"X-Auth-Token": v'` (Q1, which is masked).
Actual: `mask_header` trims plain quotes only; the name `\"X-Auth-Token\` is not recognised, value stored in clear in `imports`. (Real ffuf joins argv without escaping, so this needs a hand-written or wrapper-made report; low likelihood.)
Fix: `redact::secret_header_name` also trims backslashes around the name. Test: `redact::tests::secret_header_names`, and the QA-400 canary test.

### QA-402: origin "out of scope" marks ignore the port   [fixed, verified at 0b3d6981]  severity: minor
Item: L8 (QA-354)   Build: 6207e48d   Env: pty, 80x24 and 200x60
Steps: scope: include host 127.0.0.1, plus exclude host 127.0.0.1 port N. Import an ffuf report with hits on 127.0.0.1 on several other ports. Script: scripts/qa/L8_e.py.
Expected: only the origin on port N is marked (`excluded`).
Actual: every 127.0.0.1 origin is marked `· out of scope`, and the one-origin dialog says `! 127.0.0.1 is out of scope`, while the Services footer says `● in scope`. `scope_warning` asks `target_status(host)` with no port. Without the port exclude there are no marks.
Fix: `origins::scope_warning` asks `Scope::url_status` with the origin's scheme and port. Test: `origins::tests::a_port_exclude_marks_only_its_port`.

### QA-403: origin / Already-imported dialogs are a fixed 56 columns wide; text is clipped at every size   [fixed, verified at 0b3d6981]  severity: minor
Item: L8   Build: 6207e48d   Env: pty, 80x24 and 200x60
Steps: open the one-origin dialog with a 127.0.0.1:port origin, or the "Already imported" dialog of an ffuf file.
Expected: dialog grows to its content (it has room: 200 columns) or wraps.
Actual: `Add:  host 127.0.0.1, service 48502/tcp http (ffuf impo…`, `! 127.0.0.1 is out of scope · adding it changes no scop…`, `Import again: its origins with no service are asked abo…`; the Skip line shows a stray `…` after its padding (`(counted on the import)       …┃`). Same at 200x60.
Fix: `Dialog::sized_to_content` (up to 100 columns) for the origin and "Already imported" dialogs; the padded Skip line no longer cuts. Test: `tests::l8::the_origin_dialog_fits_its_text_and_keeps_its_keys`.

### QA-404: stale toast hides the dialogs' status-bar keys; the checklist keys never fit at 80 columns   [fixed, verified at 0b3d6981]  severity: minor
Item: L8 (UX fix 2)   Build: 6207e48d   Env: pty, 80x24 and 200x60
Steps: import any file (toast `Imported …`), then import an ffuf file with unknown origins at once.
Expected: status bar `⏎ add · Esc skip` / `⏎ add · Space toggle · A all · Esc skip all`.
Actual: the toast stays in the status bar and the hints are absent until the next key clears it; at 80x24 the checklist's hints never fit and the bar reads `Target │ Intercept off │ ◆ default`. The one-origin dialog at 80 columns with no toast does show them.
Fix: a dialog's status text or a tool modal's keys (`ToolView::modal_keys`) take the whole status bar ahead of a toast; under 100 columns the checklist reads `Space · A · ⏎ · Esc`. Tests: as QA-403, `several_origins_are_one_checklist`.

### QA-405: origin checklist has no cursor marker, no scroll cue, and the 32 cap is silent   [fixed, verified at 0b3d6981]  severity: minor
Item: L8   Build: 6207e48d   Env: pty, 80x24
Steps: import an ffuf report with 40 (or 5000) unknown origins; press Down/Space. Script: scripts/qa/L8_i.py, L8_h.py.
Expected: the selected row is marked without relying on colour (other lists use `▸`), the list shows it scrolls (`13 of 32`), and the dialog says how many origins are not offered.
Actual: the cursor is a background-colour change only (cells 238 vs 235; invisible with NO_COLOR); 13 of 32 rows show at 24 rows with no cue; the title/buttons say `Add 32` for 5000 origins. The Imports row later says `5000 URLs skipped`, which hides that 4968 origins were never offered.
Fix: `▸` marks the cursor row; a list that scrolls or is capped gets a row `1–12 of 32 ↓ · showing 32 of 5000 origins · the rest are skipped` (the engine now reports the total, `assets::Asked`). Test: `tests::l8::a_long_checklist_shows_its_cursor_scroll_and_cap` (snapshot).

Not filed (known follow-up): "Create finding" on an imported URL is refused (`an ffuf import found it · no job run to cite`).

### QA-440: `project::tests` fail now and then under the full workspace run ("open in another hexe")   [fixed]  severity: trivial
Item: test flake (seen while gating L8 fix round 2)   Build: L8 worktree on main 2026-11-09   Env: unit, `cargo test --workspace --no-fail-fast`
Steps: run the whole workspace suite under load (several agents building).
Expected: green.
Actual: once per run or so one `project::tests` case (`a_legacy_default_is_migrated_and_said_once`, `a_session_opens_default_then_remembers_the_last`) fails with `project … is open in another hexe (pid N)`; the same tests pass alone and on a rerun of `hexe-tui --bin hexe`. Likely a stale lock or pid check racing other test processes. Not touched by L8.
Cause (same as QA-431): not shared state between the tests (each has its own tempdir). Another test thread's `Command::spawn` forks a child that holds a copy of the lock descriptor until it execs (close-on-exec acts only at exec); the `flock` belongs to the shared open file description, so dropping `ProjectLock` (close only) left the project locked for that window and the reopen saw our own pid. Reproduced in 3 of 10 runs (4 project-test failures) with `hexe … project:: tools:: external_editor onboarding render_view --test-threads=64` (the `project::` filter alone runs no spawns and never failed).
Fix: `ProjectLock` drops with an explicit `flock(LOCK_UN)` on unix (releases the description even while a forked copy lives) — a real product race too (a tool spawn racing a reopen). Test: `project::lock::tests::dropping_releases_the_lock_while_a_forked_copy_lives` (`try_clone` makes the forked copy deterministically; failed before with `Some(Some(<own pid>))`).

### QA-430: html.chromium never run against a real browser   [fixed]  severity: major (test gap)
Resolved in the R5 review (Chromium 156 + bwrap 0.11 + unshare): the browser tests run, not skip; they first failed (QA-510) and pass after the fix.
Item: R5   Build: R5 commit   Env: dev box without Chromium or bwrap (util-linux unshare 2.41 only)
Steps: `cargo test -p hexe-core --features render-chromium render::chromium` on a Linux host with `chromium` (or Chrome) and `bwrap`/`unshare` on `PATH`.
Expected: `hostile_page_makes_no_connection` and `a_page_renders_without_scripts_or_network` run (not `SKIPPED`) and pass; the sandbox starts inside the user+net namespace (both wrappers); `Page.setDocumentContent` works with scripts disabled; the 16 000 px cap and the meta-refresh abandon behave as documented in `docs/ux/render.md` §11.
Actual: both tests print `SKIPPED (html.chromium): Chromium unavailable here: chromium not found`. Only the unit tests (argv, wrapper argv, forbidden flags, lockdown order with a recorder, classifier, bridge with a real WebSocket client, profile 0700/sweep, launch-failure classification) and the namespace egress probe (`unshare`, via bash `/dev/tcp`, zero connections) ran. Hands-on test also needs a terminal with kitty/Sixel/iTerm2 graphics.

### QA-431: `project::tests::open_target_opens_creates_or_refuses_by_kind` flakes under load   [fixed]  severity: minor (test)
Item: none (seen while gating R5; the test came with main at the R5 merge)   Env: dev box, parallel agents, `cargo test --workspace --features render-chromium`
Steps: run the whole hexe-tui test binary while other builds load the machine.
Expected: passes.
Actual: failed once with `project /tmp/.tmpKzH70G/temporary/20261109-101238-46e546bd is open in another hexe (pid 3528207); close it or pick another project with --project`; passed alone three times and in the default-feature run. Looks like the lock-owner check sees a live pid that is not the owner (another test in the same binary, or a reused pid); not related to rendering.
Cause: not shared state between the tests (each has its own tempdir). Another test thread's `Command::spawn` forks a child that holds a copy of the lock descriptor until it execs (close-on-exec acts only at exec); the `flock` belongs to the shared open file description, so dropping `ProjectLock` (close only) left the project locked for that window and the reopen saw our own pid. Reproduced in 3 of 10 runs (4 project-test failures) with `hexe … project:: tools:: external_editor onboarding render_view --test-threads=64` (the `project::` filter alone runs no spawns and never failed).
Fix: `ProjectLock` drops with an explicit `flock(LOCK_UN)` on unix (releases the description even while a forked copy lives) — a real product race too (a tool spawn racing a reopen). Test: `project::lock::tests::dropping_releases_the_lock_while_a_forked_copy_lives` (`try_clone` makes the forked copy deterministically; failed before with `Some(Some(<own pid>))`).

## R5 review (Chromium renderer), main after fb837afd, Chromium 156.0.8078.79 + bwrap + unshare 2.41

### QA-510: `ChromiumRenderer::render` panicked outside a tokio runtime; the browser tests never passed   [fixed]  severity: major
Item: R5   Env: core `render::chromium::ChromiumRenderer::host`
Steps: `cargo test -p hexe-core --features render-chromium render::chromium` on a box with Chromium.
Expected: `hostile_page_makes_no_connection` and `a_page_renders_without_scripts_or_network` pass.
Actual: both panicked at `mod.rs:168` "there is no reactor running": `render()` (a plain fn) called `tokio::spawn` for the host task, and the tests built the future outside `block_on`. The app calls it from the runtime, so production worked, but the trait method panicked for any caller outside one, and the egress evidence had never run green.
Fix: `host()` uses `Handle::try_current()` and the render fails with "no async runtime for Chromium"; the tests call `render` inside the runtime. Test: `render::chromium::tests::render_outside_a_runtime_does_not_panic`.

### QA-511: `Fetch` interception alone let `<link rel=prefetch>` and preconnects out   [fixed]  severity: minor (defence in depth)
Item: R5   Env: core `render::chromium::host::CdpPage`, `profile`
Steps: run the hostile fixture through hexe's real launch/lockdown with a fake wrapper that drops the namespace and the black-hole proxy flags (only interception + scripts off left).
Expected: zero connections on the local sink (design §4.6: every layer holds).
Actual: `GET /prefetch` plus four bare connections (preconnect/speculative sockets): prefetch is sent detached from the frame, outside `Fetch.requestPaused`. The shipped configuration was never exposed: the namespace alone and the proxy alone each gave zero (per-layer probe below), and no namespace ⇒ unavailable.
Fix: the profile ships `Default/Preferences` with `net.network_prediction_options = 2` (removes the preconnects), and `harden` adds `Network.setBlockedURLs` for http/https/ws/wss/ftp (removes the prefetch); requests refused there count toward the footer's blocked counter via `Network.loadingFailed` (`blockedReason = inspector`). **R6 note:** the blocked URLs also stop images before `Fetch` pauses them; R6's history fulfilment must exempt image loads (e.g. `BlockPattern { block: false }` per resolved URL first) and keep this test green. Tests: `render::chromium::tests::interception_alone_blocks_every_request` (real browser), `profile::tests::profiles_are_private_and_removed_on_drop` (Preferences).

### QA-512: on the `unshare` fallback a SIGKILLed hexe orphans Chromium   [fixed]  severity: minor
Item: R5   Env: core `render::chromium::args::Isolation::Unshare`
Steps: no `bwrap` on `PATH` (only util-linux `unshare`); render a page; `kill -9` hexe.
Expected: the browser dies with hexe (as under bwrap, which has `--die-with-parent` and its own pid namespace: checked, 9–11 Chromium processes all gone within 2 s of a SIGKILL).
Actual (by construction): `unshare --user --map-current-user --net` execs in place and sets no parent-death signal, so after a SIGKILL (no `kill_on_drop`) the browser keeps running in its netless namespace until idle; its profile is swept on the next start. Suggest `setpriv --pdeathsig KILL` (util-linux, next to `unshare`) before `/bin/sh`, or `unshare --fork --pid --kill-child`. No network exposure (namespace holds).
Fix: `Isolation::Unshare` now carries an optional `setpriv` path, and the command becomes `setpriv --pdeathsig KILL -- unshare --user --map-current-user --net --fork --pid --kill-child -- /bin/sh …` (`args.rs`). `--pid --fork` gives the browser its own pid namespace (so the whole 9–11-process tree is torn down together, like bwrap) and `--kill-child` kills the forked pid-1 when `unshare` exits; `setpriv --pdeathsig KILL` makes the kernel SIGKILL `unshare` the instant hexe dies — including a raw `kill -9` of hexe, since pdeathsig survives the non-setuid exec chain. `setpriv` is detected on `PATH` (`find_isolation`); without it the browser still dies on a graceful hexe exit (`kill_on_drop` → `--kill-child`) but may outlive a SIGKILL — one fewer guarantee, never weaker isolation. Egress stays zero (the network namespace is unchanged; the egress tests still pass). Regression test: `render::chromium::tests::a_sigkilled_parent_takes_the_unshared_browser_tree_with_it` builds the real wrapper around a pid-1 `flock` holder, SIGKILLs only the stand-in parent, and asserts the lock frees within 2 s (skips where `unshare`/`setpriv`/`flock` or namespaces are unavailable). Confirmed the old shape orphaned the tree and the new one does not.

Checked, no issue: real egress zero for the hostile fixture (CSS, `@import`, `@font-face`, images/srcset/poster/SVG image, favicon, iframe/object/embed, prefetch/preconnect/dns-prefetch, meta refresh, form auto-submit, fetch/XHR/WebSocket/beacon/STUN) with the full stack; per-layer probe with plain headless Chromium on the same page: no protection 24 connections, black-hole proxy only 0, bwrap only 0, unshare only 0. Scripts: setScriptExecutionDisabled + `--blink-settings=scriptEnabled=false`; `<script>` did not run (first pixel green); content via `Page.setDocumentContent`, never chromiumoxide `set_content`; no `BrowserConfig`/`no_sandbox` anywhere, `check_argv` on every argv, sandbox failure ⇒ `SandboxUnavailable`. Profile 0700, deleted after the render, a SIGKILLed run's profile swept on the next start. 50 000-deep, 8 MiB, 10⁶ px page: timed out at 30 s cleanly (`a_huge_deep_tall_page_stays_bounded`), caps 16 000 px / 16 Mpx unit-tested. Deviations: the loopback bridge is host-side and in-process (the browser has no loopback in its namespace, so cannot reach it; 128-bit path token, `Origin` refused, one session) — no weaker isolation; the 150 ms settle only affects whether a late meta refresh abandons the shot, never egress. Deps: chromiumoxide =0.9.1 tree MIT/Apache-2.0/MIT-0/CC0, `reqwest` without TLS, no aws-lc/openssl/native-tls in Cargo.lock; builds on 1.88 both ways.

## L11 review (ffuf with your session), main after L10 merge, fake ffuf only

### QA-460: the start-up sweep only unlinked a killed session's `session-request.http`   [fixed]  severity: minor
Item: L11   Env: core, `jobs::manager::sweep_stale_job_dirs`
Steps: hexe killed with `kill -9` while an ffuf session run is live; start hexe again.
Expected: like `cred-*` files, the request file (cookie, Authorization) is overwritten before the directory goes.
Actual: the sweep overwrote only names starting `cred-`; `session-request.http` was just unlinked with the directory (its blocks keep the session).
Fix: the sweep also wipes `REQUEST_FILE_NAME`. Test: `tests/l11_session.rs::qa_a_killed_sessions_request_file_is_overwritten_by_the_sweep` (reads the inode through a held fd: all zeros).

### QA-461: the confirm showed the template row's query string   [fixed]  severity: minor
Item: L11   Env: core `actions::session::find_session` → TUI session line
Steps: the best session row is `GET /account?access_token=…`; open ffuf's run confirm.
Expected: no secret in the confirm beyond the template's label (§15.30 names `#1234 GET /account`).
Actual: the line showed `/account?access_token=…` (path and query as stored).
Fix: the shown path cuts the query to `?…` (the request file never used it: its target is the action's `-u` path). Test: `actions::session::tests::the_shown_path_never_carries_the_query`.

### QA-462: L10 batches did not refuse a session run in core   [fixed]  severity: minor
Item: L11 × L10   Env: core `actions::batch::BatchRefusal::of_prepared`
Steps: hand `BatchPlan::new` a prepared run with `uses_session()`.
Expected: refused (the comments in batch.rs and the engine say "refused in core").
Actual: accepted; batches were safe only because the engine passes `session: None`.
Fix: `BatchRefusal::Session` ("carries a session"). Test: `tests/l11_session.rs::qa_a_batch_refuses_a_session_run`.

Checked, no issue: argv, `/proc/<pid>/cmdline` and env of the fake ffuf, stored command, Output, transcript, DB/WAL files hold no cookie/token, raw or base64/percent-encoded (`qa_cmdline_env_and_encoded_echoes_hold_no_session`); the queue-time re-read refuses a deleted row and a row whose `Host` names another site (`qa_queue_time_reread_refuses_gone_and_foreign_host_rows`); a forged session shape (`-request /etc/passwd` in hexe's slots, another proto, the marker twice) is refused at submit (`qa_a_forged_session_shape_is_refused`). The file's `Host` is the origin's authority, so ffuf connects where `-u {origin}` went (same name resolution as before L11; no regression of L7's pin, which is a history-matching pin). Not filed: header values from history that contain `FUZZ` get fuzzed by ffuf (functional, not a leak); cookie values under 8 bytes are scrubbed only as part of the whole header.

## L11 hands-on (ffuf with your session), real binary in a pty, fake ffuf, 127.0.0.1 only

### QA-500: session toggle dead-ends in "Terminal too small" at 80x24 when the command paths are long   [fixed]  severity: minor
Fix: review confirms (session L11, batch L10, jobs, scope) no longer dead-end when they do not fit. The too-small fallback is replaced by a scrollable review (`ui::overlay::review_view` → `ReviewView::{Full,Scroll,TooSmall}`, `render_review_scroll`): the dialog fills the height, its body scrolls (up/down/pageup/pagedown/wheel, `Dialog::handle_reviewed` + `scroll_delta`; arrows/page arrive as raw keys in a dialog's `global` chain) with `▲`/`▼` cues, and the key line + button row stay on screen. The session toggle `S` (and every other key, Enter to confirm, Esc to cancel) works while scrolled (QA-500), so the user can turn the session back off in the constrained view. Fails closed is preserved: below a usable viewport (terminal under the 60×16 app minimum, where the whole screen already shows the "too small" notice) the dialog still refuses and only Esc/Cancel answers it (`ReviewView::TooSmall`). Tests: `dialog::tests::a_review_dialog_scrolls_and_stays_answerable`, `tools::target::tests::s3_qa::a_command_too_long_for_the_terminal_scrolls_and_stays_reviewable`, updated snapshot `run_long_command_60x16`, existing `tools::jobs::tests::the_jobs_confirm_cannot_run_below_the_size_that_shows_it` (fails-closed at 20×8).
Item: L11   Build: 6379ead2   Env: pty, 80x24, Linux; ffuf and wordlist paths ~90 chars (a worktree-style `.../target/qa/j5/bin/ffuf`, `.../wl.txt`)
Steps: 1. History holds a same-origin request with Cookie/Authorization. 2. Services, select the http service, Run menu, ffuf: the confirm fits (session row, Run button). 3. Press `S` (or click the toggle).
Expected: the session confirm shows (it adds the warn line, two or more rows), or the toggle is refused with a hint.
Actual: the whole dialog is replaced by `Terminal too small to review this command · Enlarge the window to see it · Esc cancels` with only `[ Cancel ]`. `S`/click/Enter do nothing there, so the user cannot even toggle the session back off (only Esc, then re-open). With short paths (~15 chars) the same flow fits at 80x24 (on-state ends row 23, top row unchanged), and 200x60 is fine. Fails closed, so no leak; the on-state is just taller than the off-state by the warn line plus a longer wrapped command.
Suggestion: when the on-state does not fit, keep the dialog on the off view and toast `Not enough room for the session note · enlarge the window`, or let the toggle work in the too-small view.

### Checked, no issue (L11 hands-on; scripts/qa/L11_a.py, L11_b.py, L11_c.py, L11_e.py)
- Confirm: label `Send my session (Cookie/Authorization) with each request · S`; on: `Session: #2 GET /api/x` + warn `Cookie, Authorization sent to localhost:PORT with every request`; keys `Enter runs · E edits · S sends session · Space ticks` (on: `… Esc cancels`); top row unchanged on toggle at 80x24 and 200x60; Don't-ask greyed `(not offered with a session)` and inert for Space and click; toggle by `S` and by click both work; no toggle/line at all with empty history.
- Run: fake ffuf got `-request <job>/session-request.http … -request-proto http`, file mode 0600 while running, dir 0700, correct `Host: localhost:PORT`, both cookie and Authorization present; file and dir gone afterwards. ffuf `/proc/<pid>/cmdline` + `environ`, hexe's own cmdline/environ, the screen, jobs panel: no cookie/token (raw, base64, hex, percent forms). Jobs panel shows `-request '«session template #2»'`.
- QA-460 re-test: `kill -9` hexe (reaped) mid-run, restart: a held fd on the leftover file reads all zeros, dir removed. (A zombie hexe still answers kill(0), so the sweep correctly waits until the parent reaps it.)
- Spoofed-Host history rows (`Host: evil.example`, and `Host: localhost:<other port>`) were newer than the real ones and were never chosen: no `SPOOF` text in the request file, template stayed #2.
- Edit with `-request` as an argument: refused in the editor (`-request reads the request … not allowed in an edited command`). Any edit that keeps `-u` drops the session row.
- L10 batch (Run action on matching services): no toggle, no `S` hint; pressing `S` and running: both jobs without `-request`, no canary in argv.
- DB: canaries only in `history.sqlite` messages (the captured seed requests, expected); none in assets.sqlite (zstd blobs decoded), findings, config, logs, WAL (none present).

### QA-470: L10 × L11 merge left main red; no test that batch jobs never carry the session   [fixed]  severity: blocker
Item: L10   Build: 65ba252b   Env: `cargo test --workspace`
Steps: build main after merging L10 on top of L11.
Expected: compiles; core refuses any batch run that sends the user's session (L11 "never batched").
Actual: `PrepareEnv`/`RunOptions` literals in `actions::batch` tests, `engine::actions::prepare_batch` and `tests::l10` lacked the new `session` field (E0063). Once compiled, `BatchRefusal::of_prepared` checked intrusive/argv secret/credential but not `PreparedAction::uses_session()`, so the "refused in core" promise rested only on the engine passing `session: false`.
Fix: compile fix on main (7c0bea0e); the core refusal is QA-462 (`BatchRefusal::Session`, 7dea4e09, L11 fix round). Test: `actions::tests::l11::qa470_a_batch_job_never_carries_the_session_even_with_a_template` (a template exists for the origin, yet no approved batch job argv/command has `-request` or the session file).

### QA-471: a batch whose job-end notices were missed never ends   [fixed]  severity: major
Item: L10   Build: 65ba252b   Env: unit
Steps: run a batch of ffuf on many services with lots of output so the jobs broadcast lags (`JobsResync`); some `JobChanged` ends are dropped.
Expected: the batch still ends with its summary toast, or Stop clears it.
Actual: `Batches::running` waited for an end per member forever: title stuck at `ffuf 6/7`, every later batch refused with `ffuf runs on services · stop it first`, and Stop could not clear it (the jobs had already ended, nothing to cancel) until restart.
Fix: on `EngineNotice::JobsResync` a running batch asks `jobs_list` and replays the summaries through `on_job`. Test: `tests::l10::qa471_missed_job_ends_are_read_back_after_a_resync`.

### QA-472: batch scope boundary lacked direct tests   [fixed]  severity: minor
Item: L10   Build: 65ba252b   Env: unit
Added: `actions::batch::tests::qa472_each_approved_run_is_rechecked_against_the_scope_at_submit` (scope narrowed after confirm: only that run fails `recheck_scope`), `qa472_path_only_includes_and_excluded_ports_skip_the_service` (QA-310 path/port-only includes, excluded port), `qa472_a_name_resolving_elsewhere_is_skipped` (name-only host resolving out of scope / to an excluded address).

### QA-473: quiet job-end entries of a batch can outlive it   [fixed]  severity: trivial
Item: L10   Build: 65ba252b   Env: code review
Steps: a batch member's job end is never seen by the Jobs panel (missed notice, QA-471), then the batch ends.
Expected: the Jobs panel forgets the batch's quiet entries when the batch ends.
Actual: `notify::Quiet` keeps that member until 16 later batches push it out; a later single run of the same action on that service (queued after the batch began) has its end toast swallowed once. Not fixed here: sending `JobQuiet::Drop` from `finish_if_done` races the Jobs panel receiving the same `JobChanged` after Target (tool order), which would un-quiet a real batch end. Suggest a `JobQuiet::End { batch }` applied by the Jobs panel after its own pass, or claiming by job id once known. Quit and project switch restart the process, so nothing leaks across them.
Fix: `finish_if_done` sends `JobQuiet::End { batch }`; the Jobs panel marks the batch ended and drops it after handling the notice (`Quiet::sweep`), so the batch's last end is still kept quiet. Test: `tests::l10::qa473_the_jobs_panel_forgets_a_batch_once_it_ended`.

Reviewed, no issue: trust from a batch's "don't ask again" is the same per-project trust as a single run's (documented in §15.29, intended); remembered edits go through the edit rules in `prepare_with` (a stored edit with a typed `-request` is refused there, so each service is skipped, never run with it); per-host limiter and 256 cap enforced in the engine as well as the UI; prepare/resolve runs on engine tasks; Stop cancels queued (late ids on arrival) and running jobs.

## L10 hands-on (real binary in a pty, fake ffuf/nmap, 127.0.0.x only; scripts `scripts/qa/L10_*.py`)

### QA-530: queued batch runs still start after their host is excluded from scope   [fixed, verified]  severity: major
Item: L10   Build: 0645621c   Env: pty 80x24, Linux
Steps: 1. Scope `127.0.0.0/24`; import hosts 127.0.0.1 and 127.0.0.3 (3 HTTP services each). 2. Make the fake ffuf block (a `hold` file). 3. Run "Run action on matching services…" > ffuf: common paths > Run all (6 jobs: 2 start, 4 wait queued behind the per-host limit). 4. Select host 127.0.0.3, press `e` (`Excluded · 127.0.0.3`; the host detail says `excluded · tools never run`). 5. Release the fake ffuf.
Expected: the queued runs on 127.0.0.3 do not start (scope re-checked when a job starts, or they fail); only the 127.0.0.1 runs finish.
Actual: `ApprovedAction::recheck_scope` runs only when the job is submitted (queued). The queued 127.0.0.3:41004 and :41005 jobs then started and finished against the excluded host (runs.log START lines, Jobs `done`). A batch of up to 256 paced jobs makes the window long. Script `scripts/qa/L10_f.py`. Same gap for any queued Tools job; a batch widens it.
Fix: the `JobManager` watches the live scope (`watch_scope`, the engine's raw `SharedScope`) and re-checks every job's connected hosts (`model::vet_hosts`, keeping the stored override) the moment it leaves the queue for `Running`, in `run_job` just before spawn. If a host is now excluded (or has left scope with no override), the job fails with `<host> excluded from scope before the job started`, spawns nothing and imports nothing. Queue-time (`submit_vetted`) and confirm-time checks stay. Applies to every job, batch or single. Tests: `tests/jobs.rs::a_queued_job_excluded_after_queueing_never_starts`, `a_single_queued_job_excluded_after_queueing_never_starts`, `a_queued_job_that_stays_in_scope_runs_normally`.

### QA-531: batch confirm cannot be reviewed (so not run) at 80x24 with ordinary-length paths   [fixed]  severity: minor
Fix: same shared change as QA-500 — review confirms (the L10 batch confirm included) now scroll instead of refusing, so a long wordlist path is reviewable and the batch is runnable at 80×24; the buttons stay reachable. See QA-500 for the mechanism and tests.
Item: L10   Build: 0645621c   Env: pty 80x24
Steps: 1. State dir `target/qa/j5` (paths ~45 cells), 7 http services, run the batch.
Expected: the review fits 24 rows or scrolls (the spec shows it at 80x24).
Actual: `Terminal too small to review this command · Enlarge the window to see it` with only `[ Cancel ]`; Enter does nothing. With short `/tmp/l10` paths the confirm needs 22-23 rows; a real wordlist path (~75 cells) will not fit, so on a stock 80x24 the batch can be unrunnable. Script `L10_b.py` (without `SHORT`).
Left open (L10 fix round): same root cause as QA-500 (L11). A real fix is a shared change to the review dialog (scroll or wrap-and-still-confirm the command block), which touches every review surface (L5/L9/L11/L10) and its snapshots; it is not a cheap, safe change for this fix round, so it is deferred to the QA-500 work and tracked there. The batch confirm already drops optional note lines first; no batch-only trim reliably fits a 75-cell path at 80x24 without hiding the command.

### QA-532: `Not batched` toast for a credential action is cut at 80 columns   [fixed, verified]  severity: minor
Item: L10   Build: 0645621c   Env: pty 80x24
Steps: pick list, Enter on `tok: needs secret` (an `[[actions]]` with `secret_env`).
Actual: `Not batched · actions that need a credent…` (the useful end of the reason is cut). Intrusive and secret-in-argv rows show their reason in the row. `L10_c.py`.
Fix: the toast now uses the short reason (`BatchRefusal::short`, `needs a credential`), not the long sentence, so it fits the 44-cell budget whole (`Not batched · needs a credential`).

### L10 passed (no issue)
Entry points by palette, no-selection menu and host menu (`Run on this host's HTTP services`), keys and mouse; pick title `Run on N shown · filter … scope` follows filter and chip; intrusive/credential/secret rows disabled, `Not batched` toast; `· N services` never cut; confirm lists 5 targets then `+N more`, `Skipped: N not in scope`, one command, no override; `ffuf 3/7` title with filter text whole; one summary toast (`1 failed` after kill -9 of a job); `Shift+S` and the menu Stop row cancel all running and queued jobs (150 jobs, no process left, nothing started afterwards, a new batch is accepted); a second batch is refused `ffuf runs on services · stop it first`; path-only include gives `No in-scope HTTP service`; a planted hostile remembered edit (`-request /etc/passwd`) is ignored (own command runs, no session); a normal remembered edit is shown in the confirm; over 256 refused `narrow the filter`; 200 jobs with 20k-line noisy output end with the toast and the title clears (QA-471 not reproducible); resize 200x60/80x24/60x15/40x10/20x8 clean, no panic. Port-limited include or port-only exclude act per host (documented, QA-310).
## R5 hands-on (Chromium renderer), 2026-11-09

Run: real binary in a pty (`scripts/qa/R5_run.py <scenario>`, helpers `R5_origin.py`, `R5_listener.py`, `R5_launch.py`), `--features render-chromium`, Chromium 156 + bwrap, `[render] protocol = "kitty"` forced (no graphics terminal). Passed: Chromium shown under auto, Alt+N / F6 cycle Chromium -> text -> source -> body -> Chromium with the active renderer named in the header; normal page drawn (kitty escapes emitted, footer `HTML · 570 × 800 px · 0 requests blocked · kitty`); `chromium not found` (PATH without it) falls back to html.text with the reason when pinned; heavy page times out cleanly at `timeout_secs` (5 s and 30 s) with the palette still opening during the render; selecting another row cancels the page (CPU drops, browser idles) and the idle browser exits after 120 s with its profile deleted; egress page (img, link, iframe, video, CSS url, form, object to a local listener) -> 10 requests blocked, listener saw 0 connections; meta-refresh page -> `Chromium failed: the page tried to navigate … · showing HTML text`; kill -9 of the browser -> next render restarts it; Ctrl+Q mid-render -> hexe exits, 0 chromium, hexe profile removed, alt-screen and mouse mode restored.

### QA-540: Chromium unavailable with a long `$TMPDIR`; the reason is cut off and cryptic   [fixed, verified]  severity: major
Item: R5   Build: e6eead06   Env: pty 120x40 and 300x30, Linux, Chromium 156, bwrap 0.11
Steps: 1. `TMPDIR=<~120-char directory>` (e.g. a deep project dir) 2. start hexe with `--features render-chromium`, `[render.renderer] html = "html.chromium"` 3. open any HTML response in Render.
Expected: Chromium renders (profile path only needs to fit what Chromium needs), or the view says plainly what is wrong (path too long).
Actual: `Chromium unavailable (could not start: [..:ERROR:content/zygote/zygote_linux.cc:662] write: …` (one truncated line, no hint about the cause) and HTML text shows. Under `auto` nothing at all is said. With `TMPDIR=/tmp/r5qa` the same build renders. Cause is the profile directory `<TMPDIR>/hexe-chromium-<pid>-<rand>` growing past the unix socket path limit (Chromium's SingletonSocket); a short `TMPDIR` works. Suggest: create profiles under a short fixed path (e.g. `$XDG_RUNTIME_DIR/hexe-chromium-…` or `/tmp`) or check the length up front and say so.
Fix: profiles go under the shortest of `$XDG_RUNTIME_DIR`, `/tmp` and the temp dir (`render::chromium::profile::base_dir`), so a long `$TMPDIR` is bypassed; and `Profile::create` refuses up front, before launch, when `<profile>/SingletonSocket` would exceed 104 bytes, with the actionable reason `temp path too long for Chromium (NNN > 104 bytes): set TMPDIR or XDG_RUNTIME_DIR to a shorter directory` (`profile::tests::too_long_a_base_is_refused`). A `StartFailed` is a visible warning row under `auto` too (QA-541).

### QA-541: unavailable Chromium is silent under `auto`   [fixed, verified]  severity: minor
Item: R5   Build: e6eead06   Env: pty 120x40
Steps: 1. PATH without chromium (bwrap kept), `[render.renderer] html = "auto"` 2. render an HTML response.
Expected (docs/ux/render.md §11): unavailable shown as a muted build row.
Actual: HTML text with no row saying Chromium is missing; Alt+N never offers it. Only a pinned `html.chromium` explains (`Chromium unavailable (chromium not found)`). A user who built with the feature and sees no Chromium has no hint why.
Fix: under `auto` the service names the highest-priority renderer that is *faulted* here (binary missing, sandbox/start failure) in a **visible ⚠ row**, `Chromium unavailable (<reason>) · showing HTML text` (`RenderService::first_fault_before`, `render_view::tests::snapshot_render_chromium_unavailable`). `not compiled in` / `no terminal graphics` stay muted build facts. Test `service::tests::auto_names_an_up_front_fault_it_skipped`.

### QA-542: render timeout under `auto` neither falls back nor names the renderer   [fixed, verified]  severity: minor
Item: R5   Build: e6eead06   Env: pty 120x40
Steps: 1. `/heavy` page (3000 nested blurred 1800 px divs, `scripts/qa/R5_origin.py`) 2. open in Render, auto.
Expected: CONFIG says under `auto` a failing renderer hands over to the next with a warning row; header names the renderer.
Actual: after `timeout_secs` the pane shows only the header `HTML` and `✗ render timed out after 30 s · Alt+N tries another renderer`; no html.text fallback and no renderer name in the header. (Navigation failures do fall back.) Timing itself is exact (30.6 s) and the UI stays responsive.
Fix: a `TimedOut` (and `Failed`) under `auto` now hands over to the next renderer with a warning row like a navigation failure; a pinned one keeps the timeout, and `RenderFailure` carries the renderer name so the Failed header reads `HTML · Chromium` (`service::tests::auto_timeout_falls_back_and_names_the_renderer`, `render_view::tests::snapshot_render_chromium_timeout`).

### QA-543: switching tool tab does not cancel an in-flight Chromium render   [fixed, verified]  severity: minor
Item: R5   Build: e6eead06   Env: pty 120x40
Steps: 1. start rendering `/heavy` 2. click the Recast tab 3. watch `ps`.
Expected: leaving the page cancels the render (task asked: switch away mid-render).
Actual: the page keeps rendering at ~390 % CPU for the whole timeout (30 s) with nobody looking; only selecting another history row cancels it (CPU drops to ~5 %, browser then idles and exits after 120 s).
Fix: `ToolView::on_hide` (called for the tool being left in `app::select_tool`) cancels the pane's in-flight render (`RenderPane::on_hidden`); `on_show` renders it again on return (`render_view::tests::leaving_the_tab_cancels_the_render`).

### QA-544: Chromium's own `org.chromium.Chromium.*` dir left in `$TMPDIR`   [fixed, verified]  severity: minor
Item: R5   Build: e6eead06   Env: Linux
Steps: render once, then quit hexe (also: idle exit after 120 s, kill -9 of hexe).
Expected: no hexe-related leftovers.
Actual: hexe's `hexe-chromium-<pid>-*` profile is removed, but an `org.chromium.Chromium.XXXXXX/` dir (SingletonSocket + SingletonCookie symlink, a few bytes) stays in `$TMPDIR` every run; the profile sweep only matches `hexe-chromium-*`, so they accumulate. After kill -9 of hexe the profile dir itself also stays until the next start (as documented; swept next run).
## Test isolation (project tests under load), 2026-11-09

### QA-520: `engine::tests::a_busy_port_leaves_the_proxy_stopped_and_restart_recovers` flakes at high test parallelism   [fixed]  severity: minor (test)
Item: none (seen while reproducing QA-431)   Env: `hexe` test binary, `--test-threads=64`, loaded dev box
Steps: run the whole `hexe-tui --bin hexe` binary with `--test-threads=64` a few times.
Expected: passes.
Actual: failed 3 of 5 runs with `timed out waiting for listener running`: after `drop(blocker)` the restart sees `port in use` again on the same ephemeral port. Likely another test binds that port (ephemeral reuse) between the drop and the restart; the test has no retry or reserved port.
Fix (2026-11-10, `engine/tests.rs`): the blocker now binds a port **below** the ephemeral range (`reserved_listener`, scanning 20000..ephemeral-floor, pid-spread), so no sibling `bind(:0)` can be handed the same port while it is briefly free between `drop(blocker)` and `restart_proxy`. The test still asserts the restart rebinds the *same* address. Falls back to an ephemeral port only if no low port is free.

### QA-521: `external_editor::tests::unix::…` (fake-editor tests) flake at high test parallelism   [fixed]  severity: minor (test)
Item: none (seen while reproducing QA-431)   Env: `hexe … project:: tools:: external_editor onboarding render_view --test-threads=64`, loaded dev box
Steps: run that filter ten times (or `tools:: external_editor`).
Expected: passes.
Actual: `waits_for_a_slow_editor` and `non_zero_exit_and_signals_discard` failed once each in ten runs; after the QA-431 fix, `lf_head_is_applied_as_saved_with_a_caveat`, `oversized_file_is_discarded`, `hostile_temp_paths_stay_one_argument` and `unchanged_and_editor_final_newline_are_no_changes` failed too (8 of 30 runs). Confirmed: `NotStarted { skipped: ["argv: Text file busy (os error 26)"] }`. Cause: the same fork race as QA-431 in another shape. `Fixture::editor` writes the fake editor with `fs::write`, and a child forked meanwhile by another test thread holds the writable descriptor until its exec, so exec'ing the script fails with `ETXTBSY` (rust-lang/rust#114554). Suggested fix: retry the spawn briefly on `ETXTBSY` (raw os error 26), or run the fake editors through `/bin/sh <script>`.
Fix (2026-11-10, `external_editor.rs`): the real `spawn` now retries on `io::ErrorKind::ExecutableFileBusy` (50 × 10 ms, ≤ ~0.5 s) before surfacing it. This is a general hardening of the exec path (the transient error is a kernel/libc race, not a real writer); hexe never writes the user's editor, so the budget is invisible in practice and only the fake-editor tests exercise it. Regression test `a_transient_text_file_busy_is_retried_not_surfaced` holds a writable descriptor open across the spawn and releases it mid-retry, asserting the editor still starts (`Unchanged`, not `NotStarted`). The real spawn path holds no writable fd to anything it execs, so no production race exists.
Fix: the browser's `TMPDIR` is pointed inside the profile (`<profile>/tmp`), so Chromium's `org.chromium.Chromium.*` scratch dirs land there and are deleted with the profile — nothing is left in the shared temp dir, and no sweep of that shared dir (which also holds the user's own Chrome dirs) is needed (`profile::tests::profiles_are_private_and_removed_on_drop`). kill -9 leftovers are still swept at the next start by pid.

## R5 fix re-check (2026-11-10, scripts/qa/R5b_check.py)

QA-540..544 and UX must-fix 1 (F6 in header, status bar M-N/F6) and 3 (visible unavailable/timeout row under auto, Chromium named in header) re-verified in a pty (Chromium 156, bwrap): 116-char TMPDIR renders; tab switch drops Chromium CPU 403% -> 1% and returning re-renders; no new org.chromium.Chromium.* after a render or graceful quit; off-box img/link/iframe page gave 0 listener connections.

### QA-620: pending state is a bare `Rendering…` on a fresh render, even with `html.chromium` pinned   [fixed]  severity: minor
Fix: `RenderPane` now keeps the pinned `[render.renderer]` choices (threaded through `render_config` → `RenderPane::configure`). `ensure` names the pending label from the quick pick, then the last renderer, then a pinned renderer for the response's category (`pinned_name`: a best-effort `classify` on the raw body — exact for the common uncompressed case, bare for a content-encoded body since the engine classifies the decoded bytes, so it never mis-names). A fresh pinned HTML render now shows `Rendering with Chromium… …`; pure `auto` and `off` stay a bare label. Test: `render_view::tests::qa620_a_pinned_renderer_is_named_in_a_fresh_pending_label`.
Item: R5 (UX must-fix 2)   Build: 72f7e636   Env: pty 120x40, Linux, Chromium 156
Steps: 1. `[render.renderer] html = "html.chromium"` 2. open a slow page (/heavy) in Render 3. watch the pane.
Expected: `Rendering with Chromium… Ns / Ms`.
Actual: `Rendering… 3s / 6s` (elapsed/timeout shown, renderer not named). The name appears only after an Alt+N/F6 pick or a re-render (`Rendering with Chromium… 1s / 12s`). RenderPane::start (render_view/mod.rs ~779) names only a quick pick or the last renderer, not a pinned one. Under pure auto a bare label is defensible.

## R7 — sandboxed PDF renderer (hayro), 2026-11-10 (qa-engineer review of 5724fb4a)

### QA-700: `run_worker` hangs if the worker writes past the output cap and never exits   [fixed, regression test added]  severity: medium
Item: R7   Build: 5724fb4a   Env: Linux
Steps: parent spawns a worker that floods stdout beyond `MAX_PNG_BYTES + 1024` and does not exit (e.g. `sh -c 'exec cat /dev/zero'`); reproduced by `render::pdf::tests::a_worker_that_floods_stdout_past_the_cap_does_not_hang_the_parent`.
Expected: the parent bounds its read (it does — memory never grows past the cap) and then fails cleanly; no hang.
Actual: the bounded reader stops reading at the cap, so the child blocks forever on a full stdout pipe, and the post-exchange `child.wait().await` (outside the `timeout` that only wrapped the exchange) waited unboundedly — the render future never resolved and the worker lingered. Not reachable by a mere hostile PDF (the real worker's one response is ≤ 16 Mpx → well under the 96 MiB cap), so it needs a buggy/compromised worker, but the design requires this path to be robust.
Fix (this review, `crates/hexe-core/src/render/pdf/mod.rs`): wrap the reap in `tokio::time::timeout(REAP_GRACE, child.wait())` and SIGKILL (process group) on elapse. Regression test as above; it returns in ~2 s instead of hanging.

### QA-701: reduced-isolation (no bwrap/unshare) is not surfaced for PDF   [fixed]  severity: low
Item: R7   Build: 5724fb4a   Env: any box without bwrap/unshare, or non-Linux
Steps: run a PDF render where `sandbox::find_isolation` returns `None` (no wrapper on PATH).
Expected: per `sandbox.rs` module docs, "the footer notes reduced isolation."
Actual: the renderer caches `Isolation` only to build the argv; it is never returned in `RenderOutput`/surfaced, so the Render footer shows nothing about the missing namespace layer. Security is still sane — egress is zero either way (hayro opens no sockets; verified by the egress test running the worker directly, i.e. the macOS/Windows path), so this is a documentation/UX gap, not silently unsafe. Either wire a "reduced isolation" note (ux-engineer) or soften the module-doc claim.
Fix: the renderer now threads the resolved isolation out as `PdfInfo { sandboxed, pages_rendered, pages_total, max_pages }` on `PageInfo`/`PixelPage`, and the Render view draws a persistent `TextStyle::Warn` note "⚠ no network sandbox (bwrap/unshare not found)" when `!sandboxed` (pixel path `render_view/draw.rs`; text path `pdf::text_to_view`), plus a muted page-count note when pages were capped. Snapshots `render_pdf_capped_80x24` / `render_pdf_worker_failed_80x24`; tests `render_view::tests::pdf_r7::{a_capped_unsandboxed_pdf_says_both, a_whole_sandboxed_pdf_is_quiet}` and `pdf::tests`. (Wired by the R7 UX fix that landed on main; verified present and green while closing QA-512.)

### Note (not a bug): `hayro-syntax` has one documented `unsafe`
`hayro` and `hayro-interpret` are `#![forbid(unsafe_code)]`, but `hayro-syntax 0.4.0` (the parser) contains exactly one `unsafe` (`std::mem::transmute` to `'static` for a self-referential xref cache, `page.rs:546`), documented in its own crate docs. The CLAUDE.md R7 decision's blanket "`#![forbid(unsafe_code)]`" is therefore slightly broader than the parser crate. Contained in the sandboxed worker regardless; licence is Apache-2.0 across the tree, no C added by hayro (the only `cc`/`-sys` in the feature tree is pre-existing `libsqlite3-sys`), and the whole tree builds on MSRV 1.88.

## R8 — PDF text extraction + engine seams, 2026-11-10 (implementation-engineer)

### QA-760: `l11_session::ffuf_runs_with_the_session_and_no_secret_is_kept` flakes under parallel test threads   [fixed]  severity: low
Item: pre-existing (surfaced while gating R8); not touched by R8   Build: 6ef22e8a   Env: Linux, `cargo test --workspace` (multi-threaded)
Steps: run the whole workspace suite more than once; the `l11_session` integration binary runs its 7 tests in parallel.
Expected: `assert_eq!(hexe_core::creds::live_files(), 0)` at `tests/l11_session.rs:329` holds.
Actual: intermittently `left: 1, right: 0`. `creds::live_files()` is a **process-global** counter; `qa_cmdline_env_and_encoded_echoes_hold_no_session` (same binary) holds a live 0600 cred file while `ffuf_runs_with_the_session_and_no_secret_is_kept` reaches the assert, so the global reads 1. Confirmed a parallelism race, not a leak: `cargo test -p hexe-core --test l11_session -- --test-threads=1` passes 7/7 every time, and it reproduces with and without `render-pdf-hayro` (R8 touches neither creds nor ffuf).
Fix (2026-11-10): the test no longer asserts the process-global count. A new, narrow `creds::is_live_file(&Path)` checks whether *this job's* session file is still tracked, and the test asserts `!is_live_file(&path)` (it already asserted the file and its whole job directory are gone from disk). The real guarantee — the session template/secret file is wiped and deregistered at job end — is unchanged; it is just scoped to this job's own path so a concurrent test's secret file cannot perturb it. Before (whole binary, `--test-threads=64`, 12 CPU hogs): 15/40 runs failed with `left: 1`. After: 30/30 clean under the same load; `--test-threads=1` still 7/7.

### QA-900: `history::tests::qa::text_search_treats_any_needle_as_a_literal` flakes under full `cargo test --workspace` parallelism   [fixed]  severity: low (test)
Fails intermittently only during full parallel workspace runs (SQLite/FTS trigram history test, shared load); passes 2/2 isolated and clean on an unloaded full `hexe-core --lib` rerun.
Root cause (not load, and not a product bug): the proptest used a **random** RNG seed (`TestRunner::new`), so each run drew a different 512-needle sample. A rare class of needle — one that occurs in a haystack only across an embedded NUL — made the byte-exact reference (`find_ci`) and the FTS path disagree. Example reproduced by cranking the case count: needle `"BNEAR"` matched row 4 (heads hold `a\0b\0NEAR`) in the FTS query but not in `find_ci`. The FTS5 trigram tokenizer does not index NUL in the *indexed text*: it tokenizes *around* it, so `b\0NEAR` yields the same trigrams as `bNEAR` and the literal phrase `BNEAR` matches; `find_ci` (correct for a raw scan) sees the NUL as a barrier. The needle is still matched as a literal — only the haystack's NUL handling differs. The "full-workspace / under-load" correlation was coincidental (more invocations = more seeds drawn); the store is a private in-memory DB, isolated per test.
Fix (2026-11-10, `history/tests/qa.rs`): (1) the reference oracle now mirrors the store's own path split — for the FTS path (needle ≥ 3 chars, no NUL) it matches against the NUL-stripped haystack, exactly as the trigram index does; the scan path stays byte-exact. (2) the proptest RNG is pinned (`TestRng::deterministic_rng(ChaCha)`), so the needle corpus is fixed and reproducible. The guarantee under test — every needle byte, FTS syntax included, is matched as a *literal* (no FTS query-syntax injection) — is unchanged. Verified: 800,000 random-seed cases pass with the corrected oracle (proves the model is complete, ~530 s); the committed fixed-seed 512-case form passes 30/30 under load (16 CPU hogs). Before: the 3,000,000-case probe failed on minimal input `"BNEAR"`.

### QA-940: Long unbracketed single-line input into the Recast editor is quadratic; hexe deaf for tens of seconds   [fixed]  severity: major
Item: input/editor stress   Build: ac6032f3 (debug)   Env: pty 120x40, Linux, `scripts/qa/smash16.py`
Steps: 1. Open Recast with a request. 2. Write 60 KB of `z` (no newline, NOT inside a bracketed paste) to the pty; time until hexe answers `F1`. 3. Same on the Proxy tab for comparison.
Expected: tens of KB/s or better, roughly linear.
Actual: Recast 60 KB = 12.7 s (Proxy 1.8 s); 100 KB = 42 s; 20 KB is quick, so cost grows with line length (about n squared). A terminal without bracketed paste (or tmux/ssh dropping it) pasting a minified JS/JSON line of a few hundred KB leaves hexe deaf for minutes. A bracketed 8 MB single-line paste is fast (0.5 s), so the paste path is fine; the per-key insert/render path is the cost.
Fix (perf(editor) … [QA-940]): two O(n)-per-keystroke costs made typing a long line O(n^2). (1) `HttpMessage::splice` rebuilt (and reparsed) the whole buffer on every edit; now a single edit ending at the buffer end on a uniquely-owned buffer edits in place via `Bytes::try_into_mut` + `extend_from_slice`, so appending is amortized O(1) (capacity is reused — verified: 2 reallocations over 20k appends). (2) The small-body editor path re-tokenized the whole message synchronously on every keystroke; now a run of ordinary keystrokes (typing/backspace/delete) above 4 KiB defers its re-highlight the way a large body already does — shift the runs now, one background re-tokenize once typing pauses — so N keys cost ~1 re-tokenize, not N. Raw bytes stay authoritative and exact per keystroke, spans/selection/overlays/`\xNN`/hex unchanged, undo still word-grouped. A fresh keystroke restarts the pause so none fires mid-run; the paste fast path is untouched. Tests: `appending_at_the_end_reuses_the_buffer`, `in_place_append_matches_a_full_rebuild` (core); `long_single_line_input_is_amortized_linear` (counts re-tokenizes, not wall-clock), `char_by_char_input_equals_the_paste_fast_path` (editor). Known limit: typing in the *interior* of a very long line still shifts the tail (inherent); only end-anchored input is amortized O(1).

### QA-941: Kitty keyboard reply arriving after the 1 s probe cap is recognised but never enables the flags; Ctrl+Shift+,/. then type `<`/`>`   [fixed]  severity: minor
Item: bug #1 (history-nav chords type `<<<<`)   Build: ac6032f3   Env: pty 120x40, scripted terminal (`scripts/qa/smash6.py`)
Steps: 1. Start hexe; answer `CSI ? u` / DA1 only after 1.3 s (slow ssh/mosh link). 2. Look for `CSI > 5 u` in the output: absent (answered at 0.3 s and 0.9 s: pushed). 3. In Recast, press Ctrl+Shift+, : the terminal can only send `<`, which is typed into the editor (or the `/` filter).
Expected: a late reply (the LateReplies window is 30 s) turns the enhancement on, or the status bar stops advertising `^Sh-. history`.
Actual: log says `kitty keyboard enhancement enabled=false`; the late reply is swallowed but ignored; the hint stays. Alternates (`Alt+Shift+,`, `Alt+←`) work.
Fix: the steady-state reader now recognises a late kitty keyboard reply (`CSI ? flags u`, `terminal::decode`) and wakes the event loop, which pushes the enhancement flags then (`TerminalGuard::enable_keyboard_late`); `keyboard_enhanced()` became settable (not a `OnceLock`) so it flips to true and the flags are popped on exit as usual. Only the flag timing changed; the status-bar hint is another lane's and becomes truthful once the chords work. Regression: `terminal::decode::tests::terminal_replies_are_dropped_never_typed` (late reply detected) and `tests/pty_probe.rs::a_reply_after_the_cap_rethemes_pushes_flags_and_types_nothing` (real pty: `CSI > 5 u` pushed from the late reply, popped on exit).

### QA-942: SIGQUIT leaves the terminal in raw mode / alt screen / mouse capture   [fixed]  severity: minor
Item: terminal restore   Build: ac6032f3   Env: pty 120x40
Steps: 1. Start hexe. 2. `kill -QUIT <pid>` (not reachable from the keyboard: raw mode has ISIG off).
Expected: restored like SIGTERM/SIGHUP/SIGINT (all of which restore fully, exit 0).
Actual: process dies on the default action (core dump), terminal left with 1049/1000/1002/1003/1006/2004 on, kitty flags pushed, termios raw. Same class as SIGKILL; filed for completeness (handle SIGQUIT like SIGTERM, or wontfix).
Fix: SIGQUIT is now handled like SIGTERM in both signal sets (`app::Signals`, `startup::Signals`): registering a handler replaces the core-dump default, so the orderly shutdown runs and the guard's `restore` turns every mode back off, exit 0. Regression: `tests/pty_lifecycle.rs::sigquit_restores_the_terminal` (real pty: `kill -s QUIT`, exit 0, `assert_restored`).

### QA-950: Unbounded buffer growth on an unterminated bracketed paste in the raw tty decoder   [fixed]  severity: major (hardening)
Item: QA-decoder (adversarial fuzz of `terminal::decode`)   Build: 2e2e83eb   Env: code review + fuzz, Linux
Steps: 1. On unix the steady-state reader decodes raw tty bytes (`terminal::decode::Decoder`). 2. A hostile terminal (or a buggy multiplexer) sends a bracketed-paste start `ESC[200~` and then streams bytes forever without the closing `ESC[201~`.
Expected: bounded memory; a flood that never forms a complete event must not grow the carry buffer without bound (CLAUDE.md: no panics / no DoS on untrusted input).
Actual (before fix): the `NeedMore` arm in `Decoder::feed` capped non-paste sequences at `MAX_SEQUENCE` (1024) but explicitly **exempted** any buffer starting with `ESC[200~`, so an unterminated paste grew `self.buffer` without limit across reads. At ~billions of bytes ratatui/alloc would abort (`SIGABRT`) — the one thing the terminal-restore guard cannot catch (same failure class as QA-8). crossterm has the identical hole.
Fix (decode.rs): the paste body is still unbounded for real use but now capped loosely at `PASTE_MAX` (16 MiB); past it the paste is abandoned and the buffer resynced, so an unterminated paste can never OOM. Non-paste sequences keep the tight 1024 cap. Regression: `unterminated_paste_buffer_is_bounded` (buffer stays `<= PASTE_MAX` while filling, resyncs past it) and `non_paste_incomplete_sequence_is_capped_tight`.
Also added (same commit) a full adversarial suite: `parity_catalogue_of_well_formed_input` (crossterm parity for legacy/CSI/SS3/kitty/mouse/focus, whole and split at every byte boundary), `shifted_punctuation_chord_becomes_ctrl_angle` (bug #1's `Ctrl+Shift+,`/`.` -> `ctrl+<`/`ctrl+>`), `mouse_report_parity`, `hostile_corpus_never_panics_and_resyncs` (truncated CSI/OSC/DCS/APC/SS3/SOS/PM, overflowing/empty params, surrogate/over-max codepoints, C1 bytes, embedded NUL, overlong/5-byte/CESU-8 UTF-8), and two proptests (`arbitrary_bytes_never_panic_and_stay_bounded`, `escape_heavy_streams_never_panic` proving split==whole decoding). No panic, hang or other unbounded growth was found in the decoder; this was the only buffer without a cap.

### QA-1030: Tiny send-plan `rate` panics the engine via `Duration::from_secs_f64` overflow   [fixed]  severity: minor (hardening)
Item: F2 send-plan (adversarial review of `send/plan.rs`, `send/engine.rs`)   Build: cc9e4a5a   Env: code review + unit test, Linux
Steps: 1. Build a `SendPlan` with a tiny-but-valid rate, e.g. `SendPlan::single().with_rate(1e-30)` (or any `rate < ~5.4e-20`). 2. `SendPlan::validate()` accepts it (finite and positive). 3. Run it: `SendEngine::execute` calls `plan.min_interval()`.
Expected: no panic on configured input (CLAUDE.md: no panics; a panic must never break the terminal).
Actual (before fix): `min_interval` computed `Duration::from_secs_f64(1.0 / rate)`; `1.0 / 1e-30 = 1e30` seconds overflows `Duration` (max ~1.84e19 s), and `from_secs_f64` panics on overflow. Reachable from any surface that lets the operator set a rate (Recast/scanner); the panic fires on the engine task.
Fix (`send/plan.rs`): `min_interval` now uses `Duration::try_from_secs_f64(1.0 / rate).unwrap_or(Duration::MAX)`, saturating the interval instead of panicking (effectively "~0 req/s", one request then a cancellable wait). Regression: `send::plan::tests::tiny_rate_saturates_the_interval_without_panicking` (unit, `1e-20`/`1e-30`/`f64::MIN_POSITIVE` → `Duration::MAX`; `1e-6` stays finite) and `tests/send_plan.rs::tiny_rate_does_not_panic_the_engine` (integration: the engine runs the one request).

### QA-1031..1035: F2 race hardening (no new defect) — adversarial tests added
Covered by `tests/send_plan.rs`: a hanging server mid-race still releases the shared `Barrier` and the per-request timeout fails every copy (`race_against_a_hanging_server_times_out_without_deadlock`); an all-refused race returns one error per copy with no deadlock (`race_with_all_connections_refused_returns_errors_not_a_hang`); a pre-cancelled token returns promptly and opens no connections (`race_cancelled_up_front_returns_without_connecting`); N=1 and N=24 widths both size the barrier correctly (`race_widths_one_and_many_all_succeed`). The barrier is sized to the count of successfully-primed connections and only those connections spawn barrier-waiting tasks, so waiters == barrier count on every path (verified, no deadlock).

### QA-1040..1042: F1 store-v2 migration/dedupe hardening (no new defect) — adversarial tests added
Covered by `history/tests.rs`: the v7 migration preserves the NULL-vs-empty response distinction, dedupes a body shared between a row's own request and response and across rows with the correct `count(*)` refcount, and keeps non-UTF-8 bytes byte-exact (`migration_preserves_null_vs_empty_and_intra_row_dedupe`); the live insert path dedupes cross-kind (one body as req in one row and resp in another), refcounts, and GCs on last delete (`live_cross_kind_dedupe_refcounts_and_gcs`); and a 60-round pseudo-random insert/delete fuzz from a small body pool holds blob integrity after every mutation — no orphan blob, no dangling reference, `refcount` equals the real reference count — with every surviving row reading back its exact bytes (`refcount_integrity_under_random_insert_delete`).

## M7 — Canary cross-surface token tracking, 2026-11-14 (implementation-engineer)

### QA-1090..1109: reserved for M7 Canary review
Implementation note (not defects; for the review pass). Built: `hexe_core::canary` (token model, `MatchForm` over `transmuter::Chain`, `defaults` preset, `CanaryEngine` two-tier matcher, `canary.toml`), the generic `history::InsertObserver` insert hook + streaming `HistoryStore::for_each_message`, and the `tools::canary` tab wired via `EngineHandle::canary()` + `canary_*` methods (`engine/canary.rs`). New dep: `aho-corasick` 1.1.

Known limitations / follow-ups (deliberate, flagged for the reviewer, not bugs):
- **Hit detail = view of the carrying message, not a cross-tool pivot.** `canary.hit.open` loads the transaction into the detail viewer (with the matched span highlighted via `OverlayKind::Match`) and toasts where it lives; a real pivot that selects the row in Proxy/Recast/Ritual is a follow-up. The data model (txn id + `ToolSource`) already carries what a pivot needs.
- **`Insert Canary…` into an editor is not built.** The token is copied to the clipboard on create (`n`); paste it anywhere. The editor-insert/undo-step integration (menu-layout §6.1, §4.5) is deferred.
- **Hit view is re-queried, not pushed.** The tab refreshes its snapshot on show and on a 500 ms tick while active (design: "count since last seen, re-queried"), because `EngineNotice` coalesces under backpressure (no per-hit channel). A hit can take up to ~500 ms to appear in an already-open tab.
- **Retroactive sweep re-reads every blob** (store blobs are deduped by hash, but `for_each_message` streams per entry row); on a very large history, adding a form does one full streaming pass off the UI thread.
- **Custom form labels round-trip only if resolvable.** `canary.toml` serialises a form by its label; a custom chain added via the tab uses the typed spec as its label (e.g. `base64 -> hex`), which `resolve_spec` re-parses on load. A hand-edited unresolvable `match` entry is dropped with a `tracing::warn` (lenient load), never a hard failure.
- **Form digit chords cover forms 1–9** (`canary.form.toggle.1..9`, `0` = all); a canary with >9 forms toggles the rest by click only.

## M5/M7 — adversarial QA review, 2026-11-14 (qa-engineer)

### QA-1111: scanner `max_requests` was not a hard cap — `parallel`/`repeat` on an insertion step bypassed it   [fixed]  severity: major (budget overrun / target DoS)
Item: M5 scanner runner (`scanner/runner.rs`, `scanner/check.rs`)   Build: 406f8d44 + merge 19094988   Env: code review + integration test, 127.0.0.1
Steps: 1. `check.rs` loads a step's `parallel`/`repeat` with only `.max(1)` — no upper bound (`SendPlan` caps at `MAX_PARALLEL=4096`/`MAX_REPEAT=16M`, but the check never reaches `validate`). 2. `runner::run` checks `requests >= max_requests` only *between* variant passes; one pass executes the whole send plan atomically. 3. A single-step `sequence` check with `parallel = 500` (or `repeat = 100000`) and `max_requests = 4` fires 500 (or 100000) requests for the first payload before the budget guard is next consulted.
Expected: `max_requests` is a hard ceiling on total probes, even for a hostile/shared check TOML (checks are shareable via `hexe:check:v1:`). A buggy/malicious definition must not flood a target.
Actual (before fix): `report.requests_sent` and the server's served count reached `parallel` (or `repeat`) regardless of `max_requests` — an unbounded probe flood / target-DoS vector.
Fix (`scanner/runner.rs`): `plan_for` now takes the remaining budget (`max_requests - already_sent`) and clamps the insertion step's `parallel` × `repeat` so one variant pass can never exceed it (race: `parallel = min(parallel, budget)`, `repeat = min(repeat, budget/parallel)`; sequence: `repeat = min(repeat, budget/steps)`). The budget is computed per variant in `run_variant`, so the run total stays ≤ `max_requests`. Legitimate races keep their concurrency as long as the budget affords it. Regression: `tests/scanner_check.rs::budget_caps_a_hostile_parallel_race` (parallel=500, max=4 → ≤4 sent) and `::budget_caps_a_hostile_repeat` (repeat=100000, max=5 → ≤5 sent). Existing `max_requests_caps_the_run` still passes.

### QA-1110/1112: M5 scanner hardening (no new defect) — adversarial tests added
Scope is enforced on every variant pass (baseline, each control, each payload): `run_variant` calls `scope.request_in_scope` for *every* step's request against the connection target before `engine.execute`, returning `OutOfScope` pre-send. `tests/scanner_check.rs::every_sequence_step_is_scope_checked_before_sending` proves a 2-step sequence whose template step's path is out of scope is refused with nothing sent (insertion step in scope). `::hostile_check_toml_is_rejected_without_panic` proves unknown keys (`deny_unknown_fields`), a bad capture regex, and non-UTF-8 bytes all yield positioned errors, never a panic. Share-string inflate is already zip-bomb-capped at 1 MiB (`scanner/share.rs`), regex size-limited (`CAPTURE_REGEX_LIMIT`), recipe output-capped (`RECIPE_OUTPUT_CAP`), `control_samples` capped at 8. Note (not a defect): with no `with_scope` attached the runner does not gate — the M6 producer must always attach scope (no live producer wired yet).

### QA-1113/1114: M7 Canary insert-path hardening (no new defect) — adversarial tests added
The insert-time Aho-Corasick pass runs inside `HistoryStore::insert` **after** `tx.commit()` and **outside** the DB write lock, on a `spawn_blocking` task (`run_blocking`), so a busy proxy's inserts never block the UI thread (rule 5). The automaton is rebuilt only on an active-set change (`set_canaries`/`add_canary`/`remove_canary`/`set_active`/`add_form`), never on `scan`; `canary::tests::insert_does_not_rebuild_the_automaton` asserts 1000 inserts cause 0 rebuilds. Lock ordering is acyclic: the engine `RwLock` is never held while awaiting a DB lock, and the reader/writer DB mutexes are distinct, so the retroactive `for_each_message` sweep cannot deadlock the insert observer. Added `concurrent_scans_and_rebuilds_never_deadlock_or_panic` (8 scanner threads × 2000 inserts racing a thread that churns the active set — no deadlock/panic, builds > 1) and `random_bytes_never_panic_and_offsets_stay_in_range` (500 pseudo-random NUL/high-byte/embedded-token blobs; every recorded span stays in range). No M7 flaky parallelism test was found in the commit or ISSUES; the existing suite is deterministic.

## M6 — scanner insertion-mode UI (implementation-engineer, 2026-11-14)

Reserved QA range **QA-1130..1149** for M6 review. Known deferrals / limitations (for QA to file
or confirm; none is a shipped defect):

- **QA-1130: insertion reveal hosts are Recast request + Proxy history detail only.** `ToolView::insertion_host`/`insertion_target` are overridden there; Logger/Findings/Comparer/Oracle request panes and the Proxy **intercept** request message are not yet reveal hosts (intercept needs a `current_loaded_mut` on `intercept.rs`). Response panes never reveal (toast is not yet shown — F9 on a response pane just reports "no request editor focused").
- **QA-1131: no multi-point / scan-all.** `m`/`x` mark and clear points, but marks do not yet drive a `scan_all` across every marked point (keybindings §3.2 `insertion.scan_all`/`mark_class` unbuilt). The dropdown scans only the hot point.
- **QA-1132: no recipe suffix in the dropdown.** The "+ recipe…" transmutation-chain row (menu-layout §4.5) is not built; a quick scan runs the check's own payloads/recipe only.
- **QA-1133: scan progress is Started/Issue/Ended only.** `ScanRunner::run` has no mid-run counter channel, so the task row shows live `● running` then the final request count, not a live `N/M` progress bar. Live per-request progress is a follow-up.
- **QA-1134: Scanner results are not filterable/sortable.** The tab has no `/ filter` or sort (the hint was removed); tasks/issues list in arrival order. `scanner.false_positive`/`rerun` (keybindings §3.3) are unbuilt.
- **QA-1135: no latched Ctrl-held-pointer reveal.** Hover reveals a point only once the mode is on (`F9`/click); the "hold Ctrl over a request pane" gesture (menu-layout §4.3) needs key-release reporting hexe deliberately leaves off. Keyboard + plain hover/click are the complete paths.
- **QA-1136: project config-dir checks not loaded.** `CheckRegistry` ships the three built-ins only; `CheckRegistry::push` exists but the engine does not yet scan a project `checks/` directory.
- **QA-1137: dropdown anchors at the hot point's first cell** via `Editor::point_cells`; a point scrolled fully off-screen falls back to a centred menu (no off-screen anchor).

## M6 hands-on QA (qa-tester, 2026-11-14, build 4c06222f)

Env: tmux pty, TERM=xterm-256color, 120x40 (also 80x24, 60x15, 20x8, 300x80), Linux. Local echo origins on 127.0.0.1:18801 (in scope) and :18802 (out of scope); scope.toml = host 127.0.0.1 port 18801. Harness: `scripts/qa/m6_setup.sh`, `m6_echo.py`, `m6_k.py`.
**Verdict: no blocker.** Flow (F9 -> points -> Enter/click -> Quick scan dropdown -> Scanner tab issue + evidence) works by keyboard and mouse in Proxy history detail and Recast. An out-of-scope scan (history row on :18802, and a Recast tab retargeted to :18802) produced task state `rejected` and **zero requests** at the out-of-scope origin (its request log stayed empty). No panic, no hang, terminal restored after Ctrl+Q mid-scan (exit 0, alt screen and mouse off). Passed: F9 on request with no points (toast), rapid F9 x21, 60x rapid key spam, resize 80x24/60x15/20x8/300x80 with dropdown open, tab switch mid-reveal (mode leaves cleanly), click outside dropdown, 47 MiB body (view capped to 256 KiB), binary/non-UTF-8 request (10 points), two concurrent scans, cancel of a running scan. QA-1130..1137 deferrals confirmed as documented, except where noted below.

### QA-1150: Out-of-scope refusal is silent (no reason anywhere)   [fixed]  severity: major
Fixed (M6 fix round): `ScanUpdate::Rejected(reason)` now toasts the reason at once (`Scan not sent · <reason>`, `scanner/mod.rs on_engine`) and the selected refused/inconclusive/cancelled task shows its reason in the detail pane (`scanner/render.rs task_reason`/`draw_reason`). Scope refusals read as the engine phrased them ("out of scope"). Snapshot `scanner_rejected_90x24`.

Item: M6   Build: 4c06222f   Env: tmux 120x40, Linux
Steps: 1. Scope = only 127.0.0.1:18801. 2. Proxy history, select a row for 127.0.0.1:18802, click the Request pane, F9, Tab to `q`, Enter, pick "Reflected input". 3. Watch the status bar, then Alt+Shift+S.
Expected: a toast/row detail saying the target is out of scope and that nothing was sent (the confirm/refusal wording from workflows.md step 8).
Actual: toast says "Scanning..." then nothing; the Scanner row reads just `rejected`, the detail pane says "No issue for this scan". `TaskState::Rejected(reason)` carries a reason but `scanner/render.rs:106` discards it (`Rejected(_)`). Safe (zero probes) but the user cannot tell why.

### QA-1151: A cancelled scan is labelled `clean` / `inconcl`, not `cancelled`   [fixed]  severity: major
Fixed (M6 fix round): new `TaskState::Cancelled { requests }` drawn in `text_muted`, never green (`scanner/render.rs task_mark`). The Scanner remembers scans the user cancels (`cancelled` set) so the engine's partial verdict is overridden. Delete now asks first (destructive confirm, Cancel default) — `Scanner::cancel` opens the dialog, `on_dialog` performs the cancel. Tests `cancel_asks_then_marks_cancelled`, `declining_cancel_keeps_the_scan`.

Item: M6   Build: 4c06222f   Env: tmux 120x40
Steps: 1. Scan a request whose origin is slow (probes take 2 s). 2. Alt+Shift+S, select the running row, press Delete. 3. Wait for the toast "Cancelling scan".
Expected: row shows `cancelled` (partial results flagged); no confirm-less false assurance.
Actual: the row ends as `clean  2` (green, "no issue") after 2 of ~4 requests, or `inconcl 1` in another run. A green "clean" for an aborted scan is a false negative. Also keybindings §3.3 says Delete asks first (Cancel default); it cancels immediately with no confirm.

### QA-1152: F9 in the wrong focus gives a misleading toast   [fixed]  severity: minor
Fixed (M6 fix round): `toggle_insertion` now distinguishes `NoHost` (focused pane is not a request editor) from `NoPoints`. A non-host pane toasts "Insertion points apply to a request · focus one" (fits the 48-cell built-in-toast budget); a request with no points keeps "No insertion points in this request".

Item: M6   Build: 4c06222f
Steps: 1. Proxy > HTTP history with a row selected, focus on the list (or click the Response pane). 2. Press F9.
Expected: "Insertion points apply to a request - focus one" (the toast and QA-1130 text for a non-host pane).
Actual: "No insertion points in this request" (also for the Response pane), because `toggle_insertion` folds `insertion_host() == None` into the "no points" outcome (`app.rs` ~1717: `?` inside the closure). The request does have points; the documented "response panes never reveal" is therefore not explained.

### QA-1153: Legend row overwrites the request pane's bottom border   [fixed]  severity: minor
Fixed (M6 fix round): the legend now replaces the host editor's own status row (`EditorView::status`, inside the pane border), intersected with the tool body, instead of painting over `body.bottom()-1` (`ui/mod.rs render_insertion`). The legend's pane hit is pushed before the point hit regions so a click on a point on that row still wins. A persistent `INSERTION` status-bar chip + hints now also signal the mode (QA UX must-1).

Item: M6   Build: 4c06222f   Env: tmux 120x40 and 80x24
Steps: 1. Open a request in Proxy history detail, click the Request pane, F9.
Expected: legend (`path.segment path[0]=search 1/8`) in its own row or drawn without destroying the border.
Actual: the legend is painted over the pane's bottom edge, leaving garbage like ` path.segment  path[0]=search   1/8ad-only · Form · ascii ━┛` (the `Ln/Col` and `read-only` title text is cut).

### QA-1154: Up/Down/j/k do nothing in insertion mode; `insertion.line_next/prev` unbuilt but not listed as deferred   [fixed]  severity: minor
Fixed (M6 fix round): `insertion.line_next`/`line_prev` built (`down`/`j`, `up`/`k`) — `InsertionCmd::LineNext`/`LinePrev`, `InsertionView::step_line` jumps to the nearest point on the next/previous line (points carry their line index from discovery). Test `line_nav_moves_to_the_nearest_point_on_the_next_and_previous_line`. Still deferred (noted): `mark_class`/`scan_all`/`canary` rows (later milestones; `m`/`x` are kept but the legend now says "N marked (no scan-all yet)" so they are not dead keys).

Item: M6   Build: 4c06222f
Steps: 1. F9 on a request, Tab to `User-Agent` (line 3). 2. Press Down / j / Up / k.
Expected: moves to the point on the next/previous line (keybindings §3.2, `insertion.line_next/line_prev`).
Actual: nothing; the `[insertion]` keymap binds only next/prev/open/quick_scan/mark/clear_marks. `mark_class`, `scan_all`, `canary` rows are also unbound. Only multi-point scan is listed in QA-1131; add line nav to the deferral list or bind it.

### QA-1155: Dropdown "no checks" row is truncated and the task rows are indistinguishable   [fixed]  severity: minor
Fixed (M6 fix round): the "no checks" row label is now the short "No checks match" with the full reason in the right column, and the dropdown title names the context + match count ("param.value · 3 checks match" / "… · no checks match"). Scan-task and issue rows use fixed columns with a flexible name, confidence now sits BEFORE the name in a fixed column (no more "co"), and the context column drops first when narrow; every truncation shows a trailing "…" (`scanner/render.rs col`/`issue_line`/`draw_tasks`). New snapshots `scanner_results_80x24`, `scanner_results_120x40`; `scanner_results_90x24` regenerated.

Item: M6   Build: 4c06222f   Env: 120x40
Steps: 1. F9, Enter on a `cookie.value` point. 2. Run several scans, open the Scanner tab.
Expected: full reason ("no check's contexts match this point"); task rows show target/param name.
Actual: the row reads `no checks fo...  no check's contexts match this point` (label cut, reason shown). Scan task rows all read `info Reflected input (u param.value` with no host, param name or path, so several scans cannot be told apart.

### QA-1156: Scan of a 47 MiB request body stays `running` for >20 s with no progress   [fixed, QA batch]  severity: minor
Fixed: `ScanRunner::run` short-circuits an oversized request before any send, splice or persist. A template request over `MAX_SCAN_REQUEST` (8 MiB — HEXE's other body bound) returns an `inconclusive` verdict naming the cap (`request is too large to scan (N MiB > 8 MiB cap) · trim the body first`) with `requests_sent = 0`, so a 47 MiB body ends promptly instead of splicing/re-sending/persisting a multi-megabyte request per payload. Normal-size requests are unaffected (well under the cap) and still detect. Regression test `scanner_check::an_oversized_request_body_is_bounded_and_does_not_hang` (asserts prompt completion, zero probes sent, and that a normal-size body still fires the issue).
Item: M6   Build: 4c06222f   Env: debug build, 120x40
Steps: 1. `curl -x` a 50 MB POST through the proxy to the in-scope origin. 2. Proxy history, select it, F9, Tab, Enter, pick Reflected input. 3. Alt+Shift+S.
Expected: progress or a documented size cap; Delete cancels promptly.
Actual: the origin received nothing for >20 s (connection ESTABLISHED, queues empty); only after Delete did the origin finish logging the request and the task ended `inconcl 1`. No hang of the UI, RSS stayed ~58 MB. (QA-1133 already notes no live progress.) Possibly a debug-build slowness; not confirmed as a bug.

### QA-1170: F5 — findings/assets tables keep their own names (not `findings_*`/`assets_*` prefixed)   [accepted — by design]  severity: info
Accepted: no collision occurred (only the lone cross-schema clash, `blobs`, was prefixed); blanket `findings_*`/`assets_*` prefixing is cosmetic and unsafe (several table names also exist as column names), so it buys nothing and risks a mechanical rename across 100+ SQL sites.
Item: F5   Build: (this commit)
Deferred by design. The convergence folds findings + assets into the one engagement DB but prefixes only the lone cross-schema collision (`blobs` → `findings_blobs`); every other findings/assets table (e.g. `evidence`, `counters`, `imports`, `hosts`, `services`, `jobs`) keeps its existing, already-unique name. Full `findings_*`/`assets_*` prefixing was NOT done because several of those names also exist as COLUMN names (`evidence` column in `evidence_blobs`, `hosts`/`service` columns in assets `jobs`/`services`), so a blind rename is unsafe and a hand rename of 100+ SQL sites is bug-prone for no functional gain (no collision exists). Follow-up only if a reviewer wants the cosmetic uniformity; it is a mechanical, test-guarded change.

### QA-1171: F5 — OAST store (`hxoa`) stays a separate file   [accepted — by design]  severity: info
Accepted: OAST interactions are ephemeral and separable (registered payloads/correlation, not engagement findings/assets), and folding `hxoa` into the engagement DB is not a clean, low-risk extension of the F5 absorb/retire machinery — it needs a third schema's absorb + idempotency guard + legacy-retire path and buys no engagement-portability win, since OAST data is per-session and already lives under `<project>/oast/`. Left separate on purpose; revisit only if the graph needs OAST nodes in the one file.
Item: F5   Build: (this commit)
Deferred by scope. F5 folds findings (`hxfi`) and assets (`hxas`) into the engagement DB; the OAST interactions DB (`<project>/oast/`, `hxoa`) is out of F5 scope per the roadmap and remains a separate file. Folding it (or exposing its interactions as a node view) is a later step if M9's graph needs OAST nodes in the same file.

### QA-1190: F5 — crash-before-retire re-absorb of a counters-only / jobs-only legacy DB errored instead of no-op'ing   [fixed]  severity: minor
Item: F5   Build: (this commit)
The engine retires a pre-F5 `findings.sqlite`/`assets.sqlite` only after `absorb_legacy` commits, so a crash (or a failed retire) leaves the legacy file on disk and the next open re-runs `absorb_legacy`. The idempotency guard checked only `findings` (findings) / `hosts`+`imports` (assets). A legacy findings DB whose findings were all deleted still carries a `counters` sequence row, and a legacy assets DB can hold a host-less Tools-tab job with no hosts/imports; for those, the guard let the second absorb proceed and hit a `counters`/`jobs` PRIMARY KEY conflict — the whole transaction rolled back, so no data was lost or doubled, but every startup returned an error and never retired the file. Fixed: the guard now counts every table the absorb copies into (`findings`+`counters`+`duplicate_dismissals`; `hosts`+`imports`+`jobs`) — "any subsystem row present" is the pristine-subsystem test — so re-absorb is a clean no-op. Regression tests `reabsorb_counters_only_findings_is_clean_noop`, `reabsorb_jobs_only_assets_is_clean_noop` in `store_convergence_adversarial.rs`. No data-loss, deadlock or panic was found elsewhere: corrupt/truncated/foreign legacy files are refused without panic, three-connection concurrent writes on the one WAL file neither deadlock nor corrupt (busy-timeout bounded), and a randomized cross-subsystem insert/reopen round-trips every row.

### QA-1210: M9 — Target › Graph view not wired into the running app   [fixed]  severity: major
Fixed in M9b: `View::Graph` (`tools/target/graph.rs::GraphView`) renders a focused node + its typed neighbour groups (`EdgeKind` + `Count` chips), reverse-enrichment lines, a breadcrumb trail and facet counts; `roots()` on show, `focus()` on drill-in (`Enter`), back (`Esc`/`←`). Strip gains a `Graph` tab (`target.show_graph`). Snapshot `graph_host_focus`. The `#[allow(dead_code)]` on `GraphApi` is removed.
Item: M9   Build: (this commit)
The derivation layer (`hexe_core::graph`) and the engine boundary (`EngineHandle::graph()` → `EngineNotice::Graph`, `GraphReply::{Focus,Roots,Pivots}`) are built and tested, but the **Target › Graph view** (menu-layout §7.3: Facets / Nodes / Neighbours + breadcrumb, drill in/out, pure render + hit-test) is not yet a reachable `View::Graph`. Deferred because adding a fifth Target view touches the tool's `PaneSet`, the three exhaustive `match self.view` sites, `render.rs` dispatch + strip, hints/focused_title, the `scroll_pane` match, a keymap context/bindings + palette ids, and the whole-app snapshot harness — out of safe single-pass scope. The `GraphApi` is marked `#[allow(dead_code)]` (staged, house pattern) until wired. Follow-up: add `View::Graph`, render `GraphReply::Focus` (breadcrumb + neighbour groups with `Count` chips + enrichment lines), request `roots()` on show and `focus()` on drill, snapshot at 80x24/200x60.

### QA-1211: M9 — pivot popup not surfaced in existing context menus   [fixed]  severity: major
Fixed in M9b: `ToolView::graph_node()` resolves the node under the cursor (Proxy/Logger history rows → Request, Findings rows → Finding, Target hosts/services → Host/Service, Graph view → standing node). `AppState::open_menu` requests `graph().pivots(node)` off-thread; `menu::pivot_entries` + `Menu::prepend` fold them into the menu's first section (grouped Send/Scan/Related/Evidence/Enrich/Orchestrate with `Count` chips), `refresh_menu` on the reply. `Action::Pivot(PivotAction)` maps onto navigation/filter/send; `.` = `graph.pivot_open`. Tests: `pivot_popup_leads_the_context_menu_on_a_history_row` (+ snapshot), `a_filter_history_pivot_opens_the_logger`, `a_focus_node_pivot_opens_the_graph_view`.
Item: M9   Build: (this commit)
`graph::pivots(node)` and `EngineHandle::graph().pivots()` return the grouped next actions (Send/Scan/Related/Evidence/Enrich/Orchestrate with per-node `Count`s), but no surface renders them yet as the **first section of the context menu** (menu-layout §7.2) on a history row, a finding, a Target service/host, or a param in insertion/editor. Follow-up: in each hosting tool's `context_menu`, request `pivots()` for the node under the caret/pointer and prepend the rows; map `PivotAction` onto navigation / `AppRequest::{SendToRecast,SendToRitual,SendToComparer,Run}`; add the `.` (`pivot.open`) binding.

### QA-1212: M9 — reverse-enrichment line not shown on captured requests   [fixed]  severity: minor
Fixed in M9b: the Graph view's focused-request rows show the `enrich(record)` annotations ("cookie `sid` decodes as a JWT (alg=none)", "this host also has :445 open", "param `id` appeared in N other requests", lineage) as an `Enrichment` section above the neighbour groups, each standing on the node it points at (a pivot target). Test `enrichment_renders_for_a_request_with_a_jwt_cookie`. (A dedicated Proxy/Recast detail panel line is M9c polish; the data is one `graph().focus()` away there too.)
Item: M9   Build: (this commit)
`graph::enrich(record)` derives the annotations ("this host also has :445 open", "param `id` appeared in N other requests", "cookie `sid` decodes as a JWT (alg=none)") and `GraphApi::focus` returns them for a request node, but no view draws the derived annotations line/panel yet. Follow-up: show it in the Proxy/Logger request detail and the Graph view's focused-request header. On-demand only; no insert-time writes (that is M9b / Canary's hook).

### QA-1213: M9 — orchestration-from-node deferred (fire the right tool, pipe results back)   [fixed]  severity: info
Item: M9c   Build: (this commit)
Fixed in M9c-A. A host/service node now offers concrete `PivotAction::Orchestrate` rows in its context menu's Orchestrate section, one per **matching, available** service action — the mapping (445 → nxc, 80/443 → ffuf/sslscan) and the availability filter are the *existing* `ActionRegistry::matching` + the Run ▸ availability probe, not a parallel catalogue. The engine attaches an `graph::Orchestration { registry, availability }` to the derivation (`GraphApi::spawn`, off-thread; `build_orchestration` reuses `ActionsSlot::registry`/`tool_availability`). Selecting a row sends `AppRequest::OrchestrateRun` → `Target::orchestrate_with` → `RunRows::run_action_by_id`, which re-asks the service's Run ▸ rows and activates the matching one — the **ordinary** prepare → scope-confirm → argv-review → job path (`RunConfirm`, S3/S4); there is no second runner. Results ingest into the asset/findings stores (`AssetStore::import_job_output`), which are graph nodes, so the new ports/creds/endpoints show as neighbours on the next derivation (the graph is a pure view — no graph write). An out-of-scope host is never offered the pivot (`orchestrate_allowed`), and a fired run still hits the scope-override confirm. Deferred to a follow-up (QA-1370): auto-suggesting without a click; chaining multiple tools; a credential-picking dialog in the Orchestrate flow (a cred-needing action blocks with the ordinary "needs credentials" toast). Tests: core `service_node_offers_the_matching_available_tool`, `an_unavailable_tool_is_not_offered`, `without_a_catalogue_the_service_pivot_is_the_generic_nav`, `a_finished_scan_result_reflects_as_graph_neighbours`; TUI `tools::target::tests::m9c::{orchestrate_fires_the_matching_tool_through_the_run_path, orchestrate_out_of_scope_hits_the_scope_confirm_before_any_job, orchestrate_for_a_gone_action_says_so_and_runs_nothing}`.

### QA-1214: M9 — cred nodes not populated from the TUI creds backend   [fixed]  severity: info
Fixed in M9b: `GraphApi::spawn` reads the project's keychain-backed `CredentialRef`s (`CredsSlot::snapshot`) and builds `CredRef { key = id, label, hosts }`, attached via `Graph::with_creds`, so cred nodes and cred→host edges/pivots appear (filled once Target › Credentials has been opened). nxc/SMB-derived creds remain a separate future source.
Item: M9   Build: (this commit)

### QA-1215: M9 — param "appeared-in" / cookie search uses FTS heads only (query params + cookies), not body params   [fixed]  severity: info
Item: M9   Build: (this commit)
To stay bounded and fast, a bare param/cookie "appeared in" derivation (`ParamName`/`Cookie` neighbours, their pivots) searches the FTS-indexed heads (`text = "name="`, `search_bodies=false`), which covers query params and cookies but not url-encoded/JSON body params. A value-qualified lookup (`name=value`, param-value node, enrichment) does scan bodies (still capped). Follow-up: an optional body-aware appeared-in that remains bounded, if the review wants body params counted on the bare node.
Fixed (M9c): `request_fields` now also derives JSON body param names (`body.json.*`) from insertion discovery, so a POST JSON key is a `CarriesParam` node alongside url-encoded/multipart (`body.form.*`) ones. The bare `ParamName` "appeared-in" (neighbours, pivot count and the pivot's Logger filter) and the enrichment param cross-ref are now **body-aware** (`appeared_in(…, search_bodies=true)`); cookies stay heads-only (they live in the `Cookie` header). The body scan keeps the same bound as the value-qualified lookup: `bounded_rows` probes only `cap+1` rows on the id-ordered scan and short-circuits. Tests: `post_body_params_are_nodes_form_and_json`, `bare_param_appeared_in_searches_bodies`.

### QA-1240: M9b — `OpenFinding` pivot navigates to the Findings tab but does not select the exact row   [fixed]  severity: minor
Item: M9b   Build: (this commit)
`run_pivot(OpenFinding(fid))` selects the Findings tool and toasts "open it in the list", because the Findings tool opens by `seq` (`FindingsCmd::Open(u32)`) while the graph carries a `FindingId`. Follow-up: add a `receive`/`AppRequest::ShowFinding(FindingId)` that resolves the id to its row and opens it (the engine `FindingsApi::get` has the seq).
Fixed (M9b round): added `AppRequest::ShowFinding(FindingId)` → `Findings::show_by_id`, which selects the row (clearing filters that hide it, resolving via `select_after` when it is not in the loaded page). `run_pivot(OpenFinding)` now hands off to it instead of toasting.

### QA-1241: M9b — `FilterHistory` pivot maps only host/method/text tokens; session/lineage filters fall back to free text   [fixed]  severity: minor
Item: M9b   Build: (this commit)
`pivot_filter_text` builds `host:`, `method:` and a free-text substring (covering "requests to host" and "requests carrying `param`"). The Logger filter grammar has no `session:`/`parent:`/`origin:` token, so `FilterHistory{session_id|parent_id|origin_ref}` pivots currently produce an empty/weaker filter. Follow-up: add structured session/lineage tokens to the Logger filter (or a dedicated `AppRequest` carrying the full `HistoryFilter`).
Fixed (M9b round): no longer silently opens an unfiltered Logger. `pivot_filter_text` now also emits a `port:` token (new Logger grammar term), and a `FilterHistory` whose only fields are session/parent/origin (no expressible token) toasts "Session/lineage filters aren't supported in Logger yet" instead of navigating. Structured session/lineage Logger tokens remain the M9c follow-up.

### QA-1242: M9b — `RevealInsertion` pivot opens the request in Recast instead of entering insertion mode   [fixed]  severity: minor
Item: M9b   Build: (this commit)
A `RevealInsertion(id)` pivot ("→ Reveal insertion points") currently routes like `OpenRequest` (Send to Recast), since insertion-reveal (M6) acts on the *focused* request editor and the pivot's request may be any row. Follow-up: after loading the record into Recast, trigger `toggle_insertion` on the new tab, or reveal in place where the row is already the focused editor.
Fixed (M9b round, label honesty): the pivot rows are relabelled "→ Open in Recast (for insertion points)" so the label matches the behaviour. Actually auto-entering insertion mode on the new Recast tab stays the M9c follow-up.

### QA-1243: M9b — Graph view is a single stacked pane, not the wide three-column Facets | Nodes | Neighbours layout   [fixed]  severity: info
Item: M9b   Build: (this commit)
`tools/target/graph.rs` renders the 80×24 "stacked list + neighbours strip" form (menu-layout §7.3) at every width: a title (focused node), neighbour groups with counts, enrichment lines, a breadcrumb and facet counts on the border. The eventual wide 3-column layout (a persistent Facets pane + a Nodes column + a Neighbours column) is M9c.
Fixed (M9c): at pane width ≥ 120 **and** with a focused node, the Graph view uses a three-column layout — left: vertical breadcrumb (clickable crumbs) + focused node + facet counts; middle: the neighbour/enrichment list (unchanged selection/hit model); right: the selected row's detail and the request's reverse enrichment. Below 120, or on the flat host list, it falls back to the stacked single column. The list rows and selection logic are identical in both forms, so navigation never drifts. Snapshots: `graph_focus_3col_120x40`, `graph_focus_stacked_80x24`.

### QA-1244: M9b — pivot popup is wired on list/row surfaces, not on a param/cookie token inside a request editor   [fixed]  severity: info
Item: M9b   Build: (this commit)
`graph_node()` resolves from a tool's selected row/host/finding. A param or cookie *token* under the caret inside a request editor (menu-layout §7.1 "reachable") is not yet a node source — it needs a token→`NodeId::{ParamName,ParamValue,Cookie}` resolver over the C1 byte spans (the data exists via `http::` parsed fields). Follow-up once insertion/editor token hit-testing lands.
Fixed (M9c): new pure core resolver `hexe_core::graph::node_for_selection(msg, span)` maps a request-editor selection to a node through the shared insertion taxonomy — a value token → `ParamValue{name,value}`, a name/key token → `ParamName`, a cookie → `Cookie` (query/body form/multipart/JSON all covered); headers, path segments and custom ranges yield `None`. Proxy (History › Request pane) and Recast `graph_node()` now return it when the request editor has a resolvable selection, so `.`/right-click opens the pivot popup on the token (falling back to the history row node in Proxy). Tests: `selection_resolves_to_param_cookie_and_value_nodes`, `selection_resolves_body_form_and_json_values`, `editor_param_selection_resolves_to_a_node`.

### QA-1245: M9b — the Target strip's `Graph` tab can scroll off below ~100 columns   [fixed]  severity: info
Item: M9b   Build: (this commit)
The strip lays `Site map | Services | Scope | Credentials | Graph` left-to-right and stops drawing tabs past the pane width, so on a narrow terminal the `Graph` tab is not visible (it stays reachable via the palette `target.show_graph` and any `FocusNode` pivot). Follow-up: shorten the strip labels or scroll it when it overflows.
Fixed (M9b round): `render_strip` measures the full labels and, when they overflow the strip, falls back to short labels (`Map`/`Svc`/`Scope`/`Creds`/`Graph`, counts kept) so all five tabs — Graph included — stay visible and clickable down to ~35 columns.

### QA-1246: M9b — enrichment is shown in the Graph view's focused request, not yet as a line in the Proxy/Recast request detail   [fixed]  severity: info
Item: M9b   Build: (this commit)
QA-1212 is fixed in the Graph view (the `Enrichment` section). A muted one-line enrichment readout in the Proxy › Request and Recast request detail headers (so it shows without opening the Graph view) is M9c — it is one `graph().focus(Request(id))` call away on those surfaces.
Fixed (M9c): new lightweight `EngineHandle::graph().enrich(id)` → `GraphReply::Enrich` (off the UI thread, same bounds as `enrich`). When the Proxy selection settles on a loaded row, the Proxy requests its enrichment and shows a muted `derived · <lines>` line above the request editor (open ports on the host, param cross-refs, a JWT cookie, lineage), consistent with the Graph view's "derived" styling. Test: `proxy_request_detail_shows_enrichment`. (Recast's detail readout folds in on the same `enrich` call when wanted; Proxy was the primary surface in the task.)

## M9b hands-on entity-graph / pivot QA (build 973a877f, tmux 120x40 unless noted, Linux)

Verdict: no blocker. Pivot popup, Graph view drill/back, reverse enrichment and the big-store bound (4k rows, `500+`/`25+` caps, no stall) all work by keyboard and mouse. Ctrl+Q with the pivot menu open exits cleanly (EXIT=0). Harness: `scripts/qa/m9b_load.py`, `scripts/qa/m9b_sel.py` (plus `m6_setup.sh`/`m6_k.py`).

### QA-1260: M9b — Graph view's `.`/right-click opens the Site-map scope menu (disabled "no item selected" rows); on a host/service node there are no pivots at all   [fixed]  severity: minor
Item: M9b   Build: 973a877f   Env: tmux 120x40
Steps: 1. Target > Graph, root list, select `127.0.0.1  host`. 2. Press `.` (or right-click the row). 3. Drill into a request and press `.` again.
Expected: pivots for the focused/selected node only.
Actual: root list: menu is purely the Site-map one ("Add to scope  no item selected", "Expand everything below"…) with no pivots. On a drilled request the pivots lead but are followed by the same dead Site-map rows. The status hint advertises "`.` pivot".
Fixed (M9b round): Target's `context_menu` now returns `None` for `View::Graph` (no Site-map fall-through), and `build_menu` builds a pivot-only menu when the tool has no menu but a node is under the cursor. `graph_node` for the Graph view resolves the **selected row's** node (`GraphView::selected_node`, falling back to the standing node), and a right press selects the graph row first (`point_at`), so host and request rows alike show their own pivots and nothing else.

### QA-1261: M9b — Findings `.` menu: cursor starts on "New finding", not the pivot; pivot is only "open the finding"   [fixed]  severity: minor
Item: M9b   Build: 973a877f   Env: tmux 120x40
Steps: 1. Findings tab, select F-1. 2. `.` then Enter.
Expected: cursor on the first (pivot) row as on Proxy/Logger; a finding created from a request pivots to its origin request/host.
Actual: cursor is on `New finding`, so `.` + Enter silently created a blank F-3 (I did this by accident). The only pivot is a self-link "open the finding"; no origin request / host pivot. Same on Target › Services: cursor starts on `Run ▸`, not the `requests to …` pivot.
Fixed (M9b round, safety): a keyboard pivot menu opens **unselected** while its pivots load, so `.`+Enter can never default-activate a destructive tool row (New finding / Run); when the pivots fold in, `select_first_if_unset` lands the cursor on the first pivot. Applies on Findings and Target › Services alike. (A finding's origin-request/host pivot already exists as "→ the request behind this finding"; richer finding→request pivots stay a follow-up.)

### QA-1262: M9b — Services pivot "requests to localhost:22" filters host only and by name, so it finds nothing   [fixed]  severity: minor
Item: M9b   Build: 973a877f   Env: tmux 120x40
Steps: 1. Import an nmap XML (127.0.0.1 / hostname localhost, ports 22/445/18801) in Target › Services; have traffic to 127.0.0.1:18801. 2. Select `22/tcp`, `.`, choose "requests to localhost:22".
Expected: label and filter agree; traffic to that host (by address or name) shown.
Actual: Logger filter `host:localhost`, "0 of 10"; label claims `:22` but the port is ignored, and requests to 127.0.0.1 are missed because the tool name (localhost) is used.
Fixed (M9b round): the service pivot's `HistoryFilter.port` is now honoured — `pivot_filter_text` emits a `port:` token and the Logger filter grammar/`HistoryQuery` apply it, so label and filter agree (and `:22` with no traffic correctly shows 0, not the other port's rows). Residual: the host facet is still the node's best name (`localhost`), so traffic recorded under the bare address can be missed when name≠address — a graph host-identity (name/address alias) matter tracked separately, not a port bug.

### QA-1263: M9b — pivot on a deleted request: Graph keeps showing it; "Cast in Recast" silently switches to Site map with no message   [fixed]  severity: minor
Item: M9b   Build: 973a877f   Env: tmux 120x40
Steps: 1. Graph focused on request #6. 2. Proxy: delete #6 (`Del`, `y`). 3. Back to Target › Graph: still renders #6 with full enrichment ("499+ other requests"). 4. `.` → Enter on "Cast in Recast".
Expected: stale node dropped / a "request no longer exists" toast; no view change.
Actual: no error, nothing sent, view jumps to Site map (the earlier "Deleted 1 history item" toast still showing).
Fixed (M9b round): the silent Site-map jump was the QA-1260 dead menu; the Graph view now shows the node's real pivots. "Cast in Recast" on a since-deleted row loads its history record, gets `Ok(None)`, and now toasts "That request no longer exists" (Warn) — no navigation. (Proactively dropping the stale cached node on delete stays a follow-up; the pivots are correct and the user is told.)

### QA-1264: M9b — empty store: Graph view is a blank pane; Orchestrate row "run a tool on <host>" is a silent no-op   [fixed]  severity: minor
Item: M9b   Build: 973a877f   Env: tmux 120x40 / 60x16
Steps: 1. Fresh project, no traffic, Target › Graph. 2. With traffic: Graph > host > `.` > "→ run a tool on 127.0.0.1" > Enter.
Expected: an empty-state hint ("No hosts yet — send traffic through the proxy"); the Orchestrate row either acts (scope-gated) or says why it can't.
Actual: blank bordered pane; Enter on the Orchestrate row closes the menu with no toast and nothing started (nothing fires out of scope, so safe).
Fixed (M9b round, empty-state half): the Graph view now teaches — the entry list with no hosts shows "No hosts yet — capture traffic first / Select a host in Services or a row in Proxy, then press .", and a standing node with no neighbours shows "No related nodes". The Orchestrate "run a tool on host" auto-fire is deferred to M9c by the task (it opens Target focused on the host where the Run ▸ actions live; auto-firing/ingest is M9c).

### QA-1265: M9b — Back from a drilled node re-selects the first row, and `param` pivots omit POST-body params   [fixed]  severity: info
Item: M9b   Build: 973a877f   Env: tmux 120x40
Steps: 1. Graph: host › request #3 › `id`. 2. Esc/Left back.  Also POST /login body `user=alice&id=3`.
Expected: selection returns to the row we drilled from; body params become param nodes / count in "appeared in N".
Actual: selection resets to row 1; body params are not nodes ("`id` appeared in 8 other requests" skips the POST).
Fixed (M9b round, selection half): `GraphView` now remembers `(selected, scroll)` per trail depth and re-applies it on Back/Forward once the reply lands, so Back returns to the row drilled from instead of row 1. POST-body param nodes (the FTS-heads bound) stay the M9c follow-up noted in QA-1215.

### QA-1266: M9b — pivot-popup polish deferred from the UX+QA fix round (group headers, clickable breadcrumbs)   [fixed]  severity: info
Item: M9b   Build: (this commit)
Two low-value/awkward should-fixes from the M9b UX+QA fix round were left for later: (1) **group-header rows** inside the pivot popup (Send / Related / Evidence / …) — the groups are already divided by separators; a muted, non-selectable header row would show its reason-toast on a stray click under the current `menu.rs` model, so it was not worth the awkwardness; (2) **clickable breadcrumbs / breadcrumb-click navigation** in the Graph view — the breadcrumb is now always visible (rooted at "Hosts ›") but the crumbs are not yet hit-test targets (menu-layout §7.3); double-click on a row already drills in (`focus_selected`). Both are cosmetic/mouse-parity niceties for M9c, not correctness.
Fixed (M9c): (1) new `menu::Entry::Header(String)` — a muted, bold, non-selectable group label that divides like a separator and whose click/activate is a no-op (never a reason toast). `pivot_entries` emits one per `PivotGroup` section (Send / Scan / Related / Evidence / Enrich / Orchestrate). Menu navigation (`enabled_rows`/`step`), `clean` (drops separators adjacent to a header) and the renderer all skip it. (2) each breadcrumb crumb (both the stacked horizontal row and the wide left column) is a `HitTarget::Row { pane: GRAPH_CRUMB, row: depth }`; a click runs `GraphView::go_to_depth` to return to that trail depth. Tests: `pivot_popup_shows_group_headers`, `clicking_a_breadcrumb_crumb_navigates_back`, and the regenerated pivot snapshots show the headers.

## M10 — Apprentice Tier 1 (read-only MCP analyst)

### QA-1290: M10 — agent notes are session-only (not persisted to disk)   [fixed]  severity: minor
Item: M10   Build: (this commit)
The quarantined agent-notes layer (`apprentice::notes::NoteStore`) is in-memory on the engine `Inner`; it has `to_jsonl`/`from_jsonl` for a diffable `<project>/apprentice/notes.jsonl`, but M10 does not yet wire the engine to load/save it. Notes (and the operator's accept/discard review state) are lost on restart. Follow-up: persist the JSONL off the UI thread on change (like the scope/recast saves) and load it at project open.
Fixed (this commit): `ApprenticeSlot::new(notes_path, policy)` loads `<project>/apprentice/notes.jsonl` at engine open (missing/garbage → empty store, never a panic; notes stay quarantined-until-reviewed). Every note change — the agent's `add_note` and the operator's accept/discard/delete — persists the JSONL off the UI thread (`tokio::spawn` + `spawn_blocking`, temp-file+rename, 0600, dir 0700), never mixed with operator per-row comments. Still an attributed (`source = apprentice`), diffable, deletable layer. Regression: `notes_persist_to_disk_and_reload_with_review_state` (0600, review state survives) and `agent_add_note_persists_under_the_project`.

### QA-1291: M10 — status-bar Apprentice chip not added   [fixed]  severity: minor
Item: M10   Build: (this commit)
menu-layout §5 wants an always-visible status-bar chip (`Apprentice ● running` / `○ idle`, click = open drawer) and a tab-strip `✦` affordance so the running state shows even with the drawer closed. M10 ships the drawer, its toggle (`ctrl+shift+a`), halt (`shift+f9`) and the palette entries, but not the persistent chip/affordance. The running state is visible whenever the drawer is open; `Shift+F9` halts from anywhere. Follow-up: add the chip in `ui::status_bar`.
Fixed (this commit): `ui::status_bar::apprentice_chip` builds an `APPRENTICE` chip purely from `AppState.apprentice_snapshot` (like the INSERTION chip), shown whenever the MCP server is running: `●` a client is connected, `○` idle; ` T2` + a warn tint when Tier 2 (scope-caged send) is live. It sits after the tool/pane segment and a click opens the drawer (`Action::Apprentice(Toggle)`). Regression: `apprentice_chip_shows_while_running_and_is_clickable`.

### QA-1292: M10 — credential nodes use a per-connection last-seen snapshot   [accepted]  severity: info
Accepted — by design (for now): a long-lived agent connection reads the creds known at connect time (same last-seen limitation as the M9 Graph view, QA-1214). Tier 1 is read-only with respect to the target, so this never affects a security property; a reconnect refreshes. A live cred-watch is a later enhancement, not a gap.
Item: M10   Build: (this commit)
`EngineApprenticeTools` captures the project's keychain credential references (`CredsSlot::snapshot`) when a connection is accepted, so `get_entity` cred edges reflect the creds known at connect time (same last-seen limitation as the M9 Graph view, QA-1214). A long-lived agent connection will not see creds added after it connected until it reconnects. Not a correctness issue for Tier 1 (read-only).

### QA-1293: M10 — no bundled MCP client / local-model launcher   [accepted]  severity: info
Accepted — by design: HEXE is the MCP *server* only (local-LLM-first, cloud opt-in and loud). The operator brings their own local client and points it at `127.0.0.1:8072` — "your data never leaves your box". An in-app client / model picker / "Settings › Apprentice" model surface is out of scope on purpose.
Item: M10   Build: (this commit)
By design (local-LLM-first, cloud opt-in and loud), HEXE is only the MCP *server*; it speaks MCP to whatever local client the operator points at `127.0.0.1:8072`. There is no in-app client, model picker, or "Settings › Apprentice" model configuration yet (menu-layout §6.2 privacy banner for a non-local endpoint is therefore moot in Tier 1). Follow-up when a client-config surface is specced.

### QA-1340: M11 — no live second proxy listener socket on 8081 (agent traffic rides the send primitive)   [accepted]  severity: info
Accepted — the agent send is caged + attributed either way. Tier-2 sends ride the F2 `SendEngine` / scope-attached `ScanRunner`, tagged `ToolSource::Apprentice` + `listener_port = 8081` with the separate mutation-confirm queue; the out-of-scope CONNECT policy is proven at the proxy layer. A real second listener on 8081 would be dead code for agent-tool traffic — a later enhancement if a browser-style agent that proxies through 8081 is ever added, not a gap.
Item: M11   Build: (this commit)
The spec names a "separate listener + intercept, port 8081" for agent traffic. Tier-2 agent sends (`send_request`/`run_check`) ride the F2 `SendEngine` / scope-attached `ScanRunner` directly, not a proxy listener, so there is no long-lived TCP listener bound on 8081. Isolation/attribution is provided by `ToolSource::Apprentice` + `listener_port = 8081` on every agent row and by the separate mutation-confirm queue (the agent's own intercept window); the operator-vs-agent out-of-scope CONNECT policy (`ScopeMode::AgentCage` refuses, operator tunnels) is proven at the proxy layer (`crates/hexe-core/tests/apprentice_cage.rs`). A real 8081 listener would be dead code for agent-tool traffic. Revisit if a browser-style agent that proxies through 8081 is ever added.

### QA-1341: M11 — run_check probes are attributed ToolSource::Scanner, not Apprentice   [fixed]  severity: minor
Item: M11   Build: (this commit)
Agent-initiated `run_check` probes are recorded by the shared `ScanRunner`, which tags rows `ToolSource::Scanner` (not `Apprentice`); they carry an `apprentice-check-N` `origin_ref` for traceability. `send_request` rows are correctly `Apprentice` + `listener_port = 8081`. The cage still gates every probe (cage pre-check + `ScanRunner::with_scope`), so the security property holds; only the source tag differs. Making the runner's source/listener_port configurable per run is a follow-up.
Fixed (this commit): `ScanRunner` gained `with_source(ToolSource)` (default `Scanner`, so operator scans are unchanged) and `with_listener_port(u16)`; the agent's `run_check` runner sets `ToolSource::Apprentice` + `listener_port = 8081`, matching its `send_request` rows. An audit now shows agent probes as agent-initiated, never as operator scans, and the scanner's own attribution is untouched. The cage still gates every probe. Regression: `agent_run_check_rows_are_attributed_to_the_apprentice`.

### QA-1342: M11 — read-ish (safe-method) sends are not operator-confirmed by default   [fixed]  severity: info
Item: M11   Build: (this commit)
Per spec ("read-ish sends may be policy-configurable but default to the cage + attribution"), a safe-method `send_request` (GET/HEAD/OPTIONS/TRACE) sends after the scope cage with no operator confirmation; only non-safe (state-changing) methods are held for approval. There is no config knob yet to require confirmation for all agent sends. Add a `SendPolicy { confirm_all }` surfaced in settings when a config surface is specced.
Fixed (this commit): new `[apprentice] confirm = mutations | all | none` (default `mutations` — today's behaviour; `all` confirms every agent send incl. safe methods; `none` confirms nothing). Threaded config → `EngineOptions.apprentice` → `ApprenticeSlot` → the Tier-2 facade (`ConfirmPolicy::confirms(mutating)`), applied to both `send_request` and `run_check`. **The cage stays independent of this** — an out-of-scope send is always dropped whatever `confirm` says (`confirm` ≠ scope). Surfaced in the J5 Settings schema and docs/CONFIG.md. Regression: `confirm_all_holds_a_safe_get_for_approval`, `send_policy_clamps_timeout_and_confirm_rules`.

### QA-1343: M11 — send_request body is a UTF-8 string; no binary/base64 body   [fixed]  severity: info
Item: M11   Build: (this commit)
The `send_request` MCP arg takes a text `body`; an agent cannot send a non-UTF-8/binary body. Acceptable for the analyst use-cases (most agent sends are text); add a `body_base64` arg if a check needs raw bytes.
Fixed (this commit): `SendRequestArgs` gained `body_base64` (standard base64; schema updated). `build_send_request` decodes it to raw bytes framed verbatim with the correct `Content-Length`; setting both `body` and `body_base64`, or invalid base64, is a `BadArgs` error (never a panic). Still caged + confirmed exactly like a text body. Regression: `build_send_request_accepts_a_base64_binary_body`.

### QA-1344: M11 — send_request has a fixed 30 s per-request timeout, not configurable   [fixed]  severity: info
Item: M11   Build: (this commit)
Agent `send_request` uses a fixed 30 s `SendParams.timeout`. A slow in-scope target could make the MCP tool call block up to that long (off the UI thread; the drawer stays responsive). Expose the timeout if needed.
Fixed (this commit): new `[apprentice] timeout_secs` (default 30, range 1..=600, clamped by `SendPolicy::new`). Applied to both `send_request` and the agent `run_check` runner params. Surfaced in the J5 Settings schema and docs/CONFIG.md. Covered by `send_policy_clamps_timeout_and_confirm_rules`.

### QA-1370: M9c — orchestration offers tools on a click, not auto-suggested from node context   [accepted — deferred feature]  severity: info
Accepted: orchestration stays explicit (tools appear in a node's Orchestrate menu and fire on selection). The ambient "HEXE suggests" cue (an inline hint badging a hot node) is a future enhancement, not a gap.
Item: M9c   Build: (this commit)
M9c-A keeps orchestration explicit: the right tool(s) appear in a node's Orchestrate menu and fire on selection. The spec's "HEXE suggests" ambient cue (an inline hint on a hot node — e.g. a 445 host badged "nxc ready", or a login-ish form badged "ffuf") is a follow-up. Deferred per the task's defer list.

### QA-1371: M9c — no multi-tool chaining from a node (run nmap → auto-ffuf the discovered web ports)   [accepted — deferred feature]  severity: info
Accepted: each Orchestrate row fires one action. Chaining (one pivot that runs nmap, then ffuf on each new web service, feeding hits back) is a deferred feature; the pieces exist (results ingest into assets; the graph re-derives) but the orchestration glue is future work.
Item: M9c   Build: (this commit)
Each Orchestrate row fires one action. Chaining (one pivot that runs nmap, then ffuf on each new http service it finds, then feeds hits back) is deferred. The pieces exist (results ingest into assets; the graph re-derives), but the orchestration glue is not built.

### QA-1372: M9c — a cred-needing Orchestrate action blocks with the ordinary toast, no in-flow credential picker   [fixed, QA batch]  severity: minor
Fixed (message made actionable; in-flow picker still deferred): `RunRows::try_orchestrate` now detects — while the service rows are borrowed — a matched action that needs a credential (`def.needs_credential()`) with none usable in the project and answers with `That tool needs a credential · add one in Target › Services (or Settings), then run the pivot again`, preparing/queuing nothing, instead of dropping into the generic Run ▸ dialog mid-pivot. A credential carried on the Orchestrate pivot (a per-pivot cred submenu) remains the follow-up. Regression test `tools::target::tests::m9c::orchestrate_for_a_cred_needing_action_asks_for_a_credential`.
Item: M9c   Build: (this commit)
Firing a cred-needing action (e.g. an nxc login) from a node goes through `RunRows::run_action_by_id` → `run(n, None, …)`, i.e. with no credential pre-picked. When the action is cred-limited and the project has no usable credential, the ordinary "needs credentials" info dialog shows (the same as the Services Run ▸ menu). There is no per-pivot credential submenu; the user picks the cred from Target › Services. A credential choice carried on the Orchestrate pivot is the follow-up.

### QA-1373: M9c — Orchestrate pivots carry full asset Host/Service structs in `PivotAction`   [accepted — by design]  severity: info
Accepted: the full `Host`/`Service` are genuinely needed downstream — the TUI hands them straight to `TargetApi::actions_for` and `actions_prepare_with`, which render the tool argv from them (addresses, hostnames, port, name, tunnel). Slimming to an id key requires the two-phase async re-resolve the issue itself lists as the deferred option (fetch the rows → resolve host/service → fire), which is not a low-risk change to the current single-pass orchestrate flow. The carry is already bounded (`neighbor_sample` cap) and host-level rows are deduped, so payload size is not a live problem. Revisit only if pivot payload size ever matters.
Item: M9c   Build: (this commit)
`OrchestrateTarget` boxes a cloned `Host` + `Service` so the TUI needs no second asset round trip to fire. For a host node with many services this is bounded (`Caps::neighbor_sample`) but heavier than a `(host, port)` key. If pivot payload size ever matters, switch to a key + an async resolve in `run_action_by_id`.

### QA-1374: M9c — host-node Orchestrate rows are deduped by (action, port), not ranked by usefulness   [fixed, QA batch]  severity: info
Fixed: `Graph::host_orchestrate` now collects the deduped rows with a usefulness rank (`orchestrate_rank(port)`: web 80/443/8080/8443/… first, then SMB 139/445, then remote-access 22/3389/5985/6, then the rest), stable-sorts by (rank, discovery order), then caps at `neighbor_sample` — so the most useful tool is first and a busy host no longer caps out before its web tool is shown. Collection is bounded (`neighbor_sample × 8`) so ranking never scans unboundedly. Regression test `graph::tests::host_orchestrate_ranks_web_tools_before_smb`.
Item: M9c   Build: (this commit)
A host node lists every matching available action across its services, deduped by action id + port, in service/registry order, capped at `neighbor_sample`. There is no ranking (e.g. web tools before SMB, or "most interesting port first"); a very busy host could cap out before a lower-listed service's tool is shown. Ordering/ranking is a follow-up.

### QA-1375: M9c — the graph spawn probes the registry's tools on the first focus/pivots after start   [fixed, QA batch]  severity: info
Fixed: the engine warms the tool-availability cache at startup, off the UI thread (`ActionsSlot::warm_availability`, spawned after `start_oast`), probing every tool the registry names once. By the time the first entity-graph focus/pivot builds the Orchestration catalogue the cache is already warm, so first pivot pays no version-probe round. The warm is a no-op once the cache is filled (the Run ▸ menu and the warm share the same `presence`/`missing` cache).
Item: M9c   Build: (this commit)
`build_orchestration` calls `ActionsSlot::tool_availability` for every tool the registry names on each `focus`/`pivots` request (cached after the first probe; `roots` skips it). On a cold engine the first graph focus pays a version-probe round (off the UI thread, bounded by `VERSION_PROBE_TIMEOUT`); the Services view usually warms the cache first. If this adds noticeable first-open latency, restrict the probe to the tools of the focused node's matching actions.

### QA-1450: recipe — op ids stay kebab-case (`url-encode`), spec §7 example writes `url_encode`/`case`   [accepted — separate item]  severity: info
Accepted: the recipe TOML reconciliation changed the file *shape* (`[[steps]]` + flattened args), not the operation-id spelling. The registry id is authoritative (`url-encode`, `upper-case`, `base64-decode`); the spec §7 example's `url_encode`/`case` are illustrative. Reconciling op-id spelling (and adding the missing `prepend`/`append`/`null_pad`/stochastic-`case`-with-seed ops) is a separate, pre-existing item tracked in `docs/audit/reference/transmutations.md` §5.1/§3 "remaining spelling divergence".
Item: recipe   Build: (this commit)

### QA-1451: recipe — `DirRecipeResolver` is not wired into check loading in the TUI yet   [accepted — deferred, no loader to wire]  severity: info
Accepted: `scanner::DirRecipeResolver` (reads `recipes/<name>.toml`) and `Check::from_toml_with(payloads, recipes)` exist and are covered by core tests, but the TUI only loads the built-in checks (`CheckRegistry::builtin()`), not project checks from the config dir — that loader is itself deferred (M6 defer list: "project config-dir check loading"). So a named `recipe = "…"` reference in a *project* check has no end-to-end path in the app yet; it resolves only through the core API. When project-check loading lands it should pass a `DirRecipeResolver` rooted at `recipes/`. Inline `[[check.recipe.steps]]` works everywhere.
Item: recipe   Build: (this commit)

### QA-1452: recipe — the Cauldron UX spec still shows JSON copy (banner added, not re-typed)   [accepted — unbuilt UI]  severity: info
Accepted: `docs/ux/cauldron.md` (Open/Save/Import/Export copy and the §3.6–3.7 refusal table) still reads "JSON"/`*.json`/"version 1". A format-update banner at the top redirects to the TOML format and the real `recipe::RecipeError` strings; the per-line copy was not re-typed because the Cauldron TUI is not built (no `recipe` tool in `hexe-tui`). Re-type the copy when the Cauldron surface is built.
Item: recipe   Build: (this commit)

### QA-1453: recipe — step keys `op` and `enabled` are reserved and would shadow an op argument of the same name   [accepted — by design]  severity: info
Accepted: in a `[[steps]]` table `op` and `enabled` are the recipe's reserved keys; every other key is a flattened op argument. No current operation has an argument named `op` or `enabled` (arg keys are `mode`/`find`/`replace`/`regex`/`indent`/… — checked against `ops::REGISTRY`), so there is no live collision. If a future op needs such an argument, it must pick a different key (or the format would need a nested `args` escape hatch). Documented in `recipe/mod.rs` and `docs/CONFIG.md`.
Item: recipe   Build: (this commit)
### QA-1470: plugins — Rhai context_menu/detect run synchronously under the per-call budget   [accepted — by design]  severity: info
Item: plugins   Build: (this commit)
A Rhai `context_menu(cx)` runs while the context menu is built and `detect(req)` while insertion points are discovered — synchronously, exactly like a native contributor/detector, but each in a fresh sandboxed engine under the default `Budget` (500k ops / 250 ms). A pathological script can add up to its time budget to a menu-open or a discovery pass. Matches the existing native synchronous path; the budget caps worst case. Reserved QA-1470..1489 for this item's qa-tester pass.

### QA-1471: plugins — Rhai detector raw blob is capped at max_string_size (256 KiB)   [accepted — by design]  severity: info
Item: plugins   Build: (this commit)
`detect(req)` sees `req.raw` as the request's first `Budget::max_string_size` bytes (256 KiB default). A point addressing past the cap resolves out of bounds and is dropped by the dispatcher (never faked). Requests over the cap cannot have plugin points marked in their tail; raise the budget if a detector needs more.

### QA-1472: plugins — Rhai menu/effect text is UTF-8 only   [accepted — by design]  severity: info
Item: plugins   Build: (this commit)
Rhai strings are UTF-8, so a `clipboard`/`transmuter`/`notice` effect's `text` and a menu `label` carry UTF-8 bytes; a Rhai menu item cannot emit raw non-UTF-8 clipboard bytes (a native contributor still can, e.g. the base64 demo). Selection bytes reach the script as lossy, capped `text`. Sufficient for the declared effects; a blob effect payload is a possible additive extension.

### QA-1520: layout — all six bespoke-layout tools now resizable via per-tool `SplitPct` + `ToolView` hooks   [resolved]  severity: minor
Item: layout   Build: (this commit)
Resolved (operator decision 2026-11-17): the six bespoke-layout tools are now wired, not deferred. Rather than forcing their hand-rolled multi-level layouts through the flat `PaneSet` ratio, each holds a `tools::SplitPct` (first-part percentage with a runtime override) for its user-facing boundary and overrides the new `ToolView` resize hooks (`split_ratio`/`restore_split_ratio`/`split_boundary_horizontal`/`resize_split`/`resize_focused_split`/`toggle_split`/`split_persist`/`apply_split`). The app's `drag_gutter`/`resize_panes`/`save_tool_layout`/`apply_layouts` call the hooks, whose flat defaults keep Recast/Extensions/Target/Oracle unchanged. Each tool records its gutter(s) with `tools::note_gutters` (above the pane border, below the pane controls). Per-tool wiring: see QA-1521..1526. Statics deliberately left (QA-1528).

### QA-1521: layout — Proxy history: history/detail AND request/response dividers resizable   [resolved]  severity: minor
Item: layout   Build: (this commit)
Proxy history (headline) now resizes both boundaries: `detail_split` (history-list height vs the request/response detail, boundary 0) and `rr_split` (request vs response within the detail, boundary 1), plus a split-orientation toggle (`rr_cols`) that flips the detail side-by-side ⇄ stacked. Persisted as `[layout.proxy] ratio = [history%, request%]` + `orientation`. Intercept and WebSockets views keep their fixed layout.

### QA-1522: layout — Logger: log/detail AND request/response dividers resizable   [resolved]  severity: minor
Item: layout   Build: (this commit)
Same treatment as Proxy history (`detail_split` + `rr_split` + `rr_cols`); persisted under `[layout.logger]`.

### QA-1523: layout — Scanner: tasks/issues-over-detail divider resizable   [resolved]  severity: minor
Item: layout   Build: (this commit)
Scanner resizes the top row (tasks|issues) vs the detail viewer (`top_split`, boundary 0, persisted as `[layout.scanner] ratio = [top%]`). The tasks|issues split stays static (width-driven); no orientation toggle (the primary split is always vertical).

### QA-1524: layout — Canary: top-row-over-detail divider resizable   [resolved]  severity: minor
Item: layout   Build: (this commit)
Canary resizes the list/forms/hits row vs the detail viewer (`top_split`). The list width and the forms/hits sub-split stay static.

### QA-1525: layout — Findings: list/detail divider resizable   [resolved]  severity: minor
Item: layout   Build: (this commit)
Findings resizes the list vs the detail/viewer deck (`list_split`): a vertical divider when side by side, horizontal when stacked below 80 columns. The detail|viewer 55/45 sub-split stays static. Deck focus/switching unaffected.

### QA-1526: layout — Comparer: lists/diffs divider resizable   [resolved]  severity: minor
Item: layout   Build: (this commit)
Comparer resizes the item-lists row height vs the diff panes (`lists_split`, default formula kept when unresized so snapshots are unchanged). The left/right halves stay even.

### QA-1528: layout — boundaries deliberately left static per tool   [accepted — by design]  severity: info
Item: layout   Build: (this commit)
To keep each bespoke tool to the one boundary a tester actually resizes, these stay static (noted for completeness): Scanner tasks|issues width; Canary list width + forms/hits split; Findings detail|viewer sub-split; Comparer item1|item2 and diff1|diff2 halves; Proxy Intercept/WebSockets views. A split-orientation toggle only applies where a single axis flip is meaningful (Proxy/Logger request↔response); on the always-single-axis tools (Scanner/Canary/Findings/Comparer) `SplitToggle` is a documented no-op.

### QA-1527: layout — Target resize applies to the Services view only; multi-view persistence is per-active-view   [accepted — by design]  severity: info
Item: layout   Build: (this commit)
Target (and Oracle) have several views, each its own `PaneSet`; `panes_mut()` returns the active view's set, so a resize and the saved `[layout.target]` entry apply to whichever view is shown (Services for Target, Interactions for Oracle). Other views (SiteMap deck, Scope/Credentials/Graph single-pane) are not resizable and share one config key. Acceptable: only the Services/Interactions splits are user-resizable; per-view keys are a possible later refinement.

### QA-1529: lens rule titles/controls are clipped mid-word with no ellipsis   [fixed]  severity: minor
Item: U1   Build: 74f36d96   Env: tmux, 80x24 / 70x20 / 60x16, Linux
Steps: 1. `[ui] shell = "lens"`, project path longer than ~45 chars. 2. Target > Scope at 80x24. 3. Recast, edit the request, drag the divider left (or narrow the window to 70 columns).
Expected: text that does not fit in a header rule ends in `…` like the other truncated rule text (`501 Unsupported method ('PO… · 555 B`).
Actual: the rule text is cut off silently and reads as complete:
`━ ▸ Scope ━ Saved to /home/user/.claude/jobs/…/proj2/scope.to ━`   (file is `scope.toml`; at 100 columns it shows in full)
`━ ▸ Request · draft (from 1│─ Response …`   (`from 1/1)` cut)
Classic keeps the path out of the top border. Cosmetic, but a clipped path in a rule can mislead.

### U1 pass summary (no further issues)   [info]
Build 74f36d96, lens at 60x16, 80x24, 120x40, 160x45, 200x60, plus too-small (59x16, 60x15, 40x10, 20x8, 10x3, 1x1: message or blank, no panic, recovers). All 15 tools, Proxy x3 sub-views, Target x5 views: one `━` focus rule, no leftover frame glyphs. Recast 80x24: request pane 40 cells (4 gutter, 36 text), `│` at column 41, response 39 cells (4 gutter, 35 text); stacked at 79, side by side at 80/81. Verified: Tab/Shift+Tab, PgUp/PgDn (step = visible rows - 1, same as classic), Home/End, caret/drag/double/triple click, Shift+F11/Ctrl+F11/Ctrl+Shift+F11, `│` drag (rule row and body), stacked rule fill drag (title press focuses, does not resize), deck titles, Raw/Render, Logger pause/clear, Jobs `+ Run a tool`, hover on `│`/rows/controls, palette/quit/menu/Apprentice/F9 over lens panes (panes unfocused, `!` caveat mark shown), hot reload classic<->lens keeps caret/selection, bad value warns and uses classic, Settings > Display > Shell live and written, `color = none/16`, resize storm and resize under overlays, quit restores the terminal (stty identical). Not tested: Oracle `new` badge (Oracle off), Intercept with a live parked request, WebSocket traffic, kitty-protocol Ctrl+I (tmux sends Tab).

### QA-1600: AP1 — a saved handoff/confirm id of `u64::MAX` overflowed (debug panic at engine start) or would saturate into duplicate ids   [fixed]  severity: major
Item: AP1   Build: 03cb3f29
`HandoffLog::from_jsonl_bytes` computed `max + 1` and `ConfirmQueue::enqueue` did `next_id += 1` from `max_confirm_id()`; a hand-edited `handoffs.jsonl` with `"id":18446744073709551615` (or that `confirm_id`) panicked in a debug build and wrapped in release. Saturating would have given every new handoff the same id, so `approve_handoff(id)` could reach a different pending request than the card shown. Fix: ids and confirm ids above `handoff::MAX_ID` (2^53) are skipped and counted on load; `next_id` arithmetic is saturating behind that bound. Regression: `huge_saved_ids_are_refused_and_never_overflow`.

### QA-1601: AP1 — quadratic duplicate-id check on load   [fixed]  severity: minor
Item: AP1   Build: 03cb3f29
`items.iter().any(|o| o.id == h.id)` per line: an 8 MiB file of ~60k short lines did ~2·10^9 comparisons in the (synchronous) engine start. Fix: a `HashSet`. Regression: `a_file_of_many_lines_loads_in_linear_time`.

### QA-1602: AP1 — the writer produced lines/files the loader refuses   [fixed]  severity: major
Item: AP1   Build: 03cb3f29
Write side had no caps matching the read side (64 KiB line, 8 MiB file). A recipe of 100 steps whose capped 256 B arguments are control bytes escapes to ~2.4 MB per line (skipped on reload); 1000 kept handoffs up to 64 KiB each write ~64 MiB, which the next start sets aside **whole** — a client flood of `cook_recipe` erased every handoff across a restart. Fix: `LogInner::record` turns a handoff whose line exceeds `MAX_LINE` into a Refusal (`The Recipe is too large to hand over`); `to_jsonl` keeps the newest lines within `MAX_FILE` (the in-memory log is untouched). Regressions: `a_handoff_too_large_to_reload_is_a_refusal`, `the_written_file_never_exceeds_the_load_cap`.

### QA-1603: AP1 — a refused `handoffs.jsonl` that could not be set aside was overwritten by the next write   [fixed]  severity: minor
Item: AP1   Build: 03cb3f29
When `fsutil::quarantine` failed (100 `.bad` names taken, read-only dir) the log started empty and the next coalesced write replaced the only copy. Fix: no persister for that session (memory only). Regression: `a_refused_file_that_cannot_be_set_aside_is_never_overwritten`.

### QA-1604: AP1 — handoff tests named `base32-encode` as the unknown operation; AP4 made it real   [fixed]  severity: minor
Item: AP1/AP4   Build: 36a38e9c
`unknown_operation_is_a_refusal_and_the_reply_is_unchanged` (core) failed on the merged branch; the TUI over-MCP test asserted the same. Both now use `base58-encode`.

### QA-1605: AP1 — `cook_recipe`'s sample run (≤250 ms + decode) runs on a tokio worker   [fixed]  severity: minor
Item: AP1   Build: 03cb3f29
`call_tool` builds the Recipe card (`handoff::recipe_card` → `run_sample`) inline in the MCP connection task. Not the UI thread, but it blocks a runtime worker; move it to `spawn_blocking` (or `block_in_place`). AP6's driver will share this path. Fix: `call_tool` uses `handoff::recipe_card_off_thread` (decode inline, bounded sample via `sample_off_thread` on `spawn_blocking`, bounds unchanged); a cancelled/panicked sample task gives the new `SampleResult::NotRun`, the card is still recorded and the MCP reply is unchanged. Regression: `the_sample_runs_off_the_runtime_thread`.

### QA-1606: AP1 — the hard cap (1000) drops `new` recipes / `quarantined` Note handoffs, leaving a quarantined note without its handoff   [fixed]  severity: minor
Item: AP1   Build: 03cb3f29
`enforce_bounds` past `HARD_CAP` drops the oldest non-pending handoff; for a Note that breaks "one source of truth" (the note stays quarantined, no card, `needs_me` ≠ `quarantined`, and `reconcile_notes` never recreates it). Prefer dropping finished ones first at the hard cap as well, then needs-me non-Note ones; or recreate missing Note handoffs in `reconcile_notes`. Fix: both bounds drop only finished (and not in-flight) handoffs, oldest first. Pending/in-flight requests and quarantined Notes are not counted by the hard cap (the confirm queue and `notes::MAX_NOTES` bound them; Note handoffs past `MAX_NOTES` name gone notes and go). When `new` recipes fill the cap, a new Recipe/Refusal is refused and counted (`HandoffLog::cap_refused` → `ApprenticeSnapshot::handoffs_refused`, for AP2's toast); the soft bound never takes the new one. Load uses the same order in one linear pass. Regressions: `the_hard_cap_never_drops_a_handoff_that_needs_me`, `note_handoffs_past_the_notes_cap_name_gone_notes_and_go`, `a_quarantined_note_handoff_survives_a_load_past_the_cap`.

### QA-1607: AP1 — two concurrent imports of one Recipe handoff can both write   [fixed]  severity: minor
Item: AP1   Build: 03cb3f29
`import_recipe` checks `state == new` before the blocking write and marks `imported` after it; two calls (double press, or two plans → `x.toml` and `x-2.toml`) both write. `recipe::save(CreateNew)` is check-then-`rename` (rename replaces), so even the same name is a TOCTOU. AP2 should hold an in-flight flag per handoff; a `link`/`renameat2(NOREPLACE)` CreateNew in `fsutil` would close the window. Fix: new `fsutil::write_new_atomic` (0600 temp with a per-call name, fsync, `hard_link` to the final name — fails `AlreadyExists` on any file or symlink, never follows — then unlink the temp; `create_new` fallback where hard links are unsupported); `recipe::save(CreateNew)` and non-replacing `export` use it for every caller. Engine imports run under `HandoffLog::lock_imports`, re-read the handoff under the lock, and write + mark `imported` in one blocking job holding it; an already-imported handoff returns its `imported_as` and writes nothing. Regressions: `a_new_file_write_never_replaces_anything`, `concurrent_new_file_writes_have_exactly_one_winner`, `a_new_file_write_refuses_a_symlink_and_never_follows_it`, `two_imports_of_one_handoff_write_one_file`.

### QA-1620: U2 — editing a long Recast target pushed the caret off the context line   [fixed]  severity: major
Item: U2   Build: b6cb4b08
An open target field had no give-way step: at 80 cols a URL longer than ~55 cells overflowed the row, `render` clipped it and filtered the caret out (no cursor while typing). Fix: an open target field gets the filter's `FilterCut` step (cut to ≥10 cells, then scrolls to its caret; regrows into spare room). Regression: `context_line::tests::a_long_target_field_keeps_its_caret`, `context_ui_tests::a_long_target_being_edited_keeps_its_caret_visible`.

### QA-1621: U2 — a wide-character filter put the caret past the field   [fixed]  severity: minor
Item: U2   Build: b6cb4b08
`Field::Text::spans` windowed the text by chars, not cells: 60 × `界` showed 2× the field width and the caret fell outside it (dropped at 40..120 cols). Fix: the window is measured in cells. Regression: `a_wide_char_field_keeps_its_caret`.

### QA-1622: U2 — lens WebSockets list had no L6 focus cue   [fixed]  severity: minor
Item: U2   Build: b6cb4b08
With its rule gone, the WebSockets table kept the always-reversed selection bar: no cue difference focused vs unfocused, two reverse bars in 16 colours/`none` when the message pane had focus. Fix: `row_line(focused)` as Proxy/Logger (`row_line_cue`). Regression: `unfocused_selected_ws_row_drops_the_reverse_bar_in_low_colour`.

### QA-1623: U2 — the selected row's comment is invisible under the lens unless the Comment column is on   [deferred → U4 (shell.md L8)]  severity: minor
Item: U2   Build: b6cb4b08
Classic drew it on the list border; the lens drops it (the Comment column is off by default, L8). Editing is fine (the `Comment N:` field opens on the context line). Suggest a crumb or the status line's left segment for the selected row's comment.

### QA-1624: U2 — Logger source chips read like a second view switcher   [fixed]  severity: minor
Item: U2   Build: b6cb4b08
` Traffic  all  proxy  sockets   / filter…  proxy recast ritual ffuf 2xx …`: the `proxy` source chip sits beside the `proxy` view. Prefix the group (`src:proxy`) or separate it with `│`.

### QA-1625: U2 — give-way details to settle in shell.md L7 "As built"   [fixed: 1–3; 4 accepted, as classic]  severity: trivial
Item: U2   Build: b6cb4b08
(1) `MIN_FILTER` counts the `/ ` key, so an active filter's *text* is cut to 8 cells (spec: "a minimum of 10 cells"). (2) The active filter still drops (`FilterDrop`, before badges and the switcher) though L7 says "instead of dropping" — needed for "chip and count are the last two", but undocumented. (3) Pane titles in rules still clip without `…` (QA-1529 remainder; rule *text* is fixed). (4) Filter fields have no click-to-place caret (classic has none either).

### QA-1640: AP2 — the window's focus was derived, so an arriving or resolved request could take `y` / the filled button   [fixed]  severity: major
Item: AP2   Build: e1e2803d
`Window.focus = None` meant "newest card that needs me", recomputed per frame: with A focused (`▸`), a second pending send B arriving moved the focus to B and the next `y` approved B. The filled-button *index* survived a focus change, so Approve filled on A was filled on B once A left (Enter approved B), including on a reopened window (the parked view restored it). The palette's "Approve pending agent send" on a hidden window opened it and approved the default card unseen. Fix: `Window::pin` pins the focus to a shown card id on open and on every snapshot (window and the one beneath a stacked overlay); a focus that moves by itself resets the button to the default (Deny) and sets `moved`, so the next `y` only warns (`Another request is focused now · check it first`); a reopened pending card starts on Deny; `ApproveSend` from a hidden window only shows it. Regressions: `an_arriving_request_cannot_take_the_approval`, `a_request_that_takes_the_focus_needs_a_second_look`, `a_reopened_window_never_approves_on_enter`, `y_and_n_act_only_on_the_focused_pending_card` (updated: arrival keeps the focus).

### QA-1641: AP2 — `handoffs_refused` / `handoffs_dropped` were never surfaced   [fixed]  severity: minor
Item: AP2   Build: e1e2803d
AP1 left the hard-cap counters for AP2's toast; nothing read them. Fix: `set_apprentice_snapshot` toasts `Handoff refused · answer the waiting ones` (warn) / `Oldest handoffs dropped · N kept` when they grow. Regression: `refused_and_dropped_handoffs_are_toasted`.

### QA-1642: AP2 — the hidden-window chip loses the tier word at its short form and has no non-colour Tier-2 cue   [fixed]  severity: minor
Item: AP2   Build: e1e2803d
`ui/status_bar.rs` `apprentice_chip`: the give-way form ` Apprentice ● 2 ` (as §3.4 says) leaves only the dot's colour to tell T1 from T2, and the T2 chip is not reverse + bold in 16 colours / `none` (§9: "Tier visible everywhere … non-colour cue"). Suggest ` Apprentice ● T2 2 ` as the short form and `reverse_states()` styling on the T2 dot/word; reconcile §3.4 with §9.
Fix: every chip form keeps the tier (` Apprentice ● T1 · 2 new` → ` Apprentice ● T1 · 2` → ` ● T1 · 2`, then dropped whole); the tier word is `info`/`warn` bold, T2 reverse + bold under `reverse_states()`; §3.4 now follows §9. Regression: `the_chip_keeps_the_tier_and_marks_tier_two_without_colour` (+ `chip_t{1,2}_{none,c16}` snapshots).

### QA-1643: AP2 — cage drops and skipped handoff lines are not shown anywhere yet   [open → AP3 lens]  severity: minor
Item: AP2   Build: e1e2803d
`ApprenticeSnapshot::{cage_drops, cage_dropped, handoffs_skipped}` have no reader in the TUI since the drawer went. Confirm the lens (AP3) owns them, or toast `handoffs_skipped` at load.
AP3: the lens's `cage` view reads them: `Dropped N` and the last 50 drops (time, `METHOD url`, reason, tool), then `refused N handoffs` / `dropped N handoffs` (this session) and `skipped N lines of handoffs.jsonl when the project opened` (the snapshot keeps counts only, so those three carry no time). Regression: `tools::apprentice::tests::the_cage_lists_the_scope_the_tier_and_every_drop` (QA to confirm and close).

### QA-1644: AP2 — legacy `approve_send` / `deny_send` / `delete_note` kept behind `allow(dead_code)`   [fixed]  severity: trivial
Item: AP2   Build: e1e2803d
Only the id-keyed `approve_handoff` / `deny_handoff` path is live (verified: no caller outside tests), but the old confirm-id methods stay public on `ApprenticeApi`. Remove them (move the tests to the handoff API) so there is one approval path by construction. Also: a second Approve after the first sent toasts `No longer waiting · nothing was sent`, which is untrue for that request; say `Already answered`.
Fix: the three methods are gone (and the blanket `allow(dead_code)` on the handoff impl); the engine tests approve/deny through `approve_handoff` / `deny_handoff` by handoff id. A failed Approve/Run toasts from the handoff's current state (`apprentice::not_waiting`): `Already sent` / `Already ran` / `Already approved · on its way` / `Already denied · nothing was sent`; only an expired one says `No longer waiting · nothing was sent`. Regression: `a_second_approve_never_claims_nothing_was_sent`, `an_approved_mutation_sends_exactly_once`.

### QA-1660: U3 — a facet pass held the store's one read connection, so page/count/record reads waited behind it   [fixed]  severity: major
Item: U3   Build: 2a38d11d
`HistoryStore::facets` ran on `Inner::read()`, the same `Mutex<Connection>` every page, tally and record load uses. Measured (debug, file store, 200k rows): the pass took 350–500 ms and a 50-row page asked 20 ms into it waited 330–480 ms; under live traffic a pass runs about once a second, so scrolling stalled on `…` rows. Inserts were unaffected (WAL writer). Fix: file stores open a third, query-only `bulk` connection (2 MiB page cache) that only facets use (`Inner::bulk_read`); page wait now < 1 ms. In-memory stores still share the writer (QA-1665). Regression: `history::tests::a_facet_pass_does_not_queue_page_reads`.

### QA-1661: U3 — an extra column turned on with the toggle was folded away at once   [fixed]  severity: minor
Item: U3   Build: 2a38d11d
TLS (and the Proxy's Tool) are toggle extras but also `FOLDABLE`: turning TLS on over plain-HTTP traffic folded it in the same frame and, with no value to name, left no crumb — the toggle read as on and nothing appeared. Fix: `lens_list::folds` never folds an extra the user turned on (core columns, e.g. the Logger's Tool, still fold). Regression: `an_extra_turned_on_is_drawn_even_when_constant`.

### QA-1662: U3 — a live row from a second host sat in the list without its host until the next facet pass   [fixed]  severity: minor
Item: U3   Build: 2a38d11d
Host stayed folded for the debounce plus a whole pass (≥ 1 s) after a row for another origin arrived. Fix: unfiltered (the row is known to be in the set), `HistoryTable::absorb_facets` merges the row's values into the cached facets in `on_added` (unfolds only, grows the size maximum; marks wait for the pass). Filtered lists still wait. Regression: `a_second_host_unfolds_at_once_without_a_filter`.

### QA-1663: U3 — the 5-cell Size column cut sizes of 1000 MiB and up (`1144…`)   [fixed]  severity: minor
Item: U3   Build: 2a38d11d
`columns::bytes` gives `1144.4M` for a 1.2 GB body. Fix: `lens_list::size_text` (`bytes` below 100 MiB, then `M/G/T/P/E` with ≤ 1 decimal, ≤ 5 cells up to `u64::MAX`). Classic's 6-cell Length has the same cut from 1000 MiB (not touched). Regression: `sizes_fit_five_cells_up_to_u64_max`.

### QA-1664: U3 — under steady traffic a big history was re-read back to back   [fixed]  severity: minor
Item: U3   Build: 2a38d11d
The live refresh was a flat 1 s, so a 0.5 s pass over 200k rows kept a blocking thread ~1/3 busy for as long as traffic flowed. Fix: `HistoryTable::facet_interval` = max(1 s, 4 × last pass), capped at 15 s. Regression: `a_slow_facet_pass_stretches_the_live_refresh`.

### QA-1665: U3 — in-memory history: a facet pass holds the writer, so proxy inserts wait for it   [fixed in U3 review round]  severity: minor
Item: U3   Build: 2a38d11d
The in-memory fallback (`History in memory only`) has one connection; facets (like the existing tally) read through the writer, so recording stalls for a pass (bounded by the recorder's buffer). Suggest a lower cap (e.g. 20k) or no facets when `store.path()` is `None`.
Fix: a store without its own facet connection reads in id batches of 256 (`facets::FACET_MEMORY_BATCH`), the filter's text/body subqueries windowed to the batch (`HistoryQuery::compile_filter_window`; unwindowed, every batch re-scanned all bodies: a first attempt took 326 s for 60k rows), the lock released between batches with a 100 µs pause (`std` mutexes are unfair: without it the insert starved), marks sorted afterwards into the query's order. Cap unchanged. Regressions: `history::tests::inserts_do_not_wait_for_an_in_memory_facet_pass` (60k rows, body scan; worst insert < 60 ms and < half the pass), `in_memory_facets_match_a_file_store_in_every_sort`.

### QA-1666: U3 — a superseded facet pass is not cancelled   [fixed in U3 review round]  severity: minor
Item: U3   Build: 2a38d11d
At most one pass is in flight (good: no queue), but a pass for an old filter runs to the end before the new one starts; with a body-text filter over 200k rows that can be seconds of stale picture. Suggest `Connection::get_interrupt_handle` on the bulk connection, interrupted when the generation moves.
Fix: `HistoryStore::facets_cancellable` takes a `FacetCancel` flag, checked every 256 rows and from SQLite's progress handler (rusqlite `hooks` feature, no new crate; per pass, so no interrupt race), ending with `HistoryError::Cancelled`. The engine keeps one flag per table (`engine::facets::FacetPasses`, keyed by `HistoryTable`'s slot) and cancels the running pass when the table asks again; the table asks at once when the in-flight pass is for an older generation. Regressions: `a_body_scan_pass_stops_mid_way_when_cancelled`, `a_cancelled_facet_pass_stops`, `a_new_pass_cancels_the_running_one_of_its_table_only`, `lens_u3::a_new_filter_asks_for_facets_without_waiting`.

### QA-1667: U3 — minimap cell: clicking it selects the row at that height, unrelated to what the cell shows   [fixed in U3 review round]  severity: minor
Item: U3   Build: 2a38d11d
Row hit targets span the full width, so the minimap cell `k` (which stands for rows ≈ `k·matched/rows`) selects viewport row `k`. Spec is silent. Either make the cell inert (a hit region of its own) or jump the viewport to its slice. Also (trivial): the default order (`#` ascending) draws no sort arrow anywhere, so the sort state is only discoverable once changed — as specified in L8 "As built", consider `▲` muted on `#`.
Fix: scroll-to-slice. Each minimap cell is a `Button(HistoryAction::ScrollTo(row))` (not bindable, no palette row), `row` the middle of its two slices; the list scrolls it mid-view, the selection stays. Hover region per cell; the colours are kept under hover (`Theme::hovered` keeps a custom background). Sort arrow kept as specified (none on the default `#` ascending), now documented and tested in L8. Regressions: `lens_u3::a_minimap_click_scrolls_and_keeps_the_selection`, `a_minimap_cell_scrolls_to_its_slices`, `the_sort_arrow_marks_every_non_default_sort`. Known: the wheel over the minimap column hits a button, not the pane.

### QA-1645: flaky `s7_smb::a_stored_lm_nt_hash_goes_through_a_file_and_its_nt_half_is_scrubbed`   [open]  severity: trivial
Item: S7 (seen during AP6)   Build: 113999bc
Failed once in a full `cargo test --workspace`, passed 3/3 on rerun. The last assertion `!rec.summary.display_command.contains("8846")` also matches any `8846` in the random temp-dir / job-file path inside the display command. Assert on the hash's NT prefix (`8846f7eaee8fb117`) as the line above does, or on the argv words only.

### QA-1680: AP6 glue must deny a parked Tier-2 confirm on Stop, and own the transport rules   [open]  severity: major (glue lane)
Item: AP6   Build: 55b92143
`driver::run` awaits `call_tool` un-raced against the cancel token (by design §4.6), so at Tier 2 a mutating `send_request` parked in `ConfirmQueue` keeps the answer alive after Stop until something resolves the confirm. The `DriverSlot` must deny that exchange's pending confirm on cancel (`DenyReason::Stopped`), on halt and on shutdown; test it (stop while parked → denied, sink 0, `Stopped by you`). The real `ModelTransport` (not built yet) must: call `endpoint::resolve_checked` **once** per connection and `Client::connect_addr` to the returned address (never `connect`, which re-resolves), call `check_peer`, use its own `Client` with `UpstreamTls::Verify` + ALPN http/1.1, pass `head_timeout` = remaining answer time, `idle_timeout`, `max_head` 16 KiB and `max_body` = round cap to `send_streaming`, never follow a 3xx, and only reuse a connection that `into_connection` handed back (never after a cancelled/failed/timed-out round).

Review 2026-11-19 (AP6 steps 5–7, `e6ed75f8`): met — the facade races its parked confirm against the answer token and denies it with the token's reason, `stop_answer` also denies this exchange's pending confirms, halt runs before the drain, shutdown joins under the bound; the transport resolves once, `connect_addr` + `check_peer`, own Verify client, one fresh `Connection: close` connection per round. Tests: `apprentice_driver_tests` stop/halt/quit with a parked send. Left open only for the user to close.

### QA-1681: own-listener check misses a wildcard-bound proxy reached via this host's LAN address   [fixed]  severity: minor
Item: AP6   Build: 55b92143   Fix: 4ea1be5c
With `allow_remote`, an endpoint `https://<this host's LAN IP or name>:8080` reaches a proxy bound to `0.0.0.0:8080`; `is_own` only knows loopback/unspecified. Cheap fix in the transport: after connect, if `peer.ip() == local_addr().ip()` (a self-connection) and the port is an own listener's port, refuse as `OwnListener`. (`0.0.0.0`/`::` endpoints were fixed in the review commit.)
Fix: `is_own` is now the shared `net::local::reaches_listener`: a wildcard-bound own listener matches every address of this machine, asked of the kernel (a UDP bind to `(ip, 0)` succeeds only for a local interface address; no packet, no crate). Checked on the literal and on every resolved address, before any socket. Regressions: `net::local::tests::the_hosts_own_lan_address_reaches_a_wildcard_listener`, `apprentice::driver::endpoint::tests::refuses_own_listeners` (LAN literal and a name resolving to it).

### QA-1682: repeat guard canonicalises object keys but not numbers   [open]  severity: minor
Item: AP6   Build: 55b92143
`wire::canonical` sorts keys, so whitespace and key order cannot evade "same call 3×", but `{"limit":1}`, `{"limit":1.0}`, `{"limit":1e0}` or an ignored extra key are three different keys. Bounded by the 16-calls-per-answer cap, so not a bypass of any limit; normalise numbers (f64 when integral) if the guard should catch it. Also trivial: a model may reuse a tool-call id from an earlier round (ids are only de-duplicated within a round), so one conversation can carry two `tool_call_id`s with the same value; prefix with the round when the id was already used.

### QA-1683: SSE parser does not strip a leading UTF-8 BOM   [open]  severity: trivial
Item: AP6   Build: 55b92143
WHATWG SSE strips one leading U+FEFF. Here the first line reads as field `\u{feff}data` and the first event is silently dropped. Strip `EF BB BF` once at the start of the stream (also across a feed boundary).

### QA-1684: `run::hidden` escapes fewer characters than the shared escape model   [open]  severity: trivial
Item: AP6   Build: 55b92143
Stop lines escape C0/C1, bidi controls, ZW* and BOM, but not U+2028/U+2029 (line/paragraph separators), U+00AD, U+180E, U+FFF9..FFFB or tag characters U+E0000..E007F. Reuse the core escape table used by `render::text::styled_view` instead of a local list.

### QA-1685: wheel over the Traffic minimap column does not scroll the list   [fixed]  severity: minor
Item: U3   Build: d29a38e7   Env: tmux 3.x, 80x24, linux, `[ui] shell = "lens"`
Steps: 1. Proxy 20 requests through the proxy so the list is clipped (11 rows at 80x24, minimap `▀` in the last column, x=80). 2. Send SGR wheel up/down (`\e[<64;80;6M` / `\e[<65;80;6M`) over the minimap column. 3. Repeat at x=79 and x=70.
Expected: the wheel scrolls the list wherever it is over the list area, minimap column included.
Actual: x=79 and x=70 scroll by 3 rows; x=80 (the minimap cell) does nothing, up or down. (Click on the minimap works: it scrolls to the slice without moving the selection.)
Fix: `HitMap::wheel_target` sends the wheel over a button drawn straight onto a pane (the region directly beneath it carries a pane, as the minimap cell over its row) to that pane; the click stays the button's (scroll-to-slice). Regression: `lens_u3::the_wheel_over_the_minimap_scrolls_the_list` (testkit: same scroll as over the row beside it, selection kept).

### QA-1686: `history::tests::inserts_do_not_wait_for_an_in_memory_facet_pass` fails under a parallel `cargo test --workspace`   [fixed]  severity: minor
Item: U3 (gate)   Build: d29a38e7   Env: linux, CARGO_BUILD_JOBS=2, other agents building
Steps: 1. `cargo test --workspace` (twice, both failed) 2. `cargo test -p hexe-core --lib inserts_do_not_wait` alone: passes (7 s).
Expected: stable gate.
Actual: `crates/hexe-core/src/history/tests.rs:2017` `worst insert 74.65ms during a 3.02s pass` (bound is 60 ms wall clock). Timing assertion is load sensitive; give it a CPU-time or relative-only bound. Everything else in the workspace passed (4650 tests).
Fix: no absolute wall-clock bound. The test now proves the structure: at least 3 inserts *return while the pass is still running* (a pass holding the connection throughout leaves that at 0 however loaded the box is), and the worst insert is under a quarter of the measured pass (relative, so load slows both sides alike). Siblings checked: `a_facet_pass_does_not_queue_page_reads` uses 10 s timeouts only as hang guards (the property is structural: the facet connection is held), `a_body_scan_pass_stops_mid_way_when_cancelled` is relative to the measured pass, the 100k-row pass bound is 20 s; left as they are.

### QA-1687: the Apprentice MCP server answers every call ~45 ms late (no TCP_NODELAY, response written in two parts)   [fixed]  severity: minor
Item: AP2   Build: d29a38e7   Env: tmux 120x40, loopback, python client
Steps: 1. Start the Apprentice. 2. Time `ping` (or `tools/list`, any failing call) in a loop over one connection.
Expected: sub-millisecond on loopback.
Actual: 45-48 ms per call for every method (ping 47.4, tools/list 47.2, unknown tool 47.2); 2000 failing `cook_recipe` calls took 89.6 s. Cause: `apprentice/protocol.rs:64-65` writes the response and then `b"\n"` as two `write_all`s without `set_nodelay`, so Nagle waits for the client's delayed ACK. Write `response + "\n"` in one call and set `TCP_NODELAY` on the accepted socket.
Fix: `serve_connection` writes each response and its `\n` in one `write_all` (bytes unchanged), and the accept loop sets `TCP_NODELAY` on every accepted socket. Regression: `apprentice::protocol::tests::each_response_line_leaves_in_exactly_one_write` (53-call burst through a write-counting writer: one write per response, one `\n` at its end, valid JSON-RPC before it).

### QA-1688: Import dialog cuts the file name it asks you to confirm   [fixed]  severity: minor
Item: AP2   Build: d29a38e7   Env: tmux 120x40
Steps: 1. Tier 1, `cook_recipe` with a 70-character name (`abcdefghij` x 7). 2. Focus the card, Enter.
Expected: `Write recipes/<slug>.toml to your recipe library?` names the whole file (apprentice.md 4.1.1: "It names the file").
Actual: the line is cut with `…` inside the file name (`Write recipes/abcdefghijabcdefghijabcdefghijabcdefghija…`); a 64-character slug is never shown whole. The collision text `Import as recipes/url2-base32-2.toml instead? The exist…` also loses its second sentence. Wrap the sentence, or cut the tail, never the name.
Fix: the Import confirm is a paragraph dialog sized to its copy (`paragraphs` + `fit_content`): the copy word-wraps by cells and is never cut; a file name too wide for the row goes to a row of its own (and continues on the next only when wider than one row), so a 64-character slug reads whole at 80 and 60 columns, and the collision copy is complete. The `[ Import as … ]` button cuts a long stem in the middle (24 cells, `-2` kept). apprentice.md 4.1.1 says so. Regression: `the_import_confirm_names_a_long_file_in_full` + snapshots `import_long{,_taken}_{80x24,60x16}`.

### QA-1689: a send that arrives while the Apprentice window is hidden waits pending   [fixed]  severity: minor
Item: AP2   Build: d29a38e7   Env: tmux 120x40, Tier 2, scope 127.0.0.1:9000
Steps: 1. Tier 2, window shown, then `Esc` (hide). 2. MCP client calls `send_request` POST http://127.0.0.1:9000/... 3. Look at the screen (chip reads `Apprentice ● T2 · 1 new`); open the window with Alt+Shift+A.
Expected: spec 3.4/9 and the AP0 rule: "Hidden window: no request waits" / "a request can only wait while a surface that shows it is open", so the send is denied (or the window opens).
Actual: the request is held with no surface showing it (client call blocks, no toast); it is answerable only after the window is reopened. Hiding with a send pending does deny, so the two paths disagree. If waiting behind the chip is intended, say so in apprentice.md 3.4/9.
Fix (orchestrator decision 2026-11-18, keeps external MCP clients usable at Tier 2, fail-closed): the send stays pending, but while one waits and the window is hidden the chip is loud: the whole chip `warn` bold (reverse + bold in 16 colours / `none`), ` Apprentice ● T2 · 1 send waiting ` (`2 sends`, `1 check`, `N requests` mixed), never `1 new`, and it never gives way (only the name may drop). Nothing can be approved while hidden (Approve from a hidden window only opens it; the reopened card starts on Deny, QA-1640); the queue's timeout still denies it. apprentice.md 3.3/3.4/9 reworded: hiding denies what is pending at that moment; a later send waits behind the warn chip. Regressions: `a_send_waiting_behind_the_hidden_window_makes_the_chip_loud` (snapshots `chip_waiting_{colour,c16,none}`), `nothing_is_approved_while_the_window_is_hidden`.

### QA-1690: model-supplied recipe name can draw button look-alikes; second pending card is drawn although `+1 more need you` is shown   [fixed]  severity: trivial
Item: AP2   Build: d29a38e7   Env: tmux 120x40
Steps: 1. `cook_recipe` name `[ Import ]   [ Copy ]   [ Open in Transmuter ]`. 2. Two pending sends.
Expected: the name shown as data (it is escaped but looks like the button row; wrap it in quotes or cut at the first `[`); with two pending sends the window shows one card and `+1 more need you · z open` (apprentice.md 3.1).
Actual: card title reads `▸ Recipe  [ Import ]   [ Copy ]   [ Open in Trans…`; with two pending sends both cards are drawn and the `+1 more need you · z open` row sits between them. No hit region is affected.
Fix: (a) the recipe name is drawn quoted in the `string` role (`Recipe "[ Import ]   [ Copy ]…"`), a `"` in it escaped as `\"`, cut inside the quotes; it only ever sits on the title row (apprentice.md 4.1). (b) the spec is right (3.1: up to one pending card, `+N more need you · z open` beneath it): `cards::shown` no longer adds the latest handoff as a second card when it is itself pending. Regressions: `a_recipe_name_cannot_draw_button_lookalikes`, `a_second_pending_send_is_counted_not_drawn`; recipe-card snapshots re-blessed for the quotes.

### QA-1700: "nothing leaves this machine" holds only for traffic through `net::Client`   [open]  severity: major (should, Q7 TUI half)
Item: Q7 (example mode)   Build: 7aa88469
`ConnectPolicy::LoopbackOnly` gates `net::Client` only. These paths make their own connections and bypass it: `actions/replay.rs` and `apprentice/driver/endpoint.rs` (`lookup_host` resolves names itself), `oast/interactsh/mod.rs` (its own `ClientConfig`, policy `Any`), `render/chromium/bridge.rs`, and `apprentice/driver/http.rs` (`ConnectPolicy::Any` by design: the model endpoint is not a target). Before example mode's status line may say "nothing leaves this machine", example mode must disable each of them or put it under the policy (with a test that tries each against a non-loopback sink: accept count 0).

### QA-1701: a reflected `<meta http-equiv=refresh>` on the demo shop's `/search` can navigate the browser away   [open]  severity: trivial (nit)
Item: Q7   Build: 7aa88469
`/search?q=` reflects HTML on purpose (a planted flaw). The CSP blocks script, but no CSP directive blocks a `<meta http-equiv="refresh" content="0;url=…">` in the body, so a crafted link sends a browser that opened the shop off the loopback host. Not an egress from HEXE itself. Document it in the shop's flaw list (and the chapter that uses `/search`) rather than "fix" the planted reflection.

### QA-1702: a chosen iTerm2/WezTerm profile turned on OSC 1337 pictures with no probe   [fixed]  severity: minor (should)
Item: Q9   Build: b4e5691e
Choosing iTerm2 or WezTerm in "Your terminal" set the picture protocol to iTerm2 inline images with nothing confirming it, so a wrong pick (TERM=linux, inside a multiplexer) wrote OSC 1337 escapes into a terminal that cannot show them.
Fix: `3605a71b` — a chosen iTerm2/WezTerm turns OSC 1337 on only with the terminal's own variable (`TERM_PROGRAM`, `LC_TERMINAL`, `WEZTERM_PANE`), never with `TERM=linux` or inside a multiplexer; otherwise no inline pictures and one toast.

### QA-1703: no Settings button for `terminal.choose`; a reopened step said "first start"   [fixed]  severity: minor (should)
Item: Q9   Build: b4e5691e
The step could only be reopened from the palette, and a reopen still read as the first start.
Fix: `3605a71b` — Settings › Display `[ Choose your terminal… ]` runs `terminal.choose`; a reopen shows `[ Use auto ]` and `Esc close`. Status line (lens-shell integration): the step names itself — `Terminal │ first start` at 80×24 and 60×16 (was `Proxy › Terminal │ first start` / `Proxy │`), `Terminal` on a reopen, whose hint now reads `Esc close` (was `Esc keep auto`; a reopen's Esc changes nothing). Regressions: the Settings button test, `terminal::tests::a_reopen_is_not_the_first_start`, `terminal::tests::the_status_line_names_the_step`.

### QA-1704: the demo shop's 302 answers carry no `Content-Type`   [fixed]  severity: trivial (nit)
Item: Q7   Build: 7aa88469
The sign-in wall (`/account` without a session) and a successful `POST /login` answered `302 Found` with an empty body and no `Content-Type`, the only answers without one (404/421/500 included, every other answer has exactly one).
Fix: both 302s declare `text/plain; charset=utf-8` for the empty body. Regression: `demo::shop::tests::redirects_carry_a_content_type`.

### QA-1740: no test that a crafted `tasks.jsonl` cannot send   [fixed]  severity: minor (should, test gap)
Item: Q5   Build: 861e2e23   Fix: 04dd909c
The hostile-file tests were parser-only. Added an engine test with a project `scanner/tasks.jsonl` holding a `running` task aimed at an out-of-scope sink, a `max_requests = 1000000` line, a stored check rewritten `class = "intrusive"` (digest recomputed so it recompiles) and a body that no longer matches its digest: nothing starts on load (`running` → `interrupted`, sink 0), the over-ceiling line is skipped, the out-of-scope rerun is `Rejected` (scope), the intrusive one `Rejected` by the gate with 0 requests, the tampered one loads without its check. Regression: `engine::scan_tasks_tests::a_crafted_task_file_cannot_send_out_of_scope_or_auto_start`.

### QA-1741: a stored task's host was any 1–255 bytes   [fixed]  severity: minor (should)
Item: Q5   Build: 861e2e23   Fix: 04dd909c
`TaskRecord::into_task` took `target.host`/`sni` as written: control, bidi (U+202E) and delimiter characters (`/`, `@`, space) reached the task list's Ran card and the form's Target field, and port 0 loaded. Scope refused the send, so no egress. Fix: visible ASCII without `/?#@[]\`, port ≠ 0, else the line is skipped. Regression: `scanner::task_tests::a_hostile_file_skips_bad_lines_and_never_panics`.

### QA-1742: an API key with CR/LF split the model request head   [fixed]  severity: major (must, AP6)
Item: AP6 step 6   Build: 861e2e23   Fix: e89caf0e
`HttpTransport::request` appended the key bytes as is, so a key with a line break (env value with a trailing newline, a paste, or on purpose) injected headers or ended the head early. Fix: a key with any byte outside 0x20–0x7E is refused before any socket (`Stopped · …API key holds a character…`, key not echoed). Regression: `apprentice::driver::http::tests::a_key_with_a_line_break_is_refused_before_any_socket`.

### QA-1743: no test that `HEXE_APPRENTICE_API_KEY` is gone before a child spawns   [fixed, partly]  severity: minor (should, AP6 §8 "Env key")
Item: AP6 step 7   Build: 861e2e23   Fix: e89caf0e
`take_env_api_key` runs first in `main` (before any thread), but nothing proved a spawned process lacks it. Added to the real-binary external-editor pty test: the editor reports `key=unset` and the canary never reaches the screen. Still open (QA-1746): the §7 belt-and-braces `env_remove` on each spawn path (tool runner, job manager, editor, PDF/Chromium workers, managed browser) and one test per path.

### QA-1744: Rerun silently ran the registry's check when the stored one was not kept   [fixed]  severity: minor (should)
Item: Q5   Build: 861e2e23   Fix: 04dd909c
`r` on a loaded task whose check no longer compiled or did not match its digest ran the current registry check of that id, toasting `Rerunning #n · a new task follows it` as if it were "as it was". Fix: the toast says `Rerunning #n with the current check · the one it ran was not kept`. Regression: `tools::scanner::q5_tests::a_rerun_without_its_kept_check_says_it_runs_the_current_one`.

### QA-1745: task book memory and write amplification   [open]  severity: minor (should)
Item: Q5   Build: 861e2e23
In memory each of the 200 tasks keeps its base request even when it is over `MAX_STORED_BASE` (only the file drops it), so a few huge requests × reruns can hold hundreds of MiB; and every task change re-serialises the whole book (base64 of up to 200 × 1 MiB, cut at 48 MiB) — two full rewrites per scan. Drop an over-cap base from a finished task in memory too, and consider a per-task file or appending.

### QA-1746: AP6 §7 per-spawn-path env stripping not built   [fixed]  severity: minor (should)
Item: AP6 step 7   Build: 861e2e23   Fix: c6622a28 (browser spawn: 4ea1be5c)
The design asks every spawn path to `env_remove(HEXE_APPRENTICE_API_KEY)` as well, each with a test; none does (only `main`'s early removal protects them). Cheap and defensive if anything ever re-exports it.
Fix: one helper, `hexe_core::childenv` (`scrub_own`: the secret list plus every `HEXE_*` of the current environment, for third-party programs; `scrub_secrets`: the secret list only, for HEXE re-running itself). Wired into the tool runner (jobs and Run ▸; also after a spec's own `env`, so a spec cannot name the key), the external editor, the tool version probe, the managed browser and its `--version` probe, the Chromium render host, the PDF render worker and the project-switch re-exec. Regressions: `tool_runner::a_tool_never_sees_the_apprentice_api_key` (real child, key set on the spec → `unset`), `external_editor::tests::the_editor_command_scrubs_hexe_secrets`, `tools::presence::tests::the_version_probe_scrubs_hexe_secrets`, `browser::process::tests::the_browser_command_scrubs_hexe_secrets`, `childenv::tests::*` (a child does not see a scrubbed secret); the pty editor test of QA-1743 stays. Not covered by a test of their own: the Chromium render host and the PDF worker (built inline in async launchers; the PDF one is behind `render-pdf-hayro`).

### QA-1747: the managed browser's listener is not an own listener for the model endpoint   [fixed]  severity: minor (should)
Item: AP6 × Q10   Build: 861e2e23   Fix: 4ea1be5c (test: c6622a28)
`own_listeners`/`prepare` refuse the proxy listener (configured and bound) and the MCP address, but not the Q10 managed-browser listener (`127.0.0.1:<random>`, also a HEXE proxy that records history). An endpoint at that port is a loopback endpoint and is dialled. Add the browser slot's live/planned listener address to the own list.
Fix: `OwnKind::Browser` (`model endpoint refused · <addr> is HEXE's own browser listener`); the running browser's listener is in `own_listeners`. Regression: `engine::apprentice::driver_glue::tests::the_managed_browsers_listener_is_an_own_listener`.

### QA-1748: the request head with the key is copied into a non-wiped buffer   [fixed]  severity: trivial
Item: AP6 step 6   Build: 861e2e23   Fix: c6622a28
`HttpTransport::post` builds the head in a `Zeroizing` buffer, then `HttpMessage::request(bytes.to_vec())` copies it into `Bytes` that is dropped unwiped. Recover the buffer after the send (`into_bytes` → `try_into_mut`) and zeroize it, or document the residue.
Fix: the wiped build buffer is copied once into an exactly-sized allocation that the message then owns without another copy; after the send (failed or not) it is recovered (`Bytes::try_into_mut`) and zeroed. The connection writes straight from it; what rustls copies internally for an `https` endpoint is outside HEXE's reach (residue documented here). Regression: `apprentice::driver::http::tests::the_keyed_request_lives_in_one_wiped_buffer`.

## Q1/U4 review (qa-engineer + ux-engineer, 2026-11-19) — filed by implementation-engineer

### QA-1720: a click in Mark rows marked the previously selected row   [fixed]  severity: minor
Item: Q1   Build: 93eb5ecf   Fix: c5f26592d
In Mark rows mode a click on a history row toggled the mark of the row selected before the click, not the clicked one (the click selected after the toggle ran). Fix: the click selects first, then marks the clicked row.

### QA-1721: marks were cleared when the Delete dialog opened   [fixed]  severity: minor
Item: Q1   Build: 93eb5ecf   Fix: 4fd08fed
Opening Delete over marked rows ended Mark rows before the dialog was answered, so Cancel lost the marked set. Fix: the marks stay until the dialog is answered; Cancel leaves the mode and the set as they were, a confirm uses them (the app re-checks the mode after a dialog answer).

### QA-1722: the brief view hid a repeated or malformed `Content-Length`   [fixed]  severity: minor (security-relevant display)
Item: U4   Build: 93eb5ecf   Fix: bcb0abf2
Brief folded framing headers, so two `Content-Length` values (or a non-numeric one) — exactly what a tester looks for in a smuggling case — were not visible. Fix: brief never folds anomalous framing (repeated, conflicting or malformed `Content-Length`/`Transfer-Encoding`).

### QA-1723: in brief, header and body ran together with no fold line   [fixed]  severity: trivial
Item: U4   Build: 93eb5ecf   Fix: bcb0abf2
With headers folded the first body line followed the last shown header directly. Fix: brief parts the body from the head with its fold line.

### QA-1724: F9 in brief gave invisible insertion points   [fixed]  severity: minor
Item: U4   Build: 93eb5ecf   Fix: bcb0abf2
Insertion mode over the brief view drew candidates on bytes the brief had folded away. Fix: no invisible points (insertion mode works on what is shown, or switches to raw).

### QA-1725: brief's edit guard was a list of edit actions   [fixed]  severity: minor (should)
Item: U4   Build: 93eb5ecf   Fix: 1d5413ae
A guard that names the edit actions misses any new or indirect edit (the external editor's result did). Fix: structural — Recast's request editor is read-only while the pane shows brief; the one refusal becomes the switch to raw (`Brief is read-only · switched to raw`). Test uses the external editor's result.

### QA-1726: a filter change in Mark rows kept marks on hidden rows   [fixed, decided]  severity: minor
Item: Q1   Build: 93eb5ecf   Fix: 4fd08fed
The spec was silent on marks the new filter hides. Decision (first option, documented): every mark is kept, and the Delete dialog's title says how many are hidden (`Delete 5 requests? · 2 are hidden by the filter`, or `· 2 may be hidden …` while the filtered set is not wholly loaded); the delete takes every marked row.

### QA-1727: brief scrolling counted every body line on each step   [fixed]  severity: trivial (nit)
Item: U4   Build: 93eb5ecf   Fix: 1d5413ae
Each scroll step recounted the lines of the whole body (a 10 MiB body, 200 steps). Fix: `brief::LineCache` keyed by subject, part, buffer, length and fold list, cleared when Recast's bytes change.

## Q10 review — managed browser (qa-engineer, 2026-11-19) — filed by implementation-engineer

QA-1760..1768 were fixed in `07dc898f` as reported there; QA-1769..1775 in the fix round (`4ea1be5c`).

### QA-1760: `HEXE_*` variables (the Apprentice API key) reached the browser's environment   [fixed]  severity: major
Item: Q10   Build: 861e2e23   Fix: 07dc898f
A compromised renderer inherits its environment. Fix: every `HEXE_*` variable is removed (now through the shared `childenv` helper, QA-1746).

### QA-1761: browser stderr grew without bound before the 1 KiB cut   [fixed]  severity: minor
Item: Q10   Build: 861e2e23   Fix: 07dc898f
A newline-free flood was buffered whole. Fix: bounded line buffer; the rest of a long line is skipped.

### QA-1762: `extra_flags` let launcher-prefix and proxy switches through   [fixed]  severity: major
Item: Q10   Build: 861e2e23   Fix: 07dc898f
Fix: also refused: `--renderer-cmd-prefix`, `--utility-cmd-prefix`, `--gpu-launcher`, `--browser-subprocess-path`, `--ssl-key-log-file`, forced QUIC, insecure-origin overrides and every `--proxy-*`; names compared lower-cased.

### QA-1763: a symlinked or foreign-owned profile or CA directory was followed   [fixed]  severity: major
Item: Q10   Build: 861e2e23   Fix: 07dc898f
A project from someone else could point `browser/profile` at the user's own browser profile or `browser/ca` at another project's CA. Fix: `browser/`, `profile`, its `Default/tmp/downloads` and `ca` must be real directories owned by this user; reset never deletes through a symlinked `browser/`.

### QA-1764: CA key files were read unbounded   [fixed]  severity: minor
Item: Q10   Build: 861e2e23   Fix: 07dc898f
`/dev/zero`, a FIFO or a huge planted key hung or exhausted memory. Fix: regular file, ≤ 64 KiB, non-blocking open.

### QA-1765: no test that an invalid upstream certificate is still shown behind the pin   [fixed]  severity: minor (test gap)
Item: Q10   Build: 861e2e23   Fix: 07dc898f
Fix: listener and real-browser tests: HEXE's 502 names the TLS failure inside the pinned session; the origin gets no request.

### QA-1766: WebRTC sent STUN over UDP around the proxy   [fixed]  severity: major
Item: Q10   Build: 861e2e23   Fix: 07dc898f
`--force-webrtc-ip-handling-policy` alone did not stop it on Chromium 156 and the pref was seeded in `Local State`, where it has no effect. Fix: `webrtc.ip_handling_policy` seeded in `Default/Preferences` (measured 10 STUN packets → 0; the positive control still sends).

### QA-1767: the idle test passed with any amount of self-traffic   [fixed]  severity: minor (test gap)
Item: Q10   Build: 861e2e23   Fix: 07dc898f
Fix: only the measured residue (`accounts.google.com`, `update.googleapis.com`) may appear, so a flag or pref that stops working fails it.

### QA-1768: omnibox typing was not automated   [fixed]  severity: minor (test gap)
Item: Q10   Build: 861e2e23   Fix: 07dc898f
Fix: test-only DevTools pipe on `chrome://omnibox`: the seeded profile sends nothing while typing; the stock profile sends a suggestion per keystroke (positive control).

### QA-1769: the throwaway-profile sweep was never called   [fixed]  severity: minor
Item: Q10   Build: 861e2e23   Fix: 4ea1be5c
`profile::sweep` existed but nothing ran it, so a crash left `hexe-browser-<pid>-*` profiles (cookies, history) in the temp base. Fix: swept off the UI thread at engine start, on project close (`BrowserSlot::shutdown`) and after a browser closes (its own throwaway profile is removed again if a straggler kept writing).

### QA-1770: an empty scope let the browser reach HEXE's own listeners, loopback, the LAN and link-local/metadata   [fixed; loopback/LAN part superseded 2026-11-20]  severity: major (must)
Item: Q10   Build: 861e2e23   Fix: 4ea1be5c
With no include rule the listener forwarded everything but self-traffic: the main proxy, the MCP port, LAN services and `169.254.169.254` were reachable from any page. Fix: HEXE's own listeners (main proxy configured and bound, MCP, the listener itself, refreshed every second; a wildcard bind matches every local address) and link-local/cloud-metadata (`169.254.0.0/16`, `fe80::/10`, `fd00:ec2::254`, `100.100.100.200`, `192.0.0.192`, `metadata.google.internal`) are refused whatever the scope says; while the scope has no include rule, loopback, `localhost`, RFC 1918, shared address space, unique-/site-local (NAT64 and IPv4-mapped by their IPv4) are refused (`private-address`, block page says to add the host to scope). With a scope, the out-of-scope rule decides. Judged on the name and on every resolved address before dialling, peer checked after (`ConnectPolicy::Guarded`; DNS rebinding answered with HEXE's 403 `X-Hexe-Error: refused`). Regressions: `policy::tests::an_empty_scope_refuses_local_link_local_and_own_ports`, `resolved_addresses_are_judged_again`, `listener_tests::an_empty_scope_refuses_loopback_own_ports_and_link_local` (sinks never dialled; in scope the origin is reached, the own port still not), `a_name_resolving_to_a_private_address_is_refused_at_connect_time` (local alias from `/etc/hosts`; skips without one), `connect_policy::a_guard_judges_every_resolved_address_before_dialling`.
**Superseded in part (user decision 2026-11-20):** "make it so that the built in browser doesnt get dropped on out of scope if there is no scope. No scope should only drop requests from tier 2 apprentice". The `private-address` refusal (loopback, `localhost`, RFC 1918, shared, unique-/site-local while the scope has no include rule) is **removed**: with no scope the browser is proxied and recorded like the operator's own proxy, which is what the user expects of a browser HEXE opened for them; the agent is the party an empty scope must cage, and its cage (`ScopeMode::AgentCage`) is unchanged. Kept as always refused: HEXE's own listeners, link-local/metadata (name and every resolved address), browser self-traffic (now refused even in scope), the example project's shop-only guard. Regressions now: `policy::tests::no_scope_allows_local_but_refuses_link_local_and_own_ports`, `resolved_addresses_are_judged_again`, `the_guard_refuses_rebound_names`, `an_excludes_only_scope_refuses_the_excluded_host_only`, `listener_tests::no_scope_proxies_loopback_but_refuses_own_ports_and_link_local`, `an_excludes_only_scope_refuses_only_the_excluded_origin`, `an_example_client_guard_stays_shop_only_with_no_scope`, `a_name_resolving_to_an_own_listener_is_refused_at_connect_time`, `browser_services_stay_refused_with_no_scope_or_any_scope`, `engine::apprentice::tests::no_scope_drops_the_agent_but_not_the_browser_listener`.

### QA-1771: self-traffic refusal relied on the seeded prefs alone for search suggestions   [fixed]  severity: minor
Item: Q10   Build: 861e2e23   Fix: 4ea1be5c
Fix: path-scoped entries (`host/path`) in `self_traffic.txt` for the suggestion/omnibox endpoints of the prepopulated engines (Google, Bing, DuckDuckGo, Yahoo, Ecosia, Brave, Yandex, Baidu, Naver, Seznam, Qwant, Startpage, 360), with how they were derived; the engines' own pages stay ordinary sites. The stock profile's typing traffic (`duckduckgo.com/ac/` on Chromium 156) is refused as self-traffic, not merely out of scope (`b_typing_in_the_omnibox_sends_nothing`, plus a pure test of every host the positive controls hit). Not done: attributing a request to the browser by headers (no initiating navigation) — Chromium's browser-process fetches were not measured.

### QA-1772: `chrome://flags` experiments survived the seed   [fixed]  severity: minor
Item: Q10   Build: 861e2e23   Fix: 4ea1be5c
Flags set at `chrome://flags` are applied as switches at the next start and could undo the guarded argv. Fix: `browser.enabled_labs_experiments` and `…_origin_lists` cleared in `Local State` before every launch, counted as a reset setting. Regression: `profile::tests::flags_page_experiments_are_cleared`.

### QA-1773: `upstream_tls_verify = false` hid every upstream certificate error behind the pin, silently   [fixed]  severity: minor (should)
Item: Q10   Build: 861e2e23   Fix: 4ea1be5c
Fix: the confirm dialog leads with `! upstream certificates are not verified — errors will not show` in `warn`; the running strip keeps a `warn` segment `upstream certificates not verified` at 80 columns. Regressions: `launch::tests::unverified_upstream_tls_is_a_warning`, `jobs::browser::tests::the_unverified_upstream_warning_leads`, snapshot `browser_strip_unverified_80x24`.

### QA-1774: `setpriv` was taken from `PATH`   [fixed]  severity: minor
Item: Q10   Build: 861e2e23   Fix: 4ea1be5c
A planted `setpriv` earlier on `PATH` ran with the browser's whole argv. Fix: `/usr/bin`, `/bin`, `/usr/sbin`, `/sbin` only, a root-owned executable not writable by group/others; else no `setpriv`. Regression: `launch::tests::setpriv_is_never_taken_from_path`.

### QA-1775: `the_listener_is_loopback_only_and_closes_on_shutdown` was racy under parallel tests   [fixed]  severity: trivial (test)
Item: Q10   Build: 861e2e23   Fix: 4ea1be5c
"connect fails after shutdown" breaks when another test binds the freed ephemeral port at once. Fix: the check asks whether HEXE's landing page still answers there (`is_hexe_listener`), also in `b_close_leaves_no_process_and_no_throwaway_profile`.

### QA-1776: the argv command block breaks a long token after `/` but not after `=`   [fixed 34bd674d]  severity: trivial (nit)
Item: Q10   Build: 4ea1be5c
UX asked for breaks at spaces and `=`. The shared `ui/overlay.rs::command_rows` splits an over-long token after `/` only (`--user-data-dir=/home/` · `u/.local/…`); a row may also start with the space token. One-character change in the shared dialog renderer (shell owner).
Fixed in 34bd674d (U5 review): command rows break after `=` too (a path after `=` keeps its leading `/`), continuation rows hang 2 cells. Marked fixed at the U6 merge.

### QA-1777: no `listener:browser` Logger term and no proxy-status chip for the browser's listener   [open]  severity: minor (should, UX follow-up)
Item: Q10   Build: 4ea1be5c
Rows carry `listener_port`; neither a filter term nor a status chip exposes it yet (docs/ux/browser.md "Not yet").

### QA-1778: `browser::process::tests::the_whole_group_is_terminated_and_reaped` fails intermittently   [open]  severity: minor (test flake)
Item: Q10   Build: dc74bb45
Seen once in a full `cargo test --workspace` run and once in five isolated runs (then 0 in 8): `no orphan left in the group` (process.rs:302) after `terminate`. The failing run took 0.34 s, the passing ones 0.32 s, so the 1 s wait loop seems to have broken early (the child read as gone or a zombie) and the child then read as alive again; cause not found. Not touched by the AP3 integration.

### QA-1880: Rerun form hides the edited Target value once it differs from the run   [fixed 6a5c553c]  severity: major
Item: Q5   Build: d4a69170   Env: tmux, 160x45, Linux
Steps: 1. Jobs › scans, select a task, `Shift+R`. 2. Tab to Target, type or delete a character so the value changes.
Expected: the new value stays visible next to its scope state and `was <old>` (Max requests shows `3  ▎ was 40`).
Actual: the row reads `Target   out of scope  ▎ was http://127.0.0.1:91…`: the edited text is dropped, so you cannot see what you typed. An unchanged value shows normally. The refusal itself works (`Rerun refused`, nothing sent).
Fixed in 6a5c553c: the Target row shares its cells in priority order — the edited text (scrolling around the caret if long), then its live scope state, then the `▎` mark, then `was <old>` only in the cells left (at the 62-cell form that is usually just the mark). Run builds from the same text the row shows. Tests: `an_edited_target_stays_visible_with_its_scope_and_mark` (+ snapshot `q5_form_target_edited_80x24`), `an_edited_target_runs_as_shown_and_out_of_scope_sends_nothing` (real engine: click + type an out-of-scope target → refused, 0 connections; type another in-scope port → only that origin is hit).

### QA-1881: Resize panes status percentage lags one key behind the gutter   [fixed 6a5c553c]  severity: minor
Item: Q1   Build: d4a69170   Env: tmux, 80x24 and 100x30
Steps: 1. Open an exchange, `F8`, `r`. 2. Press Left/Right one key at a time and read the status `Resize panes · NN/MM %` against the gutter column.
Expected: the figure matches the gutter after each key.
Actual: the gutter moves at once but the figure shows the previous step (e.g. gutter at 35 % reads 37/63, then 35/65 only after the next key); the first Left from 50 even read 52/48.
Fixed in 6a5c553c: the status line reads the gutter and pane area from the frame being drawn (the tool renders before it), not the previous frame's copies on the state. Test: `resize_panes_percentage_follows_the_gutter_in_the_same_frame` (80×24, 100×30; two resize snapshots updated).

### QA-1882: Mark rows: clicking the status text opens the Mode menu, not `Act on N marked`; Space-menu `Act on` omits Delete   [fixed 6a5c553c]  severity: minor
Item: Q1   Build: d4a69170   Env: tmux, 120x40
Steps: 1. `F8`, `m`, mark 3 rows. 2. Click `Mark rows · 3 marked` in the status line. 3. Instead press `M-;`.
Expected (shell.md L22): the click opens `Act on 3 marked`; the Space menu's Act-on group offers the marked-set actions.
Actual: the click opens the Mode menu. `M-;` opens the Space menu whose Act-on group lists recast/ritual/scan/compare/transmute/copy/make a finding for the marked set but no Delete or Highlight (those are only in the `Enter` menu).
Fixed in 6a5c553c: with rows marked, the `Mark rows · N marked` label runs `mark.act` (`Act on N marked`); with none it still opens the mode menu. In Mark rows the Space menu's Act group leads with the marked set's own menu entries (`highlight…` opens that menu, `copy N URLs`, `delete N requests…` behind the same one confirm); the one-row verbs stay listed, disabled. Test: `the_mark_rows_status_text_and_the_space_menu_act_on_the_marked_set` (click + Space-menu click → `Delete 3 requests?`).

### QA-1883: `/` while marking rows ends the mode and drops all marks   [fixed 6a5c553c]  severity: minor
Item: Q1   Build: d4a69170   Env: tmux, 120x40
Steps: 1. `F8`, `m`, `a` (25 marked). 2. `/`, type `users`, Enter. 3. `F8`, `m`.
Expected (QA-1726): a filter change keeps every mark.
Actual: `/` leaves the mode; 0 marked afterwards. Only the filter chips (click) keep marks, and then the Delete dialog correctly says `2 are hidden by the filter`.
Fixed in 6a5c553c: while the list's own text field is open (`TextInput` in its chain) Mark rows is paused, not left: the field gets its keys (`c`/`a` type), the mode gives every action to it, and `after_mode_action` keeps the mode and marks; Enter/Esc close the field and the mode's keys come back. Leaving is `Esc` (on the list) or the mode's own row. Test: `filtering_while_marking_keeps_the_mode_and_the_marks`.

### QA-1884: "Your terminal" copy says `HEXE detected Other` and cuts words at 40 columns   [fixed 6a5c553c]  severity: minor
Item: Q9   Build: d4a69170   Env: tmux, 60x16 / 40x12
Steps: 1. Start with no detection (plain tmux), choose iTerm2, reopen the step from the palette. 2. Resize to 40x12.
Expected: no claim of a detection that failed; no cut words.
Actual: `Set to iTerm2 (your choice). HEXE detected Other.` At 60x16 the layout is clean; at 40x12 the first line is cut (`...HEXE`) and the footer drops.
Fixed in 6a5c553c: with nothing detected a hand-picked terminal reads `Set to iTerm2 (your choice). HEXE could not tell which terminal this is. Pick yours, or choose Other if it isn't listed.`; Help's note says `(your choice; HEXE could not tell)`. Below 60×16 the step waits behind the too-small screen (like menus/palette), state kept. The no-cut sweep now also covers every odd width 61..79. Test: `a_choice_without_a_detection_never_says_detected_other` (60..80, 100, 200 × 16/24; 40×12, 59×16, 60×15 too small).

### QA-1885: `Content-Length : 5` request is answered by the proxy and never recorded   [fixed 6a5c553c]  severity: minor
Item: U4   Build: d4a69170   Env: tmux
Steps: 1. `printf 'POST http://127.0.0.1:9100/wscl HTTP/1.1\r\nHost: …\r\nContent-Length : 5\r\nConnection: close\r\n\r\nhello'` to the proxy.
Expected: visible in Traffic so the brief view's "never fold" rule can be seen on it.
Actual: a 206-byte proxy reply, no history row. The whitespace-before-colon case could not be checked in the brief view.
Cause: by design the proxy refuses a smuggling-shaped head (B2 framing policy) with `400 Bad Request` + `X-Hexe-Error: bad-request` and never forwards it; the error event carried the request but no target, and the recorder only writes a `Failed` row when both are present. Fixed in 6a5c553c: the refusal (and the `request_framing` / chunked-body refusals, which also lacked the target) now carries the target — the tunnel's inside `CONNECT`, else the absolute-form request line's — and the request as received: the raw head plus the bytes the client had already sent after it (capped 64 KiB; no body is read for it since its framing is untrusted). The row has no response and the note `bad-request: not forwarded · malformed message head: whitespace between header name and colon`. Still not recorded: a head whose request line cannot be read, and an origin-form head addressed to the proxy itself. Tests: core `a_refused_smuggling_shaped_request_is_recorded_as_received` (byte-exact, origin untouched) + every case of `framing_tricks_in_request_heads_are_rejected` yields a history row.

## U5/U6, AP3/AP6, Q3 and Q6 reviews (qa-engineer + ux-engineer, 2026-11-19) — filed by implementation-engineer

State as of the Q6 fix round. "Being fixed" items are in the hands of the owning lane's fix round at the time of filing.

### QA-1800: the rail hid a bench item under a group heading   [fixed]  severity: minor
Item: U6   Fix: 629cc45d
A bench item whose row fell right under a group heading was drawn under it and could not be seen or clicked. Fix in `629cc45d`.

### QA-1801: the exchange column kept the previous record when the filter emptied the list or a load failed   [fixed]  severity: minor
Item: U5   Fix: 40e8b87e
With the list filtered to nothing, or the selected row's load failing, the exchange column still showed the last record, as if it belonged to the (now absent) selection. Fix in `40e8b87e`: the exchange column never shows another row's exchange.

### QA-1802: `+N more` opens the navigation menu, not the Space menu's bench group   [open]  severity: minor
Item: U6
The rail's `+N more` row opens the navigation menu; the spec sends it to the Space menu's bench group, where the hidden items are listed.

### QA-1803: go-to-id loads the full record   [open]  severity: minor
Item: U5
Going to a row by id fetches the whole record (bodies included) just to select it; the summary is enough until the row is opened.

### QA-1804: a late go-to-id reply moves the selection back   [open]  severity: minor
Item: U5
A go-to-id answer that arrives after the user already moved on re-selects the requested row. The reply should be dropped when the selection changed meanwhile.

### QA-1820: the lens acted on a neighbour when the selected handoff vanished   [fixed]  severity: major
Item: AP3   Fix: abe52527
When the selected Apprentice handoff disappeared, the lens keys acted on the card that took its row. Fix in `abe52527`: after a retarget the lens keys say so first.

### QA-1821: a long path pushed the attached selection off the about line   [fixed]  severity: minor
Item: AP6   Fix: abe52527
A long request path left no room for the attached selection on the about line. Fix in `abe52527`: the about line never hides an attachment.

### QA-1822: the lens header names only the remote model when an MCP client is also connected   [open, being fixed]  severity: minor
Item: AP3
With both a remote model and an MCP client attached, the header names only the model.

### QA-1823: the window acts on a card that took another's place   [open, being fixed]  severity: major
Item: AP3
The Apprentice window's keys resolve the card by position; when one card leaves, the next card slides under the selection and the key acts on it.

### QA-1824: a test asserts only under `if pending`   [open, being fixed]  severity: minor (test)
Item: AP3
A test's assertions sit inside `if pending { … }`, so it passes without checking anything when nothing is pending.

### QA-1840: a captured value could put CR/LF into the request head   [fixed]  severity: major (security)
Item: Q3   Fix: e2877087
A `{{name}}` capture holding a line break, rendered into a header or the request line, split the head. Fix in `e2877087`: no line break from a captured value in the head.

### QA-1841: one cookie jar across hosts   [fixed]  severity: major (security)
Item: Q3   Fix: bd256cd3
A group's members shared one cookie jar whatever host they targeted, so a cookie set by one host could be sent to another. Fix in `bd256cd3`: a cookie jar per host.

### QA-1842: a literal `{{name}}` was sent when the capture is made later   [fixed]  severity: minor
Item: Q3   Fix: bd256cd3
A member reading a capture that only a later member makes sent the placeholder text as is. Fix in `bd256cd3`: such a group is refused before anything is sent.

### QA-1843: a double click casts, then cancels   [open, being fixed]  severity: minor
Item: Q3
A double click on `[ Cast ]` starts a cast and the second click cancels it.

### QA-1844: stale `target.*` values after a per-step target   [fixed]  severity: minor
Item: Q3   Fix: e2877087
A step with its own target kept the previous step's `target.*` values. Fix in `e2877087`: `target.*` is rebound per step.

### QA-1845: scope is checked before captures are rendered into the path   [open, being fixed]  severity: major (security)
Item: Q3
The scope check reads the path before `{{…}}` captures are filled in, so a capture can move the request out of scope after it was checked.

### QA-1846: the `Cast anyway` allowance is keyed by the target only   [open, being fixed]  severity: minor (security)
Item: Q3
One `Cast anyway` for a target lets any later request to it through, whatever it is.

### QA-1847: change marks are computed on the UI thread   [open, being fixed]  severity: minor (performance)
Item: Q3
Recast's change marks are diffed on the UI thread on each edit; a large body stalls input.

### QA-1848: the Edit/Transmute dialog does not remember its tab   [open, being fixed]  severity: trivial
Item: Q3
Reopening the dialog always starts on its first tab.

### QA-1849: `[ Follow redirect ]` follows a hop to loopback/metadata with an empty scope   [open, being fixed with a confirm]  severity: major (security)
Item: Q3
With no scope set, following a redirect to `127.0.0.1`, `169.254.169.254` or similar is not stopped. The fix asks before following such a hop.

### QA-1860: the wheel over the classic tab bar bypassed the tutorial's gate   [fixed d3e1c1b2]  severity: minor
Item: Q6   Fix: d3e1c1b2
`route_mouse` ran `TabNext`/`TabPrev` through `apply_action`, so the wheel switched tools under a tutorial step. Fix: it goes through `apply`, the gated choke point. Test: `the_wheel_over_the_tab_bar_is_gated_like_its_action`.

### QA-1861: the lens list cloned every row's URL into a named region on every frame   [fixed d3e1c1b2]  severity: minor (performance)
Item: Q6   Fix: d3e1c1b2
`tools/proxy/lens_list.rs` noted `Region::Row(url.clone())` per visible row per frame, tutorial or not. Fix: `Region` is `Copy`; a row is noted by its history id, and the tutorial looks up `(id, path)` from the tool only while the step on screen lights a row by path. Budget test: `a_named_region_never_allocates` (`Region: Copy`, ≤16 bytes); the headless tutorial test still lights `row:/search?q=hexe` and `row:/api/v1/cart`.

### QA-1862: tutorial containment wrapped the app's handling of scripted actions   [fixed d3e1c1b2]  severity: major
Item: Q6   Fix: d3e1c1b2
`[ Show me ]`, `[ Take me back ]`, a chapter's start state and the last card's buttons applied their actions inside `tutorial_contained`, so an app bug in one was swallowed with the state half-changed. Fix (first option): tutorial code only queues them; they run after the contained part returns, through the ordinary dispatcher and outside any containment (an app panic there is fatal like a key press's), then the tutorial's follow-up runs contained again. A panic in tutorial code now also logs at `error` and drops whatever it had queued. Test: `scripted_actions_run_outside_the_tutorials_containment`.

### QA-1863: steps 4.7 / 6.7 data and the step 4.4 `[ Show me ]` edit   [open → Q7]  severity: minor
Item: Q6 → Q7
Chapter 4 step 7 (change marks: no `change marks` region, and `[ Show me ]` of step 4 casts without making the -3 edit) and chapter 6 step 7 (`button:scanner.rerun` cannot resolve where the step stands) need new data; both stay on the tutorial test's PENDING list. Owned by the Q7 lane (chapters 2, 4, 6).

### QA-1864: chapter 2's wide-screen variant   [open → Q7]  severity: minor
Item: Q6 → Q7
From 100 cells the peek key focuses the exchange column, so steps 2.5 and 2.6 need a wide variant (PENDING `(from 100 cells)`). Owned by the Q7 lane.

### QA-1865: an anchor as tall as the screen got the callout over its lower edge   [fixed d3e1c1b2]  severity: minor
Item: Q6   Fix: d3e1c1b2
With no room above or below the anchor the callout was put over its bottom edge, possibly over the second lit thing. Fix: `place_callout` puts it inside the anchor, in the corner hiding the fewest drawn cells (bottom-right on a tie), never over the step's second anchor when a corner avoids it (`tour.md` §5.2). Test: `the_callout_sits_above_or_below_and_inside_a_screen_tall_anchor`.

### QA-1866: `{n}` unknown read "the the requests"   [fixed d3e1c1b2]  severity: trivial
Item: Q6   Fix: d3e1c1b2
An unknown count expanded to `the`. Fix: it is left out with its space (`These are the requests HEXE saw.`). Test: `an_unknown_count_is_left_out_with_its_space`.

### QA-1867: the last progress write could be lost on quit   [fixed d3e1c1b2]  severity: minor
Item: Q6   Fix: d3e1c1b2
The writer thread was detached, so a write queued just before quit could die with the process. Fix: on quit a running tutorial's chapter is saved, the writer's channel is closed and its thread joined off the UI loop (`spawn_blocking`) alongside the engine shutdown, bounded at 1 s. Test: `finishing_the_writer_writes_the_last_text_before_the_join_returns`.

### QA-1920: group mode `at once` still passes a captured value (and the cookie jar) between members, and the Group dialog does not flag it   [fixed fd72de47]  severity: major
Item: Q3   Build: 608d8954   Env: tmux 160x45, Linux, loopback servers :18081/:18082, scope = 127.0.0.1
Steps: 1. Recast tabs: A `GET /other/1` (:18082), B `POST /login` (:18081, response `{"token":"TOK123"}`), C `GET /item/{{tok}}` (:18081). 2. Group them (order A, B, C), add capture `tok` regex `"token":"([^"]+)"` on B. 3. Chip menu, `at once, single packet`. 4. `[ Cast group ]`; also after a fresh restart.
Expected: `recast.md` B.5/B.6: at once passes no value between items; C is refused or marked `✗ /item uses {{tok}}: not available at once` (danger) in the Group dialog, nothing sent.
Actual: the dialog shows no ✗; the cast sends all three, the server log shows `POST /login` then `GET /item/TOK123 cookie=sid=abc` (value and Cookie carried over, B before C as in the sequence mode), so the mode behaves like a sequence. Not verified whether the three really leave concurrently.
Fix: fd72de47, 54a940e2 · After a cast each member shows its newest attempt, whose request is the rendered bytes; the next cast snapshotted those, so `{{tok}}` was gone and the refusal never fired (a sequence also re-sent the old token). A group attempt now keeps its template and a cast reads it (`RecastTab::cast_template`); one shared check `recast::capture_problem` serves `send_group`, the chip and the dialog (working copy: `✗` on the row, the reason in `danger`). At once uses no cookie jar at all, none from earlier casts either (design note §5). The `Cookie: sid=abc` seen was in C's request bytes (curl). Tests: `at_once_refuses_a_reader_even_after_a_sequence_left_the_value`, `at_once_carries_no_cookie_between_members_or_from_an_earlier_cast`, `the_dialog_marks_a_reader_at_once_and_keeps_the_note_whole`.

### QA-1921: tutorial chapter 3, step 2 (peek) can strand the user, and completes on any row   [fixed fbe08346]  severity: minor
Item: Q6   Build: 608d8954   Env: tmux 160x45 then 80x24, example project
Steps: 1. Tutorial, Traffic step 1: `/`, type `export`, `Enter`. 2. Step 2 reads `palette › Peek / close peek peeks at it…`; press `Down`, `v`.
Expected: the callout says how to get back to the list; keys do what it says.
Actual: the filter keeps the keyboard, `Down`/`v` do nothing, the status bar says only `Esc leave`; the callout resolves to the palette wording and never names `Esc`. `Esc` clears the filter (the step then reads `v peeks…`). After that any row peeked completes the step: peeking `/static/app.js` (#2) moves on to step 3, "500, and the server printed its stack trace. That is your first lead" over a 200 response.
Fix: fbe08346 · `filter shows` held while the prompt still had the keyboard; it now holds only for an applied filter, so step 1 ends on `Enter` and step 2 names `v`. Step 2 lights the export row and completes on `traffic.peek` then `selection is path /api/v1/export`. Test (headless): `the_peek_step_waits_for_the_filter_and_the_failed_row`.

### QA-1922: 80x24 acceptance numbers differ from `shell.md` by one row   [fixed 1d5d10e7]  severity: trivial
Item: U5   Build: 608d8954   Env: 80x24
Closed: chrome is 3 rows (context, header, status) and 21 request rows show; `shell.md` says 20. Peek open: chrome 5, 10 rows (as specified). Fix the doc or the layout.
Fix: 1d5d10e7 · The layout is right (24 − 3 = 21); the "20" was the acceptance's 20 history rows. `shell.md` corrected; test `the_closed_list_holds_21_rows_at_80x24`.

### QA-1923: Group dialog mode help line is cut at the frame   [fixed fd72de47]  severity: trivial
Item: Q3   Build: 608d8954   Env: 160x45
With `at once` the dialog's line under Mode reads `last byte held, then sent together · HTTP/1.1, one` and ends at the border (words dropped, no ellipsis).
Fix: fd72de47 · The note gives way in whole parts (two rows when one is too narrow, a part that fits nowhere left out). Test: `the_mode_note_gives_way_in_whole_parts`.

### QA-1924: `not sent · …` is drawn over the first line of the previous response   [fixed fd72de47]  severity: minor
Item: Q3   Build: 608d8954   Env: 160x45
After a group cast stops at a missing capture, the member's response pane shows `not sent · {{tok}} not found in POST /xlogin's response` on row 1 and the old response (`1 HTTP/1.0 200 OK` …) right below it with its own line numbers, so the stale response looks current.
Fix: fd72de47 · The `Not sent` state stands alone in the response pane (no older response, no status on the rule, both shells); picking an attempt in the strip shows it. Test: `not_sent_stands_alone_over_an_older_response`.

### QA-1930: chapter 7's preview layer let other config writes through   [fixed 63f9c047]  severity: major
Item: Q8   Env: 120x40
While the Settings chapter previewed, a gutter drag's `[layout]` save, Render's "Save as default", a wordlist save and "Your terminal"'s answer (reached from Settings › Display's button past the step's gate) still went to the J5 queue and wrote `config.toml`.
Fix: 63f9c047 · `AppState::previewing()` guards every config write while the layer holds. Test: `chapter_7_starts_no_config_write_of_any_kind`.

### QA-1931: a Settings field opened during the preview could commit after it ended   [fixed 63f9c047]  severity: major
Item: Q8   Env: 80x24
A value input, API-key field or key capture open when the preview started or ended stayed open, so an edit begun as a preview was committed as a real write afterwards (the API key row reached the keychain).
Fix: 63f9c047 · the field closes when the preview starts or ends; the API-key row leaves the keychain alone during the preview. Test: `a_settings_field_opened_in_the_preview_closes_when_it_ends`.

### QA-1932: `tutorial.toml` was read through a symlink   [fixed 63f9c047]  severity: minor
Item: Q8
Fix: 63f9c047 · read with `symlink_metadata`; a link is refused as a bad file and never followed. Test: `a_linked_progress_file_is_not_followed`.

### QA-1933: a tour that came up while typing took `Enter` from the editor   [fixed 63f9c047]  severity: minor
Item: Q8   Env: 120x40
Ritual's tour comes up on the first typed byte; the user's next `Enter` went to the tour instead of the request editor.
Fix: 63f9c047 · a tour raised by typing keeps its hands off typing keys over a text-entry pane (buttons and `Esc` still work). Test: `a_tour_over_a_text_editor_never_takes_a_typing_key`.

### QA-1934: `Don't show again` was undiscoverable by keyboard; no `[tip]` context; it could hide a tip that was gone   [fixed, Q8 fix round]  severity: major
Item: Q8   Env: 80x24
At 80 columns the strip's key line fell back to `any key carries on`, naming no keyboard route; the `[tip]` keymap context the spec asks for did not exist; `tip.dismiss_forever` from the palette acted on "the last tip shown", so it could dismiss a tip that had already closed.
Fix: `Context::Tip` (`[tip]` in `keymap.default.toml`, `tip.ok`/`tip.dismiss_forever` with no default chord) is innermost only while a tip or tour is on screen; the key line names `{tip.dismiss_forever}` when bound, else the palette key + `Don't show again`, dropping `any key carries on` first; opening the palette keeps the tip and the action acts on the tip on screen only (`No tip on screen` otherwise). Tests: `the_tip_context_holds_only_while_a_tip_is_up`, `dont_show_again_never_hides_a_tip_that_is_gone`, `a_tip_shows_at_most_three_times_and_never_after_dont_show_again`.

### QA-1935: Full, then the restart cancelled, lost the certificate/proxy walkthrough   [fixed, Q8 fix round]  severity: major
Item: Q8   Env: 80x24
Choosing Full took the walkthrough out from under the question; cancelling `Start the tutorial?` (or a platform with no re-exec, or no loopback) dropped it, so the certificate and proxy steps were never offered.
Fix: the walkthrough is kept for the restart question: Cancel, no re-exec and no loopback resume it as for `tips` (the mode stays `full`); Restart and `Without sending` leave it to the last card. Test: `full_with_the_restart_cancelled_keeps_the_walkthrough`.

### QA-1936: (number reserved by the QA review; its content was not handed to the fix round)   [open: QA to fill in]  severity: —
Item: Q8

### QA-1937: the headless test passed a tour step when one of several anchors resolved   [fixed, Q8 fix round]  severity: minor
Item: Q8   Env: 80x24, 160x45
`tours_and_hints_resolve_at` used `any`: a broken anchor beside a good one passed. Two such dead fallbacks existed (Held step 2 `button:proxy.forward`, no such hit target; Bench step 1 `region:scan activity`, only with a running scan).
Fix: `every_tour_and_practice_anchor_resolves` judges every anchor of every tour step and practice hint and fails one that resolves at neither 80x24 nor 160x45; the two dead anchors were removed from `tours.toml`.

### QA-1938: tutorial data owed by other specs' checklists   [open]  severity: minor
Item: Q8 (follow-up)
Not built in Q8: the Apprentice **window** tour and its "stopped the answer" tip (`apprentice.md` §16, needs AP6's prompt line); the Apprentice lens "leaving denied the request" tip (§16.1, needs a denied-send moment); the managed browser's Tools tour, refusal tip and "add a refused host to scope" practice task (`browser.md`, needs a browser-running moment and a scope check). The checklists now say so. Built: the Apprentice lens tour, the Cast Settings tip (`selection`) and practice task (`decode`), the scan-rerun practice task (`recipe`) and the Jobs tour's `Jobs › scans` line.

### QA-1939: the question card's `(selected)` marker was cut at 80 columns without colour   [fixed, Q8 fix round]  severity: trivial
Item: Q8   Env: 80x24, `none`
Fix: the selected row reads `>` with a full-width reverse bar; the trailing word is gone. Snapshot: `q8_question_80x24_none`.

### QA-1940: a tour's `Don't show again` turned every tour off   [fixed, Q8 fix round]  severity: minor
Item: Q8
The brief gives each tour `[ Skip ]` and `Don't show again`; the button ended all ten tours.
Fix: it ends that tour only; `[ Skip ]`/`Esc` closes it for the session (back at a later start); every tour at once is `[tutorial] mode = "off"` in Settings › Tutorial. Tests: `a_tours_dont_show_again_ends_that_tour_only`, `a_tour_waits_for_content_shows_once_and_follows_the_mode`.

### QA-1970: Chromium 156 still tries accounts.google.com and update.googleapis.com despite every flag and the seed   [fixed in part: no vendor host named; the attempts remain]  severity: major
Item: Q10 (zero telemetry)   Build: 51f3f98f   Env: release build, lens shell, tmux 160x50, Debian 13, Chromium 156.0.8078.79 on a real X11 display (forwarded)
Steps: 1. Project with an include rule for 127.0.0.1:18081. 2. `browser.launch`, confirm. 3. Leave it idle and watch Traffic / the log (`managed browser request refused`).
Expected: no connection attempt to any vendor host (the user's main requirement).
Actual: per launch within ~1 s: `POST accounts.google.com/ListAccounts?gpsia=1&source=ChromiumBrowser` (origin `https://www.google.com`) and `POST update.googleapis.com/service/update2/json` x2 (component updater); then ListAccounts again at about +1 s, +3 s, +11 s, +38 s, +2 min and update2 again at +60 s (steady cadence). All refused by the listener as `self-traffic` (403, never dialled, no direct socket seen), so nothing left the machine here; the guarantee rests on layer 3 alone (flags and seed do not silence these in 156, as the design note already measured). Evidence: HEXE log and Traffic rows; `ss -tunap` polled every 0.15 s over the process tree showed only the listener and the X display socket; no UDP socket in the tree.
Suggested: try more `--disable-features` entries for the sign-in and updater paths, or accept and document.
Fix (Q10 no-scope round, measured headless on Chromium 156.0.8078.79): no flag or feature stops the calls (tried, no effect: `OptimizationGuideManifestBroker`, `OptimizationGuideModelExecution`, `OptimizationTargetPrediction`, `PredictionModelComponentDelivery`, `OnDeviceModelBackgroundDownload`, `OnDeviceModelPerformanceParams`, `AIPromptAPI`, `EnableBoundSessionCredentials`, `DeviceBoundSessions`; the already-set `--disable-background-networking`, `--disable-component-update`, `--disable-sync`, `--no-pings`, `--disable-domain-reliability`, `--disable-client-side-phishing-detection`, `signin.allowed=false`). The update POST is an **on-demand** install of the optimization-guide models manifest (appid `ceofaddefefcbblgcgnibnonglccbfja`, found by its key hash next to `OptimizationGuideModelsManifest` in the binary), which `--disable-component-update` does not cover. Added `--gaia-url=https://accounts.hexe.invalid/` and `--component-updater=url-source=https://update.hexe.invalid/service/update2` (both verified by behaviour: the host in the requests changes) and `hexe.invalid` on the self-traffic list. 90 s idle: 5 × `accounts.hexe.invalid/ListAccounts`, 2 × `update.hexe.invalid`, **0 requests naming a vendor host**, all refused, none dialled, sockets to the listener only. What remains: the attempts themselves (Chromium has no switch for them); they never leave HEXE. Visible-window re-run not done: the forwarded display (`localhost:10.0`) was gone (`Missing X server`). The idle test now allows no residue (`b_startup_and_idle_nothing_leaves`); the probe `b_probe_background_requests` (`--ignored`) prints what the browser asks for.

### QA-1971: a managed browser that exits at start says only "exited with 1", no reason   [fixed]  severity: minor
Item: Q10   Build: 51f3f98f   Env: as QA-1970
Steps: 1. Start hexe with `DISPLAY` set but no usable X authority (throwaway HOME, no XAUTHORITY). 2. `browser.launch`, confirm. 3. Look at the status line and Tools.
Expected: the reason (design note section 3: stderr as scrollback).
Actual: dialog closes, status line `HEXE's browser exited with 1`, Jobs `0 jobs`, no strip, no hint. The cause (`Missing X server or $DISPLAY`) is only in `hexe.log` (`managed browser ended last_err=...`).
Fix (Q10 no-scope round): `BrowserNotice::Closed` carries `exited with 1 · <the browser's last non-empty stderr line>` (Chromium's `[pid:tid:…:ERROR:file.cc(n)] ` prefix dropped, cut at 160 chars); the toast escapes it and is a `warn`. Tests: `engine::browser::tests::a_failed_browser_says_why`, `tools::jobs::browser::tests::a_failed_browser_toast_names_the_reason_escaped`.

### QA-1972: odd `[browser] binary` values give "No Chromium found ... looked for <path> on PATH"   [fixed]  severity: minor
Item: Q10   Build: 51f3f98f   Env: as QA-1970
Steps: 1. `[browser] binary = "/nonexistent/chromium"` (also `/etc/passwd`). 2. `browser.launch`.
Expected: say the configured path is missing or not executable.
Actual: strip `No Chromium found · install your distribution's chromium package · ... looked for /etc/passwd on PATH, or set [browser] binary`; `/etc/passwd` exists and an absolute path is not looked up on PATH. (`/bin/true` is handled well: `did not report a version · is it a Chromium?`.)
Fix: a configured path gets `Unavailable::BadBinary`: `[browser] binary <path> does not exist` / `is not an executable file` / `is not an absolute path` `· set it to a Chromium binary, or leave it empty to look for chromium on PATH`. A bare name not found on PATH keeps the old message. Test: `locate::tests` (the `find` order test).

### QA-1973: the managed listener answers a request for its own address with the landing page   [fixed]  severity: minor
Item: Q10   Build: 51f3f98f   Env: as QA-1970
Steps: 1. Browser running on listener port P. 2. `curl -x http://127.0.0.1:P http://127.0.0.1:P/`.
Expected: design note section 12 lists this listener among HEXE's own ports refused whatever the scope says (the main port 8080 is: 403 `one of HEXE's own listeners`).
Actual: 200 with the `HEXE's browser` landing page (fixed content, harmless, but not the stated rule).
Fix: a new `ProxyHooks::own_address_page` (default `None`: the main proxy is unchanged) is asked when an absolute-form request names the listener's own address rather than `hexe`; the managed listener answers it with the `own-port` block page (403, counted). `http://hexe/` still serves the landing page; a CONNECT to its own address was already refused. Test: `listener_tests::no_scope_proxies_loopback_but_refuses_own_ports_and_link_local`.


### QA-1950: turning memory on after a remote consent uploaded MEMORY.md without asking again   [fixed 8b636b39]  severity: major
Item: AP6
Fix: memory turned on with a remote endpoint resets the session's consent; the dialog names MEMORY.md before its first upload.

### QA-1951: kept memory versions were capped by bytes only   [fixed 8b636b39]  severity: minor
Item: AP6
Empty versions under new names grew without bound. Fix: also capped by count (`MAX_VERSION_FILES`); emptied version folders are removed.

### QA-1952: log.jsonl and thread files with another hard link were appended through   [fixed 8b636b39]  severity: major
Item: AP6
Fix: a file with `nlink > 1` is never appended to (memory log and thread files).

### QA-1953: concurrent memory writes could interleave the read-check-replace   [fixed 8b636b39]  severity: major
Item: AP6
Fix: one write lock per `MemoryDir`, shared by clones; racing writers on one base: one wins, the rest get `changed`.

### QA-1954: a forged exchange id near u64::MAX made every new exchange share one id   [fixed 8b636b39]  severity: minor
Item: AP6
Fix: records over `MAX_EXCHANGE_ID` are skipped; the session counter is clamped.

### QA-1955: a parked send did not say which thread asked for it   [fixed 8b636b39, AP6 fix round]  severity: minor
Item: AP6
Fix: Send/Check cards carry `asked by  main` / `asked by  task #N · title` (window, lens detail); the inbox `What` starts with the thread.

### QA-1956: a review-mode Memory proposal showed only sizes and +N −M   [fixed, AP6 fix round]  severity: major
Item: AP6   Env: 80x24, 160x45
Accept wrote text the user never saw. Fix: the card shows the changed lines (escaped, at most six, `… N more lines`) and `[ View whole ]` opens the whole proposal read-only in the lens memory view; Accept names the shown proposal's digest and the engine writes exactly those bytes, refusing any other digest, an id alone, or a proposal no longer open. Tests: `review_mode_proposes_and_only_accept_writes`, `proposals_expire_when_memory_turns_off_or_the_file_changes`, `task_and_memory_cards_show_what_accept_writes`, `a_proposal_is_shown_whole_and_read_only`.

### QA-1957: pending proposals survived memory turned off   [fixed, AP6 fix round]  severity: minor
Item: AP6
Fix: turning memory `off` expires every open proposal (nothing written); Accept refuses with memory off.

### QA-1958: thread folders were checked by path, then files opened by path   [fixed, AP6 fix round]  severity: major
Item: AP6
A folder swapped for a symlink between the check and the open was followed. Fix: `ThreadDir` opens `apprentice/threads/` as directory descriptors through the memory folder's `openat` + `O_NOFOLLOW` chain and every file relative to it (load, append, compact, delete, archive, set-aside). Test: `a_swapped_folder_is_never_followed`.

### QA-1959: engine start listed and hashed the memory files with memory off   [fixed, AP6 fix round]  severity: minor
Item: AP6
Fix: the slot lists nothing at start; turning memory on lists the files off the UI thread. Tests: `the_slot_lists_nothing_at_engine_start`, `memory_off_lists_nothing_until_turned_on`.

## Second real-app pass (AP6, Q8, Q6, Q7, Q2, Q3, Q4) at `650dc3de`, release binary, tmux 80x24 to 160x45, real local model `dsv4-abl`

Acceptance example at Tier 1 passed: `cook a recipe for url encoding the payload twice and then base32 encoding it` gave a HEXE-built Recipe card (sample `<script>` becomes `EUZDKM2DONRXE2LQOQSTENJTIU======`); nothing was written before the user's `i` + Enter; Transmuter then showed the same three outputs.

### QA-2010: the command palette does not open while the tutorial runs, and the typed text reaches the app as keys   [fixed, second-pass fix round]  severity: major
Item: Q6   Build: 650dc3de   Env: tmux 160x45, release, `--example`, fresh state dir
Steps: 1. Start the tutorial (palette, `Start the tutorial`). 2. Chapter 2 (Traffic): `/`, `export`, `Enter`, `Down`, `v`, then the step "brief folds, raw shows every byte. Switch to raw, then back" (`palette › View: raw`). 3. Press `Ctrl+P` (also `Alt+P`, also after clicking the list).
Expected: the palette opens (the card tells the user to use it); at worst the keys are not typed into the app.
Actual: nothing opens, and the text typed for the palette (`View: raw`, later `skip this chapter`, `Start the tutorial`) goes to the history list as plain keys (selection moved from #12 to #16, `h`/`c`/`v` act). The step can only be finished by the click route (the `brief`/`raw` switch). `Ctrl+P` does open at the chapter 3 step that asks for it (`Ctrl+P finds any action by name`), so the gate is per step. Same in the chapter 2 "Esc goes back" step and anywhere the card says `palette ›`.
Fix: open the palette whenever a card names it, or reword the card to the click/key route; never let a closed palette's text become keys.
Fix: `app.palette` is always allowed while the tutorial runs (`tutorial::always_allowed`); the row it runs passes the step's gate like a key, and its typed text stays in the palette. Test: `the_palette_opens_mid_step_and_esc_closes_the_peek_first` (the peek and raw/brief steps completed through palette rows at 160x45, the list selection unmoved by the palette text).

### QA-2011: Esc at chapter 2 step 7 pauses the tutorial instead of closing the peek the card names   [fixed, second-pass fix round]  severity: minor
Item: Q6   Build: 650dc3de   Env: tmux 160x45, example project
Steps: 1. Chapter 2 step 7: the card reads "Esc goes back. Then clear the filter." with the peek open. 2. Press `Esc`.
Expected: the peek closes (step 7's own wording) and the card goes on to "clear the filter".
Actual: the card vanishes and the status line says `Tutorial paused · palette: Start the tutorial`; the peek stays open. (Also: after a pause, `Start the tutorial` resumes at the same step, which is fine.)
Cause: at 160 cells with the list focused, `Esc` has nothing to go back from beside the exchange column, so the unchanged navigation read as a leave. Fix: a step whose words ask for `{nav.cancel}` takes the first `Esc` that changed nothing as its own (`Runner::take_esc`); the next one leaves (never traps; `esc_always_leaves` still holds). From the exchange column `Esc` goes back as before. Test: as QA-2010.

### QA-2012: the "first time intercept is switched on" tip never appears   [fixed, second-pass fix round]  severity: minor
Item: Q8   Build: 650dc3de   Env: tmux 160x45, `[tutorial] mode = "tips"`, `answered = true`, fresh state dir, a temporary project with 3 flows
Steps: 1. `Ctrl+T` (on), `Ctrl+T` (off), `Ctrl+T` (on); also click the rail `Intercept` chip. 2. Look above the bottom line; quit and read `<state>/tutorial.toml`.
Expected: `Requests now wait in Held until you forward them.` once; a `[tips.intercept…]` entry.
Actual: no strip, no entry. The other moments work: rail hidden on narrowing (shown, `any key carries on` closes it, click and `palette › Don't show again` dismiss it and it stays gone after a restart), curl paste, three dead keys (stops at `shown = 3`), per-tour `Don't show again` (`tours_seen = ["held"]`), `mode = "off"` silences tips and tours. Hint: `live_after` compares `proxy.intercept` before and after the action; if the flag is set by the engine notice rather than the action, the edge never shows. A unit test calls `offer_tip` directly, so it does not catch this.
Cause: with an engine the flag follows `InterceptToggled`, not the action, so `live_after` never saw the edge. Fix: `handle_notice` passes the flag from before the notice to `live_notice`, which offers the tip on the off-to-on edge. Test: `the_intercept_tip_comes_when_the_engine_turns_it_on` (real engine, `ToggleIntercept`).

### QA-2013: the "outside scope" tip shows as soon as the example project opens   [fixed, second-pass fix round]  severity: minor
Item: Q8   Build: 650dc3de   Env: tmux 160x45, `--example`, mode `tips`
Steps: 1. `hexe --example`. 2. Do nothing.
Expected: the tip (`HEXE asks before it sends anything out of scope.`) waits for the first out-of-scope request.
Actual: it is on screen at the first frame, over the seeded history; nothing was sent. The trigger is `HistoryAdded` for a Proxy row outside a non-empty scope, and the example project's seeded rows reach it.
Fix: no tip before the user's first action of the session (`TutorialState::user_acted`; a resize, focus change, wheel or pointer motion is not one), and none while the example project is still seeding. Test: `no_tip_before_the_first_action_or_while_the_example_seeds`.

### QA-2014: after a restart the Apprentice window shows an empty exchange for the main thread; a closed task still reads `started`   [fixed, second-pass fix round]  severity: minor
Item: AP6   Build: 650dc3de   Env: tmux 160x45, release, local model, Tier 1
Steps: 1. Ask the main agent to start a task (it called `task_start`, thread `#1 survey`), start `#2` yourself, ask for a long answer in `#1`, quit (`Ctrl+Q`, `y`) mid-answer. 2. Start again on the same project, start the Apprentice, open the window.
Expected: threads reload as history (they do: `#1 survey ✗`, its cut answer is closed/incomplete, `#2` shows its answer).
Actual: the main thread in the window shows a blank `> ` line and `no handoff` although `threads/main.jsonl` holds five exchanges (the lens thread view shows them); the task's handoff card in the inbox still says `started` for a task that is `closed`.
Cause: main's latest item was the task result HEXE posts when a task closes (no prompt, no handoffs), drawn as a prompt exchange; the Task handoff stays `started` by design. Fix: the window draws a task result as HEXE's line plus the task's answer (no `> `, no `no handoff`); the Task card, inbox row, thread row and lens detail read `closed` once the task's thread is closed (`cards::state_label`). Test: `a_restored_task_result_and_a_closed_task_read_as_they_are`.

### QA-2015: the window's initial focus changes between opens; typed text can land on a card's one-letter keys   [fixed, second-pass fix round]  severity: minor
Item: AP6   Build: 650dc3de   Env: tmux 160x45
Steps: 1. With one or more cards in the window (memory cards, a Send card), hide and show it with `Alt+Shift+A`; read the hint. 2. Type a prompt.
Expected: a fixed rule, e.g. the prompt keeps focus when the window opens.
Actual: sometimes the hint reads `Enter send` (prompt), sometimes `Enter dismiss · Tab prompt` (card). With the card focused the letters of a prompt run `i c o a d x y n` (a Send card's `y` approves). `Tab` also visits every card before it reaches the prompt, so with many cards it takes many presses, and a mouse click on the prompt is the only quick route. Nothing was approved by accident in this pass; the risk is the combination of focus on a pending Send card and typing.
Fix (trust rule): the window opens on the prompt whenever it is enabled, the same on every open (focus and filled button are not restored); a prompt that turns enabled takes the focus. A card key (`y n i c o a d x`, `Enter`) acts only on the card the last frame drew with its focus cue (`Window::seen`, set in `AppState::drawn`): never while the prompt has the caret, never on a card that took the focus since (the prompt disabled under the typing, a card arriving on an empty window). The QA-1823 retarget guard stays. The lens detail follows the same rule (`ApprenticeLens::seen`). Spec section 3.3 updated. Tests: `prompt_text_never_reaches_a_card_that_was_not_shown_focused`, `the_window_always_opens_on_the_prompt_when_it_is_enabled`, `card_keys_before_the_card_was_shown_focused_send_nothing` (real confirm queue, the origin sees nothing), `a_card_not_drawn_yet_takes_no_key` (lens). Not changed: `Tab` still walks every card before the prompt. Follow-up (2026-11-20): `Tab`/`Shift+Tab` on any card now returns to the enabled prompt in one press; `↑`/`↓` move between cards; the QA-2015 guard is unchanged (test `the_prompt_is_one_tab_from_any_card`).

### QA-2016: a first-visit tour is drawn over an open dialog   [fixed, second-pass fix round]  severity: trivial
Item: Q8   Build: 650dc3de   Env: tmux 160x45, default config (`mode = "tips"`)
Steps: 1. Recast with three tabs, click `[ Group… ]` the first time the Recast lens opens.
Actual: `Tour · Bench` (then `Tour · Recast`) is drawn at the bottom while the Group dialog is open in the middle; both take input. Tips are dropped over a dialog, tours should be too.
Cause: tips and tours checked only app overlays; Recast's Group dialog is the tool's own modal. Fix: `live_covered` (an overlay or the active tool's `modal_open`) holds tips and tours: none is offered under it, and a tour already up is not drawn and takes no key until the dialog closes. Test: `a_tour_waits_while_a_tool_dialog_is_open`.

### Confirmed in this pass (no new issue)
- AP6 threads: the main agent started a task (`task_start`), user task `#2`, the third is refused (`Task limit reached (2) · close one`), switcher by mouse, restart reloads threads with the cut answer marked `✗`.
- AP6 memory: `on` writes `MEMORY.md` (0600, a Memory card with lines/version), memory view with versions, `[ Delete ]` asks first and Cancel is the default; `review` shows a proposal with the changed line and writes nothing until `[ Accept ]` (file then holds exactly the shown line); `off` expires an open proposal and the model reports it has no memory tool; names `../../evil`, `/etc/passwd`, `a/b/../../../x.md` became `evil.md`, `etc-passwd.md`, `a-b-x.md` inside the folder.
- AP6 stream: `Esc` stops (second `Esc` hides), a second prompt while answering stays in the field (spec), a 5000-word answer is cut at `16 KiB` and says so; a mock endpoint sending raw ESC/OSC 52/C1/bidi/NUL bytes and a fake `[ Approve ]` shows them escaped (`\u{1b}[2J…`) in the muted model style, never as a card.
- Tier 1: the server log stays empty for a model request and for `send_request` through MCP (`unknown tool`). Tier 2: empty scope drops GET and POST; out of scope dropped (card `Refused`); in-scope GET sent, rows are `apprentice`, port 8081, `origin_ref apprentice/send:N`; POST parks, the card names `asked by main`, approve by `y`, deny by mouse, `Shift+F9` halt, `Esc` stopping the answer and hiding the window all deny and the server sees nothing.
- E: the window under 100 columns is a sheet at 80x24 and 60x16; 20x8 shows the too-small message; resize to 300x80 and back is fine.
- Q8: statement, then Your terminal, then the three-choice question; `Esc` returns it at the next start; mouse choice of `Live tips only` writes `[tutorial] mode = "tips"` and `answered = true`; Settings › Tutorial rows list the tips with `shown n of 3`.
- Q7 chapter 7: theme previewed (dark) and put back, `sha256sum config.toml` identical before and after (a gutter drag was not possible in Settings and the other lenses were not reachable during the chapter).
- Q2/Q3/Q4: QA-1920 fixed (`at once` with a reader: `✗ GET /item/{{tok}} uses {{tok}}: not available at once` in the dialog, `Not cast` toast, server log unchanged); QA-1923 fixed (mode note wraps in whole parts); sequence with separate connections: server log shows `POST /login conn=57662 cookie=sid=abc` then `GET /item/TOK123 conn=57676`; Edit decoded and Transmute… change nothing until `[ Apply ]` / `Enter`, `Esc` cancels, Apply is one undo; QA-1921 fixed (chapter 2 step 1 ends on `Enter`, step 2 names `v`); the Recast action bar gives way at 80x24 and 60x16 with `[ Cast ]` kept.
- Not tested: QA-1924 (a `not sent` row), QA-1801, 1823, 1840, 1842, 1844 to 1848, chapters 4 to 6 step by step, a mouse-only replay of all chapters, a remote or tools-off endpoint, `Edit decoded` on read-only buffers.

## Third real-app pass (Q6, Q7, Q8; binary hexe-c3de0bc9 = HEAD c3de0bc9, tmux 80x24 keyboard, 160x45 mouse)

Note: a first start on a stale binary (3435df1d) was discarded; every result below is from the fresh build, which has `hexe launch`.

### QA-2050: chapter 4 step 4 gives no way to keep Content-Length right, so the cast is a 400 and the next card says "The shop accepted -3 items"   [fixed, third-pass fix round]  severity: major
Item: Q7   Build: c3de0bc9   Env: tmux 80x24 (keys) and 160x45 (mouse), example project
Steps: 1. Chapter 4: Ctrl+R, Alt+Shift+R, cast once. 2. Step 4 ("Change the 3 after qty to -3 in the body, then press Ctrl+Space"): change `3` to `-3` by keys, or by double-click on the 3 and typing `-3`; cast.
Expected: the shop takes the negative quantity (second lead).
Actual: the body is 46 bytes but `Content-Length: 45` stays; the shop answers `400 {"ok":false,"error":"send a JSON object"}` (attempts strip `1 201  2 400`), yet step 5 says "The shop accepted -3 items. Second lead." and the lead counter goes to 2. The step's `allowed` list lacks `editor.fix_content_length` (only [ Show me ] runs it), and the text never mentions it. Same by mouse. A user who follows the words never reproduces the planted flaw and is told they did.
Fix idea: fix the length on cast in the tutorial tab (or add the action to `allowed` and to the words), and make step 5 conditional on a 2xx.
Fix: the example project's Recast tabs start with Cast Settings' `Content-Length` fix on (the tab's own C5 option, shown in Cast Settings; the editor's one-undo rewrite before each cast shows it, `ToolView::example_project`). The step's cast part holds only on `attempt count is at least 2 and response status is 2xx and body contains response "items": -3`; a new step field `wrong`/`wrong_says` shows `The shop refused it (4xx). Make it "qty":-3, cast again.` while a 4xx is shown, and never completes the step; `editor.fix_content_length` and `recast.auto_content_length` are allowed. Tests (real shop): `the_cart_edit_is_cast_with_its_length_right_and_the_shop_takes_it`, `a_refused_cast_says_so_and_waits_for_the_retry`.

### QA-2051: chapter 6 stalls when the check menu is still open at the chapter 5 closing card   [fixed, third-pass fix round]  severity: major
Item: Q7   Build: c3de0bc9   Env: tmux 80x24
Steps: 1. Chapter 5 to the end (F9, Tab to `q`, Enter: the check list opens). 2. The closing card "Learned..." has [ Next ] = Enter; press Enter. 3. Chapter 6 step 1 "Press Enter on the lit row": press Enter. 4. Try [ Take me back ] (palette: Tutorial: take me back), then palette Tutorial: show me.
Expected: the step finds the list open, or Take me back / Show me reopen it and run the check.
Actual: the Enter at step 2 closes the list (no check runs); step 1 then says "Not yet · run the lit check" with no list on screen, F9 is blocked by the gate, Take me back removes its own button without reopening the list, and [ Show me ] (palette) says "Ran the reflected input check" and goes on although no scan ran (Jobs: 0 tasks); step 4 "One issue. Open it" is then impossible. [ Back ] / `previous step` also does nothing on press steps whose condition already holds (step 3 re-completes at once). Recovered only by leaving the tutorial, running the check by hand and resuming.
Fix: a closing line closes a menu its last step opened (its `Enter` is the tutorial's). Chapter 6 has a `restore` that opens `/search`, reveals the points, moves to `param.value q` and lists its checks from any state; step 1's `[ Take me back ]` and `[ Show me ]` run the same (Show me then chooses the check, a real scan). Closing the list keeps the step on (insertion keys and the pointer are allowed; Take me back is offered). New script `wait` (the rest after a frame with the shown request loaded, bounded by the Show me grace); `point` reveals the points first. Not changed: `[ Back ]` onto a Press whose state already holds. Tests: `the_check_list_closed_and_reopened_is_still_the_step`, `take_me_back_and_show_me_recover_the_check_list`.

### QA-2052: several steps have no mouse route, so a mouse-only run cannot finish by clicking   [fixed, third-pass fix round]  severity: minor
Item: Q6   Build: c3de0bc9   Env: tmux 160x45
Chapter 1 step 6 (close help: a click on the help's `Esc close` border or outside does nothing, only [ Show me ]); chapter 2 step 2 (peek `v`: no click target, right click does nothing); chapter 3 steps 5 and 6 (Space menu, palette: the status line offers no clickable hint); chapter 4 steps 2 and 8 (Send to Recast, Create finding); chapter 5 steps 2 to 4 (F9, Tab: no pointer reveal); chapter 6 step 4 (double click on the issue row answers "Not yet · Enter opens it"; `own(Confirm)` is not `scanner.open`); chapter 7 step 3 (clicking `light` or double-clicking the Theme row does nothing; the card says Space/Enter). Every one of them completed through [ Show me ]. Chapters 2.1 (click 5xx), 3.1 to 3.4 (hint, menu rows), 4.3 ([ Cast ]), 4.4 (double-click token + typing), 4.6 (attempt `1`), 6.1 (menu row), 6.3 (bench task) did complete by mouse.
Fix (mouse routes): the tutorial's bottom line offers the keys its step's words name as click targets (`v peek`, `Space menu`, `F9 points`, `Tab next`, `^R recast`, `^⇧R show`, `^⇧S scans`…; it replaces the status line's hints); a context-line chip a step lights is held (5xx at the 62-cell list, `clear` beside the folded crumbs at 80×24); a double click on a list row counts as what `Enter` runs there (`nav.confirm`, `scanner.open`); Settings: a double click on a row does what `Enter` does (a choice lists its values, a click on one sets it); the help's ` Esc close ` is a button and chapter 1 step 6 completes on `view is no overlay` (a click outside closes it); chapter 6 step 3 lights `hint:scanner.show` below 150 cells. Test: `tutorial/mouse_tests.rs` plays all seven chapters by clicks at recorded hit targets and typed text only (no `[ Show me ]`) at 80×24 and 160×45.

### QA-2053: "Learned" line prints raw palette routes when the keys are not bound in the current focus   [fixed, third-pass fix round]  severity: trivial
Item: Q6   Build: c3de0bc9   Env: tmux 160x45 (mouse run)
Chapter 2 closing card after clearing the filter with the mouse: `Learned · palette › Search or filter filter · palette › Peek / close peek peek · palette › Confirm open · Esc back`. The same card after the keyboard run reads `/ filter · v peek · Enter open · Esc back · brief and raw`.
Fix: a closing line fills its keys from the focused place's chain, then any place's (`tutorial_fill_learned`); step words keep the palette route rule (QA-2010).

### QA-2054: at 80x24 the card covers the first rows of the Go to menu and the peek exchange   [fixed for menus, follow-up batch 2026-11-20; peek stack trace unchanged]  severity: trivial
Item: Q6   Build: c3de0bc9   Env: tmux 80x24
Chapter 3 step 2 (`Ctrl+G`): the card sits over the menu title and its first two rows (Traffic, Held); the step is about the bright letters. The card also covers the stack trace the chapter 2 step 3 text talks about, and the ▲/▼ pointer reads like a scroll mark.
Fix: with a menu, the help or the palette open, the callout goes above or below the overlay and the anchor together when one side has the rows (the Settings value list and chapter 6's check list at 80×24 stay visible). Left: the Go to menu at 80×24 is taller than the room either side, so the callout still overlaps it; the peek stack trace and the `▲`/`▼` tail glyphs are unchanged.
Fix (2026-11-20): with a menu open (context, quick, go-to-id) the callout never covers the menu or the lit anchor: above/below both, else a narrower box beside them (≥30 cells, every button), else one line on a free row right below/above them (row 0 only as the last free row) with the step's words and buttons. The help and palette keep the box. The tail no longer lands in the title (`Gettin▲ around`). Test: `the_callout_never_covers_the_navigation_menu_or_its_lit_row` (80×24, 80×20, 80×18, 120×18, 100×30, 160×45). Still left: the peek stack trace (chapter 2 step 3).

### QA-2055: palette search for "practice" ranks "Open example project" above "Practice tasks"   [fixed, third-pass fix round]  severity: trivial
Item: Q8   Build: c3de0bc9   Env: tmux 160x45
`Ctrl+P`, `practice`, `Enter` runs Open example project (first row); the row Application: Practice tasks is second.
Fix: Open example project no longer carries the palette keyword `practice` (Practice tasks is its own row since Q8; `demo shop` and `tutorial` still find it). A rule ranking every title match above keyword matches was tried and dropped: it broke `switch` finding Open project (projects.md §10 #14). Test: `practice_finds_practice_tasks_first`.

### QA-2056: dragging a pane gutter during the tutorial writes `[layout.proxy]` to the user's real config.toml   [fixed, third-pass fix round]  severity: minor
Item: Q6/Q8   Build: c3de0bc9   Env: tmux 160x45, tutorial running in the example project
Steps: 1. sha256 of config.toml. 2. During a tutorial step drag the Traffic list/exchange gutter. 3. sha256 again.
Expected (tour.md rule 3): nothing a tutorial does touches the user's settings.
Actual: `[layout.proxy] ratio = [55, 50, 57]` appears. It is the user's own drag and the layout persistence is by design, but it is global config written from a throwaway project during the tutorial. The tutorial's own steps, the theme preview, the resize keys (blocked: "Not yet") and Esc/resize at 60x16 and below changed nothing (`keymap.toml` never existed; the user's project holds an empty recast set only).
Also: a gutter dragged narrow made chapter 2 step 1 ("click 5xx") impossible at 160x45 until it was dragged back, because the chip gives way and the card still says to click it.
Fix: `save_tool_layout` writes nothing while the tutorial runs (any chapter) or the example project is open; the layout applies for the session. The 5xx chip a step lights no longer gives way when the gutter is dragged narrow (QA-2052). Test (sha256 of the file, plus a control drag outside the example project that is written): `a_layout_change_in_the_tutorial_never_writes_the_users_config`.

### QA-2057: first-visit tours do not show Held/Findings, a latched INSERTION mode shows on other lenses   [partly fixed, third-pass fix round]  severity: trivial
Item: Q8   Build: c3de0bc9   Env: tmux 160x45, mode tips
`Tour · Recast` appears only after the next lens change, not when Recast opens; Esc on a tour skips it for the session without recording it (`tours_seen` stays `["bench"]`); after Go to Held, the status line still reads `INSERTION 2/9 param.value` (the mode is latched under another lens).
Fix: changing lens (Traffic → Held, same tool) leaves insertion mode, as leaving the tool does. Left, by design: the Held tour waits for a held request and the Findings tour for a finding (`tours_ready`); `Esc` on a tour is `[ Skip ]` (session only, not recorded). Not reproduced: the Recast tour waits only for the Bench tour before it (one tour at a time).

Note (third-pass fix round): the "scan finished elsewhere" tip was checked at the notice level under the lens shell: a scan ending with Traffic in front draws the strip with its words and records it once; on the Jobs lens none (`the_scan_done_tip_shows_when_a_scan_ends_under_another_lens`). No fix needed.

### Confirmed in this pass (binary hexe-c3de0bc9)
- QA-2010 fixed: Ctrl+P opens at chapter 2 step 6 (80x24), text typed stays in the palette, `View: raw` and `View: brief` rows complete the step. QA-2011 fixed at 80x24 (Esc from the opened exchange goes back, then clear filter). QA-2012 fixed (`Requests now wait in Held until you forward them.`). QA-2013 fixed (no tip at the first frame of `--example`). QA-2016 fixed (no tour over the Recast Group dialog). QA-2014 fixed for the main thread (after a restart the window shows `> reply with only the word pong` / `model says · dsv4-abl  pong`; the closed-task state was not retested). QA-2015 fixed: with a pending Send card (POST to an in-scope loopback server, Tier 2) the sentence `y n i c o a d x yes now` + Enter went to the prompt, the card stayed pending, the target log stayed empty; after Tab put the focus on the card on purpose, `y` approved and the target saw `POST /mutate x=1`.
- Q8: `mode = "off"` is silent (no question, tips, tours, no state file); the intercept tip, the "scan finished elsewhere" tip (`scan-done` recorded), per-tour `Don't show again` (`bench`, `jobs`), the practice list (`redirect` ticks and persists), and tips waiting for the first action all work.
- Never traps / sends elsewhere: Esc on Look, Press and Do steps pauses or goes back, resize to 60x16, 59x15 (too-small screen), 40x12, 20x8, 10x4 and 300x80 mid-step all keep state; a loopback sink on 9911 and a target on 9912 saw nothing outside the intended send, the proxy refused an out-of-scope curl (403); `ss -ltnp` showed only 8080 (proxy), 9000 (shop), 8072 (MCP, Tier 2 run) from HEXE.
- Input smoke (tmux, enhanced protocol off): typing, shifted punctuation, Ctrl chords, Esc, Tab, bracketed paste, quit all work; `kill -TERM` restores the terminal (cooked mode, main screen). `hexe launch --help` prints; `hexe launch` with no kitty/wezterm/ghostty on PATH prints `hexe: launch: no supported terminal found (kitty, ghostty, wezterm); running here instead` and runs HEXE in place.
- Not tested: QA-1924 (needs a group cast with a missing capture), practice tasks 2 to 5, the first-visit tours of Held, Findings and Ritual, a full mouse run without [ Show me ] (see QA-2052).

## Tutorial confirmation pass (Q6, Q7, Q8; binary hexe-7dcaf87b, fresh build; tmux -L qa6, 160x45 mouse, 80x24 keys and mouse)

Confirmed fixed: QA-2050 (a wrong edit gives `The shop refused it (4xx). Make it "qty":-3, cast again.`, the step stays; the retry with `-3` answers 201 `"items": -3`, auto Content-Length on, by mouse and by keys), QA-2051 (check list closed and reopened, `[ Take me back ]` reopens it, Reflected input scan finds the issue, evidence opens), QA-2052 (all seven chapters played by clicks and typed text, no `[ Show me ]`, at 160x45 and 80x24; hover before click is needed on the insertion points, as a real terminal sends), QA-2053, QA-2054 at 80x24 (the Go to menu is fully visible, the card sits below it), QA-2055, QA-2056 (sha256 of config.toml unchanged by a full run, a gutter drag and Shift+F11/Ctrl+F11 inside the example project; the same drag in a normal `--temp` project writes `[layout.proxy] ratio = [55, 50]`). Q8: Held tour (shows with a held request, `Done` records `held`), Findings tour (shows after Create finding), practice tasks 2, 3 and 5 tick and persist, Bench tour, intercept tip. Never traps: Esc on Look/Press/Do steps goes back or pauses, resize to 60x16, 40x12, 20x8 (too small notice), 59x15, 300x80 and back mid-step keeps the step; no panic in the log, stderr empty, `ss` shows only 8080 and 9000 from hexe, a loopback sink on 9911 saw nothing.

### QA-2080: chapter 5 step 4 ("Move to the value of q") does not complete when Tab already left the point on q   [fixed, Q8 fix round]  severity: minor
Item: Q7   Build: 7dcaf87b   Env: tmux 80x24 keys, 160x45 and 80x24 mouse
Steps: 1. Chapter 5, open /search, F9, Tab (step 3 completes, the legend reads `param.value q=hexe 2/9`). 2. Step 4 says "Move to the value of q".
Expected: the step holds at once (or the words say Tab twice / Shift+Tab).
Actual: stays on step 4, "Not yet · Tab until param.value q", although the legend names q. Only Shift+Tab then Tab (keys), or a hover+click on the q value (mouse), completes it. By mouse the Tab hint is forward only, so a user who clicks the Tab hint to q is stuck unless they find the point under the card.
Fix: a Do step without parts whose check already holds when it comes on (after its setup and baseline) completes at once, so the Tab that finished step 3 on q also does step 4 (`Runner::holds_on_entry`, `Then::Entered`). Test `tutorial::last_fix_tests::a_do_step_already_done_on_entry_completes`.

### QA-2081: practice task 4 "Run the scan again with a recipe" cannot be done in the example project   [fixed, Q8 fix round]  severity: minor
Item: Q8   Build: 7dcaf87b   Env: tmux 160x45
Steps: 1. Fresh example project, run a scan, Jobs › scans, palette `Scanner: Rerun scan with changes…`. 2. Open the Recipe field.
Expected: a recipe to pick (or the hint says how to get one).
Actual: the list holds only `none` (no `check default`, no saved recipes), so the task has no route; the hint ("Rerun with changes, from the scan's task") does not say a recipe must be saved first. A recipe file dropped into `<config>/recipes/` while hexe runs was not offered either (not retested after a restart).
Fix: as the brief's hint ("Rerun with changes, from the scan's task.") assumes a recipe exists, the example project ships one: its recipe library is its own `<project>/recipes/` (never the user's config), seeded with `url-encode.toml` at engine start (`engine::example::seed_recipes`, 0600, atomic, off the UI thread, kept when present). The rerun form lists it; the probe now reads the scan tasks from any lens. Test `practice_task_4_reruns_the_scan_with_the_shipped_recipe` plays the task to its tick.

### QA-2082: `Forget tutorial progress?` says "Enter forgets" but Enter cancels   [fixed, Q8 fix round]  severity: minor
Item: Q8   Build: 7dcaf87b   Env: tmux 160x45
Steps: 1. Palette `Reset tutorial progress`, Enter. 2. Press Enter on the dialog (default hint `Enter forgets · Esc stays`). 3. Read tutorial.toml.
Expected: progress forgotten, toast `Tutorial progress forgotten`.
Actual: the dialog closes, no toast, `chapters_done`, tips and practice unchanged (tried three times). Clicking `[ Forget ]` works (file reset, toast shown).
Fix: Cancel stays the default; the key line, read from the live keymap, is now `Y or Tab, Enter forgets · Enter or Esc stays` (`y` is the dialog's own accelerator). Test `the_reset_dialog_says_what_enter_does_and_y_forgets` (Enter keeps, Tab Enter and Y forget).

### QA-2083: chapter 6 step 1 completes with any check, then steps 4 and 5 describe an issue that does not exist   [fixed, Q8 fix round]  severity: minor
Item: Q7   Build: 7dcaf87b   Env: tmux 80x24 keys
Steps: 1. Chapter 6 step 1 with the check list open, press Enter without moving (cursor on the first row, Time-based blind injection). 2. Continue.
Expected: the step wants the reflected input check (the card says so) or says it ran another one.
Actual: the scan runs (0 issues), step 2/3 pass, step 4 "One issue. Open it." completes on Enter over an empty task, step 5 says "HEXE's marker came back unescaped. Third lead." and step 6 cannot create a finding. Recovery needs Back to step 1 and the right row (the lit row is not visible in a plain capture, only the cursor).
Fix: the step completes on `insertion.scan` then `scan started is reflection-context` or `reflected-input` (a new check: a task started during the step runs the check with that id); another check's scan holds the step with `That was another check. Open the list again and run Reflected input.` Test `the_scan_step_waits_for_the_reflected_input_check`.

### QA-2084: after `/export` + Enter no row is selected, so the chapter 2 peek is empty   [fixed, Q8 fix round]  severity: trivial
Item: Q6   Build: 7dcaf87b   Env: tmux 80x24 keys
Steps: 1. Chapter 2 step 1: `/`, `export`, Enter. 2. Step 2: `v`.
Expected: the one failing row selected (the step says "v peeks at it").
Actual: peek opens with "No request selected" and the step says "Not yet · v peeks"; Down selects the row and completes it. The chapter 1 closing line also reads `F1 keys` / `palette › Cancel or close back` while the step said `?` and Esc.
Fix: the list's rule stays (a filter that hides the selection leaves none), so the step's words say `Select it ({nav.down} or a click), then {traffic.peek} peeks without leaving the list.` The closing line now resolves each key in the place's chain, then each context alone (`words::fill_first`): one chain of every context let a later context shadow `?` and `Esc`; it reads `? keys` / `Esc back`. Tests `the_peek_step_says_to_select_the_row`, `the_closing_line_names_the_keys_the_steps_taught`.

### QA-2085: Inspector dialog/pane is labelled "Cast Settings" in the status line and pane rule   [not a bug · by decision]  severity: trivial
Item: Q4/Q8   Build: 7dcaf87b   Env: tmux 160x45
Steps: 1. Recast, select the prefs cookie value, Shift+F7 (Inspector). 2. Click `[ Edit decoded ]`.
Expected: Inspector.
Actual: the pane rule reads `Cast Settings ─ selection request response options` and the status line `Recast › Cast Settings` while Edit decoded is open. Apply works and ticks practice task 5.
The user renamed the Inspector to "Cast Settings" (decision 2026-11-18, `docs/design/recast-groups.md`). Shipped text already says Cast Settings; the remaining specs (`tour.md`, `map.md`, `keybindings.md`, `shell.md`) now say it too.

### Not tested in this pass
The "scan finished elsewhere" tip counter reached 3 (recorded) but the strip was not caught on screen by 0.3 s polling after the scan ended on the Held lens; practice task 4 (QA-2081); kill -9 of child tools; a Ritual first-visit tour.

## U7 full pass (lens is the default), build 28e940fe, tmux 60x16 / 80x24 / 120x40 / 160x45 / 200x60

Verdict: no blocker. Default and switching (fresh HOME, one-time dialog by key and mouse, `classic` honoured, bad value warns and gives lens, hot reload both ways by key and mouse), width levels (99/100/149/150), the too-small state and recovery, resize storms with menus/dialogs/Apprentice window/tutorial open, a 500-request burst while scrolling, 100 kB paste, `kill -TERM` and Ctrl+Q terminal restore all passed. Acceptance at 80x24: chrome 3 rows closed / 4 + the dashed rule = 5 with the peek; 10 list rows open, 21 closed; path 38 cells (40 when the list is not clipped, so no minimap); Recast 20 content rows, request 36 and response 35 text cells (the action bar takes the 21st row, as Q2 specifies).

### QA-2100: status line names the tool (`Proxy ›`) instead of the lens in palette, help, quit and menu overlays   [fixed]  severity: minor
Item: U7   Build: 28e940fe   Env: tmux 80x24 and 120x40, lens
Steps: 1. Traffic lens. 2. Open the palette (Ctrl+Shift+P), `?` help, a lens-chip menu or Ctrl+Q.
Expected: `Traffic ›` (or the plain overlay name), as the left of the status line says `Traffic` / `0/40` outside overlays.
Actual: `Proxy › Command palette`, `Proxy › Menu`, `Proxy › Quit hexe?`, `Proxy │` under help. Broader than the known first-run walkthrough case.
Fix: under the lens shell the status line's left segment names the tool's lens under every overlay and in a dialog's key line (`Traffic › Command palette`, `Traffic › Menu`, `Traffic › Quit hexe?`, `Traffic › First-run walkthrough`); a tool with no lens keeps its name. Test `the_status_line_names_the_lens_under_overlays`.

### QA-2101: Jobs lens has no `tools  scans` view switcher; scan tasks are reachable only through the palette   [fixed]  severity: major
Item: U7 / Q5 (shell.md L25 item 3: chip ` Jobs `, switcher `tools  scans`)   Build: 28e940fe   Env: tmux 80x24, 160x45
Steps: 1. Lens shell, Go menu (Ctrl+G) `j` Jobs. 2. Look at the context line; click it; look for a scans row in the Go menu or Space menu.
Expected: a view switcher `tools  scans` on the context line (click and key).
Actual: the line reads only `Jobs ... 0 jobs`. `scans · 0 tasks` (no switcher back to tools either) appears only after palette `Go to Scanner (tool 6)`.
Fix: Jobs has the views `tools` (Tools) and `scans` (Scanner) in the lens table (`LensView::{Tools,Scans}`), so its context line reads ` Jobs  tools  scans · 3 tasks` on either view (click, or the views' own actions `jobs.show`/`scanner.show`); Scanner is no longer a place of its own in the lens menu. Tests `jobs_switches_between_tools_and_scans` (80x24 and 160x45 snapshots, mouse both ways), `jobs_scans_by_keyboard_and_named_jobs` (`ctrl+g j`, then the view's chord, `Jobs` under the palette), `every_tool_is_reachable_without_the_palette` (table-driven over `ToolId::ALL`: every Go/Space menu row, then the switcher it leads to).

### QA-2102: pivot menu title reads `request ##18`   [fixed]  severity: trivial
Item: U7   Build: 28e940fe   Env: tmux 120x40
Steps: 1. Traffic list, right-click row #18.
Expected: `Pivot · request #18`.  Actual: `Pivot · request ##18`.
Fix: `HistoryId` displays its own `#`; the title is `request {id}`. Test `pivot_title_names_a_request_with_one_hash`.

### QA-2103: editor status is still on the pane rule in Held, and missing from the status line in Held and Transmuter   [fixed]  severity: minor
Item: U7 / U0 (editor status lives in the status line for the focused editor)   Build: 28e940fe   Env: tmux 120x40
Steps: 1. Ctrl+T, send one request through the proxy, Go menu `h`. 2. Go menu `u` (Transmuter), focus Input.
Expected: `Ln, Col` and the caveat in the status line only, like Recast (`1:1`).
Actual: Held's rule shows `Ln 1, Col 1 · 0/114 B ━ No body · CRLF` and the status line has no `1:1`; Transmuter's Input shows no editor status anywhere. The status line also reads `Extensions › Extensions` at 160+ cells.
Fix: Held's message pane and every Transmuter panel record the focused editor's status for the status line under the lens shell (nothing on the rule; an unfocused pane with a caveat gets the rule's `!`); classic unchanged. A pane named like its tool is not named twice (`Extensions`, not `Extensions › Extensions`). Snapshots `q8_tour_80x24`/`60x16` now read `Transmuter │ Intercept off  1:1`. Tests `held_editor_status_is_in_the_status_line`, `transmuter_editor_status_is_in_the_status_line`.

### QA-2104: palette shows `g in Go to menu` / `d in Go to menu` for Logger and Dashboard, but the lens Go menu has no such rows   [fixed]  severity: trivial
Item: U7   Build: 28e940fe   Env: tmux 80x24
Steps: 1. Palette, type `Logger` / `Dashboard`. 2. Ctrl+G, press `g` / `d`.
Expected: no binding text for rows the menu does not draw (or the rows).  Actual: the hint is shown and the keys do nothing (Dashboard and Logger are reachable only through the palette or the Traffic `all` view).
Fix: the palette names a quick-menu letter only for a row that menu draws now (`AppState::elsewhere_shown` over the drawn rows of the Go, Mode and Space menus), so under the lens shell Logger and Dashboard no longer advertise `g`/`d in Go to menu` (Dashboard shows its Space menu letter). Test `the_palette_names_only_menu_letters_the_menu_draws`.

### QA-2105: classic shell's Space menu lists lens names (Held, Map, Signals, Jobs, Apprentice, `bench`)   [fixed]  severity: trivial
Item: U7 item 6   Build: 28e940fe   Env: tmux 120x40, `shell = "classic"`
Steps: 1. Classic, Proxy history. 2. Space.
Expected (task brief: nothing lens-only leaks in; shell.md L1217 lists tools for classic): the Go column names tabs, no Bench. (shell.md U6 "as built" says same rows in both shells; the two paragraphs disagree.)
Actual: Go column `Traffic Held Map Findings Signals Jobs Apprentice`, App column `bench 1`. The Go to menu (Ctrl+G) is correct (tabs).
Fix: under classic the Space menu's Go group lists the tabs (Dashboard, Proxy, Logger, Target, Scanner, Findings, Oracle, Canary, Tools; provisional letters `l o u t s f a n j`, a letter shared only with a lens-only row as in `[go_menu]`) and App has no `bench` or `event log`; `shell.md` L11 and "As built (U6)" now say so. Snapshot `space_menu_classic_80x24` changed (the only classic snapshot changed).

### QA-2106: Dashboard event log wraps the CA path mid-word at 60 columns   [fixed]  severity: trivial
Item: U7   Build: 28e940fe   Env: tmux 60x16
Steps: 1. Fresh project, Dashboard at 60x16.  Expected: path on its own line or truncated with an ellipsis.  Actual: `.../ca/hex` / `e-ca-cert.pem` split inside the file name.
Fix: an empty-state line holding a word wider than the pane is wrapped at spaces, then after a separator (`/ \ - _ . ? & = : ,`), so the CA path breaks before `hexe-ca-cert.pem`; lines that fit are unchanged. Test `empty_state_paths_wrap_at_separators`.

### Not tested in the U7 pass
Colour-mode check of search hits and hover cues in 16/none; kill -9 and an induced panic; the Inspector third column at 200 cells (only confirmed the Recast bar); Ritual/Comparer/Findings/Canary with real data; drag selection and clipboard content (only the `Copied selection` toast); the whole tutorial beyond its first steps at 60x16 and 120x40.

## AP6 observer, tab naming and U7 fix confirmation (build 24853cd5, tmux 160x45 / 80x24 / 60x16)

Verdict: AP6 PASS, no blocker. Real model (`dsv4-abl`) behind a logging proxy; every observer and namer request was read. Observer digest rows carry id, source, method, host, path (query reduced to names), status, sizes, time, class only: no body, header value, cookie, password, token or userinfo reached the model (grep of all logged requests and MEMORY.md for 11 planted secrets: 0 hits). Secret-looking path segments became `{redacted}` (`/reset/{redacted}`, `/users/{redacted}`, `/auth/{redacted}`, a 90-char poison segment became `/{redacted}/x`). Namer requests: `method`, `host`, `path`, `parameter names`, no tools (`tools: []`). Confirmed: U7 QA-2100..2106 fixed. Not tested: "identical memory content is not rewritten" (the model always writes a new `## Current state`; unit-level only), a namer request for a `user:pass@` URL (observer path covered it: `admin:pa55w0rd@host` came through as `host`), the remote observer's namer under TLS.

### QA-2170: Recast tab menu rows ignore mouse clicks   [fixed: guarded, not reproduced]  severity: major
Item: AP6 (Restore automatic title) / Recast tab menu   Build: 24853cd5   Env: tmux 160x45, lens, truecolor
Steps: 1. Recast with 3 tabs. 2. Right-click a tab title: menu opens (Rename tab, Restore automatic title, Duplicate tab, New tab, ...). 3. Hover (SGR motion) then click `Rename tab`, `Restore automatic title` or `New tab` (press+release).
Expected: the row runs. Actual: the menu closes and nothing happens (no dialog, no restore, no new tab), for all rows tried. The same click sequence on the Traffic pivot menu (`→ Cast in Recast`) works. Keyboard (Down, Enter) and the palette (`Restore Recast tab title`) work, so only mouse is broken.
Fix: not reproduced at 127b0e65, in the testkit or in the real app (tmux 160x45, lens and classic, a copy of this pass's project and config with its Apprentice-named tab): a right press on a tab label, an SGR hover and a press+release on `Rename tab`, `Restore automatic title` or `New tab` runs the row every time. A hit-map dump at the press showed the one way to get the reported result: the press landed outside the menu's rows, on its backdrop (`Click(Backdrop)` closes a menu). The tab menu opens at the pointer's column (x 77 for a right press on `5 ~reset by id`), over the response pane, not under the strip's start, so a click aimed by eye at the rows lands left of them; the fix agent did exactly that twice while reproducing. Guard: `testkit::menu_click_tests::every_menu_runs_its_rows_on_a_click` discovers every context and quick menu the testkit opens (both shells, every tool, a right press on one cell of every pane, list row, label, tab and bench row, plus the Go, Mode and Space chords: 48 menus, 227 enabled rows) and clicks each row from a fresh app, asserting the row is the top hit where it is drawn and that its own action ran (`AppState::menu_runs`, test-only); `the_recast_tab_menu_runs_new_tab_on_a_click` replays this issue's steps in both shells. Related, not changed: with the Apprentice window shown, a right press outside it opens no menu and leaves the window up (a left click hides it); QA-2173 below. Follow-up (2026-11-20, anchor rule): a right-press menu now opens with the pointer inside its first enabled row (interaction.md §8 #8), so a click without moving runs that row instead of hitting the backdrop; the right release runs nothing. Test `a_click_without_moving_after_a_right_press_runs_the_first_row` over every discovered pointer menu.

### QA-2173: a right press outside the Apprentice window opens no menu   [fixed, follow-up batch 2026-11-20]  severity: minor
Item: AP2 / AP6   Build: 127b0e65   Env: tmux 160x45, lens
Steps: 1. Recast, open the Apprentice window (`ctrl+shift+a`). 2. Right-click a tab label or a pane outside the window.
Expected (rule 3, mouse parity; a menu reopens at a right press elsewhere, QA-33): the window hides and the menu of what is under the pointer opens, or the window says why not.  Actual: nothing happens; the window stays and no menu opens (a left click outside hides it).
Fix: the window is not modal for the panes behind it (spec §3.1: they draw undimmed). A right press outside opens that pane's menu above the window, which waits beneath (`apprentice.beneath`), shown and unfocused; nothing is denied. `Esc`/a click outside the menu returns to the window; a row runs on the pane (a pane menu no longer restores the window before its row runs, the window's own `about` menu still does), then the window is back. A right press on the window or its status hints opens nothing. Pending sends: card keys still act only on a card the last frame drew focused (QA-2015). Test: `a_right_press_outside_opens_the_pane_menu_and_keeps_the_window` (both shells, a Tier 2 pending send).

### QA-2171: observer silent when it cannot run (remote not allowed, memory off)   [fixed]  severity: minor
Item: AP6 observer   Build: 24853cd5   Env: tmux 160x45
Steps: 1. `allow_remote = true`, remote endpoint, `observe_remote = false` (default); or `memory = "off"`. 2. Browse through the proxy, open the lens activity view.
Expected: CONFIG.md: the observer "says why" it does not run with a remote endpoint. Actual: no badge, no activity row; `observer · needs your OK` appears only after `observe_remote = true`. With `memory = "off"` the only trace is the one-off `memory turned off` row. (Correct otherwise: zero requests were logged in both cases.)
Fix: `ObserverPhase::Off` carries a typed `ObserverOff` reason. With the Apprentice running the lens badge says it in a few words: `observer off · memory off` and `observer off · remote not allowed` (warn, every view; the status chip adds `· observer off`), `observer off · observe off` / `· no usable model` / `· example project` (activity view); `observer · waiting for consent` (was `needs your OK`) and `observer paused` as before. The click goes where it changes: Settings › Apprentice for a setting, the consent dialog, resume; the example project has no click. `apprentice.md` §7.3 updated. Tests `the_lens_says_why_the_observer_does_not_run`, `a_remote_endpoint_observes_only_with_the_key_and_its_own_consent`, `observe_off_or_memory_off_means_no_observer`, the example-project test.

### QA-2172: Memory card's `written by the observer` is cut to `written by the obs…`   [fixed]  severity: trivial
Item: AP6   Build: 24853cd5   Env: tmux 160x45, window 68 cells
Actual: the card's `lines +17 −0 · version (…) · written by the obs…` loses the word the spec requires on the card; drop the version hash or wrap the source onto its own line. Also trivial: the activity rows show `memory_write · ok` twice per write, and the palette names the action `Restore Recast tab title` while the tab menu says `Restore automatic title`.
Fix: the card reads `· by observer` like `· by main` (whole in the 68-cell window; spec §7.3 says so). One activity row per write: `written()`/`propose()` no longer add an `audit_memory` row beside the tool call's (`ok` / `observer · ok`); the activity view fills that row's detail from the handoff's `did` line (`MEMORY.md · +323 B −0 B · written · observer`; the proposal's `did` now names the file and writer). One title: `recast.title_restore` is `Restore automatic title` in the palette, help, Settings › Keymap and the tab menu. Tests `an_observer_memory_card_names_its_writer_whole`, `an_observer_write_is_one_activity_row_with_its_detail`, the observer and memory engine tests (one `memory_write` row).

### QA-2162: Apprentice-made tab titles lose their `~` marker in the group dialog and the close-tab dialog   [fixed]  severity: trivial
Item: AP6 (Recast tab names)   Build: 24853cd5   Env: tmux 160x45
Steps: 1. A tab the namer titled (`~reset by id` in the strip). 2. Edit it and close it (`Close tab?`), or open `[ Group… ]` on it.
Expected: the title with its marker wherever a title is shown.  Actual: `reset by id` without `~` in both dialogs (and the bench menu's `item …` header, a capture problem line).
Fix: `recast::shown_title` is the one function that draws a tab's title; the strip, bench, group dialog (state one and its member list), bench menu header, capture-problem line and close-tab dialog all use it; the rename field still edits the bare title. Test `an_apprentice_title_keeps_its_marker_everywhere_it_is_shown`.

### QA-2174: the Space and Mode menus name only themselves in the status line, not the lens   [fixed]  severity: trivial
Item: U7 / Q1 (QA-2100's rule)   Build: 24853cd5   Env: tmux 160x45, lens
Actual: `Mode │ Intercept off`, `Space │ …` while every other overlay reads `Traffic › …`.
Fix: under the lens shell every quick menu is named after the lens it opened over, like the other overlays: `Traffic › Go to │`, `Traffic › Mode │`, `Traffic › Space │`, `Traffic › Go to id │` (a tool with no lens keeps its name; where only one name fits, the menu's: `Go to │` at 60 cells); classic unchanged (`Mode │ …`, mock 2). `shell.md` Q1 status-line rule updated. Tests `the_status_line_names_the_menu_and_its_keys`, the Space menu and go-to-id tests, 8 snapshots.

### Confirmed in this pass
QA-2100 fixed (`Jobs › Command palette`, `Jobs › Keyboard shortcuts`, Held/Transmuter named); note the Space and Mode menus name only themselves (`Space`, `Mode`), not the lens. QA-2101 fixed (`tools  scans` by `alt+shift+s`/click at 80x24 and 160x45). QA-2102 fixed (`Pivot · request #13`). QA-2103 fixed (Held `2:18 · 39/115 B`, Transmuter `1:4 · 3/3 B` in the status line only). QA-2104 fixed (palette names only drawn menu letters). QA-2105 fixed (classic Space menu lists tabs, no bench). QA-2106 fixed (CA path breaks before `hexe-ca-cert.pem` at 60x16). QA-2162 still open as known (close-tab dialog title `reset by id` without `~`).

## U8 Map surface tree: QA review and the fix round (2026-11-20)

QA review of U8 (QA-2200..2207, fixed in `562466a8`) and the fix round that applied the QA and UX findings (QA-2201 for good, QA-2208..2214).

### QA-2200: host scope reading looked its asset row up by a linear scan (O(hosts²))   [fixed]  severity: major
Item: U8   Fix: `562466a8`. 100k scanned hosts with an include rule: first open 33.5 s CPU, each rebuild 5.7 s (debug). Asset rows found by id, host marks cached per join and scope generation. Test `many_scanned_hosts_in_scope_rebuild_in_linear_time`.

### QA-2201: tree rebuilds and the filter ran on the UI thread at O(rows)   [fixed]  severity: major
Item: U8   Measured (release): 33 ms a rebuild and 36 ms a filter key at 50k expanded rows, 40 ms at 100k hosts; a first discovered-URL read of 100k entries 718 ms (debug).
Fix: the join, the rows and the filter are a `SurfaceJob` over shared snapshots (site map, assets, scope view, filter, the expansion sets plus a log of changes since them) run on the blocking pool by `EngineHandle::surface_rows`; a newer build cancels the one in flight (`BuildSlot`, as the facet passes); the picture (`Built`: rows, key → index, the minimap's badge rows) lands as `EngineNotice::SurfaceRows`; the old rows stay, the selection kept by key, `updating…` after 150 ms; the old picture is dropped on the blocking pool. Expand, collapse and collapse-all only log a change (O(1)). The discovered endpoints go into a copy of the map off the thread (`EngineHandle::discover_sitemap`). A row recorded while a build shares the map waits in the replay buffer instead of copying the map. The minimap reads the badge rows, not every row. Debug-build UI-thread CPU after the fix: worst action (filter key, move, page, expand, collapse) and landing a picture under the 120 ms debug / 16 ms release budget at 100k hosts and 50k rows; tests `actions_stay_under_the_frame_budget_on_large_maps`, `frames_stay_under_the_frame_budget_on_large_maps`, `live_inserts_do_not_grow_the_ui_threads_cost`, `a_filter_key_builds_off_the_ui_thread_and_the_old_rows_stay`, `a_newer_build_supersedes_and_updating_shows_only_when_slow`.

### QA-2202: scope readings and the host haystack computed per row with no rule or filter   [fixed]  severity: minor
Item: U8   Fix: `562466a8` (50k-row rebuild 762 → 218 ms debug).

### QA-2203: the first open expanded every in-scope host   [fixed]  severity: minor
Item: U8   Fix: `562466a8`; test `the_first_open_stays_under_sixty_rows_with_many_in_scope_hosts`.

### QA-2204: Show in Traffic on the `/` row narrowed to the whole origin   [fixed]  severity: minor
Item: U8   Fix: `562466a8` (`path:/`).

### QA-2205: an IPv6 literal in another spelling did not join its scanned address   [fixed]  severity: minor
Item: U8   Fix: `562466a8` (canonical join key).

### QA-2206: a Run row from a stale menu fired at another service   [fixed]  severity: major
Item: U8   Fix: `562466a8`; under the Map a Run row refuses unless the selection is still the menu's service. Test `a_run_row_from_a_stale_menu_never_fires_at_another_service`.

### QA-2207: a host labelled with a name the tools would not use   [fixed]  severity: minor
Item: U8   Fix: `562466a8` (the label is `actions::target_name`).

### QA-2208: several origins on one port gave duplicate path rows   [fixed]  severity: minor
Item: U8   Steps: traffic to `shop.acme.test:443` and `192.0.2.10:443` (one host). Actual: `/account` twice under `443 https`.
Fix (spec §3.1: rows are by port): the origins on one port are one service and their path trees are merged, one row per path, counts summed over the origins; the card lists them (`Origins`). Test `two_names_on_one_port_give_one_row_per_path`.

### QA-2209: Show in Traffic filtered on the first traffic name while the count covered all   [fixed]  severity: minor
Item: U8   Fix: the Logger's `host:` term takes a list (`host:a,b`, any of them; `HistoryQuery::also_hosts`, at most 32), and Show in Traffic writes every name the row counts.

### QA-2210: a vanished selection and clicks by row index from an older frame   [fixed]  severity: minor
Item: U8   Fix: the selection falls to the nearest row above that is still there; a click resolves the row the last frame drew by its key. Test `a_vanished_selection_falls_to_the_nearest_row_above_and_clicks_go_by_key`.

### QA-2211: the hidden classic Site map rebuilt its rows on every key and tick under the Map   [fixed]  severity: minor
Item: U8   Fix: while the Map pins the Site map its rows are marked stale and rebuilt once on unpin. Test `the_hidden_site_map_does_not_rebuild_while_the_map_shows`.

### QA-2212: a validated name shared by two scanned hosts joined silently to the first   [fixed]  severity: minor
Item: U8   Fix: both rows read `shared name` (`warn`) and the card says `Shared name · another scanned host has it too`. Tests `a_shared_validated_name_is_said_on_the_rows`, core `a_shared_validated_name_is_marked_on_both_hosts`.

### QA-2213: the card called a collapsed row's rolled-up badge "on this node"   [fixed]  severity: trivial
Item: U8   Fix: `HIGH worst below this node` for a roll-up. Test `a_rolled_up_badge_reads_worst_below`.

### QA-2214: slash look-alikes in a path segment read as two segments   [fixed]  severity: trivial
Item: U8   Fix: `∕ ⁄ ／ ⧸ ᜵ ╱ 〳` in a segment are drawn `\u{…}`. Test `slash_look_alikes_in_a_segment_are_escaped`.

### QA-2220: Import scan (ffuf JSON) adds no unseen rows to the Map until hexe restarts   [fixed]  severity: major
Item: U8   Build: 43ede728   Env: tmux 120x40, truecolor, Linux
Steps: 1. Map lens with traffic and a scanned host. 2. `i`, import an ffuf JSON (3 hits on 127.0.0.1:18081) → toast `Imported ffuf.json · 3 URLs on 1 service`. 3. Look at the tree; switch lens (`^G t`, `^G m`) and back.
Expected: `/admin`, `/api/v1/backup`, `/api/v1/users/export` appear as `unseen · ffuf import 403` rows (the extras are re-asked after a finished job and 500 ms after a findings change; an import is neither).
Actual: no unseen rows, also not after the lens switch. After quitting and restarting hexe all three are there. An nmap import does refresh at once. Same for the 2000-URL import.
Fix: an import that filed a file, a finished job and a findings change mark the extras stale (`Surface::extras_stale`); the Map asks again at once through the same off-thread `surface_extras` read (or when it next shows), and a change while a read runs asks once more after it lands. Test `an_ffuf_import_shows_its_unseen_rows_at_once`.

### QA-2221: a finding made from a Proxy request never lands on its endpoint; the badge sits on the host   [fixed]  severity: major
Item: U8   Build: 43ede728
Steps: 1. In Traffic select `#6 GET /api/v1/users`, `Alt+F` (F-1), `#18 /api/v1/orders/7` (F-2). Set F-2 to Low. 2. Map: expand everything.
Expected: `LOW` on the `orders/7` row (owner), `INFO` on `users`; the host/service show a badge only while collapsed.
Actual: no badge on any path; `LOW` is on the expanded host row and the card says `Findings LOW on this node` on the host. DB: `origin = {"kind":"history","ref":"Proxy #18"}`; `FindingsStore::owners` only reads refs that start with `#` (`strip_prefix('#')`), so every Proxy-created finding falls back to the host. Owner badge, roll-up and minimap ticks cannot be seen from the normal create path.
Fix: a finding owns the endpoint of every request it names (rule in `map.md` §19): its origin's row (`Origin::history_row` reads `#N` and, for a history row, `Proxy #N` / `Logger #N`; `Recast #1` and `Job #4` name no row) and the rows its exchange evidence was copied from (`FindingPlace::evidence`, at most 8 a finding), each distinct endpoint once; the host only when none of them is recorded. The graph's finding → request edge reads the same helper. Tests core `owners_read_a_proxy_origin_and_every_evidence_row`, `a_proxy_finding_links_to_its_request`, engine `a_proxy_finding_owns_its_endpoints_not_the_host` (owner badge on the endpoint, the host only its collapsed roll-up).

### QA-2222: pivot "requests under /missing (4)" opens Traffic filtered on the whole host   [fixed]  severity: major
Item: U8   Build: 43ede728
Steps: 1. Select `/missing` (4 requests) on 127.0.0.1:18081. 2. `.` → `→ requests under /missing (4)` → Enter.
Expected: Logger shows the 4 requests (like `t`, which writes `host:… port:… path:/missing`).
Actual: Logger filter is just `host:127.0.0.1`, `41464 of 41476` rows. The count promised does not match what opens.
Fix: one builder, `HistoryFilter::requests_under(hosts, port, path)` (with `also_hosts`, `to_query`, `logger_text`), used by `map.show_in_traffic`, the engine's endpoint pivot (counted with the very same query) and every pivot's Logger text; the Map widens a path row's pivot to every traffic name the row counts (`ToolView::adjust_pivots`, the count then the row's). The card's U9 "in Traffic" row should go through `Target::surface_filter`. Tests `requests_under_a_path_opens_what_it_counts` (count = rows opened), `requests_under_a_path_opens_what_show_in_traffic_opens`.

### QA-2223: tour step 2 reads "palette › Confirm previews it"   [fixed]  severity: minor
Item: U8   Build: 43ede728
Steps: first visit to the Map, press Enter through the tour. Step 2: `→ opens a row, ← closes it; palette › Confirm previews it.` The `{nav.confirm}` placeholder does not resolve to `Enter` in `[map_tree]` (the status line does say `Enter preview`). Expected `Enter previews it`.
Fix: the step names `{nav.confirm@map_tree}`, the tree's own key, so it reads `Enter previews it` wherever the tour comes up (`[tutorial]` binds Enter while it shows). Test `the_map_tours_preview_key_is_the_trees`.

### QA-2224: paths merged from two origins on one port are not sorted together   [fixed]  severity: minor
Item: U8   Build: 43ede728
Steps: traffic to `127.0.0.1:18082` and `localhost:18082` (`/bbb` only via localhost; `/q`, `/static/a.css`, `/x/y/z`, `/xx/y` via 127.0.0.1). Actual order under `18082 http`: `/`, `/a/b/c/d`, `/aaa`, `/q`, `/static/a.css`, `/x/y/z`, `/xx/y`, `/bbb`. Expected `/bbb` after `/aaa` (one sorted list per service, §3.1/QA-2208).
Fix: merged path groups sort as the site map sorts one origin's children (rooted first, natural order). Test `merged_paths_sort_as_one_list`.

### QA-2225: the useful part of a detail is cut first: `unseen · ffuf import 403` and `filtered`   [fixed]  severity: minor
Item: U8   Build: 43ede728
Steps: ffuf import (source `ffuf import`), Map at 100/120/160 columns (label area 39/40/45). Actual: `/admin  unseen · ffuf import …` (120, 160 with minimap) or `unseen · ffuf import 4…`: the status is lost, which is the one thing the row carries (the block is empty on an unseen row, so there was room). Likewise service `443 https  not browsed · filtered` loses ` · filtered` (warn) without an ellipsis at 120. Expected: cut the source word first, or use the empty block cells.
Fix: both. An unseen row's detail may use its empty block cells and, still short, cuts the source word before the status (`unseen · ffuf im… 403`); a `warn` note (`filtered`, `shared name`) is kept and the detail before it cut while the detail keeps 4 cells. Test `details_keep_the_status_and_the_filtered_note` (120 columns).

### QA-2226: `r` on a path row or on a traffic-only service says "Select a service in Target › Services first"   [fixed]  severity: minor
Item: U8   Build: 43ede728
Steps: Map, select a path row (or `18081 http` of traffic-only host 127.0.0.2), press `r` (the status line advertises `r run`). Actual: toast above; there is no Target › Services under the lens, and a traffic-only service has no Run at all (the right-click row says `for a scanned service` only on paths). Expected: wording for the Map (`Run needs a scanned service`) and the hint not advertised where it cannot work.
Fix: under the Map `r` on a path under a scanned service opens that service's Run ▸ (a path row now pins its scanned service, so the right-click menu has the Run rows too), on a scanned host the host's menu; on a traffic-only row it toasts `Run needs a scanned service · scan or import this host first`, and the status line drops `r run` there. Test `run_on_a_path_acts_on_its_service_and_says_what_is_missing`.

### QA-2227: pivot menu on the root path `/` has an empty name   [fixed]  severity: minor
Item: U8   Build: 43ede728
Steps: select `/` under 18081, `.` or right-click. Actual: title `Pivot · ` and row `→ requests under  (500+)` (two spaces). Other paths read `Pivot · /missing`.
Fix: the root row's node is the endpoint `/` (an empty path also titles `/`), so the menu reads `Pivot · /` and `→ requests under / (N)`, N the root's own rows (QA-2204). Tests `the_root_rows_node_is_slash`, core `requests_under_a_path_opens_what_it_counts`.

### QA-2228: a TLS service from nmap is labelled `18443 http`   [fixed]  severity: minor
Item: U8   Build: 43ede728
Steps: import nmap XML with `<service name="http" tunnel="ssl">` on 18443, also browsed over https. Map row: `18443 http  SimpleHTTP`; classic Services says `ssl/http`; spec §3.1 draws `443 https`.
Fix: HTTP over nmap's `ssl` tunnel reads `https` in the surface join (another tunnelled service `ssl/<name>`, as classic Services prints it); it joins the https origin on its port. Test core `a_tls_tunnelled_http_service_reads_https`.

### QA-2229: host marked `●` while its only service is `○`   [fixed]  severity: minor (may be by design)
Item: U8   Build: 43ede728
Steps: traffic to http://127.0.0.2:18081/foo, /foo/bar, /qux; include only `/foo` (`a`). Actual: host `● in scope` (card says `host · in scope`), service `○ partly in scope`, `/foo` `●`, `/qux` out of scope. A host that is fully in scope with a partly-in-scope only service reads inconsistently; Run on it would not ask for the host.
Fix (not by design): decision 2 has services read the tools' scope, but the service row used the proxy's CONNECT reading (`connect_status`, which takes the port as `https`, so the `http` rule never matched). Tools target a service's host, not its port (QA-310), so a service now reads its host's tools' reading (`×` still when an exclude covers the port): under this host it shows no marker, `/foo` none, `/qux` muted. Test `a_service_reads_its_hosts_tool_scope`.

### Map fixes confirmation (U8, build hexe-d0c836ea, tmux 80x24 and 160x45)
QA-2220..2229 re-tested by keyboard and mouse: all confirmed fixed. No new issues. Notes: the pivot row loads after about 3-5 s on a 100-row project (the menu shows `loading…` first); a 5k-request path shows `(500+)` (capped count) and opens all 5000 rows. Expand latency (key to screen, 5.1k requests): single expand 6-8 ms, expand-all 10-14 ms.

### QA-2250: a click on a card row could run the row that moved under the pointer   [fixed]  severity: major
Item: U9   Build: worktree-agent-abda7dfec8fd0b3ee
Fix (QA, `af0d4ae4`): card row hit targets carry the shown card's generation (`card::row_hit`); a click on a replaced card runs nothing and toasts `The card changed · click the row again`. Kept in the fix round; the reveal button (`mouse.map_reveal`) carries the same generation. Test `a_click_on_a_row_of_a_replaced_card_runs_nothing`.

### QA-2251: a refresh moved the selection to the neighbouring row   [fixed]  severity: major
Item: U9
Fix (QA, `af0d4ae4`): a re-read of the standing node keeps the selection on the same action, never the same index. Test `a_refresh_keeps_the_selection_on_the_same_row_not_the_same_index`.

### QA-2252: the opened exchange acted on the previous record while the next loaded   [fixed]  severity: minor
Item: U9
Fix (QA, `af0d4ae4`): `subject_loaded_mut`. Test `the_exchange_acts_only_on_the_record_it_shows`.

### QA-2253: the card shows param, cookie and note values in the clear   [fixed]  severity: major (orchestrator's decision, user to confirm)
Item: U9
Fix (fix round): values are cut to 24 chars and **masked** `••• (N)` (N = the value's full length) when the name sounds secret (`apprentice::observer::secret_name`: word parts of the name against the observer's secret-name list plus field spellings: password, pass, pwd, token, secret, session, sid, auth, key, csrf, jwt, … and `password`/`token`/`secret`/`csrf`/`session` anywhere in it), when the value looks like one (`observer::secretish`, the same bounded rule the Apprentice observer redacts by), for every cookie, and for a generic card's param-value and JWT rows. `map.reveal_value` (no default chord) or a click on the row's `click reveals` note shows them for the session (`click hides` masks again; at most 4096 remembered); the raw bytes stay where they always were (the preview, the exchange). Credential-store secrets never enter a card. Tests core `secret_values_are_marked_to_mask`, `secret_names_are_found_by_their_word_parts`; TUI `secret_values_are_masked_until_revealed`.

### QA-2254: capped Credentials, Params and Cookies counts read as exact   [fixed]  severity: minor
Item: U9
Fix (QA, `af0d4ae4`). Test `capped_sections_never_claim_an_exact_count`.

### QA-2255: `REPLAY_PATIENCE` cloned the whole site map on the UI thread   [fixed]  severity: major
Item: U9
Fix (fix round): rows that waited past patience for a map someone holds are put **into** a copy the engine makes on its blocking pool (`Tree::offload_replay` → `EngineHandle::replay_into_sitemap`, a `Sitemap` notice); only without an engine (tests) is the copy inline. The rows travel with the copy, so a Map build that grabs the new map at once cannot keep them out again (a first try that only rescoped and replayed after the answer livelocked in the tutorial run: rows 6–20 never reached the tree). Patience now counts debounce ticks only (a live row arriving is not a wait). Test `a_map_held_too_long_is_copied_off_the_ui_thread` (each tick under the frame budget, the map never copied on the UI thread).

### QA-2256: tutorial Map step 3 promised a dim unseen row the example project did not have   [fixed]  severity: minor
Item: U9
Fix (QA, `af0d4ae4`, reworded); fix round: the example project now files one tool-found path (`/backup`, ffuf 200) through the ordinary ffuf import, so step 3 has its original meaning again ("A dim row was found by a tool and nobody has requested it yet"). Practice task `unseen` added. Tests `the_example_projects_unseen_path_is_in_the_map_and_its_task_ticks`, the headless keyboard and mouse runs.

### QA-2257: cookie counts ran one substring search per cookie over the whole history   [fixed]  severity: major
Item: U9
Fix (fix round): counted from the **parsed** `Cookie` headers of a bounded sample (the host's newest 200 requests, heads only, read in chunks of 25 with a yield between, so an aborted card stops), `N+` when the sample did not cover the host; a cookie name in a query string no longer counts. Test `cookie_counts_read_cookie_headers_of_a_bounded_sample`.

### QA-2258: jobs past the newest 500, imports past 25 services and params past 64 distinct values read as exact   [fixed]  severity: minor
Item: U9
Fix (fix round): each is `N+` past its bound (`Param.distinct` is a `Count`). Test `many_distinct_values_are_a_lower_bound`, TUI `secret_values_are_masked_until_revealed` (`64+ values`).

### QA-2259: `map.forward` with nothing ahead toasted "Nothing to go back to"   [fixed]  severity: trivial
Item: U9
Fix (fix round): `Nothing to go forward to · back first`. Test `forward_with_nothing_ahead_has_its_own_toast`.

## U9 / resizable splits / follow-ups real-app pass (QA tester, build eff21e91, 2026-11-20)

### QA-2260: Map card, peek and drill-in results are not painted until the next input event   [fixed]  severity: major (the brief's "UI stall" wording makes it a blocker for U9 if the orchestrator reads it that way)
Item: U9   Build: eff21e91   Env: tmux, 120×40, Linux, release build, loopback site, 17k-row project
Steps: 1. Map lens, tree focused. 2. Press `Down` (or click a row) and wait 4 s without touching anything. 3. Look at the card column. 4. Press any key (`Esc`).
Expected: the card, its request preview and a drilled-in param card appear as soon as the off-thread read lands (ms).
Actual: intermittently (about one move in three; always for the preview) the previous node's content stays under the new context line until the next key: `Loading…` / `Loading #9…` for 10+ s, or the previous endpoint's `#3 · proxy · …` preview under `/account`; a service card showed the host card dimmed with `Loading…` on top and the previous request's preview. The next key paints the right content at once, so the data had landed (not a slow query; mouse motion and wheel do not repaint, keys do). Also the first card after start took > 5 s. Selection and context line move instantly (4–5 ms) so input is not blocked. No wrong-node run happened: Next rows ran only against the node named in the confirm (A3 below). Suggest: mark the frame dirty on `EngineNotice::Graph`/record-load replies (and when the card cache fills), not only on input.
Fix: the frame *was* redrawn (every notice sets `dirty`); what was missing was the **follow-up read**. The card asks for its card and its preview's record only from `Target::sync`, which ran after an action, a tick and some notices, but not after `EngineNotice::Graph` (the card's own answer: the landed card changes the preview's subject, so the record was asked at the next key: always for the preview, also for a drilled-in card) nor after the tree's `Surface`/`SurfaceRows`/`FindingsChanged` notices (the first card after start waited for the tree landing plus a key; an invalidation dropped the reply in flight and asked again only at the next key, the "one move in three" while live traffic or findings changed). `Target::on_notice` now syncs the card after **every** notice. Checked for the same fault: Proxy and Logger (`sync_record` after page/count/record notices, `sync_enrich` after Graph), Findings (each reply chains its follow-up), Oracle (`sync_render`), Scanner (detail record), Target Services/Contents (`sync` after their notices), the Graph view, the app's pivot menu (`refresh_menu` on its reply): none had it. Tests `a_moved_selection_paints_card_and_preview_without_input`, `a_drilled_in_card_paints_without_input` (whole app over a real engine, the example project, notices only: no key, click or tick after the move; both fail without the fix), `a_superseded_card_answer_never_paints_and_the_landing_asks_the_preview`.

### QA-2261: Jobs rows on a service card read `ffuf: ffuf: common paths`   [fixed]  severity: trivial
Item: U9   Build: eff21e91   Env: 120×40
Steps: run `ffuf: common paths` on a service; open that service's card (Jobs section). Jobs › tools lists it as `ffuf: common paths`.
Expected: `#1 ffuf: common paths  Nov 20 14:40 · done`.
Actual: `#1 ffuf: ffuf: common paths` (the card prefixes the tool name to a label that already carries it; `#2 u9tool: u9 spray` is fine because the label has no prefix).
Fix: the job row names the tool once (`job_text`: no prefix when the label already starts with `<tool>:` or `<tool> `). Test `a_job_row_names_its_tool_once`.

### QA-2262: a right-click menu's rows shift under the pointer when the pivot reply lands, so an immediate click can hit another row or a separator   [fixed]  severity: minor
Item: follow-ups (C2)   Build: eff21e91   Env: 120×40
Steps: right-click a Traffic row at (30,6), or a Findings row at (30,6); at once left-click the same cell.
Expected: the pointer opens on the menu's first actionable row and a click runs that row.
Actual: Map tree, Recast editor and Jobs menus are right (pointer on the first row, click runs it: `Already in scope`, `Set the target first`). Traffic and Findings open with `Pivot · loading…` at the pointer; when the reply is prepended the rows move down: the click ran `Send to Ritual` (second row; first is `Cast in Recast`) and in Findings landed on a separator. A fast click can run a row the user never saw under the pointer (same class as QA-2250; all rows here are harmless, nothing sends).
Fix: the row under the pointer is followed **by identity** across a refresh (`Menu::refresh` remaps `under_pointer`), so landed pivots grow the list upward; those that do not fit above the pointer scroll away behind `▴ n above` instead of pushing the row off it (`grown_above`, only rows a refresh added, so the open-time placement is unchanged). Each frame records which root row it drew where (`Menu::note_drawn` from `AppState::drawn`); after a refresh a row drawn where another (or nothing) was is *unseen*: its first click runs nothing and toasts `The menu changed · click the row again`; a hover counts as seeing it; a scroll marks nothing. **Slowness (3–5 s on `loading…`):** every pivot/card/focus derivation built the orchestration catalogue first, i.e. waited for a tool version-probe round (a cold or slow `--version` up to 3 s each, in sequence), even for a request or finding node that never shows an Orchestrate row; and a request's pivots loaded up to 300 whole findings one by one (each queued on the findings store's one connection) to read their origin. Now only a host or service node builds the catalogue, and it waits at most 400 ms (`ORCHESTRATION_WAIT`) for probes, which keep running on their own task and fill the cache; the findings come from one `FindingsStore::origins` query. Tests `pivot_rows_landing_never_move_the_row_under_the_pointer` (real engine, right press, then the reply), `a_refresh_keeps_the_pointer_row_and_new_rows_need_a_second_look`, `pivots_never_wait_on_a_slow_tool_probe` (a fake tool whose `--version` sleeps 5 s: a request pivot never probes, a host pivot answers under 2.5 s), `request_findings_come_from_one_origins_query`.

### QA-2263: the card of a traffic-only host has no Services section, and an unseen path's card is empty   [fixed]  severity: minor
Item: U9 (A1)   Build: eff21e91   Env: 120×40
Steps: 1. Project with proxy traffic to 127.0.0.1:18081/18082/18443 and no scan. 2. Map › host card. 3. Select `/admin` (ffuf-only, unseen) or `/api/v1/backup`.
Expected: §7.2 `Services N` (the tree synthesises three services from traffic); an unseen path says something (e.g. `Not requested yet · found by ffuf import`).
Actual: host card = Facts (Seen, Scope) + Next only, while the tree lists three services; the unseen path's card column is blank under its context line (no Facts, no Next, no hint).
Fix: a traffic-only host's card lists the tree's synthesised services as `Services N` (`443  https  not scanned · N requests`, each drills in); an unseen endpoint's card has `Facts` (`Source  found by <tool> <status> · not requested yet`, `Seen` first/last find from the discovered URL, `Scope`) and a Next row `request it · send to Recast` (new `PivotAction::SendUrlToRecast`, the discovered-URL table's own preloaded Send to Recast); an answer with no section at all reads `Source  nothing recorded here yet`. `map.md` §7.2 says so. Tests `a_traffic_only_host_lists_its_traffic_services`, `an_empty_answer_still_says_something`, core `an_unseen_path_says_who_found_it_and_offers_recast`.

### QA-2264: tutorial Map step 2 teaches expand on a host that is already open   [fixed]  severity: trivial
Item: U9 (A6)   Build: eff21e91   Env: example project, 120×40
Steps: tutorial chapters 1–3 by keyboard, then chapter 4. The example host is `▼` (open); step 2 says `→ opens a row; the ▶ arrow does too.`
Expected: a collapsed host (the step's own anchor description).
Actual: keyboard run: `→` on the open host completes the step with nothing visible happening; the second (mouse) run started from the chapter picker with the host collapsed, so the click on `▶` worked. The step's precondition depends on the tree state left by the first visit.
Fix: the step's setup already collapses the host (`act nav.top`, `act target.collapse`); it lost a race with the Map's **first open**: on a Map never shown, the chapter's `lens.map` sends the seeding build (which expands the host), the setup's collapse finds no row yet and does nothing, and the seed then lands open. A collapse asked for before the first open landed now wins over it (no seeding; a plain build supersedes the seeding one). Test `the_map_expand_step_starts_on_a_collapsed_host` (a never-opened Map with `Enter` on step 1 at once, then a visited and expanded one: both start step 2 on `▶`; fails without the fix).

### QA-2265: `+4975+ more` and `500+` on one card disagree   [fixed]  severity: trivial
Item: U9 (A5)   Build: eff21e91   Env: 120×40, endpoint with 5 000 requests; host with 600 findings
Actual: Requests rule/`these 500+ requests in Traffic` vs last row `+4975+ more` (tree's exact 5 000 − 25 plus a trailing `+`); Findings `500+` vs `+475+ more` (500 − 25). The Requests row is exact in the tree (5000), `N+` in the card; the `+more` row mixes both. Expected one basis (`+475+ more` or `+4975 more`).
Fix: one form: an exact remainder is `+N more` (the tree's exact count for Requests: `+4975 more`), a remainder past a bound is `more…` (the rule already says `500+`); on a tree node the Next row reads the tree's exact count (`these 5000 requests in Traffic`). Tests `a_capped_card_draws_within_the_frame_budget` (no `+N+ more`), `the_traffic_row_counts_like_the_tree`, snapshot `map_card_capped_160x45`.

### QA-2266: a live tip counted as shown while it was never drawn   [fixed]  severity: minor
Item: U9 (Q8 tips)   Build: eff21e91   Env: reported twice (the scan-done tip in an earlier pass, the intrusive tip in this one)
Actual: the tip's counter reached 3 without the strip being seen on screen. `offer_tip` counted a showing when the tip was *offered*: a tip closed by the next key of the same input batch, or hidden by an overlay or a modal, counted without any frame drawing its strip.
Fix: a tip counts as shown only when a frame drew its strip (`live_tip_drawn` reads the strip's `LIVE_NOTE`/`TIP_STRIP` note in `AppState::drawn`, once per showing). Test `a_tip_counts_as_shown_only_when_its_strip_was_drawn` (closed before a frame: 0; under an overlay: 0; drawn: 1; a second frame: still 1); the three-showings and Settings tests now draw each tip before answering it.

### Pass notes (no issue): U9 A1 to A6, B and C, build eff21e91
Races (A3, 16 + 6 trials, delay 0–0.4 s, plus 6 clicks during live traffic): the confirm named the node selected at the click, never the previous one; with a confirm open, clicks/keys on the tree are swallowed; out-of-scope confirm (`Cancel` default) and intrusive confirm (`Tab` then `Enter` to run) name host:port and the exact argv (stub `u9tool` logging argv); excluded rows disabled with reason and a click toasts it, no run; Send to Recast/Ritual from a card sent nothing (server log unchanged). Values: password/token/session/cookie `••• (N)`, reveal by click on the note and by palette `Reveal a masked value`, 10 kB value masked, ESC/bidi names escaped. Counts equal Traffic rows; 600 findings `500+`. Splits (drag, keys, Resize panes, turn) work and persist for Ritual, Jobs, Scanner, Findings, Map; Services ratio restored; Oracle layout kept; toggle on Oracle says `one pane here` and writes nothing. Map tutorial chapter, keyboard and mouse only, all 7 steps; dim `/backup` row present. Not tested: error state (a locked WAL DB did not fail reads), credential rows (`HEXE_KEYCHAIN=memory` is debug-only), 300 req/s (8 parallel loops gave about 30/s), forward after crumb back.

### QA-2270: a Map card's request counts stay at the first value when new traffic arrives   [open]  severity: minor
Item: U9 (A5)   Build: 1ba376af   Env: tmux 160×45, release build, loopback site, small project
Steps: 1. Map, select host `127.0.0.1` (tree `147`, card `these 147 requests in Traffic`) and service `18082` (tree 7, card `these 7 requests`). 2. Send 3 more requests through the proxy to 18082 (`curl -x … http://127.0.0.1:18082/zz1`). 3. The tree shows 150 / 10. Click the host and the service again, switch to Traffic and back, wait 10 s.
Expected: the card's Next row and Facts follow the tree (`these 150 requests`, `these 10 requests`).
Actual: the card keeps 147 / 7 for the rest of the session (a node never visited before shows the right count). `t` then opens Traffic with 150 / 10 rows, so the row's label is wrong. Same cause shows `this request in Traffic` on a service whose tree row says 7 when the card was cached before the traffic came.

### QA-2271: a cookie on the card reads `in 0+ requests` while it sits in the request the card lists   [open]  severity: trivial
Item: U9 (A5)   Build: 1ba376af   Env: 160/200×45, 16.5k-row project
Steps: 1. Select `/account` (request #13 is listed, with cookies `sid`, `theme`). 2. Read the Cookies rows.
Expected: `in 1 request` at least (small project: `in 1 req…`), or `1+`.
Actual: `sid ••• (18)  in 0+ requests`, `theme ••• (4)  in 0+ requests`. The sample of newest rows misses the old request, and `0+` contradicts the row above it.

### QA-2272: a host card's Next rows keep `needs nxc · not checked yet` for the whole session   [open]  severity: minor
Item: U9 (QA-2262 follow-up)   Build: 1ba376af   Env: 160/240×45; `nxc` on PATH is a stub whose `--version` sleeps 3 s (a slow probe, the case the 400 ms wait was added for)
Steps: 1. Start with the 16.5k project, Map, select host `localhost` (445 on it). 2. Read Next. 3. Wait a minute, select other nodes, come back; restart and wait 12 s before opening the Map.
Expected: after the probe ended (`nxc --version` is in the stub's log) the rows read `asks first` like the service card of the same 445 and like the host card of `fs01.corp.test` (opened later).
Actual: `nxc: host info · on 445  needs nxc · not checked yet` stays on `localhost`'s host card in both runs, while the 445 service card and fs01 show it ready. A tool that is installed looks missing; Run ▸ is not affected.

### QA-2273: a host with one imported service lists only that service on its card   [open]  severity: trivial
Item: U9 (QA-2263)   Build: 1ba376af   Env: 120×40, 21 proxy rows to 18081/18082/18443, then an ffuf import that added service 18081
Actual: before the import the card says `Services 3` (all `not scanned`); after it `Services 1` (18081) while the tree still shows three services under the host. Expected the traffic-only siblings stay listed.

### Pass notes (no issue): U9 confirmation, build 1ba376af (binary fresh: `request it` string present)
Paint timings (no input after the key; 20+ moves per size, 160×45 and 80×24, keyboard and mouse): selection/card/peek landed in 4 to 27 ms in every case (hosts, services, endpoints, unseen path, drill-in by click+Enter, back, with 6 traffic loops running: worst 806 ms once); first card after start 410 to 430 ms (16.5k rows); no `Loading` left at 4 s, no case needed a key. Resize (100×30, 160×45, 120×40, 80×24, 60×15): reflow 4 to 27 ms, card present. QA-2262: right-click Traffic/Map/Recast/Jobs: pivots `loading…` gone in 29 ms (was 3 to 5 s); Traffic click at 0 to 400 ms ran Send to Recast (the row under the pointer); Findings click at 50 ms and 400 ms toasts `The menu changed · click the row again`, runs nothing; a click 1 ms after the right-click (before any frame, not human) opened `New finding` (F-700 created). QA-2263: traffic-only host lists services, unseen path says `found by ffuf …` and `request it · send to Recast` opened Recast #5 `GET /admin` (target not set); server log unchanged. QA-2261, 2265 (`+4975 more`, `500+`/`more…`, `these 5000 requests`), 2264 (collapsed host, all 7 Map steps by keyboard + click) confirmed. QA-2266: intrusive tip drawn once (shown = 1); a Map tour hides it until closed. Safety: 8 click races between services (confirm named the selected service 8/8), excluded host refused with toast, out-of-scope + intrusive confirm Cancel default (Enter cancelled, nothing run), masked values + palette reveal work. No panic, terminal intact. Not retried: reveal by clicking the note.

## Second playtest (2026-11-20 run 2, build 2782a19e): trust and tools fixes

Report: `hexe-playtest/2026-11-20-run2/playtest-report.md` (§2 Top 10, §5 R1–R22). One entry per finding; `fixed` entries name the test.

### QA-2350: Tier 2 approval is blind; leaving the lens denies silently   [fixed]  severity: major
Repro (R1, R6, Top 1/5): MCP `send_request` POST with a body → the window, inbox and `Enter` show method and URL only; `Ctrl+G t` from the lens denies the request with no toast.
Cause: `PendingConfirmView` carried method + URL only (the handoff record keeps no body by design, §2.1); leaving the lens denied in `select_tool` with nothing in between.
Fix: the confirm queue keeps the exact request bytes (memory only, never in `handoffs.jsonl`) and their SHA-256. The pending Send/Check card shows `request  N B · exactly as it will be sent`, the start line, up to 10 header lines (credential values `••• (N B)`, `[ Show values ]` reveals), the first 240 body bytes escaped and `… N more bytes`; `[ View request ]` opens the whole request read-only in a dialog stacked above the window/lens (viewing denies nothing). Approve/Run/`y` call `approve_shown(id, digest)`: the engine approves only when the digest is the shown request's. Leaving the lens with a request pending asks first (`Leaving denies 1 pending request`, `[ Leave ] [ Stay ]`, Stay default; the spec's "leaving denies" rule kept, §3.3); a deny by hiding/leaving toasts the request (`Window hidden · denied POST https://…`) and the activity line names why (`denied POST … (#3) · denied · lens left`).
Tests: `apprentice::request_view::tests::*` (rows, masking, escapes, `… N more`, hostile input), the window/lens snapshots with the request rows, `tools::apprentice::tests::engine::leaving_the_lens_*` (asks, Stay keeps it, Leave denies + toast).

### QA-2351: an agent `run_check` on a GET ran unasked and was logged "approved"   [fixed]  severity: major
Repro (R5): `run_check reflected-input` on a GET row → five probes, the card's Did line `run_check · approved`.
Cause: `holds_check` followed the send policy (only mutating methods confirm, spec §13 item 6 left open); the Did line printed `approved` for every `Ran` check.
Fix: `[apprentice] confirm_checks` (default **true**): every agent check waits for `[ Run ]` (a check sends many probes; stricter is safer); `false` restores the method rule, and such a check reads `run_check · ran · no confirm needed at Tier 2`. `confirm = "none"` still holds nothing. Cage view and window copy say checks are held. Docs: CONFIG.md, config.default.toml.
Tests: `engine::apprentice` hold tests (GET check held by default; unheld with `confirm_checks = false`).

### QA-2352: a service action on the in-scope `localhost:9443` announced "Out of scope · 127.0.0.1 is not in scope"   [fixed]  severity: major
Repro (R3): include rule `https localhost port 9443`; Map › localhost › 9443 › `curl -I {origin}/` → "127.0.0.1 is not in scope. The action targets that name; only localhost is in scope" over `https://localhost:9443/`; Jobs `r` → "Not in scope: localhost:9443/tcp".
Cause: `prepare` checked the host's recorded address as a target even when the argv carries only the name; the dialog then called the address "that name".
Fix: an address the argv does not carry, of a host whose name is in scope, is no longer a target (an *excluded* address still blocks); an argv with `{ip}` keeps it. The dialog says "The command connects to that address" when the out-of-scope target is an address. Tool scope stays host-level (QA-310).
Test: `actions::tests::scope_gate_checks_ip_and_hostname` (name-only argv in scope; `{ip}` argv asks; excluded address blocks).

### QA-2353: "nothing was imported, applied or sent" right after an agent GET was sent   [fixed]  severity: minor
Repro (R4): stand-in model `send_request` GET (no confirm needed) → window footer `no handoff · nothing was imported, applied or sent`.
Fix: the closing line counts the exchange's sends that went out without a card: `no handoff · 1 request sent · nothing imported or applied`.
Test: `apprentice::prompt_tests::an_exchange_that_sent_a_get_says_it_was_sent`.

### QA-2354: the Tier 2 window/lens copy promised only mutating sends wait   [fixed]  severity: trivial
Part of QA-2351: the cage view reads "holds every state-changing request and every check for you" while checks are held; the window's intro names checks.

### QA-2355: a deleted credential let an old job re-run with an empty secret   [fixed]  severity: major
Repro (R9, Top 8): run a `{creds.file}` action, delete the credential, `r` on the finished job → the tool got an empty secret file.
Cause: `rerun_request` re-used the live job's own request, whose secrets S6 wipes to empty strings once the job ends; `unattached_credential` saw the arguments "covered" and delivered the empty secret. Delete, rename and an unavailable keychain all hit the same path (the secret was never read again).
Fix: a job that ran with a credential (or a session) is never re-run from its copy: `JobError::SecretNotKept` (`job N used credential «cred:x», whose secret is not kept after a run · run its action again from the Map or Services`); the action path reads the keychain again and refuses a deleted/renamed/unreadable credential as before.
Test: `tests/jobs.rs::a_finished_credential_job_is_never_rerun_with_its_wiped_secret`.

### QA-2356: upstream TLS errors were library text; a client refusing HEXE's certificate left no trace   [fixed]  severity: minor
Repro (R12, R13): `Other(OtherError(CaUsedAsEndEntity))`, expiry in UNIX seconds, `InvalidContentType`; curl without `--cacert` → nothing in HEXE.
Fix: `net::tls_words` classifies the handshake error (self-signed, CA used as a server certificate, expired, not yet valid, wrong name, unknown issuer, revoked, not TLS at all, protocol/cipher mismatch) and the error reads `TLS handshake with H failed: <plain words> · to test it anyway: Settings › Proxy › Verify upstream TLS (…)` with `details: <raw, ≤200 chars>` on a second line. A client refusing HEXE's certificate: a warn toast at most once a minute (`Client refused HEXE's certificate · host:port`) and a counted status chip `TLS ✗ N` (wide: `TLS: client refused our cert · N`); the ProxyError notice now carries the host.
Tests: `net::tls_words::tests::*`. Left: a per-host verification exception and an "upstream verification off" indicator (R12's second half; a settings change, not a wording one).

### QA-2357: custom `[tools.<id>]` were never offered in Run a tool; missing tools were found out four steps late   [fixed]  severity: major
Repro (R2, Top 2/10): `[tools.curlhead]` loads and lists in Settings › Tools; Jobs `n` offers nmap/ffuf/subfinder only (both shells).
Fix: Jobs takes the config's `[tools.*]` (`config_applied`) into its registry and form; they follow the built-ins as chips (S3: ad-hoc Tools-tab tools, `{target}` typed), go through the same review → scope confirm → argv dialog (always asks). The startup availability probe now covers the form's tools too (`ActionRegistry` records them; no action added), and a tool it did not find is marked `✗` on its chip with the install hint in the help line; Review refuses it at once.
Tests: `tools::jobs` form tests (custom tool listed, missing tool refused before the confirm).

### QA-2358: `Tab` in the Add credential form left the form for the rail   [fixed]  severity: major
Repro (R10): lens shell, Add credential, `Tab` → the label kept receiving text (focus went to the rail and handed keys back to the form's Label field).
Cause: the rail took `Tab` whenever the tool's pane focus was at its last pane, whatever had focus inside it.
Fix: a text-input-led chain (any form field, a filter) keeps `Tab`/`Shift+Tab`.
Tests: `tools::target::tests::playtest2::tab_and_shift_tab_cycle_every_field_of_every_form` (Credential and Scope rule forms, both shells), `the_run_a_tool_form_keeps_tab`, `the_secret_field_is_masked`.

### QA-2359: `hexe launch` exited 0 in silence when the terminal could not open a window   [fixed]  severity: minor
Repro (R16): a `kitty` that prints an X11 error and exits 1 → no output, exit 0.
Fix: the terminal's stderr goes to `<cache>/term/<term>.launch.log`; `hexe launch` watches it for 800 ms: an immediate non-zero exit prints `kitty exited at once with status 1; no window opened`, what it said, and that HEXE runs in place; exit 1. A terminal still running, or exiting 0 after forking (`kitty --detach`), stays detached.
Test: `launch::tests::a_terminal_that_exits_at_once_with_an_error_is_reported`.

### QA-2360: a model that never answered got "try a narrower question" after 120 s   [fixed]  severity: minor
Repro (R8, Top 7): endpoint accepts TCP, sends nothing → `Stopped · no answer within 120 s · try a narrower question`.
Cause: the reply head is awaited under the answer budget only (the driver's head timeout is the answer timeout, so a slow local model can still think); the stop could not tell "no reply at all" from "a long answer".
Fix: when the budget runs out before any reply head: `The model server at <host:port> did not answer in 120 s · check the model server, then ask again (↑ recalls it)`. Left: a `[ Try again ]` button in the window (the prompt keeps the question; ↑ recalls it).
Test: `apprentice::driver::run_tests::a_server_that_never_answers_is_named_not_the_question`.

### QA-2361: the Run a tool target accepted a sentence   [fixed]  severity: minor
Repro (R15): a typed sentence became "In scope: d a GET to https://…". Fix: Review refuses a target with whitespace (`One target, no spaces`). Test: jobs form test.

### QA-2362: no keychain: a raw, cut D-Bus error and a dead `+ Add`   [fixed]  severity: minor
Repro (R11, Top 9): `! Keychain unavailable · zbus error: org.freedesktop.DBus.Error.ServiceUnknown …` cut; `+ Add` click does nothing.
Fix: a session bus without a Secret Service reads `! Keychain unavailable · no Secret Service is running` with lines naming gnome-keyring, KeePassXC (Secret Service on) or KWallet; greyed buttons keep a hit region and their action toasts why (`Keychain unavailable · …`). Test: creds status tests.

### QA-2363: the cage view's Tools line omitted memory and task tools   [fixed]  severity: trivial
Repro (R20). Fix: the line lists what the main thread is offered (tier, memory mode, tasks) via `tools::offered`. Test: lens cage snapshot.

### QA-2364: an empty second `send_request` line per send in the activity log   [fixed]  severity: trivial
Repro (R21). Fix: a row with neither detail nor result (a held tool's plain return) is not drawn. Test: lens activity snapshot.

### QA-2365: Oracle "unreachable" for a server that answered 404; the reason cut with room to spare   [fixed]  severity: trivial
Repro (§3.5, R18 part): a non-interactsh HTTP server → `registration rejected: not found`; a closed port → `…Conne…`.
Fix: a 404/405 on `/register` reads `not an interactsh server (POST /register answered 404): check the Oracle server address` under the headline `Oracle server answered, but is not an interactsh server`; the reason wraps onto two lines instead of being cut at 70 cells. The off state names Settings › Oracle next to config.toml (§3.5).

### QA-2366: the Chromium renderer created `~/.config/chromium/Crash Reports/`   [fixed, not run here]  severity: trivial
Repro (R22). Fix: `XDG_CONFIG_HOME`/`XDG_CACHE_HOME` point inside the profile's temp dir for the browser process (crashpad follows them, not `--user-data-dir`). Behind `render-chromium`; compiled, not run on this box (no Chromium).

### QA-2367: `--print-default-config` claimed the build lacked renderers it had   [fixed]  severity: trivial
Repro (R17). Fix: the `[render.renderer]` comment names which renderers every build has and which cargo feature brings the others, instead of a fixed list.

### QA-2368: services seen only in traffic cannot run `[[actions]]`   [left]  severity: minor
Repro (Top 10, §3.3): Map › traffic-only service → `Run ▸ · for a scanned service`.
Left: an action needs an asset-store host/service (their ids carry the job's results and imports back to the Map); a synthetic one would attach results nowhere. Owed: a store `record_traffic_service` (marked `from traffic · not scanned`) that the Run ▸ menu calls first, then the ordinary confirm path.

### QA-2369: an agent check that matched left no scan task or issue   [fixed by QA-2402]  severity: minor
Repro (R7). Left: wiring agent `run_check` reports into the Scanner tasks/issues store is a Scanner change (task records, issue → finding), not a wording one; the card shows the verdict and the probes are attributed rows in Traffic.

### QA-2370: Restart proxy retried the old port after Listen address changed   [left]  severity: minor
Repro (R14). Left: the listener address is read at engine start; applying it on restart is a proxy/config-apply change in the startup config path, which another engineer owns this round.

### QA-2371: Map lists a refused port and a plain-HTTP port as `https` services; calibration paths as endpoints   [left]  severity: trivial
Repro (R19). Left: the surface tree derives services from the requested scheme; fixing it needs the response outcome in the derivation (U9 follow-up).

### QA-2372: remaining truncations (`see Too…` browser toast, `Appren…` source column)   [left]  severity: trivial
Repro (R18 rest). Left: column widths and the browser toast are shared table/toast layout (the other engineer's table work); the Oracle one is QA-2365.

### QA-2373: no CA hint for command-line clients; no palette CA action; out-of-scope CONNECT intercepted   [left]  severity: minor
Repro (§3.1). Left: walkthrough copy and a passthrough setting for out-of-scope CONNECT are onboarding/proxy features beyond this round; the TLS chip of QA-2356 now points at a refused certificate.

### QA-2320: a corrupt `config.toml` locks the user out at startup   [fixed, playtest 2026-11-20 #6/B1]  severity: major
Item: playtest   Build: 1ba376af   Capture: `130-corrupt-config`
Steps: 1. Put an invalid table header in `config.toml` (`[[[ui`). 2. `hexe --project X`.
Expected: HEXE starts on defaults and says which file and where.
Actual: `hexe: config error: …config.toml:1:4: invalid table header` / `fix the file, or start with --config-dir …`, exit 1; the same for `keymap.toml` and `theme.toml`.
Cause: `main` loaded the config strictly (`config::load`) and exited on any `ConfigError`.
Fix: `config::load_lenient` puts only the broken file on its built-in defaults (`Config::broken`, `broken_sources`; the others still apply) and never touches it. `main` prints the error to stderr and goes on (hard refusal only for broken *built-in* defaults, a build bug; nothing else is unsafe to guess, since every default is the conservative value: loopback listener, TLS verify on, Apprentice/Oracle off). The first frame opens `Config file not loaded` (file, line:column, what HEXE did, how to fix or reset) with `[ Open Settings ]` / `[ Continue with defaults ]`; Settings gets the error as its failure banner (`The built-in defaults are in use`) and Problems lists every broken file. No write reaches a file that does not load: `write_values`/`write_layout` refuse it (`does not load …; nothing written`), Settings' own dry-run rule already did (only the fixing edit passes), and the walkthrough/first-start writes are skipped while `config.toml` is on defaults. The watcher sends `ConfigEvent::Partial` (the lenient config) with an error; the app applies it only when its broken files are ones already on defaults, so fixing `keymap.toml` applies while `config.toml` is still broken, and a good file that breaks at runtime still keeps the last good config. A fully loading reload ends the notice (`config.toml loads again · applied`).
Test: `config::tests::lenient_load_puts_only_the_broken_file_on_defaults`, `lenient_load_reads_from_disk_and_never_touches_the_file`, `background_writes_are_refused_while_config_toml_does_not_load`, watcher `bad_edit_is_reported_and_not_applied` (Partial), `app::config_notice::tests::*` (dialog, Open Settings, Continue, partial-reload rule), `tests/config_cli.rs` (`broken_config_is_reported_and_startup_goes_on_on_defaults`, keymap), pty `tests/pty_config_broken.rs` (dialog on the first frame, Esc continues, file byte-identical, fixing it reloads; Open Settings shows the reason).

### QA-2321: the pivot menu leads with "→ Cast in Recast", which does not cast, and lists Send to Recast again   [fixed, playtest 2026-11-20 #7/B5]  severity: minor
Item: playtest   Build: 1ba376af   Capture: `051-pivot-menu`
Steps: 1. Traffic, select a row, `.`.
Expected: each command once, under its palette title.
Actual: `Send` group `→ Cast in Recast` / `→ Send to Ritual` / `→ Open in Comparer`, `Scan` group `→ Open in Recast (for insertion points)`, then the row menu's `Send to Recast Ctrl+R`, `Send to Ritual`, `Send to Comparer (request)`: Recast three times, Ritual and Comparer twice, and the top row's name implies it sends.
Cause: the graph pivots (core labels) were prepended to the tool's context menu with no regard for the rows it already had; `RevealInsertion` only opens Recast too (QA-1242).
Fix: core labels are the action titles (`→ Send to Recast`, `→ Send to Comparer`); `menu::pivot_equivalent` maps a pivot to the plain action it is, and `pivot_entries_for` (used by `AppState::build_menu`) drops a pivot whose equivalent the menu already offers or an earlier pivot listed. The Graph view's pivot-only menu keeps one Recast row.
Test: `menu::tests::pivots_never_repeat_a_row_the_menu_already_has`; `menu::tests::assert_each_action_once` now runs on every menu a test builds through the app (no two enabled rows run the same action; a pivot row with an equivalent is named by its title); `target::tests::graph_view` follows the new label.
Audit (same item): every menu a test opens through the app now runs `assert_each_action_once`; it found one more: the Recast bench group menu's item section listed `Ungroup all…`, which ran `recast.group_delete` again (the same command as `Delete group…` above it). Dropped (`tools/recast/group.rs::bench_menu`, recast.md §B.5 as-built line); snapshot `recast_group_bench_menu_160x45` updated. No other menu in the suite repeats an action.

### QA-2322: the Apprentice's `cook_recipe` refuses every real model: it cannot know the ops' argument names   [fixed, playtest 2026-11-20 #8/B6]  severity: major
Item: playtest   Build: 1ba376af   Capture: `090-apprentice-answer`
Steps: 1. Built-in local model, Tier 1. 2. Ask for a URL-encoding recipe.
Expected: a Recipe card.
Actual: two refusal cards, `step 1 (URL encode): unknown argument "input"` and `"value"`: the model passed the text to encode, and its schema said only `args: object`.
Cause: the `cook_recipe` schema listed no op ids, arguments, types or defaults; the refusal named only the bad key; `op` spellings other than the registry's kebab-case were unknown; and a key written next to `op` (outside `args`) was silently dropped by serde.
Fix: the schema is generated from `ops::REGISTRY`: `op` is an enum of the ids and the `steps` description lists every op with its exact arguments, types and defaults plus the no-input rule (bounded by `MAX_COOK_SCHEMA_BYTES`, 8 KiB). A step that does not build is `ToolError::BadStep` whose text names the op's real arguments, says a recipe holds no input, and gives one corrected step built from the defaults (the refusal card shows it as its instead line). `canonical_op` reads `url_encode`/`URL-Encode`/`url encode` as `url-encode` and the recipe stores the canonical id (the op-id spelling open item, for the Apprentice tool); a key next to `op` is moved under `args` (`RecipeStepArg::extra`, flattened) and checked there, a key given twice is refused, `-` in an argument key reads as `_`. Unknown arguments are still refused, never dropped. Nothing changes about the card: HEXE builds it from the tool result and it waits in state `new` for the user's Import.
Test: `apprentice::tools::tests::a_refused_step_names_the_real_arguments_and_a_working_example`, `both_op_spellings_are_read_and_the_canonical_one_is_written`, `an_argument_next_to_op_is_checked_never_dropped`, `the_cook_schema_lists_every_op_and_its_arguments_within_its_bound`; scripted model `apprentice::driver::run::tests::a_model_recovers_from_cook_recipe_errors_from_the_text_alone` (round 1 `url_encode` + `args.input`, round 2 `value` next to `op`, round 3 built only from the first error's `Corrected step:` text → two refusal cards then one Recipe card in state `new`, canonical `url-encode` in the share string).

### QA-2323: the built-in model cannot be switched on from Settings: endpoint and model each wait for the other, Start is palette-only   [fixed, playtest 2026-11-20 #9]  severity: major
Item: playtest   Build: 1ba376af   Captures: `086-settings-endpoint-catch22`, `087-settings-model-catch22`
Steps: 1. Settings › Apprentice, no `[apprentice]` keys. 2. Enter `Model endpoint` = `http://localhost:11434/v1`. 3. Or enter `Model` first.
Expected: either field saves; a way to find the model id and to start the Apprentice from Settings.
Actual: each field shows `[apprentice] endpoint is set without model; the built-in model stays off` (or the reverse) and is not saved; no model list; Start only in the palette; the user hand-edited `config.toml`.
Cause: `ApprenticeConfig::problems` reported the half-set pair as a loader warning, and Settings refuses any write that adds a loader warning (§5.1), so neither field could be saved first. Settings had no model discovery and no server rows.
Fix: the half-set pair is no longer a warning; `ApprenticeConfig::setup_note` (`needs a model` / `needs an endpoint`) is shown muted under the Model row. `[ Test connection ]` asks `ApprenticeApi::test_connection` (new; a `DriverConfig` with the endpoint even without a model) which runs `probe_models` off the UI thread: `endpoint::check` policy (loopback, or remote with `allow_remote` *and* this session's consent; HEXE's own listeners refused), the key only where a round would send it, the CA file, then `HttpTransport::list_models` (`GET <prefix>/models`, one fresh connection, 256 KiB cap, OpenAI `data[].id` or Ollama `models[].name`, at most 32 ids of ≤128 printable bytes), 10 s bound; answered by `ApprenticeNotice::ModelsProbed`. Each listed id is a `[ Use <id> ]` row that writes `[apprentice] model` through the normal Settings write. `Server` rows `[ Start · Tier 1, read-only ]` / `[ Start · Tier 2, scope-caged send… ]` / `[ Stop ]` run `apprentice.start` / `apprentice.start_tier2` / `apprentice.halt`; Tier 2 asks first (Cancel the default). No secret goes to `config.toml`.
Left: the API key row still says `set the model endpoint first` until both endpoint and model are set (its keychain account comes from the driver config, which is off while half set up); enter the key after the model.
Test: `config::tests::endpoint_and_model_come_together` (no warning, the note); `settings::tests::model_setup::*` (endpoint first, model first, Test connection + mouse pick writes the model, a failed test says why, a stale answer is ignored, no endpoint asks for it and sends nothing, server rows run the palette actions and Tier 2 asks with Cancel default); core `driver::http::tests::list_models_reads_both_shapes_and_keeps_the_rules`, `parse_models_is_bounded_and_never_panics`; engine `test_connection_lists_models_and_keeps_the_endpoint_rules` (a remote endpoint without consent never dials).

### QA-2324: `recast.json` keeps full response bodies: one 20 MB response left an 11 MB file re-read on open   [fixed, playtest 2026-11-20 #10/B9]  severity: minor
Item: playtest   Build: 1ba376af   Capture: none (file size seen on disk)
Steps: 1. Cast a request whose response is 20 MB (truncated to 8 MB for the UI). 2. Quit. 3. `ls -l <project>/recast.json`, reopen.
Expected: the project file stays small; the attempt still shows its response.
Actual: an 11 MB `recast.json` (base64 of the 8 MB in memory), parsed again on every open.
Cause: every `HistoryItem`/`Hop`/draft response was serialised whole; the attempt did not remember its history row, so nothing could be referenced instead.
Fix: attempts record their history rows (`HistoryItem::history_rows`, filled from the send's `history_ids` in `SendOutcome::with_rows`). `recast_file::encode` writes `recast::compact::compact(set)`: a response is kept whole only up to `INLINE_RESPONSE_MAX` (64 KiB) within `INLINE_RESPONSES_TOTAL` (4 MiB per file, newest attempts first); any other keeps its head (≤16 KiB) plus `NotKept { len, row }`. Recast reads the body back from that row off the UI thread when the attempt is shown (`Recast::read_back` → `load_history` → `RecastTab::restore_response`, cut to `UI_RESPONSE_CAP`); a muted line above the response says `⋯ body in/reading Traffic #N` meanwhile and `⋯ body not kept` (honestly) when no row exists or it is gone; the rule's size is the whole response's. Loading stays off the UI thread (unchanged). The file stays version 2: an older v2 file with inline bodies loads as it is and is written compact on its next save.
Test: `project::recast_file::tests::a_20_mb_response_is_kept_by_reference_and_the_file_stays_small` (file < 16 KiB, decode < 1 s, marker row/len, read-back restores), `an_older_v2_file_with_inline_bodies_loads_and_saves_compact`; `recast::compact::tests::*` (head + reference, newest kept within the budget, odd bytes never panic); TUI `tools::recast::tests::a_response_kept_by_reference_is_read_back_from_its_history_row` (a real engine's history row, the saved-and-reloaded attempt shows `body in Traffic #N`, then the whole body after attach).

### QA-2325: the Type column header is not click-to-sort while Status/Path/Size are   [cannot reproduce, playtest 2026-11-20 B8]  severity: trivial
Item: playtest   Build: 1ba376af   Capture: `141-sort-click`
Steps: 1. Traffic (lens), header `# Path▲ Status Size Type`. 2. Click `Type`.
Expected: sorted by Type (`Type▲`). Actual (report): nothing happens.
Cause: not found. `HistoryColumn::Mime` is sortable (`table::sort_column`) and `lens_list::render_header` records a sort target for it like for the others; at 100, 160 and 200 cells a click on every cell of `Type` sorts, as do Status, Size and Path.
Left: no code change; a regression test now clicks every cell of every sortable label at three widths, so a later break shows. If the playtester's click landed on the list│exchange gutter cell right of `Type` (a drag handle), that is by design.
Test: `tools::proxy::lens_tests::every_sortable_header_sorts_on_a_click_including_type`.

### QA-2326: the example project's empty Jobs table advertises `n runs nmap…`; only the toast after `n` says external tools are unavailable   [fixed, playtest 2026-11-20 honourable mention]  severity: minor
Item: playtest   Build: 1ba376af   Capture: `072-run-tool`
Steps: 1. Open the example project. 2. Jobs: the empty state reads `No jobs yet · n runs nmap, ffuf or subfinder on a target`. 3. Press `n`: toast `External tools are unavailable in the example project`.
Expected: the empty state tells the truth before the key is pressed.
Cause: the Jobs table's empty lines were static.
Fix: `ToolView::example_project` (already called for every tool when the example starts) sets `Jobs::example`; the table's empty state is then `No jobs in the example project · External tools (nmap, ffuf, subfinder) are unavailable here: nothing leaves this machine · In your own project {jobs.new} runs one; you see the exact command first`. The refusal itself is unchanged.
Left: in a user's own project with no tool installed the empty state still says `{jobs.new} runs nmap…`; the Run form names what is missing (the availability probe runs per tool when the form opens), so a cheap always-true empty state needs that probe's result first (follow-up).
Test: `tools::jobs::tests::the_example_projects_empty_state_tells_the_truth`.

### QA-2327: a corrupt project database silently drops all prior flows, with no backup or recovery offer   [fixed, playtest 2026-11-20 B7]  severity: major
Item: playtest   Build: 1ba376af   Capture: `131-corrupt-db`
Steps: 1. Overwrite the project's `history.sqlite` header with garbage. 2. Open the project.
Expected: the damaged file is kept, the user is told where, and HEXE goes on.
Actual: history in memory and `Assets in memory only (database unavailable) · see log`; the 12 earlier flows are gone from the list with no word about the file, and the next start fails the same way (every new flow of the session is lost too).
Cause: `open_history` treated a corrupt file like any open error: memory fallback, a toast, the file left in place.
Fix: on `HistoryError::Corrupt` (`is_corrupt`; never for a locked, foreign or newer-schema file) the engine moves the file aside with `history::set_aside_corrupt` (`history.sqlite.corrupt-<unix seconds>`, a `-N` suffix if taken, its `-wal`/`-shm` moved under the same name so a fresh database never replays an old WAL; never deleted), opens a fresh database at the path (findings and assets, which share the file since F5, open on it too), and sends `EngineNotice::HistorySetAside`; the app shows `Project database was damaged`: nothing deleted, the kept path, what happens now, and the `sqlite3 .recover` hint (a toast when another overlay is up). If the move or the fresh open fails, history stays in memory as before.
Test: `history::tests::a_corrupt_database_is_set_aside_with_its_wal_and_a_fresh_one_opens`; `app::config_notice::tests::a_set_aside_database_is_named_in_a_dialog`.

### QA-2328: Settings' footer says `set in config.toml:11` during the tutorial's preview, where nothing is written   [fixed, playtest 2026-11-20 B10]  severity: minor
Item: playtest   Build: 1ba376af   Capture: `033-tut-settings-filter-stolen`
Steps: 1. Tutorial chapter Settings: change the theme (previewed in memory). 2. Read the theme row's footer.
Expected: no claim about the file. Actual: `set in config.toml:11`, a line that does not exist on disk.
Cause: during the preview Settings shows the in-memory text and named its line as the file's.
Fix: while `Settings::preview` is on, a located key's footer reads `previewed · config.toml is not written` (Settings code, outside the tutorial modules).
Test: `tools::settings::tests::qa::the_preview_footer_never_claims_a_config_line`.

### QA-2329: other playtest findings left, with the reason   [open, playtest 2026-11-20]  severity: minor
- §4 Structured filter `status:abc` / `foo:bar` match 0 rows with no error: by design an unreadable term is kept as searched text (`parse_terms`, nothing typed is dropped); a visible "searched as text" hint on the context line is a follow-up, not a contained change.
- §6 Scanner issues list shows identical rows (same check and point) with no payload/task distinguisher, and the evidence highlight can be below the fold: needs a column/design decision (scanner UX), not contained.
- §3 Rail shows `Jobs 0` with two scan tasks: the rail's Jobs count is tool jobs only; whether scans count there is a lens-design question (shell.md), left.
- §4 Target › Credentials without a keychain and Oracle without a server: environmental, already explained in the UI.
- Top 10 #1–5 and B2–B4: tutorial, owned by the other lane.
### QA-2300: tutorial cards cover the thing they teach (the filtered row, the request in brief view, the help's key rows)   [fixed, playtest 2026-11-20]  severity: major
Item: Q6/Q8 (playtest top 10 #1, B4)   Build: 1ba376af   Env: tmux 160×45, captures 015, 017, 034, 035
Cause: placement was per-anchor luck: `place_callout` only avoided the first anchor that resolved (and the open overlay for menus); the rows the words tell the user to read were never known to it, and a screen-tall anchor put the card inside it. The help overlay (read, not picked from) kept the card over it.
Fix: one rule in the engine (`ui/tutorial.rs::draw_callout`/`place_clear`): the card keeps clear of every rect the step names — the lit anchor, `also`, its other anchors (a fallback that only encloses the lit one excepted), the new `keep` anchors (the step's rows to read: `row:/api/v1/export`, `region:request`, the request body line), the selected row and the open overlay (whole). Only drawn cells count (a rect is cut to its ink). It takes the free spot nearest to the anchor (above, below, beside, further), then narrower re-wrapped boxes (52/44/36), then the one-line form on a free row (only as wide as it needs, so an overlay's backdrop stays clickable), the strip last. Tours use the same placement. The brief step now starts in brief (`setup = act view.brief`; it opened in raw). `tour.md` §5.2.
Test: `every_step_plays_at_80x24`/`_160x45` assert for every step of every chapter that the callout's rect intersects none of the rects the layer notes (`callout_clear`, `KEEP_SLOT` notes); `every_tour_and_practice_anchor_resolves` asserts every tour card misses its anchor at both sizes; unit tests `the_callout_takes_free_space_and_never_covers_what_it_keeps`, `only_drawn_cells_need_to_stay_in_sight`; the navigation-menu test.

### QA-2301: press/type steps lose their key when a prompt takes focus, and "type theme" completes on "th"   [fixed, playtest 2026-11-20]  severity: major
Item: Q6 (top 10 #2, B3)   Build: 1ba376af   Env: captures 015, 033
Cause: (1) placeholders were resolved in the chain where focus is now: once the filter prompt (a text field) had the keyboard, `/` was shadowed and `{nav.search}` read `palette › Search or filter`; the status line read keys in the tool's pane chain, which holds no app-level mode (`palette next` for Tab in insertion mode). (2) Settings' "find a setting" completed on `selection is theme`, which held after `th`; the next step allowed `settings.edit`, so the `e` of the rest of the word ran as a command and the search field stayed open with every other key refused.
Fix: keys a step names are pinned to the place they are pressed in (`{nav.search@list}`, `{traffic.peek@history}`, `{settings.toggle@settings_fields}`, `{nav.confirm@global}`, …, every Press/Do step audited) and, unpinned, read where focus is, else where the step came on (`TutorialState::step_chain`, recorded at the step's first frame), else the tool's chain; the status line reads the same chains and honours pins. New check `search is <text>` (whole text, applied with Enter, never while typing; Settings and Traffic report `ListFacts::query`); Traffic's step completes on `5xx` or `search is export`, Settings' on `search is theme and selection is theme`; both words now name the Enter.
Test: `a_typed_step_waits_for_the_whole_word_and_types_only_into_its_field` (both steps typed character by character at 80×24 and 160×45: never done before the last letter and Enter, every letter in the field, no setting changed), `a_step_keeps_naming_its_key_once_a_prompt_has_the_keyboard`, unit `a_search_holds_only_for_the_whole_text_once_applied`.

### QA-2302: the Scan step shows nothing to act on for 3–5 s, then the checks menu arrives late   [fixed, playtest 2026-11-20]  severity: major
Item: Q6 (top 10 #3, B2)   Build: 1ba376af   Env: captures 029, 030, 042; reproduced in a debug build (4.2–4.5 s from `Enter` on chapter 5's closing line to the menu on screen; from the tutorial map it was instant)
Cause: the menu opened 50 ms after `Enter` (traced), but was not drawn: the chapter's start state has a `wait` that resumes **inside `AppState::drawn`** (after the layout it waited for), and the event loop drew once per wake, so the state it changed stayed undrawn until the next unrelated wake — the 4 s "Insertion mode" toast expiring. (The check registry, discovery and probes were not involved.) Second, chapter 5's last step opened the list and its closing line closed it ("Enter lists… → the recap, no list").
Fix: the loop draws through `app::draw_settled`: after a frame's `drawn()` leaves the state dirty it draws again at once (at most 3 frames, so a state dirty after every frame cannot spin); the test driver draws the same way. The list now opens by the user's own key as the Scan chapter's step 1 (`{insertion.open@insertion}` on the lit point); step 2 says to run the check only once the list is on screen. Chapter 5 ends at "Move to the value of q".
Test: `the_scan_steps_start_state_is_drawn_without_waiting_for_a_wake` (no tick, no extra settle: the points are on screen and the state is clean once the request loaded), `the_check_list_closed_and_reopened_is_still_the_step`, `take_me_back_and_show_me_recover_the_check_list` (updated), mouse runs.

### QA-2303: a wrong check on the Scan step started a scan before the step noticed   [fixed, playtest 2026-11-20]  severity: major
Item: Q6 (B2)   Build: 1ba376af   Env: capture 030 (Path traversal ran with no confirm)
Cause: the step's action was `insertion.scan` (any row), and its `wrong` check only read the scan **after** it started (QA-2083); the gate was also skipped while any overlay (the checks menu) was open.
Fix: a step names the checks it may run (`scan_checks = ["reflection-context", "reflected-input"]`); the gate resolves an `InsertionScan` row to its check id and refuses any other **before** it runs; a menu row the step refuses keeps the menu open and runs nothing (`tutorial_refuses_row` in the menu's `Run` arm). The `wrong` line shows at once (`Not that one: run the lit row, Reflected input.`).
Test: `a_wrong_check_is_refused_before_anything_is_sent` (no scan task, menu open, the line shown; the lit row then completes the step with one task), `the_scan_step_waits_for_the_reflected_input_check` (updated: refused, not sent).

### QA-2304: a wall of three-card first-visit tours right after the tutorial   [fixed, playtest 2026-11-20]  severity: major
Item: Q8 (top 10 #5)   Build: 1ba376af   Env: capture 037 (Bench tour in Settings right after `Keep exploring`)
Cause: ten tours of two to four modal cards each (`[tutorial]` on the chain took `Enter`), shown on each lens's first visit regardless of what the tutorial had just taught, and from the moment the last card closed.
Fix: a tour is one card (two or three facts, `[ OK ]`, `[ Don't show again ]`), never modal (no `[tutorial]` on the chain; any key or `Esc` carries on, counts as OK and still does its job), never for a lens a finished chapter taught (`covered_by`: Map ← map, Recast/Bench ← recast, Findings/Jobs ← scan), never in the quiet minutes after the last card or leaving the tutorial (`TOUR_QUIET`, 3 min), at most once per lens. A post-tutorial user can meet five (Held, Signals, Ritual, Transmuter, Apprentice). `tour.md` §11, brief §7.
Test: `after_the_tutorial_tours_are_few_quiet_and_one_card_each`, the tours file's parser refuses two cards, `every_tour_and_practice_anchor_resolves` (card never over its anchor).

### QA-2305: names that do not match the UI; "step back and compare" went on at once; the last card's keys   [fixed, playtest 2026-11-20]  severity: minor
Item: Q6 (top 10 #4)   Build: 1ba376af   Env: captures 026, 036
Cause: "Create finding from selection" was written by hand (the palette says `Create finding from this`); the step back was a Press completed by the key, and the next step's setup went back to the edited attempt; the last card listed `F8 modes` (never taught) and `v` twice (Traffic's and the Map's peek), and read `M-;` for the Space menu in Settings.
Fix: `{title:action.id}` placeholders name an action as the palette shows it; the step back is a Do (`attempt shown is 1`, new check and `ToolFacts::attempt_shown`) followed by a Look on attempt 1; the last card lists taught keys only, each once, read where they were taught (Traffic's list first).
Test: `every_action_a_step_names_is_its_live_title`, `the_step_back_is_a_do_with_a_look_after_it`, `the_last_card_lists_only_taught_keys_each_once`, words unit test.

### QA-2306: smaller tutorial fixes from the playtest   [fixed, playtest 2026-11-20]  severity: trivial
- Leaving the tutorial toasted `Tutorial paused · palette: Start the tutorial`; it names the navigation menu's letter now (`Ctrl+G k continues`).
- A chapter start leaves the rail's focus (the playtest's arrows moved the rail, `Not yet · palette › Move down`); the arrow step's nudge names the list.
- The status line's keys read where focus is (insertion mode included), never `palette next` while the card says `Tab`.
Test: covered by the chapter runs; `a_step_keeps_naming_its_key_once_a_prompt_has_the_keyboard`.

### QA-2307: tutorial items from the playtest left open   [open]  severity: minor
Left for a follow-up (none blocks the tutorial): `[ Show me ]` click once selected the row under the card (not reproduced); `[ Back ]` on a chapter's first step does nothing; `[ Without sending ]` in the restart question is not explained; two key notations (`M-Sh-R` in the status line, `Alt+Shift+R` in the card); the evidence highlight can sit below the fold in the issue view; six identical issue rows; `light` needs a second click in Settings; the rail's `Jobs 0` with scan tasks; the Temporary-project default row skips the walkthrough.

## Third playtest (2026-11-20 run 3, build 7c445789): Apprentice with a real model, tutorial leftovers

### QA-2400: at the default `Earlier exchanges = 6` the model wrote fake tool results instead of calling the tool   [fixed]  severity: major
Repro (A1, Top 1; captures 010–015, 045, `logs/model/0002..0008`): ask for a recipe, then two or three more in the same thread → the model's answer starts `[tools: cook_recipe · ok]` and carries an invented `hexe:transmutation:v1:` string (not valid gzip); no tool call, no card (`no handoff`). With `Earlier exchanges = 0` every ask worked.
Cause: `convo::earlier_messages` replayed each earlier answer as one assistant message whose **content** began `[tools: cook_recipe · ok]`, followed by the answer's prose (which held the share string). The model continued that pattern as text.
Fix: earlier calls are replayed in the chat API's native structure: the prompt, an assistant turn with `tool_calls` (no content), one `tool` message per call holding only `{"ok":true,"note":"earlier call: result not replayed"}` / `{"ok":false,…"refused"}`, then the prose. The call turn carries the model's own arguments for `cook_recipe`/`query_history`/`get_entity`/`list_insertion_points` only (JSON object ≤2 KiB, persisted as `args` in the thread record and re-parsed on read); other tools' arguments read `{"not_replayed":…}` (a `{}` placeholder made the model call `cook_recipe` with `{}`, "missing field `steps`", on 3 of 6 asks). Earlier prose loses share strings (`(share string on the card)`) and `[tools:` lines. The system prompt says a recipe, note or sent request exists only when its tool is called in this answer. Results and bodies are still never replayed; `context_bytes`/`context_exchanges` bounds unchanged.
Test: `convo::tests::six_exchange_history_has_no_imitable_marker` (6 exchanges whose prose holds the old marker and a share string: no assistant content carries `[tools:`/a share string, 18 native calls each with one result, only recipes that ran keep arguments, a `send_request` header never replayed), `scrub_keeps_prose_and_drops_only_markers_and_share_strings`, `run_tests::imitated_tool_marker_is_no_card_and_not_replayed`, `earlier_exchanges_reach_the_context_without_old_results` (roles `system,user,assistant,tool,assistant,user`), `prompt::tests` (the new sentence). Real model (`dsv4-abl` at `localhost:11434/v1`, ignored test `http::tests::real_model_six_recipes_in_one_thread`, history 6): before 1/6 real calls (asks 2–6 fake share strings in prose); after 6/6, twice, no refusals.

### QA-2401: a token in the path or a `?token=` value reached the model and MEMORY.md   [fixed]  severity: major
Repro (§3.1(c); notes "Memory / observer"; `logs/model/0070-req.txt`): `/admin/export?token=TOKEN-PATHSECRET-4242` in the main thread's `query_history` result (64 times in the log) and from there in MEMORY.md; `/reset/RESETTOKEN-INPATH-5150/confirm` was redacted (only because of the `reset` before it). The observer's own digest already dropped query values.
Cause: (1) the main thread's `query_history` returned `r.url` verbatim and `get_entity` printed request/endpoint labels verbatim; (2) `secretish` caught tokens only when a letter touched a digit twice — `TOKEN-PATHSECRET-4242` (21 chars, `[A-Z]+-[A-Z]+-[0-9]{4}`) has no such pair, so as a path segment it passed too (namer, Map card).
Fix: `observer::redact_target` (path via `redact_path`; per parameter the value kept unless `secret_name(name)` or `secretish(value)`, then `{redacted}`; fragment dropped) for the main thread's `query_history` paths and every `get_entity` request/endpoint label and ref. `secretish` adds: 10+ token characters containing `token`/`secret`/`passw`/`apikey`/`session`/`bearer` and a digit; 12+ with no lower-case letter, ≥6 upper-case letters and a run of ≥3 digits. Shared by the observer digest, the namer and the Map card mask.
Test: `observer::tests::the_playtests_leaked_token_shapes_are_redacted` (both playtest shapes plus four siblings, as segment and as value), `ordinary_paths_and_values_stay_readable` (slugs, SKUs, CVE ids, `token-docs`, the playtest's `id=abc`, `q=owl`, `next=/search%3Fq%3Dx` unchanged), `engine::apprentice::tests::tool_results_redact_path_and_query_tokens`, `qa_2154_…` (main facade now `token={redacted}`).

### QA-2402: an agent `run_check` produced no scan task and no issue; its card linked nowhere   [fixed]  severity: major
Repro (A2, Top 2; captures 069–071; second run R7 / QA-2369, still there): Tier 2, ask the Apprentice to run `reflected-input` on a `/search` row, approve → a Check card `ran · matched`, a quarantined note; Jobs › scans `No scans yet`, `No issues yet`; nothing to open.
Cause: the facade's `run_check` drove its own scope-attached `ScanRunner` and kept only the verdict for the card; the task book and the Scanner's notices were never involved (QA-2369 left it).
Fix: the same runner (cage, confirm, scope gate, `ToolSource::Apprentice`, port 8081 unchanged; now `with_session_tag`) runs through `engine::scanner::run_agent_scan`: a task created with the new `TaskBy::Apprentice` (persisted as `"by":"apprentice"`, absent = operator), reported like a quick scan (task, `Started`, each issue, `Ended`), registered for cancel/shutdown; the shared tail is `run_and_finish` (the operator's quick scan uses it too). `CheckResult.task` (`CheckTaskRef { id, number }`) links the card; the card shows `scan task  #N` and `[ Open task ]`, which selects the task in the Scanner (`ScannerCmd::SelectTaskNumber`, not bindable). Task rows read `· Apprentice`; the detail `Started by  the Apprentice (run_check)`. Issues are the ordinary `ScanIssueView` rows, so Create finding works on them. Supersedes QA-2369. (Calibration paths in the Map are still QA-2371.)
Test: `engine::apprentice::tests::agent_run_check_rows_are_attributed_to_the_apprentice` (one task, `TaskBy::Apprentice`, `base_row`, finished; probes = the task's `scan:<id>` rows, all `source = apprentice`/8081; the card's `task` names it), `apprentice::tests::a_check_that_ran_links_to_its_scan_task` (card row + button; Enter hides the window, Scanner active, missing task toasts), `scanner::task_tests::who_started_a_task_round_trips_and_defaults_to_the_operator`.

### QA-2403: credential `+ Add` was a dead button with no keychain   [fixed]  severity: minor
Repro (A3, Top 3; capture 264; second run R11 / QA-2362 "partly fixed"): no Secret Service → `! Keychain unavailable · no Secret Service is running`, `Check again  + Add  Edit  Test unlock  Delete`; click `+ Add` → nothing, no toast.
Cause: QA-2362 added the reason toast to `CredAdd` but the toolbar render still pushed a hit region only for enabled buttons (UX fix-now 1, "greyed with no hit region"), so the click never reached it; the toast also cut the reason to 24 cells, and with no engine yet it said "engine is still starting" instead.
Fix: every Credentials toolbar button keeps its hit region (greyed ones in `text_disabled`); `CredAdd` while unavailable is answered before the engine check with `Can't add a credential: <plain reason> · start a keychain (gnome-keyring, KeePassXC with Secret Service, KWallet), then {target.creds.recheck} checks again`; each no-keychain empty state ends `+ Add stays off until a keychain answers`.
Test: `s6::fixes::an_unavailable_keychain_offers_check_again_and_no_add` (greyed look, hit region, click → the toast with reason, remedy and live key, the empty-state line), `s6::an_unavailable_keychain_says_why_and_blocks_add`, snapshot `target_creds_unavailable_80x24`. Button audit (table tests, every `Button` hit region clicked on a fresh app must change the screen, open something or toast): `s6::fixes::every_credentials_button_answers_a_click` (ready/no-bus/no-Secret-Service × empty/rows, 20+ buttons), `apprentice::tests::every_window_button_answers_a_click` (every window state). No other dead button found there.

### QA-2404: finding creation gave no confirmation; a tutorial finding silently did not stick   [fixed, part left]  severity: minor
Repro (A6, Top 6; capture 162; run 1, still there): in the tutorial, "Create finding from this" → no dialog, no toast; the third one (focus in the issue's response editor) made nothing and the completion card said "2 findings".
Cause: the Findings tool did toast (`Created F-n · {findings.show} goes there`, or `Nothing to record · …` for a pane with nothing to record), but while the tutorial runs it draws its own status line over the status bar, which hid every toast. Outside the tutorial the toast shows (covered by `findings::tests::engine_round_trip_create_edit_reload`).
Fix: the tutorial's status line shows a live toast (level glyph + colour) in place of its label until the toast expires.
Test: `tutorial::app_tests::a_toast_shows_in_the_tutorial_status_line`.
Left: a finding marker on Traffic rows — the list has no findings column and no findings→row index (a new engine query and list column); the Map endpoint's Findings badge updates within its 500 ms debounce.

### QA-2405: `Alt+Shift+R` in the tutorial card, `M-Sh-R` in its status line   [fixed in the tutorial, rest left]  severity: trivial
Repro (A5, Top 5; captures 151, 157; run 1 #4): Recast step — card `Ctrl+R makes it yours to change, Alt+Shift+R shows it.`, status line `^R recast · M-Sh-R show · Esc leave`; the last card's key list `^G … ^P … ^R`.
Cause: two label styles by design (`keymap::label`: `full` for palette/help/menus/prose, `compact` for the status bar and toasts); the tutorial's own status line, card status line and cheat sheet used `compact` while its prose used `full`. `[ui] key_labels` only chooses physical vs produced punctuation, not the notation.
Fix: `Labeler::full_preferring`; every tutorial surface (status line hints, card status line, last-card key list) uses the full style. `every_step_plays_at_80x24`/`_160x45` now also run `one_notation` on every step: no `^X`, `M-…` or `Sh-` in the tutorial line or the callout.
Test: the playthrough check above; tutorial snapshots (`tutorial_press_*`, `tutorial_look_*`) updated.
Left: the main status bar, toasts and live-tip routes keep the compact style. Making them full changes ~570 snapshots and widens every status line (hints give way sooner at 80 columns); whether the status line should spell `Alt+Shift+R` or keep `M-Sh-R` is a display decision for the user, best taken with a `[ui]` notation setting that reaches the status bar, help, palette, menus, tutorial text and toasts through the one formatter.

### QA-2406: `[ Without sending ]` unexplained; two tutorial cards cover the control they say to click   [fixed / not reproduced]  severity: minor
Repro (A4, Top 4 and 8; captures 120–124, 180–186; run 1): (a) the "Start the tutorial?" dialog offers `[ Restart ] [ Without sending ] [ Cancel ]` with no word on the second; (b) Traffic chapter step 7 ("click clear in the top line") and Settings chapter's theme step ("double-click it and pick another"): the tester could finish only by `x` / `Space`, which the card did not name.
Cause: (a) no line for the extra button (and `Dialog::confirm` caps consequences at four, so a fifth line would have been dropped). (b) Not reproduced: the headless playthrough at 80×24 and 160×45 and the tester's own captures 122/180 show the `clear` chip and the Theme row outside the card (both are kept: `context:history.filter.clear` and the Settings `region:selected row`); capture 123's click left the filter on, which matches the harness's ~1-column click offset the tester notes. What was true: the Traffic card named only the click, not the key.
Fix: (a) two lines after the consequence cap: `Without sending: no restart, the tutorial runs here` / `and skips the chapters that send requests.` (true: `example_here` starts it in this project with the sending chapters skipped). (b) a new playthrough check `click_targets_clear`: for each step, every control its words say to click must not be drawn only under the callout while a hit region there names it; the Traffic step's long form now also names `{history.filter.clear@history}` (`x`).
Test: `starting_outside_the_example_project_asks_to_switch` (both lines on screen at 80×24), `every_step_plays_at_80x24`/`_160x45` (now with `click_targets_clear` and QA-2405's `one_notation`), `every_chapter_plays_by_mouse_*` (the clear chip clicked).

### QA-2407: a canary labelled `mymark` showed as `mmar`   [fixed]  severity: minor
Repro (§3.3 Canary nit; capture 204): Signals › canary, `n`, type `mymark`, Enter → label `mmar`.
Cause: not truncation — with the label field open the Canary list kept its pane chain (`[list]`, `[canary_list]`), so `y` (copy token) and `k` (up) ran as commands and never reached the field.
Fix: while the label/rename/chain field is open the pane chain is `[text_input, canary]` (as Jobs, Findings, Ritual do).
Test: `tools::canary::tests::every_letter_typed_into_the_label_field_is_text` (`mymark jkly?` arrives whole).

### QA-2408: prompts (with pasted Authorization/Cookie values) are on disk verbatim; only MEMORY is warned about   [part fixed, rest left]  severity: minor
Repro (A8; notes "Memory / observer"): a prompt with `Authorization: Bearer …MYSECRETTOKEN…` and a session cookie → both in `threads/main.jsonl` and `handoffs.jsonl` (`asked.prompt`), 0600; the lens warns only that memory files are not scrubbed.
Fix: the memory view's warning gains `Your prompts are kept as typed in threads/ and handoffs.jsonl: a token you paste into one is on disk there.`
Left: scrubbing free-text prompts before they are written needs the design note's `redact::scrub_text` (§14, not built) and a decision on what a restored thread then shows and replays; the Send payload already stores no header values.
Test: the Apprentice lens memory-view snapshots (both lines).

### QA-2409: the Scan step said "the lit row" while the cursor sat on another check   [fixed]  severity: trivial
Repro (Top 10 #10; capture 168): checks menu severity-sorted, cursor on Time-based, the card says `Enter on the lit row`; a wrong Enter says `Not that one: run the lit row, Reflected input.`
Fix: the step names the row and the move: words `Run the Reflected input check: move to it, then Enter.`, short/long forms and nudge likewise, the wrong-check line `Not that one: move to Reflected input, then Enter.` (keys from the live keymap).
Test: the tutorial playthrough and its word lint (`every_step_plays_at_*`, `the_words_fit_at_80_columns…`), `a_wrong_check_is_refused_before_anything_is_sent`.

### QA-2410: playtest findings left this round   [left]  severity: minor
- **Ritual `Alt+a` add § vs `Alt+Shift+A` Apprentice** (A7, Top 7): a default-chord question, which is the user's call (keybindings §3.11, provisional table); `Auto §` not marking `?x=` did not reproduce in code (`auto_points` runs `discover_with`, which lists query values; the "no positions" text the tester saw is the disabled reason of Clear positions in the menu).
- **Comparer: no "Send response to Comparer"** (A9, Top 9): a new action and menu row across Traffic/Recast/Ritual; feature work, not a contained fix.
- **Traffic rows show no finding marker** (part of QA-2404): needs a findings→row index pushed to the list.
- **No way to stop one Apprentice task** (§3.1c): only halt-all exists; a per-thread stop is a driver/threads feature.
- **Settings › Apprentice detail shows `[apprentice] confirm` help while on Test connection** (notes): a stale detail pane for a button row; not investigated this round.
- **Calibration probes as Map paths** (Top 2 tail): still QA-2371.
- **Main status bar keeps compact key labels** (part of QA-2405).
- **The model claimed "Status 303 · wrote request:64" without a call** (notes, Tier 2 at history 6): the same root cause as QA-2400 (an imitated replay marker); the new native replay and the system prompt's "a sent request exists only when you call its tool" cover it, the card footer already said `nothing sent`. Not re-run against Tier 2 here (the harness used `cook_recipe`).
- Known and not ours this round: Ritual pause/resume against a fast loopback target; no operator→agent recipe sharing flow.
### QA-1530: Quick Cast — `file` cast followed symlinks out of the casts folder   [resolved]  severity: major
Item: QC1   Build: 2e54dfc7
`cast::confined` checked the path lexically only, so `casts/words.txt -> ~/.ssh/id_rsa` (e.g. in a shared project's `casts/`) turned a local secret into payloads sent to the target. Fixed: the path is canonicalised and must stay under the canonical casts folder; the resolved path is what Ritual reads (a later link swap changes nothing); a missing file is refused at load. Regression: `cast::tests::qa_file_payloads_refuse_links_out_of_the_casts_folder`. The scanner `@file` resolver (`scanner::loader::DirPayloadResolver`) has the same lexical-only rule (follow-up QA-1531).

### QA-1531: scanner `@file` payloads follow symlinks out of the checks folder   [resolved]  severity: minor
Item: M5 (found in QC1 review)   Build: 2e54dfc7
`DirPayloadResolver::resolve` refuses `..`/absolute paths but follows a symlink inside the checks folder. Payloads are read into memory and sent; apply the QA-1530 canonicalise-and-contain rule.
Fixed (QC1 fix round): `DirPayloadResolver::resolve` canonicalises the path and the checks folder and refuses a file outside it (`… leaves the checks directory`); the resolved path is what is read. Regression: `scanner::loader::tests::qa_payload_links_out_of_the_checks_folder_are_refused`.

### QA-1532: Quick Cast — `encoding = "context"` on a custom selection leaves spaces/CR/LF raw   [resolved]  severity: minor
Item: QC1   Build: 2e54dfc7
A selection the classifier cannot name is `Context::Custom`, whose default encoding is Ritual's "URL-encode these characters" set (`./\=<>?+&*;:"{}|^`#`), so the built-in `ascii-printable` (context) sends a raw space when fired at e.g. a path fragment, splitting the request line. Existing Ritual default, now reachable in one keypress; consider a stricter Custom encoding for casts or naming the effective encoding in the menu row. Pinned by `cast::tests::qa_context_encoding_on_a_custom_span_uses_the_custom_default`.
Fixed (QC1 fix round): `encoding = "context"` on a Custom span is framing-safe for where it lies — request line: Custom's URL-char set plus space, control and non-ASCII bytes (new `Encoding::UrlCharsLine`); header section: plus CR/LF; body: Custom's default unchanged. `encoding = "none"` stays the explicit raw switch (the `bytes-00-ff-raw` built-in says it can break framing on purpose). Test renamed `cast::tests::qa_context_encoding_on_a_custom_span_is_framing_safe`.

### QA-1533: Quick Cast QA regression tests   [resolved]  severity: info
Item: QC1   Build: 2e54dfc7
Added: every one of the 256 `bytes-00-ff` requests byte-exact `%00`..`%FF` (no double encoding, `%` → `%25`); byte-range edges (255..=255, off-grid end, counting down to 0, `iter_from` up to `u64::MAX`, out-of-range/`step = 0` refused); extreme `numbers` ranges never panic; loader refuses an oversized file and skips hidden/non-TOML/directory entries; behavioural: an out-of-scope Quick Cast against a counting origin shows the scope question, makes **zero** connections while it is open and after Cancel (`qa_an_out_of_scope_cast_sends_nothing_without_the_confirm`).

### QA-2411: Quick Cast + Scry merged onto the lens shell — follow-ups   [open]  severity: minor
Item: P0.1 / P0.6 (merge of `feat/selection-actions` into `feat/quick-cast-lens`)
- Traffic rows carry no Scry `A` badge (the HTTP history detail is a `scry_source`; the chip says A is set).
- `cast.from_file` / `cast.new` are not selection verbs: reachable from the Quick Cast menu and the palette only (two more editor-menu rows would break the Intercept menu's 24-row fit).
- `scry.anchor` / `scry.compare` are app actions, not verbs, and have no Space-menu row; they keep the provisional `shift+f12` / `ctrl+f12`.
- `scanner.mark` has no default key (`space` is the Space menu in `[scanner]`); Scanner rows are not part of Mark rows mode.
- The insertion dropdown hides the Saved Casts while the tutorial runs (its nudge line needs the room at 80x24).
- QA, UX review and a real-app run are still owed.

### QA-2412: Ask Apprentice — Cast card preview differs from the configurator's   [resolved]  severity: minor
Item: QC4   Build: 5af199ee
The card's `first … last …` are computed in core with no point (encode chain only), while the configurator's preview also applies the point's encoding (`encoding = "context"`): `%27` on the card, `%2527` in the form for a query value. Fixed: a `context` card says so on a muted line (`before the point's own encoding (preview adds it)`), the model's reply carries the same `preview` note, quick-cast.md documents it. Snapshots `quick_cast_ask_card_*`.

### QA-2413: `propose_cast` let bidi / zero-width characters into the Cast name   [resolved]  severity: minor
Item: QC4   Build: 5af199ee
The Cast rules refuse control characters only; U+202E, U+200B, U+2066.. are format characters and passed, so model text could reorder or hide what the saved Cast's menu row reads. Fixed: `propose_cast` refuses format characters (shared `jobs::redact::is_format`) in `name` and `rationale`; payload bytes stay free (escaped on the card). Regression: `apprentice::cast_tool::tests::format_characters_in_text_are_refused`, plus `hostile_shapes_are_errors_not_panics` (non-string items, 200-deep nesting, huge `min_digits`, `FILE`, path-like transform ids, `options`).

### QA-2414: QC4 flow test used a 300 ms pause; snapshot port mask kept the digit count   [resolved]  severity: info
Item: QC4   Build: 5af199ee
`a_card_for_an_operator_who_moved_on…` relied on the model replying 300 ms late; now the reply is held on a `Notify` the test releases after switching tabs (deterministic). The end-to-end test had the opposite race (seen in a loaded full run: the loopback model answered before `cast_asking()` was asserted); its first reply is gated the same way. `masked()` wrote one `N` per port digit, so a 4-digit port would shift the line; now always `NNNNN`. Also asserted: zero origin connections right after the proposed Cast opens the form (before Run), as well as at the scope question.

### QA-2415: Saving a Cast missed an id clash under another file name   [resolved]  severity: minor
Item: QC2   Build: 40b3fd71
Fixed in b3f4cab1 (see the commit); regression `cast::tests::saving_finds_the_same_id_under_another_file_name`.

### QA-2416: QC3/QC4 review follow-ups   [open]  severity: minor
Item: QC3 / QC4   Build: 5af199ee
- **Fixed (QC fix round):** Ritual Send to Recast (loaded or lazily loaded row) uses the tab's *current* target, not the row's recorded one: after editing the target bar post-attack, the preloaded Recast tab points elsewhere than the row went. Prefer the record's scheme/host/port when it differs (never auto-sent either way). Now the record's target (the tab's own when it names the same place, keeping its SNI override); copies too. Tests: `ritual::task_tests`.
- **Fixed (QC fix round):** Reflection counts the baseline's occurrences of each form on every row (`occurrences(baseline, …, usize::MAX)`, up to 1 MiB per form per row, on the workers): cache per distinct form, or count once per payload, for 1-byte payloads against a large baseline. Now `BaselineRef::reflection`: a byte histogram built once, multi-byte forms counted once and cached (≤4096 forms of ≤256 B), and a form the row lacks never reads the baseline; same answers (`baseline_counts_are_computed_once_per_form`).
- Outliers, two equal clusters: the status rule flags every row whose status is not the (first-reached) mode, so a 50/50 run marks half the rows. Per spec (ritual.md §8.2); consider a minority threshold.
- Canary hits are unbounded in memory (pre-existing M7 design); the new `by_txn` index doubles the per-hit bookkeeping. History deletes do not drop hits (stale rows simply match no Ritual row).
- No test drives `propose_cast` from an external MCP client end to end (the shared `record` path is covered by `cook_recipe`'s tests; the QC4 card only opens a form on the operator's key).

### QA-2417: A Cast file that is a symlink out of its folder is read; its first line lands in the log   [resolved]  severity: minor
Item: QC2   Build: d7a67c0a   Env: tmux, 120x40 / 80x24, Linux
Steps: 1. In `<config>/casts/` (or a shared `<project>/casts/`) create `evil.toml` as a symlink to `/etc/passwd` (or any file). 2. Start hexe.
Expected: refused with one clear warning that names the folder rule (the file-trust table says payload `path`s may not leave the folder; a Cast file that is itself a link out of it should be treated the same, or at least never read).
Actual: the link is followed and parsed; the log warning quotes the target's first line (`1 | root:x:0:0:root:/root:/bin/bash`, `1 | <hostname>` for a project cast). A hostile project folder can make hexe copy the first line of any readable file into the log. The toast ("N saved Casts not loaded … see log") is fine. Payload `path`s (`../..`, absolute in a project cast, symlinked wordlist) and the 10 MB file are refused correctly.
Fixed (this commit): the cast loader resolves each file's real path (`fsutil::real_path_within`) and refuses one outside the real casts folder unread (`is a link pointing outside the casts folder; not read`; the log names the link only); a link to a file inside still loads; reads go through `read_bounded`. Cast and check TOML errors are `line L, column C: <kind>` (`fsutil::toml_error_position`), never the source excerpt. The scanner check loader had both problems and gets the same fix; the recipe library already refused symlinked files and kept only the first line (`TOML parse error at line L, column C`) — unchanged. Regressions: `cast::tests::qa_cast_files_linking_out_of_the_folder_are_not_read`, `scanner::loader::tests::qa_check_files_linking_out_of_the_folder_are_not_read`, `project::fsutil::tests::{toml_errors_carry_no_source_excerpt, real_paths_outside_the_folder_are_refused}`.

### QA-2418: Raw-byte payloads are indistinguishable in the Payload column   [resolved]  severity: minor
Item: QC3   Build: d7a67c0a   Env: tmux, 80x24 and 120x40
Steps: 1. Select a URL value in Recast. 2. Quick Cast -> `Byte range 0x00-0xff (raw)`. 3. Read the Payload column.
Expected: each row says which byte it is (`\x0a`, `0x0a`).
Actual: every non-printable byte reads `·`, so rows 1..31 (and 0x7f+) look identical; only `#` tells them apart. A non-UTF-8 wordlist line (`caf\xe9`) shows U+FFFD `caf�` instead of `caf\xe9`. The `%`-encoded Cast reads fine (`%0A`).
Fixed (this commit): `ritual::results::payload_text`/`payload_tail` go through the editor's escape model (`transmuter::selection::escape_display`: `\xNN` for control/non-UTF-8 bytes, `\u{…}` for bidi/invisible, `…` when cut), so the Payload column and the Scry row labels (`Ritual #N · <i> <payload>`) read `\x0a`, `caf\xe9`. No Recast tab title is derived from a payload. Regression: `ritual::results::tests::qa_payload_bytes_are_escaped_one_to_one`; Ritual results snapshots regenerated.

### QA-2419: A selection that spans a CRLF is not refused   [resolved]  severity: minor
Item: QC1   Build: d7a67c0a   Env: tmux, 80x24
Steps: 1. Recast request: select from the end of line 1 across the line break into `Ho` of `Host:` (status `4 B sel`). 2. Space menu `z` -> `Byte range %00-%ff` -> Enter.
Expected (task brief): refused with a clear message.
Actual: the menu title shows `4 bytes: \r\nHo`, the Cast starts, baseline passes, then 256 rows end `connection closed mid-response` (the origin never logs a payload request). No toast says the span cuts the framing. quick-cast.md is silent about this; if refusal is not intended, a one-line warning on the title/toast would save 256 doomed requests.
Fixed (this commit): `NotOnBoundary` only fires for an edge *between* CR and LF; `\r\nHo` holds a whole CRLF with both edges on boundaries. New `cast::check_framing` (in `Cast::points` and the Quick Cast check path) refuses a selection holding a CR/LF of the request line or headers, or reaching from them into the body: `Quick Cast · the selection crosses a line break — select within one line`, nothing sent. Multi-line selections inside the body stay allowed. Documented in quick-cast.md. Regression: `cast::tests::qa_selections_across_head_line_breaks_are_refused` (every insert mode).

### QA-2420: Scry compares gzip responses as raw bytes   [resolved]  severity: minor
Item: SCRY   Build: d7a67c0a   Env: tmux, 120x40
Steps: 1. Origin answers `Content-Encoding: gzip`. 2. Cast twice in Recast, `shift+f12` on one, `ctrl+f12` on the other.
Expected: the decoded bodies are diffed (Ritual's `W`/`L` columns already use the decoded body).
Actual: `binary — showing byte diff`, the whole compressed stream differs (5 differences, mostly `\x..` noise) even when the decoded text is identical but for the Date header.
Fixed (this commit): the Scry overlay's response part diffs the decoded messages (head as sent, body through R1 `decode_body`) when every coded side decodes; summary `decoded body`, row 1 `decoded | raw`, `scry.decoded` (provisional `d`) switches to raw and back. A side that fails, names an unsupported coding, or exceeds 128 KiB raw / 2 MiB decoded (the decode runs on the UI thread) is compared raw: `raw body — A body does not decode`. Overlay only: the Comparer tab still diffs raw (its items are raw by design; not free). Regressions: `scry::tests::{qa_gzip_responses_diff_decoded_with_raw_reachable, qa_undecodable_or_plain_responses_compare_raw}`, snapshot `scry_decoded_120x40`.

### QA-2421: Small cosmetics in the Quick Cast forms and toasts   [resolved]  severity: minor
Item: QC2 / QC4   Build: d7a67c0a   Env: tmux, 80x24
- `New Cast from file…` with a relative path shows the message twice (`! type an absolute path (~ is your home)` and the same line again under it).
- 80 columns: the disabled `Ask Apprentice` toast is cut at `the Apprentice is off · the command p…`, losing how to fix it (the menu row itself reads `off · Alt+Shift+A opens it`).
- Sorted column header is truncated (`Statu…`) when `Status` is the sort column at 120 columns.
Fixed (this commit): the form's help line no longer repeats an error the preview line already shows; the off toast is `Ask Apprentice · Apprentice off · <key> opens it` (the row's own wording, start key else toggle); the Status column is 7 cells (`Status▼`). Regressions: `qc2_flow_tests::the_from_file_prompt_snapshot_and_a_relative_path` (said once), `qc4…::the_row_says_why_when_the_apprentice_is_off` (fix visible at 80 cols), `qc3_tests::sort_by_diff_puts_the_differing_rows_first` (`Status▲/▼`).

### QA-2422: Real-app run of Quick Cast + Scry [QC] — coverage note   [info]  severity: minor
Build: d7a67c0a. PASSED (keyboard and mouse where a mouse path exists): 256-byte canonical Cast (exactly 256 payloads + 1 baseline, upper-case `%00`..`%FF`, selection replaced byte-exact, JSON body Content-Length right, gzip W/L decoded), outlier next/prev, filters, sort by Δ, Compare with baseline, side/unified, request/response, next/prev diff, resize (down to 61x16; below 60x16 the overlay closes with a toast), Send to Recast (nothing sent), append/prepend/wrap/none insert modes, caret-only, header/JSON/form selection, scope confirm (no include rule: nothing sent before confirm, Esc sends nothing; note tool scope is per host, so a port-limited include still covers other ports of the host, as documented), New Cast from file (missing, directory, relative, `~`, 200 MB single line, non-UTF-8, CRLF/empty lines), configurator (kinds, invalid values, preview, save to config 0600, overwrite confirm defaults to Cancel, survives restart), hostile casts (unknown key, 10 MB, absolute/`..`/symlinked payload path: one warning, app fine), insertion `F9` Saved Casts + checks submenu, Scry anchors (attempt/tab/closed-tab/clear, identical, binary 2 MiB, 8 MiB response gives a clear "bytes" hint), marks (one/two/three), Ask Apprentice against a local fake model (`scripts/qa/qc_model.py`): card, Open as Quick Cast, nothing sent before Run, bidi payload shown as `·`, 10k numeric Cast stays responsive, pause/resume/cancel, 5 concurrent Casts, quit mid-run (no further requests). NOT RUN: tutorial Scan step, Scanner-row marks (no check produced an issue against the toy origin), the cancel-an-ask path while still asking (the model reply always beat the palette round trip; only "No Apprentice ask is running" seen), 50 MB request bodies, kill -9 of child tools, panic hook (existing pty scripts use the real config dir).


## Q10 managed browser: visible-window test (qa-tester, 2026-11-21, build 26f9b1c1)

Env: release `hexe` 26f9b1c1, lens shell, tmux 160x45, Debian 13, Chromium 156.0.8078.79 in a real X11 window (`DISPLAY=localhost:10.0`, input and screenshots through python-xlib/XTEST, `scripts/qa/q10_xin.py`), throwaway HOME/XDG, loopback http/https test site, independent socket monitor (`ss -tunap` over every browser descendant). Launched by keyboard (palette) and closed by mouse (`[ Close ]`).

Passed: http and https (self-signed origin, `upstream_tls_verify = false`) pages load through the listener and appear in Traffic; no certificate warning, no interstitial; `/etc/ssl/certs` listing hash and `~/.pki` unchanged; out-of-scope navigation gets the block page (also inside TLS) and the origin sees nothing; self-traffic (`accounts.google.com`), link-local (`169.254.169.254`) and HEXE's own port are refused; the refused-hosts list opens and `Add to scope` (mouse) adds a rule; typing 21 characters in the URL bar sent nothing and showed only the local "HEXE (no search)" row, Enter gave `http://hexe/search`; idle for 6 minutes: one refused `accounts.hexe.invalid` attempt, sockets only to the listener and the X display; a second launch says "already open"; the Quit dialog lists the browser and quitting closes it; a throwaway profile is removed on close, on closing the window by hand and a stale `/tmp/hexe-browser-<deadpid>-*` is swept; a second HEXE on the same project is refused; example project: only the demo shop loads; closing HEXE's terminal (tmux server killed) ended HEXE and the browser with no orphan.

### QA-2420: the launch dialog confirms while the command is cut off (`▼`), contrary to "confirmable only while shown in full"   [open]  severity: major
Item: Q10   Build: 26f9b1c1   Env: tmux 160x45, Linux
Steps: 1. `browser.launch` at 160x45. The argv block is clipped with `▼`. 2. Press Enter at once without scrolling.
Expected: Launch refused or disabled until the whole command has been shown (design/browser.md).
Actual: the browser starts. The tail of the command (the `extra_flags`, `--disable-features`, the start URL) was never on screen.

### QA-2421: a forbidden `[browser] extra_flags` entry (`--no-sandbox`) is dropped silently at launch   [open]  severity: minor
Item: Q10   Build: 26f9b1c1
Steps: 1. Add `extra_flags = ["--no-sandbox"]` to `[browser]` while HEXE runs. 2. `browser.launch`, confirm.
Expected: CONFIG.md: the launch is blocked and the flag is named.
Actual: the dialog and the browser run without the flag; no toast, no warning in `hexe.log`. (A harmless `--lang=de` is applied and shown.) The sandbox is not weakened, but the user is never told the key was refused. Not checked: the same entry at startup.

### QA-2422: the managed browser's crash database goes to `$XDG_CONFIG_HOME/chromium/Crash Reports`, outside its profile   [open]  severity: minor
Item: Q10   Build: 26f9b1c1
Steps: 1. Run with `XDG_CONFIG_HOME=<dir>`, launch, close. 2. `ls <dir>/chromium/Crash Reports`; `crashpad_handler --database=` in the process list.
Expected: nothing is written to the user's own Chromium config (CONFIG.md: nothing is added to "your own browser").
Actual: `<dir>/chromium/Crash Reports/{attachments,completed,new,pending}` (and `settings.dat`) is created; for a normal user that is `~/.config/chromium/`, the real browser's directory. Suggest `--crash-dumps-dir` inside the profile or `XDG_CONFIG_HOME` pointed at it.

### QA-2423: the refused-hosts list keys by host without port, so an out-of-scope local port hides behind "HEXE's own port"   [open]  severity: minor
Item: Q10   Build: 26f9b1c1
Steps: 1. Scope include `127.0.0.1:18081`. 2. Browse `http://127.0.0.1:18080/` (HEXE's port) and `http://127.0.0.1:18082/`, `https://127.0.0.1:18443/` (out of scope). 3. `browser.refused_hosts`.
Expected: the out-of-scope ports are listed with `Add to scope`.
Actual: one row `127.0.0.1 · 5  HEXE's own port · always refused`; no `Add to scope` for the two ports. (`localhost` appears as out of scope; its `Add to scope` adds `localhost` for every port.) Host names are also cut (`accounts.hexe.inval…`) with room to spare.

### QA-2424: block pages repeat their title, and the link-local page is bare text   [open]  severity: trivial
Item: Q10   Build: 26f9b1c1
Heading `Refused by HEXE` is followed by `Refused by HEXE · <host> …`. The link-local/metadata refusal is plain monospace `Refused by HEXE: link-local or cloud-metadata address`, unlike the other pages.

### QA-2425: `--example` ignores `[proxy] listen` and binds 8080; a deep data path stops the example browser   [open]  severity: minor
Item: Q10   Build: 26f9b1c1
`hexe --example` with `listen = "127.0.0.1:18080"` bound `127.0.0.1:8080` (rail shows :8080). Undocumented, and 8080 is often taken. In the example project the kept profile path (here 112 bytes) exceeded Chromium's 104-byte socket limit: `profile path too long for Chromium` (a clear message, but a default-profile example launch fails on deep data dirs; throwaway works).

### QA-2426: the self-traffic refusals fill Traffic with rows   [open]  severity: trivial
Item: Q10   Build: 26f9b1c1
Every `accounts.hexe.invalid` / `update.hexe.invalid` attempt (about one a minute idle, 8 in the first 10 s) is a Traffic row (403, 291 B) among the user's own requests, with nothing marking it as the browser's own. No vendor host is ever named and nothing is dialled. Consider hiding them behind the refused list.

### QA-2427: test-only race in QA-1778's `alive()`   [open]  severity: minor (test)
Item: Q10   Build: 26f9b1c1
Cause found. `alive()` in `browser/process.rs` returns true when `/proc/<pid>/stat` cannot be read (`unwrap_or_default()`). The final `assert!(!alive(child_pid))` runs after the loop saw a zombie: if init reaps it between the `exists()` and the read, the read fails and the dead child counts as alive. Fix: treat a read error as not alive.

### QA-1778 update   [open, cause found: see QA-2427]
Reproduced: 0 failures in 40 unloaded runs, 1 failure in 60 runs with 6 busy loops on 16 cores (`no orphan left in the group`, process.rs:302). Fits the race above.

### Not tested (Q10 visible window)
- Panic and `kill -9` of HEXE or the browser: the permission classifier refused `kill -9` on pgrep-found pids. Only the SIGHUP path (tmux killed) was seen: clean, no orphan.
- Tutorial `[ Set up my browser ]` opens the first-run walkthrough as documented, but no `[ Open HEXE's browser ]` step exists in it (browser.md says "when Q6/Q8 add it"); the demo shop launch works by palette.
- Persistence of cookies in the kept profile, 50 MB and binary bodies, WebSocket pages, Wayland.
- The early XTEST keystrokes (`zz27`) went to another user's Brave window because focus had moved; the helper checks focus before each key since.

### QA-2510: browser egress test counts the local X11 display as a foreign peer   [open]  severity: minor
Renumbered from QA-2430 when main was merged in (2026-11-27): main uses QA-2430 for a pipe-result issue.
Found: 2026-11-22 (AT2 integration gate), build d4313300 (pre-existing — reproduced on the merge tip *before* the Tier-3 module). `browser::tests::b_startup_and_idle_nothing_leaves` asserts `foreign.is_empty()` at tests.rs:376, where `foreign` filters socket peers by `!unconnected(p) && !p.ends_with(&listener)`. When the test host has a reachable X server (here `DISPLAY :10`), the launched browser connects to it over IPv6 loopback — peer `tcp6 [::1]:6010` — which the filter does not exclude, so the test fails even though nothing left the box (every refused host is `SelfTraffic`; no upstream exchange). Environment-dependent: passes when no X display is reachable. Fix: also exclude loopback X11 display sockets (`::1`/`127.0.0.1` on `60NN`) from `foreign`, or restrict the leak assertion to non-loopback peers. Not caused by the Tier-3 change (additive `hexe_core::apprentice::tier3` only). Owner: browser/Q10 lane.

## Phase BK review — P0.1 selection verbs, P0.4 pipe-to-shell, P0.2 variables (qa-engineer, 2026-11-23, `feat/selection-actions` 4a3eae48..b7c4cd8f)

Numbered after main's QA-2427 (this branch's own file ends at QA-2410).

### QA-2428: a pipe run left the command's background processes running   [fixed]  severity: major
Repro: Pipe to shell `sleep 30 & echo $!` → the run ends after the 500 ms drain grace, but `sleep` keeps running (its pid stays alive 30 s). Also: a run whose future is dropped part-way (engine runtime shutting down before the task sees the cancel, an aborted task) left every group member alive — `kill_on_drop` reaches only the `sh` leader.
Cause: `pipe::run` killed the process group only on timeout/cancel; after a normal exit a member still holding a pipe was only cut off from its reader, and nothing killed the group when the future was dropped.
Fix: a `GroupGuard` kills the process group on drop unless the run ended in order (disarmed at the end); after a normal exit, a reader still blocked at the end of the grace means a member holds the pipe, so the group still exists (its pgid cannot be reused) and is killed. A daemon that closed its pipes or left the group (`setsid`) is not touched.
Test: `pipe::tests::a_background_process_left_holding_the_pipe_is_killed`, `pipe::tests::a_dropped_run_kills_the_whole_group` (Linux; polls `/proc/<pid>/stat`, a zombie counts as dead).

### QA-2429: Set variable rewrote a variables.toml that had failed to load, dropping everything in it   [fixed]  severity: major
Repro: `<project>/variables.toml` with 50 variables and one typo (`oops = 1`) → warning `project variables.toml not loaded`, the project scope starts empty (as documented); select a value, Set variable `x` → the file is rewritten atomically with only `x`; the 50 variables are gone.
Cause: `engine::vars::change` wrote the in-memory scope (empty + the edit) over whatever was on disk; "the file itself is left alone" held only until the first edit. Same for an unreadable file (permission denied).
Fix: `VarPaths::unloaded` records the scopes whose file did not load at the last (re)load; `var_set`/`var_remove` on such a scope return the new `VarError::NotLoaded` ("variables.toml did not load · fix it, then Reload", shown in the name prompt), and a write already queued re-checks under the io lock (the engine-start load can land after an edit) and reports instead of writing. A successful Reload lifts it. Also: a non-regular file (FIFO, device) at the path is refused rather than read (a FIFO would have blocked the load and, through the io lock, every later write).
Test: `engine::vars::tests::a_file_that_did_not_load_is_never_overwritten_by_an_edit`, `engine::vars::tests::a_fifo_is_not_read`.

### QA-2430: a late pipe result replaced another dialog, and Replace selection could paste into a different editor   [fixed]  severity: major
Repro: Pipe `sleep 5; echo X`; while it runs a notice opens a dialog (an S3 run confirm, an Apprentice question): `show_dialog` replaces the busy prompt without cancelling the run; when the command ends, `on_piped` replaces that dialog with the pipe result (the question is lost). After dismissing the other dialog the user can move to another tab/selection; `[ Replace selection ]` then pasted into whatever editor had focus.
Cause: the code relied on the prompt/dialog being modal; `show_dialog` (and any direct `overlay =`) is not.
Fix: `on_piped` shows the result only over the pipe prompt or nothing; over another overlay it drops the output with a warning toast (`Pipe ended while another window was open · output not shown`). `PipeJob.origin` keeps the tool, span and message the bytes came from; Replace selection pastes only if the focused editor still has that selection over the same bytes, else `Pipe · the selection changed, nothing replaced`.
Test: `verbs::app_tests::a_late_pipe_result_does_not_replace_another_dialog`, `verbs::app_tests::replace_selection_refuses_a_changed_selection`.

### QA-2431: user variables reach every in-scope host and every check template   [fixed]  severity: minor (design)
(a) A global/project variable is substituted into any request that contains `{{name}}`, whatever its host. A hostile page can make the browser send `?x={{token}}`; recasting or Quick Casting that row sends the user's token to that host (Recast does not gate scope). (b) `SendEngine::with_vars` seeds the **check's** namespace, so a check template (a teammate's `<project>/checks/`, an imported `hexe:check:v1:` string) can name `{{token}}` and send it to the scanned (in-scope) host; captures win over a same-named user variable, `payload.*`/`target.*` are reserved, so no collision bug, only reach.
Expected: secrets belong in target-scoped tables (document it in CONFIG.md); substitute user variables into the operator's base request before a scan instead of seeding the check namespace; show `uses {{token}}` on the Recast cast line / attempt.
Fixed (2026-11-26, user decision): `[vars]` fill only requests whose connection target is in the project scope (strict, `vars::UserVars`); a `[target."origin"]` table fills only its origin, in scope or not; checks never read user variables (the runner fills the base request once, `scanner::runner::fill_base`; the send engine fills only `Step::user_vars` steps); Recast group members and redirect hops are filled per target (a hop to another origin is rebuilt from the request as written, `HistoryItem::final_written` / `Hop::written`); a placeholder left as typed is on the attempt (`HistoryItem::withheld`) and the request border (`! {{token}} not filled · out of scope`); Variables… marks `[vars]` ones `in-scope hosts only`. Hooks unchanged (a `{{var}}` needs the hook's `host`). Tests: `vars::tests::*scope*`, `tests/recast.rs` (QA-2431 block), `tests/recast_group.rs::a_mixed_group_fills_each_member_for_its_own_target`, `tests/scanner_check.rs::a_check_template_step_never_reads_a_user_variable`, `verbs::app_tests::an_out_of_scope_cast_leaves_untargeted_variables_as_typed_and_says_so`, snapshots `recast_withheld_vars_*`.

### QA-2432: values are plaintext; S6 position   [part fixed]  severity: minor
Verdict: not an S6 conflict. S6 forbids a plaintext *fallback store for credentials* (the keychain-backed `creds` module); variables are user-authored config, like `recast.json` tabs and the history DB that already hold the same Authorization/Cookie values in plaintext. Minimum acceptable: (1) files written 0600 (done, `write_atomic`); (2) never offered as a home for `creds` secrets nor read by the tool runner's `{creds.*}`; (3) CONFIG.md says plainly that values are plain text and should not be committed with a project; (4) warn when a hand-written `variables.toml` is group/world-readable (not built). A keychain-backed secret scope stays the follow-up the checklist names.
Fix (fix round 2026-11-23): (3) done: `docs/CONFIG.md` "Variables (`variables.toml`)" (both locations, format, scopes and precedence, reserved names, limits, plain text in a 0600 file, never commit it, not a home for tool-runner credentials). Left: (4).

### QA-2433: a Reload racing an edit can lose the edit   [fixed]  severity: minor
`vars_reload` then an immediate Set variable: the reload holds the io lock, replaces the store from the files (dropping the edit set in memory), then the edit's write writes the reloaded store; the toast said `Set {{x}}`. Expected: apply the edit to the store under the io lock (or re-apply after a reload).
Fix: `engine::vars::change` keeps the edit (a set or a remove, idempotent) and applies it again to the shared store under the io lock before writing, so a reload that replaced the store while the edit waited is followed by the edit on top. Also: a reload keeps a memory-only scope (no project) instead of emptying it.
Test: `engine::vars::tests::an_edit_made_during_a_reload_is_kept` (the reload held at the lock, the edit made, both the file's variable and the edit end in the store and the file); `verbs::app_tests::set_variable_without_a_project_says_this_session_only` (reload part).

### QA-2434: Set variable says "· project" with no project open   [fixed]  severity: trivial
With no project the project scope is memory-only (`VarPaths::project = None`); the toast still says `Set {{name}} · project` and the value is gone on restart. Expected: say `· this session` (or refuse).
Fix: `EngineHandle::var_persists`; the toast is `Set {{name}} · this session only` (the name ellipsized so every form fits 48 cells).
Test: `verbs::app_tests::set_variable_without_a_project_says_this_session_only`, `verbs::app_tests::a_set_variable_toast_fits_with_a_long_name`.

### QA-2435: Windows `cmd /C` gets the command line re-quoted   [open]  severity: minor
`shell()` passes the line with `.arg(line)`; Rust's Windows quoting escapes inner `"`, which `cmd /C` does not undo. Expected: `raw_arg` on Windows (tokio `Command::raw_arg`), plus a test there. Not compiled or run on Windows in this review.

### QA-2436: a command that opens the terminal is stopped, not refused   [open]  severity: trivial
The command runs in its own process group with stdin piped; one that opens `/dev/tty` (`sudo`, `ssh` asking a password, `fzf`) is stopped by SIGTTIN/SIGTTOU and sits until the 30 s timeout. The terminal is never corrupted (good). Expected: say `the command waits for the terminal` or start it with `setsid` so `/dev/tty` fails at once.

### QA-2437: review notes, no action needed now   [part fixed]  severity: trivial
- Quick Cast: `quick_cast_run` re-checks the focused editor's bytes and `fire_scan` takes the active tool's target; with the menu modal this is the menu's request, and scope stays enforced (`scan_quick` → scope-attached runner). Two Recast tabs with identical bytes but different targets would pass the byte check if the tab could change under an open menu: storing the target in `PendingCast` would make it exact. A free selection listing every non-intrusive check is acceptable (each run is one explicit click, in scope).
- `vars::substitute` reports `used` from `placeholders()` (capped at 1024): a request with more than 1024 unknown placeholders before a known one is sent unsubstituted. Cosmetic.
- A `variables.toml` that is a symlink is read through it and replaced by a regular file on the first write (`write_atomic`); dotfile managers lose the link.
- `menu/tests.rs`: the QuickCastRun exemption comment was inserted between the plugin comment and its `if`.
- Flaky under full-suite load (1 of 2 full `hexe-tui` runs; 4 isolated runs pass): `verbs::app_tests::a_variable_set_from_a_selection_resolves_on_cast` failed at its last assert (`screen contains {{greeting}}` after the cast); the wire assert before it passed. Not diagnosed; likely a frame not yet redrawn after the response lands.
  Fixed (fix round 2026-11-23): the test now waits on state (the Recast tab's cast ended and has its one attempt) and redraws before the screen assert, so it proves the placeholder is still shown once the response is in, not only in flight. The menu/tests.rs comment order and the other notes are left.

## Phase BK real-app test (qa-tester, 2026-11-23, `feat/selection-actions` d89142aa)

Driven in tmux (120x40, also 80x24 and 60x16) against a loopback echo target (`scripts/qa/bk_echo.py`), throwaway config/data/project dirs. Mouse was SGR sequences injected through tmux (a real pointer was not available). Confirmed in the app: QA-2428 (normal end, Esc, 30 s timeout, SIGTERM of hexe mid-run: no `sleep` left), QA-2429 (broken project variables.toml: Set variable refused with `variables.toml did not load`, file sha256 unchanged), QA-2430 (a palette opened over a running prompt was not overwritten when the command finished), QA-2434 not reachable (a Temporary project is still a project), QA-2433 not reproducible by hand (timing).

### QA-2438: Replace selection output is not byte-exact for non-UTF-8 output   [fixed]  severity: major
Item: P0.4   Build: d89142a   Env: tmux 120x40 and 80x24, Linux
Steps: 1. Recast tab with a text body, triple-click the body line. 2. Palette `pipe`, Enter, clear the prefilled command, type `printf '\377\376\000A\200\r\n'`, Enter. 3. Click `[ Replace selection ]`. 4. Switch the request to `hex`.
Expected: the 7 bytes `ff fe 00 41 80 0d 0a` replace the selection (raw bytes are authoritative).
Actual: the dialog shows `��\x00A�` and the request now holds `ef bf bd ef bf bd 00 41 ef bf bd` (each invalid byte became U+FFFD, the trailing CR LF is gone): silent corruption of binary results (`gzip`, `base64 -d`, `xxd -r`). Piping a binary selection IN is byte-exact (`od -An -tx1` showed `ff fe 00 41 80 81 0d 0a 00`).
Fixed (2026-11-23): the replacement goes as bytes through a new runtime `Action::ReplaceSelection` that the focused editor applies with `Editor::replace_selection` (one undo step, the new bytes selected), with QA-2430's tool/span/bytes guard kept and a `Pipe · nothing replaced` toast if the editor did not take it. Deliberate line-ending rule (`verbs_app::strip_final_newline`): exactly one final `\n` or `\r\n` is dropped (the line end `echo`/filters print); everything else is kept, including a lone final `\r` and any further newline. So this repro now yields `ff fe 00 41 80`; print `\r\n\r\n` to keep one CRLF. The dialog's `\xNN`/U+FFFD preview is unchanged (display only).

### QA-2439: after a cast the request pane shows the sent bytes, and the next edit makes the placeholders literal   [fixed]  severity: major
Item: P0.2   Build: d89142a   Env: tmux 120x40
Steps: 1. Global/project/target variables set (`tok` under `[target."http://127.0.0.1:18099"]`). 2. Recast request `GET /api/{{base}}/{{tok}}?x={{7*7}} ...`, F5. 3. Look at the request pane, then type any character at the end of line 1.
Expected: the tab keeps and shows `{{base}}`/`{{tok}}`; only the attempt and history show the substituted bytes.
Actual: the tab title and `recast.json` `request` keep the placeholders, and the wire and history bytes are right (`GET /api/TARGETBASE/TARGETTOK?x={{7*7}}&u={{undefined}}`; `{{7*7}}` verbatim; a CRLF value in a header is refused unsent), but the request pane shows the attempt's bytes (`GET /api/TARGETBASE/TARGETTOK...`, 149 B). Typing there starts a `draft` from those bytes, so the template (and the secret) becomes literal text without a warning.
Fixed (2026-11-23): a single cast whose `{{name}}`s the store filled records the request as written in the new `HistoryItem::written` (persisted in `recast.json`, absent when nothing was substituted); `RecastTab::request()` shows that for an attempt, so the pane, an edit's fork, a re-send (substituted again), Duplicate/Copy/Send to Ritual all use the placeholders, while `HistoryItem::request` and the history row stay the bytes sent (rule 2). The request border says `{{variables}} filled on cast · sent bytes in Logger`. `cast_template()` falls back to `written` too. Group casts are unchanged (their attempts still show the rendered bytes; `template` as before).

### QA-2440: Pipe result dialog with `[ Replace selection ]`: full-height dialog and a clipped `[ Close ]`   [fixed]  severity: minor
Item: P0.4   Build: d89142a   Env: tmux 120x40, 80x24 and 60x16
Steps: 1. Select the body line in an editable Recast request. 2. Pipe to shell `echo hello`. 
Expected: a compact dialog like the one without Replace (no selection, or a response pane), all four buttons visible.
Actual: the dialog fills the pane height with 15+ blank rows and the button row reads `[ To Transmuter ]   [ Copy ]   [ Replace selection ]   [` with `[ Close ]` cut off at the 56-cell width (unclickable; Esc still works).
Fixed (2026-11-23): the button is `[ Replace ]` (key `r`), so the four buttons take 54 of the 56 inner cells; the dialog then fits and is drawn compact instead of in the full-height scrolling review layout. Test: every button visible, the dialog `ReviewView::Full` and `[ Close ]` answering a click at 80x24 and 60x16.

### QA-2441: a variables.toml that fails to load is not explained in the app   [fixed]  severity: minor
Item: P0.2   Build: d89142a   Env: tmux 120x40
Steps: 1. Write `[vars]\nkeep = "me"\noops = 1` (or a >256 KiB file) to `<project>/variables.toml`. 2. Palette `variables`, press `r`.
Expected: the dialog or toast names the file and the error (line/column; docs promise "reported with its line and column").
Actual: toast `Variables reloaded`, the dialog lists the other scopes or `No variables yet. ... write variables.toml ...` (misleading, the file exists). The error is only in the log (`TOML parse error at line 3, column 8`); Settings > Problems says `Nothing here`. The Set variable refusal (`variables.toml did not load · fix it, then Reload`) is the first place the user learns of it, and does not say which scope. (Startup shows a one-off toast for an oversized file.)
Fixed (2026-11-23): the engine keeps each unloaded scope's reason (`EngineHandle::vars_not_loaded`); the reload toast is `project variables.toml failed · line 3, column 8` (warn, ≤48 cells) instead of `Variables reloaded`, and the Variables view leads with `! project variables.toml did not load · <reason>` (TOML source excerpt dropped) plus `Its variables are not used until it is fixed; then Reload.`, and says `No variables loaded.` instead of the "No variables yet … write variables.toml" hint. Settings › Problems and the Set-variable refusal wording are unchanged.

### QA-2442: multi-line paste into the Pipe prompt is silently altered   [open]  severity: minor
Item: P0.4   Build: d89142a   Env: tmux 120x40, bracketed paste
Steps: 1. Open Pipe to shell, clear it. 2. Bracketed-paste `echo A` LF `echo B`.
Expected: refused, or newlines shown/converted visibly.
Actual: with CR line ends the line breaks are dropped (`echo Aecho Btab`, and ran); with LF only the text after the first line is dropped (`echo A` ran). Tabs dropped.

### QA-2443: small wording nits   [open]  severity: trivial
- Set variable name `1abc` says `letters, digits, _ - . only` (the rule broken is the leading digit).
- A timed-out or killed command with no output still offers `[ To Transmuter ]` and `[ Copy ]`.
- A command over the length cap shows `command too long` and the prompt is emptied.

### Phase BK results (no new issue)
Quick Cast (keyboard, right-click, Space `z`, palette `cast a check`): matching checks only for a param value, every check for a free selection, last-used first, scan appears in Jobs/Scanner, out-of-scope target refused (`Scan not sent · target ... is not in scope`), empty selection says `Quick Cast · nothing selected`, response pane has no Quick Cast row. Pipe: `tr a-z A-Z`, `wc -c` on the whole message (94), `od` on a binary selection, `yes | head -c 50000000` (8 MiB kept, 52 ms, RSS 144 MB), `cat /dev/zero`, `less`, `read </dev/tty`, `kill -9 $$` all end cleanly; Esc cancels and kills the group; 30 s timeout kills the group; placeholder, `running... · Esc cancels` and warn row confirmed. Variables: precedence (project-target, global-target, project, global as documented), Reload re-opens the dialog and Enter closes it, FIFO at the global path and a 340 KB project file do not hang, `target.host` refused as a name, rapid Set variable x3 kept all three at 0600, multi-line value written as valid TOML, body variable with fix-Content-Length on cast sent `Content-Length: 17`. Not tested: a real pointer, a selection splitting a multi-byte character (cannot be made in the editor), Reload racing an edit (QA-2433, timing), no-project `this session only` (QA-2434; a Temporary project is a project), Windows.

## Phase BK review — P0.3 hook points (qa-engineer, 2026-11-23, `feat/selection-actions` ccf02722..6b9a6275)

Checked and holding: a hook cannot change the connection target (only bytes; `host` is matched against the target's host, never the `Host` header); the scanner gates every rendered (hooked) step and Recast groups keep the QA-1845 gate on the hooked bytes (an accepted out-of-scope member whose path a hook changes is refused, fail-closed); QA-1849 consent compares targets from `Location`, which no hook touches; the Apprentice's sender and `run_check` have no hooks; `InsertObservers` contains each observer's panic and Canary's tests pass; `HooksChanged` is not sent at engine start; `HistoryItem::hooks`/`written` are serde-defaulted (old `recast.json` loads), the row and the attempt hold the bytes sent and the draft never gains a hook's header.

### QA-2444: a hand-followed redirect to another host carried a `host`-filtered hook's header (its token)   [fixed]  severity: major
Repro: hook `host = "api.example.com"`, `set_header = { name = "X-Key", value = "{{token}}" }`; cast to api.example.com, the response is `302 Location: https://other.example/`; follow it by hand and confirm the other host. The hop request is built from the bytes sent (`final_exchange`), so it went out with `X-Key: <token>` to other.example. `next_request` strips only Authorization/Cookie/Proxy-Authorization cross-origin. The docs promise "a token is never added to a request to a host you did not name". (Auto-follow is not affected: it never leaves the host.)
Fix: `HookSet::strip_for_hop` / `SendEngine::unhooked_for_hop`: `follow_redirect` removes every header a `host`-filtered `set_header` hook sets for the hop's source host but would not set for its target (enabled or not, as it may have been turned off since), before the scope check sees the hop. `replace` hooks are not undone (no variables there; documented).
Test: `crates/hexe-core/tests/hooks.rs::a_hand_followed_hop_to_another_host_drops_a_host_filtered_hooks_header`.

### QA-2445: two quick toggles of one hook could end on the wrong state   [fixed]  severity: minor
Each toggle spawned a write task that re-applied its own value under the io lock; on a multi-thread runtime the second toggle's task can take the lock first, so off-then-on ended off (set and file agreeing on the state not asked last).
Fix: `HookPaths::wanted` records the last state asked per hook in call order; the write applies that.
Test: `engine::user_hooks::tests::two_quick_toggles_end_on_the_last_one_asked_whatever_the_write_order`.

### QA-2446: hook flags are delivered (blocking) and silently dropped past 256   [fixed]  severity: minor
The forwarder `deliver`s one `PluginActivity` per flag into the shared UI channel (plugins `offer`); a post-receive hook matching every row of a Ritual attack or a big scan holds that channel full behind flags, and once the 256-report queue fills further flags are dropped with only a debug log, so a flag can be lost with no trace in the app. Expected: `offer` the flags, count drops, and show `N flags dropped` in the Extensions activity log.
Fix (P0.3 fix round): the forwarder `offer`s every notice; a flag dropped by the sink's queue or the UI channel is counted and the running total reaches the UI as one `EngineNotice::HookFlagsDropped` (it waits for room, never holds flags behind it); the Extensions activity heading says `N flags not shown`, the Hooks menu a header row. Unseen flags leave a `flags N` chip (Hooks menu title, Extensions tab / lens navigation row) until Extensions is shown.
Tests: `engine::user_hooks::tests::flags_are_offered_and_the_dropped_ones_are_counted`, `app::hooks_app::tests::unseen_flags_leave_a_chip_until_the_activity_log_is_shown`.

### QA-2447: post-receive regex cost on the history insert task   [open]  severity: minor
Each insert runs every applicable hook over up to 1 MiB per side, before the store's `Added` notifications: 256 hooks make up to 256 MiB scanned per row; a pattern whose lazy DFA thrashes inside the 1 MiB cache (e.g. `(?-u)[\x00-\xff]*a[\x00-\xff]{3000}`) falls back to the PikeVM, O(NFA states × bytes). The file is user config, so this is self-inflicted, but a project file shared by a teammate is enough. Expected: a `RegexSet` prefilter or a per-insert byte/time budget across hooks, or run them off the insert task.

### QA-2448: pre-send `replace` hooks apply twice on a redirect hop; the hop's scope check sees it before its hooks   [fixed]  severity: trivial
(a) Hops (auto and by hand) are built from the hooked bytes and hooked again, so a non-idempotent `replace` (`foo` → `foo-bar`) yields `foo-bar-bar` on the hop. (b) `follow_redirect`'s `allow` checks the hop before `run` hooks it, so a `replace` that rewrites the path can move a hand-followed hop's path after the check (single casts are not scope-gated anyway; groups and the scanner are gated after hooks). Expected: build hops from the pre-hook request (keep it per attempt/hop) and gate the hooked bytes.
Fix (P0.3 fix round): `HistoryItem::unhooked`/`Hop::unhooked` (and `StepRun::unhooked` for group casts) keep the request before its hooks; auto-followed and hand-followed hops are built from it (`final_unhooked`) and hooked once by their own send. Recast's hooks moved from the send task into `prepare` (vars, framing, hooks, synchronously), so `follow_redirect`'s scope check sees the hooked hop; a refusal ends the send. QA-2444's `unhooked_for_hop` strip is kept (attempts recorded before this keep only the bytes sent).
Tests: `crates/hexe-core/tests/hooks.rs::an_auto_followed_hop_is_hooked_once`, `::a_hand_followed_hop_is_hooked_once_and_gated_after_its_hooks`.

### QA-2449: review notes   [open]  severity: trivial
- A toggle whose write fails leaves the hook toggled in memory while the file keeps the old value (an error toast says so; a restart reverts). Acceptable, not silent.
- A symlinked `hooks.toml` is read through and replaced by a regular file on the first toggle (as QA-2437 for variables).
- A hooked attempt stores the request twice in `recast.json` (`written` + `request`).
- `HistoryItem::hooks` records only the first request's hooks, not each hop's.
- Docs (done in this review): `host` is the connection host, not the `Host` header; `replace` may insert line breaks (headers, a second request, broken framing) by design.

### QA-2450: the tab's "Fix Content-Length on cast" runs before pre-send hooks on a single cast   [fixed]  severity: minor
Item: P0.3   Build: ba8ac0eb   Env: tmux, 120x40, Linux 6.12
Steps: 1. Hooks file with a `replace = { pattern = "hello", with = "hello-hello-hello" }` hook (no `fix_length`). 2. Recast tab from `curl http://127.0.0.1:18081/p -d "hello world"` (loopback echo target `scripts/qa/bk_echo.py`). 3. Palette `Recast: Fix Content-Length on cast (this tab)` (request title shows `auto length`). 4. Click `[ Cast ]`; read the bytes the target received.
Expected: CONFIG.md says hooks run "before the length fix", and a group cast does (`with_content_length_fix` after `hooked`); with the option on the sent `Content-Length` should match the hooked body (23).
Actual: `Content-Length: 11` with a 23-byte body (`hello-hello-hello world`). `RecastEngine::prepare` calls `prepare_request` (the length update) and only then `hooked`, so a body `replace` leaves a stale length even with the option on. `fix_length = true` on the hook works (20 for `world-and-more`). Either run the update after the hooks on single casts too, or document that the option does not see hook changes.
Fix (P0.5 lane, 2026-11-24): `RecastEngine::prepare` now runs the protocol preference, then the hooks, then the length fix (`apply_protocol` / `apply_length_fix`, `prepare_request` = both for group casts); the request before the hooks gets its own length fix as before. Test: `crates/hexe-core/tests/hooks.rs::a_single_cast_fixes_the_length_after_the_hooks` (`Content-Length: 23`).

### QA-2451: Hooks menu banner truncates the reason; startup toast carries a raw multi-line TOML snippet   [fixed]  severity: minor
Item: P0.3   Build: ba8ac0eb   Env: tmux, 120x40 and 80x24
Steps: 1. Project `hooks.toml` with an unknown key (`bogus=1`), or a bad TOML header. 2. `Reload hooks`, open `Hooks…`; start hexe with a broken global `hooks.toml` and read the status line.
Expected: the three-row banner names the file and the whole reason.
Actual: row 3 ends in `…` (`line 9, column 1 · unknown field \`bogus\`, expect…`, `invalid table header · expect…`, `{{token}} needs a \`host\` fil…`, `a pre-send hook needs exactly …`), so what was expected or which field is cut off. The startup status line shows the toml crate's raw multi-line caret snippet flattened (`... line 3, column 1   | 3 | bogus=1   | ^^^^…`). Wrap the reason over two rows or shorten it.
Fix (P0.5 lane, 2026-11-24): the menu shows the whole reason word-wrapped over header rows (each problem of a file starts a row, line number first; at most 8 rows), and the startup warning is one line (`crate::ui::one_line_reason`: the toml excerpt rows dropped, `TOML parse error at` stripped). Tests: `app::hooks_app::tests::the_empty_menu_says_where_hooks_go_and_a_broken_file_says_why`, `::a_toml_error_reason_is_one_line`; menu snapshots updated.

### QA-2452: "hook X applied on cast" is in the footer only, and absent at 80 and 60 columns   [fixed]  severity: minor
Item: P0.3   Build: ba8ac0eb   Env: tmux, lens shell, 220/120/80/60 columns
Steps: 1. Enable a pre-send hook (`set_header`), cast from Recast. 2. Resize to 220, 120, 80, 60 columns and read the screen.
Expected (task text): the request border says `hook X applied on cast …`.
Actual: the note sits in the status footer, after the cursor position: 220 cols `hook add-h applied on cast · sent bytes in Logger` (with variables `hook add-h + {{variables}} applied on cast …`); 120 cols only `hooks applied` (no id); 80 and 60 cols nothing at all, so a narrow terminal gives no sign that the sent request differs from the pane. The request title border shows `Request !` only.
Fix (P0.5 lane, 2026-11-24): under the lens shell the note is drawn in the request's own rule, focused or not (the status line keeps it for the focused editor): the widest title that leaves room for a note form, then the widest form that fits (`hook add-h applied on cast · …`, `… applied on cast`, `hook add-h applied`, `hooks applied`); with no room for any, the title says `Request · hooked` (`vars filled`, `sent h1.1` for the other cases). Classic gains the `hook add-h applied` form before `hooks applied`. 120x40: `Request · 144 B ━ hook add-h applied`; 80x24 (40-cell pane): `Request · hooked`; 60x16 (stacked): `hook add-h applied`. Test: `tools::recast::tests::snapshot_hook_note_on_the_request_rule_at_three_widths` (three snapshots).

### P0.3 real-app test log (qa-tester, build ba8ac0eb, tmux 120x40, loopback echo targets)
Acceptance: pre-send `set_header` reached the target with the hook on and not with it off (keyboard Enter and mouse click toggles, and the Space-menu `hooks…` row by click); `hooks.toml` changed only by one `enabled = …` line (comments kept, other bytes identical); the post-receive hook flagged (Extensions activity `flag-a · Low · A one · #id`, `extensions flags N` in the Space menu, `flags N` in the Hooks title, cleared by opening Extensions; the pane draft never gained `X-Pentest`).
Confirmed fixed in the real app: QA-2438 (pipe Replace of `a\xff\xfeb\n\n` left exactly `61 ff fe 62 0a`, hex view), QA-2439 (pane and next edit keep `{{token}}`; wire has the value; footer `hook add-h + {{variables}} applied on cast`), QA-2440 (four buttons at 80x24 and 60x16), QA-2441 (broken variables.toml: file, line/column, reason), QA-2444 (hand-followed 302 from 127.0.0.1 to 127.0.0.2: second host got no `X-Key`, first host did), QA-2445 (31 keyboard toggles and 41 mouse clicks, file and menu agree), QA-2446 (1500 then 3000 flags from a match-everything hook through the proxy under `xargs -P16`: `flags 3000`, no loss, UI palette latency 50 ms; the `N flags not shown` line was not triggered), QA-2448 (replace `/x` -> `/x-bar` on a hand-followed hop gives `/x-bar`, once).
Hostile files (app started and stayed up, named the file and reason, never rewrote an unloaded file): unknown key, two actions, action not fitting `on`, duplicate ids (same file: refused with the line; across files: both listed, toggled independently), 300 hooks (refused, 250 loaded and scrolls), 300 KB file, `(a+)+$`, CR/LF in a header name and value, `{{token}}` without host, binary garbage, empty and absent file, global broken + project good (and the reverse), FIFO and chmod 000 at startup and on reload, read-only directory (error toast `not saved · Permission denied`, file untouched), symlink (replaced by a regular file on toggle, QA-2449 note). Order (set A=1, set A=2, set B, remove B -> `X-A: 2`, no `X-B`), `replace` on Host / request line / `remove_header Host` apply to the bytes (connection stays on the tab's target), a scanner quick scan with an absolute-form request-line hook still connected only to the in-scope target, quit while 25 toggles were queued exited 0 with a valid file, toggles via an outside edit without Reload kept the outside edits.
Not tested: a real pointer (only synthetic SGR mouse), group casts with hooks, a 50 MB Recast body (a curl `@file` import is not read, so no large request could be loaded), hooks on a scanner scope refusal with a path-limited scope, `N flags not shown` (no drops reached).

### QA-2453: a pre-send `replace` can multiply the request without bound, on the UI thread for a single cast   [fixed]  severity: major
Item: P0.3 (found in the P0.5 review)   Build: 6e7b5492   Env: unit test
Steps: a `replace = { pattern = "x", with = "<8 KiB>" }` hook; cast a request with a 1 MiB body of `x`.
Expected: bounded work and memory.
Actual: `HookSet::pre_send` called `replace_all` with no cap: 8 KiB per matched byte is an 8 GiB allocation, built in `RecastEngine::prepare` on the UI thread (and in the scanner/group sends); an OOM abort does not restore the terminal.
Fix (QA, P0.5 review): `replace_capped` builds the result match by match and skips the hook, reported (`the replacement would grow the request by more than 1024 KiB`), once it grows past `MAX_REPLACE_GROWTH` (1 MiB) over the input; `$1`/`${name}`/`$$` expand as before. CONFIG.md says so. Test: `hooks::tests::a_replace_that_would_blow_up_the_request_is_skipped`.

### QA-2454: `find_bytes` was quadratic, so one call ran seconds past a script's 250 ms budget   [fixed]  severity: major
Item: P0.5   Build: 6e7b5492   Env: debug test build
Steps: a hook (or plugin) script `let b = blob(540000, 97); let n = ""; n.pad(270000, 'a'); n += "b"; loop { find_bytes(b, n); }`.
Expected: stopped near the 250 ms budget.
Actual: 1.56 s per call (the window scan is hay × needle; the budget is checked only between operations, and one native call is one operation). Every script hook waits behind it on the one worker; a plugin script blocks its caller.
Fix (QA): `memchr::memmem::find` (already a direct dependency), linear; results unchanged (`0` empty needle, `-1` absent). Test: `tests/hook_scripts.rs::find_bytes_is_linear_so_one_call_cannot_outrun_the_budget` (fails at 1.56 s on the old code, 255 ms now).

### QA-2455: Recast runs variable substitution and every pre-send hook on the UI thread   [open]  severity: minor
Item: P0.3   Build: 6e7b5492
`RecastEngine::send` / `follow_redirect` (called from the UI) run `prepare` inline: `vars::substitute`, the protocol conversion, up to 256 hooks (each clones the request; `replace` is a regex pass over the whole request) and the length fix. Linear in request size × hooks, and memory is now capped (QA-2453), so not a hang, but a multi-MiB Recast body with many hooks janks the UI. Must move into the spawned send task (with its error reporting) **before** pre-send scripts are built; the P0.5 line already defers them for this reason. Not fixed here: not a contained change (`prepare` mutates the tab and returns errors synchronously).

### QA-2456: other single native calls can still outrun the script budget   [open]  severity: minor
Item: P0.5   Build: 6e7b5492   Env: debug test build
The time budget is checked between operations. Measured (debug): `a.pad(500000, 1); a.sort()` 1.2 s; a 1 MiB `split("")` 0.5 s. Bounded by the array (540,672) and string (2 MiB) caps, and release builds are several times faster, so the worker stalls for at most about a second per call, never for good. Options: a lower array cap for hook scripts (the blob cap only needs 2 × 256 KiB of `raw`), or run hook scripts with a per-call watchdog that marks the hook faulted.

### QA-2457: queued exchanges run with the hook set of the time they were queued   [open]  severity: minor
Item: P0.5   Build: 6e7b5492
A job carries clones of its hooks (`ScriptJob::hooks`). After a Reload, a toggle off or a project switch, up to 64 queued exchanges still run the old scripts (each up to 250 ms), their flags attributed to hook ids that may no longer exist, and their faults counted on the old `HookScript` (invisible). Expected: the worker re-reads `SharedHooks` per job (skip a hook no longer present/enabled) or a reload generation drops stale jobs. Project switch / engine restart not traced end to end (whether the old sink still reaches the new UI).

### QA-2458: review notes (P0.5)   [open]  severity: trivial
- Sandbox checked and holding (debug build, direct `script::run` probes): unbounded recursion → Rhai `Stack overflow` at call depth 32 on a 2 MiB thread, no abort (test added to the hostile list); 30,000-deep `(`/`[`/`{`/`if` nesting and 60,000 unary operators → `Expression exceeds maximum complexity` at compile in ~3 ms; `eval` disabled, `import` refused (dummy resolver, 0 modules); no file/network/process/env function exists; `timestamp()` is the only time read; arrays/maps of large strings or blobs stop at the size caps or the time budget, resident memory stayed flat; a 2 MiB title is cut to 200 characters; a span outside the message becomes `0..0`.
- `host = "*.com"` is a valid filter, so one wildcard hook sees (and, with variables, reads the variables of) every `.com` host regardless of scope. By design of the `host` rule, but worth a sentence in CONFIG.md "Script hooks".
- A fault reason can carry script-chosen text (`throw ex.vars.token`, or a Rhai index error naming a value) and is written to the log file by `tracing::warn!` as well as the activity log. A script is user-written, so not a leak by itself; consider logging the hook id and row only.
- `check_name` allows bidi/zero-width characters in a script name; the menu escapes them (`ui::escape`), so display only.
- A FIFO swapped in between `metadata` and `open` would block the blocking load task under the io lock (needs write access to the project folder; open with `O_NONBLOCK` to close it).
- A `hooks.toml` symlink reads `scripts/` beside the link, not beside its target (consistent with "beside the file that names it"; undocumented).
- Faults: per `HookScript`, per session; a toggle keeps the count and the stopped state, Reload resets, nothing persisted; a fault report lost to a full report queue still shows in the menu (`! N faults`), so never fully silent.
- Plugin behaviour change (`print`/`debug` silenced, `sleep` refused, three helpers added): the built-in demo plugin and the EXTENSIONS.md samples use none of them; a script's own `fn header`/`fn finding` takes precedence over the registered helper in Rhai, so no existing script breaks. `API_VERSION` covers the Rust boundary types, which did not change: no bump needed (a minor bump would be defensible if script helpers are ever versioned with it).
- Test: the documented example now also takes its `hooks.toml` block from CONFIG.md, not a test constant (`the_documented_example_script_works`, fixed in the review).

### QA-2459: a script hook's row loses `script name.rhai` when the id or host is long, or when it is `stopped`   [open]  severity: minor
Item: P0.5   Build: 40fd318d   Env: tmux, lens shell, 80x24 and 60x16 (also 120x40), Linux
Steps: 1. Project `hooks.toml` with `[[hook]] id = "hook-number-0" on = "post-receive" host = "127.0.0.1" script = "boom.rhai"` (script is `fn post_receive(ex) { throw "x" }`), 30 such hooks or one with `host = "long-host-name.example.com"` and `id = "debug-page"`. 2. Reload hooks, cast 3 exchanges so every hook stops (or leave a long host on a healthy hook). 3. Open `Hooks…` at 80x24 and 60x16.
Expected (docs/ux/hooks.md, review fix): row `✓ id · post-receive · [host ·] script name.rhai`, the host cut first, the script's name kept.
Actual: the host is cut (`127.0.0.…`) or kept whole and the script is dropped: `✓ hook-number-0 · post-receive · 127.0.0.…  stopped`, `✓ debug-page · post-receive · long-host-name.examp…`, `✓ a-very-long-hook-identifier · post-rece…  stopped`. The menu is 56 cells wide at every size, so the user cannot tell which script a stopped hook runs. A healthy row with a short id and a short host (`✓ slow · post-receive · script slow.rhai`) is fine.

### QA-2460: the `out-of-scope` live tip fires for an in-scope proxied row, and takes the slot of the `hook-flag` tip   [open]  severity: minor
Item: P0.5 (tutorial gate; the tip itself is older)   Build: 40fd318d   Env: tmux 120x40, fresh `XDG_STATE_HOME`
Steps: 1. Project scope `[[include]] host = "127.0.0.1"` (also tried with `port = 18081`); post-receive script hook without `host` (the CONFIG.md example). 2. Press a key (so the app counts the user as active), dismiss the lens note, `curl -x http://127.0.0.1:18080 http://127.0.0.1:18081/a1`. 3. Read the tip strip.
Expected: no tip about scope (the row is in scope: the hook, which is scope-gated strictly, flagged it); the `hook-flag` tip.
Actual: `HEXE asks before it sends anything out of scope.` appears (counted in `tutorial.toml`, up to 3 times, once per row), and the `hook-flag` tip is dropped while it is up (one tip at a time). With an empty scope, or a hook with `host` and no scope, the `hook-flag` tip shows as documented. `app_live.rs` `live_notice` tests `scope.url_in_scope(&summary.url)`; the summary URL probably lacks what `UrlParts::parse` needs. Not P0.5 code, but it hides the new tip in the common case.

### QA-2461: trivial notes (P0.5 real-app test)   [open]  severity: trivial
- The `! stopped · choose "Reload hooks" below to retry` line is exactly the menu's inner width, so it touches the right border (`retry┃`) while every other line keeps a space.
- docs/ux/hooks.md names the test `tutorial::live_tests::the_first_hook_flag_brings_its_tip_once`; it lives at `app::live_app::tests::the_first_hook_flag_brings_its_tip_once` (passes).
- A `hook-flag` moment dropped because another tip was up is retried on the next flag (good), but a dialog open at the first flag drops it for good only until the next flag; fine, noted for the record.
- Once, a 250-curl flood against a hook set of three script hooks (one stopped by `Script terminated`) took 30.1 s instead of ~1.5 s (some curl hit `-m 30`). Four repeats of the same flood (also with Reload hooks pressed six times meanwhile) finished in 1.1 to 2.1 s with 250 x 200. Not reproduced; recorded in case it is a proxy stall, not the hook worker.

### P0.5 real-app test log (qa-tester, build 40fd318d, tmux 120x40, loopback echo targets, throwaway dirs, isolated XDG_STATE_HOME)
Acceptance (CONFIG.md example script verbatim): confirmed. A proxied curl and a Recast cast (button click) of an in-scope exchange flagged: `flags N` in the Hooks title, activity `debug-page · Medium · Debug mode on at http://127.0.0.1:18081/recast1 · #28`, toast `Hook debug-page · #N · …`; `Go to id 28` in Logger opened row #28 (Proxy history filters out a Recast row, by design). Toggle off by Enter and by click: no flag; toggle on by click: flag; edit script, no Reload: old behaviour keeps running; off + edit + Reload hooks + on: the new behaviour flags.
Confirmed in the real app: fault wording (`! 1 fault · Runtime error: …` in the menu; `! script failed · …` in the activity log and toast; `! script stopped after 3 faults · …`), the third fault announced as a toast while `Hook … on` was showing, stopped row copy `! stopped · choose "Reload hooks" below to retry` + reason, Reload brings it back; 33-finding script reported once (`script returned 33 findings · first 32 kept`) and again after Reload; skipped-exchanges header (3 lines, exact copy) and the UI answered in 1.3 s during a 250-request flood; broken file banner with hook, line and the script's own position, `none of its hooks run until it is fixed` / `then Reload hooks`, file md5 unchanged at 120/80/60 columns; Recast request rule `hook add-h applied` / `vars applied` / `hooks applied` at 120, 80 (`hook applied` as the title) and 60 columns; QA-2453 (20 KB body, 8 KB replacement: toast `Hook grow not run · the replacement would grow the request by more than 1024 KiB`, UI responsive); QA-2454 (60 KB needle over a 120 KB body: both script hooks flagged all 10 exchanges promptly). NOT confirmed: row labels keep the script name (QA-2459).
Tutorial tip `hook-flag`: shown on the first flag (key pressed first), 3 showings over 3 restarts then none (`tutorial.toml` shown = 3), not twice in a session, not over the open Hooks menu (nor after it closes), `Don't show again` by click and by palette both set `dismissed = true` and later sessions show nothing; the headless tests `the_first_hook_flag_brings_its_tip_once` and `every_tip_fits_one_line_at_80_columns_and_its_keys_resolve` pass. Not played: the tip during a running tutorial (the Start-the-tutorial dialog click did not open it reliably in tmux; covered only by the code path `live_on()` and the unit test), and a keyboard `Don't show again` chord (no default key; palette used).
Hostile (app stayed up, every case contained): `loop {}` (Too many operations), unbounded recursion (Stack overflow), string/array growth (Length of string too large / Script terminated), 10,000 findings, a 4 MiB title, span out of range and negative, runtime `import`, `eval` (refused at load, names the line), `sleep` (error), `print`/`debug` (silent), `os::env`, `open()` (not found), returning an integer (fault), non-UTF-8 binary body (found `ZZ` at the right byte offset); path cases (absolute, `..`, `sub/../x`, symlink out, FIFO, 70 KB script, missing, `.txt`, directory, empty, control character, symlinked `scripts/`) each refused with a named reason, hooks.toml never rewritten; same script name in global and project folders each ran its own script; out-of-scope host: no-host hook silent, `host` hook flags; variables: empty without `host`, filled with it; Reload hooks x6 during a 300-request flood fine; Ctrl+Q while 200 requests queued behind a script: exit in 1.1 s, status 0; the seven sample plugins load and flag as before. Hooks menu at 80x24 and 60x16 with 30 stopped rows: scrolls (Down, End), Esc and an outside click close it; 30x10 and 20x8 show the too-small screen.
Not tested: a real pointer (synthetic SGR only), a pre-existing `kill -9` of the app, restoring the terminal's termios under tmux (the pane just closed), 50 MB bodies, a keyboard-only `Don't show again`.

### QA-2462: Apprentice pending send at 60x16: `[ Approve ]` is cut off the button row   [open]  severity: minor
Item: UA1 (APPRENTICE-01)   Build: 3ac3a289   Env: hx.sh/tmux, 60x16, Linux
Steps: 1. Temp project, scope 127.0.0.1, `apprentice.start_tier2`. 2. Queue a POST with `scripts/qa/ua1_mcp_send.py 8072 <port>`. 3. Resize to 60x16, PgDn to the end.
Expected: all four buttons (or give-way that keeps Deny and Approve) reachable by mouse.
Actual: the row reads `[ Deny ] [ View request ] [ Show values ]`; `[ Approve ]` is not drawn, so it cannot be clicked (`y` still works). 80x24 and up are fine (all four, clickable).

### QA-2463: Canary list cues are cut at 80 columns   [open]  severity: minor
Item: UA1 (CANARY-01)   Build: 3ac3a289   Env: hx.sh/tmux, 80x24, Linux
Steps: 1. 14 canaries, 50 hits on tok1. 2. Focus Hits, wheel to the middle.
Expected: the `↑ N above · ↓ N more` cue readable.
Actual: the Canaries title reads `↑ 1 a…` / `↓ 1 m…` and, with `50 new`, `↑ 1…`; the Hits cue is `↑ 23 above · ↓ 18 mo…`. The cue is present and correct, only clipped. Also `Home` in the canary list answers `Move to top: not available yet`.

UA1 real-app summary (build 3ac3a289): MAP-01, FINDINGS-01 (and the manual-finding negative), CANARY-01 (incl. wheel no-snap-back, click-after-scroll) and APPRENTICE-01 (PgDn/PgUp, `↑ N above`, clickable buttons, resize) pass. Apprentice Tier 2 is unavailable in the example project, so the pending send was queued from a `--temp` project via `scripts/qa/ua1_mcp_send.py`.

### QA-2464: Show in Traffic on a deleted request says "not in the current filter"   [fixed in 134d0f30; confirmed at ecea59c2: Comparer item and finding evidence, #N no longer exists, filter untouched, Send to Recast says the request no longer exists]  severity: minor
Item: UA2 (CANARY-03)   Build: bb736ae1 (hexe-ua2)   Env: hx.sh/tmux, 120x40, Linux, --temp project
Steps: 1. Canary hits for token T. 2. Traffic: delete request #5 (`Del`, `y`). 3. Signals › canary, select hit #5 (still listed), `.`, `Show in Traffic`.
Expected: a line saying the request was deleted (or the row is gone).
Actual: Traffic opens on another row with `#5 is not in the current filter`; the row is not hidden by a filter, it no longer exists. `Ctrl+R` on the stale hit still works (bytes cached), which is fine.

### QA-2465: Comparer item from a scanner/Logger row: `Show in Traffic` is disabled with "not a proxy row"   [fixed in 558a1794; confirmed at ecea59c2: Logger row item, Show in Traffic enabled and lands on #21, no Send to Comparer row]  severity: minor
Item: UA2 (COMPARER-02)   Build: bb736ae1   Env: hx.sh/tmux, 120x40, Linux, example project
Steps: 1. Findings F-1 › Show in Traffic (scanner row #32), `.` › Send to Comparer (response). 2. `Ctrl+G c`, `.`.
Expected: `Show in Traffic` enabled (Traffic lists scanner rows; Findings' own Show in Traffic lands on #32).
Actual: the row is greyed `not a proxy row`; the item label reads `Logger #32` while the tool is called Traffic (CONV-11). A proxy row (`Proxy #4`) works. Also the menu leads with `→ Send to Comparer` while already in Comparer.

### QA-2466: Scan issue `t` leaves the internal scan id in the Traffic filter chip   [open]  severity: minor
Item: UA2 (SCAN-03)   Build: bb736ae1   Env: hx.sh/tmux, 120x40, Linux
Steps: 1. Run a scan, `Alt+Shift+S`, `Tab` to Issues, `Down`, `t`.
Expected: chip reads `scan #N` (acceptance line).
Actual: the row is selected correctly (`3/6`), but the filter reads `Scanner / scan:q-ftSNY11Otll3`.

### QA-2467: NO_COLOR, Scans: unfocused task and issue lists both keep a reverse selection bar   [open]  severity: minor
Item: UA2 (SCAN-02)   Build: bb736ae1   Env: HX_ENV=NO_COLOR=1, 120x40
Steps: 1. Run a scan, `Alt+Shift+S`, `Tab` until the Issue detail is focused. 2. Capture (`\e[7m` on the selected row of both lists).
Expected: one focus cue on screen (U0: an unfocused list keeps only `▸`).
Actual: the task row and the issue row are both reverse video while the detail pane has focus. (The evidence match itself is bold+underline under NO_COLOR: good.)

### QA-2468: Two identical canary hit rows when a token appears twice in one message   [open]  severity: trivial
Item: UA2 (CANARY-04)   Build: bb736ae1   Env: hx.sh/tmux, 120x40, --temp project
Steps: 1. `curl -x proxy 'http://127.0.0.1:P/ansi?T' -H "X-B: T"` for canary token T. 2. Signals › canary.
Expected: one row, or rows telling the matches apart (offset/field).
Actual: two rows `#8 Proxy req raw GET 127.0.0.1:P/ansi?T`, indistinguishable.

### UA2 real-app test log (qa-tester, build bb736ae1, tmux 120x40 / 80x24 / 60x16 / 20x8, loopback only)
Confirmed fixed: SCAN-01 (Issues `Ctrl+R` -> `Sent to Recast #1`, request `GET /search?q=hexeRfx7Ctx%3C%3E...`), SCAN-02 (detail opens scrolled to the highlighted match), SCAN-03 (row selected, `3/6`), SCAN-05 (payload + `#txn` columns), FINDINGS-02/03/04 (Ctrl+R from list/Evidence/viewer; Space `recast` live; severity/tags/description/remediation filled), MENU-01/02/04, MAP-02/03/05 (Imports unfolds the command; `^R recast · t traffic · . pivot` footer), GLOBAL-07 (first click 1 s after open runs), CANARY-02/03/04 (hit side + highlight, pivot rows, `Show in Traffic` marks the token), ORACLE-01 (toast), COMPARER-02 (proxy row), EDITOR-03 (response hex), Discovered-URL table at 80/120/200, Apprentice `z open` at 80 columns, finding pivot `Show in Traffic` (clears a hiding filter: "Filters cleared to show #32"). Hostile header content (ESC/OSC/bidi/0xFF) in canary detail: escaped, 0 OSC in the capture. No panic; resize to 20x8 shows the too-small notice and recovers.
Key counts (after the request is open): scan issue -> ready Recast request: `Tab`, `Ctrl+R` (2; making the scan: select token, `Alt+;`, `z`, 7x`Down`, `Enter`). Finding -> request: `Ctrl+R` (1) or `.` + Show in Traffic (2). Canary hit -> Recast: `Ctrl+R` (1). Map path -> Recast: `Ctrl+R` (1). Comparer item -> Traffic: `.` + row (2, proxy rows only). Not tested: real pointer, 50 MB bodies.

> Renumbered 2026-11-27 before merging into main: this branch first filed these as QA-2462..2467, ids main's UA1 and UA2 runs also used; they are now QA-2490..2495 (a block clear of other branches). Mapping, old → new: 2462 → 2490, 2463 → 2491, 2464 → 2492, 2465 → 2493, 2466 → 2494, 2467 → 2495. Commit messages `20278347`, `88b4cfe7`, `1ad4c084`, `18d469aa` and `a4dbe6af` still name earlier ids.

### QA-2490: a hand-followed chain A → A → B carries the values filled for A to B   [fixed]  severity: major (security)
Item: P0.2 (QA-2431 review)   Build: 4249002c
A hand-followed **same-origin** hop is built from the filled bytes (correct: same origin) and becomes an attempt of its own whose `written` was `None` (no placeholder left to fill), so `HistoryItem::final_written` fell back to the bytes sent. A second hand-follow from that attempt to another origin was then built from them: `X-Tok: A-SECRET` (a target-table value of A, or an in-scope `[vars]` value) went to B. The auto-follow path tracked `written` per hop and was not affected. The pane of the same-origin hop attempt also showed the filled value instead of `{{tok}}`.
Fix: `RedirectHop::written` (the same-origin hop also built from `final_written`, kept when it differs); `follow_redirect` strips hook headers from it like the request (QA-2444) and records it as the attempt's `written`.
Test: `tests/recast.rs::a_hand_followed_chain_a_a_b_never_carries_as_values_to_b` (fails without the fix at the `A-SECRET` → B assert).

### QA-2491: the scope decision reads the request line before the fill and before the hooks   [fixed]  severity: minor
Item: P0.2 (QA-2431 review)   Build: 4249002c
`UserVars::untargeted_allowed` reads the template's request-line path. A placeholder in the path (`GET /app/{{p}}` with `p = "../admin"`) or a pre-send hook `replace` on the request line can move the bytes sent outside a path-limited include rule after the `[vars]` values were filled. The connection target cannot change, so this only matters for path-limited scopes, and the values/hooks are the user's own. Expected (cheap): re-check the final path after fill + hooks and refuse (or withhold) when it left the scope.
Fixed (2026-11-27, fix round): the decision holds for the bytes sent. `UserVars::fill` reads the scope again from the filled request; every sender asks `UserVars::may_carry(target, written, sent)` about the final bytes (after the fill, the framing, captures and the pre-send hooks) and, when the request as written asks for an untargeted value and the final bytes are not in scope, **builds the request again from what was written with the target tables only** (`fill_targeted` / `resolve_targeted`; the send is not refused, the placeholder goes out as typed and the attempt names it with the reason `request not in scope`). Covered senders: a Recast single cast (`RecastEngine::build_checked`), every auto-followed hop and a hand-followed hop, **same-origin hops included** (a redirect from `/app/x` to `/admin` on the same origin no longer carries the values filled for `/app`), and Recast group members (`SendEngine::render`). The scanner already refuses a probe whose rendered bytes left the scope (QA-1845), so nothing is sent there. Tests: `vars::tests::{a_filled_path_that_leaves_the_scope_takes_the_untargeted_values_back, may_carry_reads_the_bytes_sent}`, `tests/recast.rs::{a_path_placeholder_that_leaves_the_scope_sends_no_untargeted_value, a_hook_that_moves_the_request_out_of_scope_sends_no_untargeted_value, a_same_origin_hop_out_of_a_path_limited_scope_drops_the_untargeted_values}`, `tests/recast_group.rs::a_member_whose_filled_path_leaves_the_scope_carries_no_untargeted_value`.

### QA-2492: notes from the QA-2431 review   [open]  severity: trivial
Fix round 2026-11-27: the **Visibility** note below is fixed; the other three stay open. A name bound only in another origin's target table (a trailing-dot or IP-literal spelling included) is now reported (`Resolved::elsewhere`, reason `WithheldWhy::OtherOrigin`, border `! {{token}} not filled · not this origin`), and the names an auto-followed hop left as typed are added to the attempt (`HistoryItem::add_withheld`). The attempt keeps why (`HistoryItem::withheld_why`: no scope rule / host not in scope / request not in scope / another origin), so the border never reads today's scope. Tests: `vars::tests::{a_name_of_another_origins_table_is_reported, the_reason_tells_no_rule_from_host_from_request}`, `tests/recast.rs` (`an_auto_followed_hop_to_another_origin_is_filled_again_for_it` asserts `["btok", "base", "tok"]`), `tools::recast::tests::{snapshot_withheld_variables_note_at_three_widths, snapshot_a_downgraded_and_withheld_cast_keeps_both_notes, the_withheld_note_is_a_click_target_for_variables}`.
- Absolute-form request lines are read by their path only (`GET https://evil.example/app` to an in-scope `api.example.com` is in scope for `/app`), the same reading as the scope matcher and the Apprentice cage; the authority never picks the connection. Only an in-scope server acting as an open forward proxy would relay the filled values. Pinned in `vars::tests::path_tricks_do_not_open_a_path_limited_scope` (with `..`, `%2e%2e`, `..%2f`, `//host`, `*`, empty: all out of scope).
- Attempts recorded by a pre-QA-2431 build and restored from `recast.json` have hops without `written`; `final_written` falls back to `unhooked`/the bytes sent, so a hand-follow to another origin from such an attempt can still carry filled values. Only unreleased P0.2 builds wrote those; recast once to get a clean attempt.
- Scanner baseline: `fill_base` fills a body placeholder without fixing `Content-Length`; the spliced variants are fixed by `build_request`, the baseline (sent as the template) keeps the old length. Pre-existing (the engine filled without a length fix before), but now cheap to fix in `fill_base` (the point shift must then count the header's digit change).
- Visibility: the border note covers only names withheld by the scope. A name bound only in another origin's target table (including a trailing-dot or IP-literal spelling of the same origin: target keys are exact, fail-closed) goes out as typed with no note, and an auto-followed hop's own withheld names are not recorded (`withheld` is the first request's).
- Checked and holding: the point shift in `fill_base` (placeholders before, after, under, partly over, zero-length point inside/after; CR/LF in head refused, in body filled) — `scanner::runner::fill_base_tests`; payload text, template steps and rewrite values never read a user name (single-pass interpolation, captures only from responses, scanner steps all go to the scope-checked plan target); `payload.`/`target.`/`oast.` are reserved names; the Apprentice engine has no `UserVars`.

### QA-2493: a pre-send hook's `{{name}}` fills `[vars]` values for an out-of-scope host or path   [by design, documented — user decision 2026-11-27: a hook's `host` filter is permission, like a `[target]` table; CONFIG.md Variables "Hooks are the exception" + Hooks "Header safety"]  severity: major (security; may be intended, needs a decision)
Item: P0.2 (QA-2431)   Build: fcae73bc   Env: tmux 120x40, lens shell, Linux, loopback echo targets (`scripts/qa/p02_redir.py`)
Steps: 1. Global `variables.toml`: `[vars] hk = "HOOKSECRET"`. Project `hooks.toml`: `[[hook]] id="withhost" on="pre-send" host="127.0.0.1" set_header={name="X-HookHost", value="{{hk}}"}`, `[[hook]] id="moveout" on="pre-send" replace={pattern="GET /app/mv", with="GET /admin/mv"}`, and a hook with `host="127.0.0.2"` and `set_header X-HookB = "{{btok}} {{hk}}"`. 2. Scope: one include, `127.0.0.1` port 19001 path `/app`. 3. New Recast tab, paste `curl -H 'X-T: {{token}}' http://127.0.0.1:19001/app/mv`, click `[ Cast ]`. Repeat for `http://127.0.0.1:19001/other` and `http://127.0.0.2:19002/app/x` (host not in scope).
Expected: the Variables rules (CONFIG "Where a variable is filled", rules 1 and 3): `[vars]` fill only for bytes sent to an in-scope target and path; the hook moved the request out of the rule, so `HOOKSECRET` is not sent.
Actual: the request's own `{{token}}` is withheld correctly (`X-T: {{token}}`, note `request not in scope`), but the hook's value is filled: the echo target received `X-HookHost: HOOKSECRET` on `GET /admin/mv` and on `GET /other`, and `127.0.0.2` (not in scope, no rule) received `X-HookB: BTARGET HOOKSECRET`. The hook's `host` filter acts as consent, which CONFIG ("A hook's `{{name}}` needs the hook's `host` filter, which names the host") neither says nor denies; the Variables section's "`[vars]` fill in-scope hosts only" reads as absolute. Decision needed: either a hook-named host is permission (then say so in CONFIG/variables.md and the Variables… marker) or a hook value is built from `[target]` tables only when the final request is out of scope. (A hook with `{{var}}` and no `host` is refused at load with a clear line, which holds.)

### QA-2494: the practice task `variable` cannot be reached from its hint in the shipped example project   [open]  severity: minor
Item: P0.2 tutorial gate   Build: fcae73bc   Env: tmux 120x40, lens shell, example project (Start the tutorial, Restart)
Steps: 1. Palette `Start the tutorial`, `[ Restart ]`, `Esc` the card, palette `Practice tasks`, `Enter` on `Make a withheld variable fill` (and, separately, click its `[ Hint ]`): `Add a scope include rule.` 2. Recast: cast `curl -H 'X-T: {{token}}' http://127.0.0.1:9000/account`. 3. Palette `Variables…`.
Expected: a withheld variable exists to be made to fill.
Actual: the example project has no variables (`Variables…` says `No variables yet.`; the user's global `variables.toml` is not read there) and its scope already includes the shop, so nothing is ever withheld and the hint has nothing to act on. The task only completes after three undocumented preparations, which I did by keyboard and mouse: Scope, `Remove` the shop rule (`y`); select text in the request and palette `Set variable…` named `token` (toast `Set {{token}} · project`; the note `! {{token}} not filled` appears); Scope `+ Include` `127.0.0.1` / `9000`, cast: toast `Practice · done: Make a withheld variable fill`, row `[x]`. The headless test sets exactly these up in code. Suggest the example project ship a `[vars]` variable and the hint say `Remove the shop's scope rule, cast, then add it back`.
Also seen: in that session (tutorial paused with `Esc`, `current = "look-around"`) the first withheld cast showed the tip `vars-withheld` instead of the first-visit card `recast-withheld`, and the card stayed unseen (`tours_seen = ["bench"]`); outside the example project (fresh state) the card shows first and the tip on the next three sessions, then nothing, as documented.

### QA-2495: notes from the real-app run (P0.2)   [open]  severity: trivial
Build: fcae73bc. (a) The 200-column status-line advice for `request not in scope` says `add a scope include rule, or move it to a [target] table` although an include rule exists (it is path-limited); the other ladder texts are exact. (b) Scope `path = "/app"` is a string prefix: `/appx`, `//app/x` and `/app%2fx` count as in scope, so `[vars]` fill there (same reading as the scope matcher; `..`, `%2e%2e`, `/APP/x` and `//evil` are out). (c) After a hand-followed A -> B the status line kept the first attempt's name (`{{btok}}`) while the second attempt was shown; the chain A -> A -> B showed the right name (`{{atok}} not filled · not this origin`).

Real-app run (build fcae73bc, throwaway dirs, `scripts/qa/p02*.py`): confirmed fixed QA-2439 (draft keeps `{{token}}`, wire has the value, Content-Length fixed on cast to 22), QA-2444, QA-2490 (hand-followed A -> A -> B and auto-follow A -> A -> (confirm) -> B: the second host received `X-A: {{atok}}` as typed and `X-B: BTARGET`), QA-2491 (`/app/{{p}}` with `p = ../admin` and a replace hook to `/admin/mv`: `X-T` and `X-P` went as typed), QA-2492 Visibility (`not this origin` for trailing-dot `localhost.:19001` and the IP literal; `LOCALHOST:19001` fills the `localhost` table). The headless tutorial tests (63 `tutorial::` tests, including `the_withheld_variable_card_tip_and_task_work_in_the_example_project`) pass.

### QA-2530: a plugin that invalidates its view all the time fills the shared notice channel with models   [fixed]  severity: major
Item: TV3 (QA review)   Build: 272abf4f
The view forwarder (`engine/plugin_views.rs` `forward`) sent one `EngineNotice::PluginView` per model the view thread produced, waiting only for room in the 1024-slot UI channel. The demo view invalidates on every proxied request, so under traffic (or any plugin calling `invalidate` in a loop) models competed for every free slot with the `offer`ed notices (history, hook flags), which are dropped when the channel is full, and each queued notice held its own `Arc<ViewModel>` (up to tens of MB for a full table). Coalescing only worked while the channel was already full.
Fixed (QA, 2026-11-27): at most one batch of models per `MODEL_GAP` (100 ms); models made meanwhile replace the one waiting in `pending`; the ordered `PluginViews` notices are delivered before and after the wait. Regression: `engine::plugin_views::tests::a_plugin_that_invalidates_all_the_time_does_not_flood_the_ui` (400 invalidations in about 0.5 s: at most one model per gap, the newest arrives).

### QA-2531: plugin context-menu effects dropped from the fifth tab on (`run_requests` depth = active slot)   [fixed]  severity: major
Item: TV3 (pre-existing since I2, reported by the implementer)   Build: 272abf4f
`AppState::run_plugin_menu_item` called `run_requests(requests, self.active.slot())`, passing the active tab's slot as the request-chain depth. With `MAX_REQUEST_DEPTH = 4`, every effect (notice, copy, open in Transmuter, finding) of a plugin menu item was dropped as "chain too deep" while Target, Scanner, Transmuter, Comparer, Logger, Findings, … (slots 4 and up) or any plugin tab (slot 16 and up) was active. It was the only call site passing a slot. Fixed (QA): depth 0. Regression: `tools::plugin_tab::tests::plugin_menu_effects_run_whatever_the_active_tab`.

### QA-2532: Extensions detail draws plugin metadata and fault text raw   [fixed]  severity: minor
Item: TV3 (pre-existing since I2; TV3 routes view panics through the same fault line)   Build: 272abf4f
`tools/extensions/render.rs` drew the plugin's name (list and detail), id, version, api version, description and `fault:` text as given. ratatui drops most zero-width code points, but combining marks merged into the previous cell (seen: `e\u{301}`), and the text skipped the escape model every other plugin string goes through. Fixed (QA): all of them through `ui::escape::escaped_text`. Regression: `tools::plugin_tab::tests::hostile_text_in_menus_the_palette_extensions_and_the_error_pane_is_escaped` (also covers the error pane, the lens menu, the navigation menu and the palette with hostile title, pane titles, fault and metadata).

### QA-2533: one stuck view provider freezes every plugin's views and unloading cannot remove the tab   [fixed]  severity: major
Item: TV3 (QA review)   Build: 272abf4f
All providers and the set-of-views announcement share the one `hexe-plugin-views` thread (`engine/plugin_views.rs` `run`). While a `view_model` call never returns: (a) every other plugin's views stop updating (they show `waiting`, which is right, but forever); (b) `refresh` is only handled by that thread, so after disabling or unloading the stuck plugin no `PluginViews` notice is sent and its tab (and every other plugin tab) stays registered until the call returns, which may be never. Expected: the set of views follows load/disable/unload even while a provider is stuck (announce off the provider thread, serialised so two announcements cannot cross), and ideally a stuck plugin does not hold the others (a thread per plugin, or abandoning a call past a deadline). Suggest fixing (b) before TV4 adds user events through the same thread.
Fixed (TV3 fix round, this commit, `fix(tabs): TV3 review fix round [TV3]`): the `hexe-plugin-views` thread is now a coordinator that never calls plugin code (announcements, dirty views, starting workers); each plugin has its own worker thread (`hexe-plugin-view`, started on first use, at most 64 alive) with its own queue. An announcement drops the workers of plugins that are gone, disabled or faulted; a thread stuck in a call is abandoned, never joined, and its answer thrown away. No lock is held across a provider call; a worker in a call holds only a weak reference to the service, so shutdown does not wait for it. Design note: `docs/arch/tabs-and-views.md` §6.6 "As built (TV3)". Regressions in `engine::plugin_views::tests`: `a_stuck_provider_does_not_hold_another_plugins_views`, `disabling_or_unloading_a_stuck_plugin_removes_its_views`, `a_worker_for_a_plugin_without_views_ends`, `shutdown_does_not_wait_for_a_stuck_provider`. Known limit: a stuck plugin disabled and re-enabled inside one coordinator wake keeps its old worker until it is disabled or unloaded again.

### QA-2534: notes from the TV3 review   [open]  severity: trivial
Two of the six notes were fixed in the TV3 fix round and two in TV4 (marked below); the other two stay open.
- **Fixed (TV3 fix round):** `ViewModel::within_limits` now checks action `reason` lengths (`Unsupported.kind` was checked in bytes, as `clamp` cuts it); `plugin::view::tests::within_limits_checks_every_capped_field` breaks each cap in turn.
- **Fixed (TV4):** `ViewResponse::clamp_for` caps a response at 8 effects (and removes them all from the answer to an event that allows none), in core, before anything leaves the engine (`plugin::view::tests::at_most_eight_effects_leave_a_response`, `effects_exist_only_in_the_answer_to_a_deliberate_event`).
- **Fixed (TV4):** spans without text are dropped by the clamp in every pane kind and in the status (`plugin::view::tests::empty_spans_are_dropped`).
- `TabRegistry` slots: holes below a live plugin tab stay, so a session that reloads one plugin many times while another plugin's tab lives grows `slots` by one per reload and every notice loop walks them. Harmless at human rates.
- **Fixed (TV3 fix round):** tab titles could contain box-drawing glyphs, so `Notes │ Proxy` could read as two tabs. `clean_title` now turns the box-drawing block, `|`, `¦`, `›`, `‹`, `»`, `«`, `▸`, `▶`, `◇` and `◆` into a space wherever they stand (`tools::plugin_tab::tests::a_title_cannot_fake_a_second_tab`).
- **Fixed (TV5):** plugin `register`/`view_specs` ran under the `PluginHost` mutex during load, and enable/disable/unload took that mutex on the UI thread: a plugin that blocked in `register` blocked the UI on the next enable/disable/unload. `register` now runs outside the host (`PluginHost::begin_load` / `finish`) on a thread of its own and no `PluginsApi` call runs on the caller's thread; such a plugin is listed `LOADING`, answers `busy`, and can be unloaded. Regressions: `engine::plugins::tests::a_plugin_stuck_in_register_holds_up_no_enable_disable_or_unload`, `tools::plugin_tab::tests_tv5::a_plugin_stuck_in_register_reads_loading_and_hangs_nothing`, `plugin::tests_tv5::a_plugin_in_register_is_loading_and_the_host_stays_free`.

### QA-2540: a plugin row's text can imitate row structure (`│`, `◇`, runs of spaces)   [fixed]  severity: trivial
Fixed (TV4): in a list row or a table cell the glyphs hexe draws as structure (the box-drawing block, `▸`, `▶`, `◇`, `◆`) are shown as escapes (`\u{2502}`), and a run of spaces inside one span is one space; the spaces a span starts or ends with stay. Rule and reasons: `docs/ux/plugin-views.md` §4 "Row structure". Regression: `tools::plugin_tab::tests::a_row_cannot_fake_chrome_or_a_second_column`.
Item: TV3   Build: d50ed233   Env: tmux 120x40 and 80x24, lens and classic, Linux, loopback proxy
Steps: 1. Load the demo plugin, open Hosts seen. 2. Send through the proxy requests with `Host: pipe│bar.test`, `Host: dia◇mond.test` and `Host: x.test  99999` (two spaces). 3. Look at the list.
Expected: row text from a plugin cannot be mistaken for chrome or for the row's own count column (tab titles are already cleaned of box-drawing glyphs, QA-2534).
Actual: names are escaped for control, bidi, zero-width and combining marks (no colour/title/cursor change, layout intact, a 10k-char name is cut with `…`), but `│` and `◇` draw as given inside a row, and a name with two spaces and digits looks like a count column. Cosmetic: no escape or layout break.

### QA-2541: notes from the TV3 real-app run   [open]  severity: trivial
Build: d50ed233. (a) While a plugin tab is active, unload is not reachable (the palette row answers `Unload plugin: not available yet`, the status hints omit it), so "unload while the plugin tab is active" is covered only by automated tests. (b) The demo caps its list at 200 hosts (the request count keeps rising), so the `N/5000+` truncated position cannot be produced with the demo. (c) Plain `Space` does not open the Space menu on a plugin tab (nor on Extensions); `Alt+;` (sent as CSI-u) does, and refuses Traffic-only rows politely (`Search or filter: not available yet`), but its Act group still lists the Traffic rows (`Act · nothing selected`). (d) The tmux pane title reads `Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA` (the kitty graphics probe taken as an APC by tmux); not TV3.

(a) fixed in TV5: `Action::Extensions(_)` is handled for every tab (`AppState::extensions_action`); on a plugin tab Disable, Enable, Reload and Unload act on the plugin that owns it, and a closed tab says why (`tools::plugin_tab::tests_tv5::the_palette_on_a_plugin_tab_acts_on_the_plugin_that_owns_it`). (b) and (d) stay open.

(c) fixed in TV4 for plugin tabs: a plugin view's keymap table carries hexe's own `leader.open` on `space` (`keymap::plugin::HOST_KEYS`), which a plugin's suggestion cannot take (`tools::plugin_tab::tests::space_opens_the_space_menu_on_a_plugin_tab`). Extensions itself and the Act group's Traffic rows are unchanged. (a), (b) and (d) stay open.

TV3 real-app run (build d50ed233, throwaway dirs, both shells, loopback only): confirmed QA-2530 (3000 and 6000 proxied requests: UI responsive, history count exact, RSS 110 to 126 MB with 9000 rows), QA-2531 (the plugin item `Copy selection as base64` copies from Proxy history and from Logger), QA-2532/2534 (hostile names escaped, tab title unchanged), QA-2533 (100+ rapid load/disable/enable/unload cycles: one tab, no crash).

### QA-2550: a plugin's finding title is read as a toast template   [fixed]  severity: minor
Item: TV4 (QA review)   Build: 5404df10
`run_view_effects` (`tools/plugin_tab/app.rs`) put the `EmitFinding` title into the text of an `AppRequest::ToastWithKeys`, which is filled with live keys **and values** after the fact: a title `{app.quit}` read as hexe's own key (`Ctrl+Q`), `{ca_path}` as the CA file's path, `{config_dir}` as the config directory, and a ` · {some.unbound}` part of the title was silently dropped. Screen-only (nothing reaches the plugin), but it is plugin text posing as hexe's. Fixed (QA): only hexe's own suffix (`{extensions.show}`) is filled; the attributed, escaped title is a plain `Toast`. Regression: `tools::plugin_tab::tests::a_plugins_finding_title_is_no_template`.

### QA-2551: two toasts carry a plugin's own words without the `◇ <plugin>:` attribution   [fixed]  severity: minor
Fixed (TV4 fix round): (a) the tab's toasts are built by `plugin_tab::attributed` (`◇ <plugin>: <label> unavailable · <reason>`; over 44 cells the id is cut first, then the label, the reason last; `~` in plain glyphs, the app tells the tab the theme's marker before every action). (b) a disabled row of the actions menu or the row menu runs its action (`Item::explains`), so the tab says the same attributed toast and the menu's `<label>: <reason>` is never built from plugin text. The other toasts that name a plugin (`not answering`, `no actions`, `reloading…`, `busy`, `N views refused`, `tab not added`) carry the marker too, and the refused-views toast no longer reads the plugin's name as a key template. Regressions: `tools::plugin_tab::tests::a_toast_about_a_plugin_cuts_the_id_then_the_label_then_the_reason`, `plain_glyphs_mark_the_toasts_and_the_menu_headings_too`, `a_click_on_a_button_runs_the_action_and_a_disabled_one_says_why`, `the_actions_menu_lists_every_action_and_runs_the_chosen_one`.
Item: TV4 (QA review; the UX review found the first)   Build: 5404df10
Every toast about a plugin is meant to start `◇ <plugin>: ` (§6.7 "As built (TV4)"). Two do not, and both carry text the plugin chose (cleaned, but free to read like hexe):
(a) `tools/plugin_tab/mod.rs:436-441`: running a disabled action (button, key, palette) toasts `<label> unavailable · <reason>`; label and reason are the model's (`Export unavailable · CA expired, regenerate it`).
(b) `menu.rs:869-870` (generic): activating a disabled row of the plugin's actions menu or row menu (`action_entries`, `Item::disabled_because`) toasts `<label>: <reason>`.
Expected: both attributed like `Notify`. Not fixed in review: the 44-cell toast budget then cuts the reason (`◇ hexe.demo: Note this host unavailable · sel…`), `ToolCx` carries no theme for the plain `~` marker, and the copy is the UX fix round's. Suggest: route (b) through the action (`disabled_explained`-style, so `invoke` speaks) and give the reason the room (drop `unavailable`, or the label).

### QA-2552: the row-structure rule (QA-2540) only collapses ASCII spaces   [fixed]  severity: trivial
Fixed (TV4 fix round): in a row every Unicode white space and blank-looking letter (`text::is_blank_char`: `char::is_whitespace`, U+2800, the Hangul fillers) counts as a space and is drawn as one, so a run inside a span is one space whatever it is made of. ASCII `|` in rows stays as typed (spec §4, ordinary in paths and commands). Regression: `tools::plugin_tab::tests::a_row_cannot_fake_chrome_or_a_second_column` (NBSP, U+3000, U+2003, U+202F, U+205F; list and table).
Item: TV4 (QA review)   Build: 5404df10
`text::row_cells` merges runs of `' '` inside a span, but a `Host` value from traffic with runs of U+00A0, U+2000..U+200A or U+3000 (two cells each) still draws a wide gap that reads as a second column (`x.test\u{3000}\u{3000}\u{3000}99999`). ASCII `|` is not escaped in rows (tab titles turn it into a space). Cosmetic; suggest treating every `char::is_whitespace` as a space in a row and escaping the non-ASCII ones. Later (TV5).

### QA-2553: a plugin that blocks in `register` now also stops every plugin's announcements and models   [fixed]  severity: minor
Fixed (TV4 fix round): `announce` reads the plugin host with `try_lock`. While a load holds it, the set of views is announced from the registry alone (a faulted view keeps the fault text it had, else `the plugin stopped`), and the coordinator asks the host again every 250 ms (`HOST_RETRY`, a timed wait on its condvar, no spinning) until it can settle the faults; nothing else on the coordinator, the workers or the forwarder takes the host mutex. Regression: `engine::plugin_views::tests::a_plugin_stuck_in_register_does_not_stop_the_other_plugins_views` (a `register` that blocks until released; 20 runs of 20). Still open under QA-2534: `register` itself runs under the host mutex, so the next enable/disable/unload (taken on the UI thread) waits for it.
Item: TV4 (QA review; QA-2534 remainder)   Build: 5404df10
The coordinator's `announce` (`engine/plugin_views.rs`) locks `PluginHost` to settle faults and read the rows. While a load holds that mutex in a `register` that does not return, the coordinator waits there, so no `PluginViews` set and no dirty-model batch goes out for **any** plugin (events already queued still run on their workers, whose calls take only the registry lock); with QA-2534 the next enable/disable/unload also freezes the UI. Native plugins are in-process code the user chose to load and Rhai runs under its budget, so this is not a TV4 must-fix; for TV5: run `register` outside the host mutex (or with a deadline) and read the rows in `announce` with `try_lock` + retry.

TV4 review notes (no issue): mouse paths (click, double click = one `Activate`, wheel over an unfocused pane, right-click selects then opens the row menu, buttons, `[ ⋯ ]`) were already tested through the `HitMap`; QA added the gutter drag (`dragging_the_gutter_resizes_the_panes_and_says_nothing`) and a probe that a plugin cannot suggest its way onto `esc`/`enter`/`tab`/`?`/`ctrl+q`/`ctrl+c`/`ctrl+g`/`f8`/`alt+;`/`ctrl+shift+p`/`space`/arrows/paging/`f1` in either shell (`a_plugin_cannot_suggest_its_way_onto_the_keys_that_get_you_out`). The tutorial test fails when the `plugin strip` anchor is removed (tried locally). The 113 `plugin` tests passed 20 runs out of 20. `Context::from_name` now resolves interned plugin names in Settings' `user_entries`/`canonical_keymap_key`: harmless (both filter on `Action::from_id`); the Settings › Keymap context picker still lists `Context::ALL` only: harmless (it edits hexe's own tables; plugin tables are listed in Extensions and edited in `keymap.toml`). The eight `q8_settings_tutorial_*` snapshots changed only by the two new tips' rows (plus an `assertion_line` header insta added).

### QA-EG2-1: Map card keeps a credential on its old host after the credential's host hint is edited or the credential is deleted   [open]  severity: major
Item: EG2 (pre-existing, not caused by EG2)   Build: 66ab8ced + uncommitted EG2 tree (same screens on a 03:57 main binary)   Env: tmux 160x45, lens shell, Linux, `HEXE_KEYCHAIN=memory`, `scripts/qa/eg2_cred.py`
Steps: 1. Import an nmap XML with 127.0.0.2 and 127.0.0.3. 2. Map › creds: add credential `cred1` with Hosts `127.0.0.3`. 3. Map › surface, select 127.0.0.3: the card shows `Credentials 1 · cred1`. 4. Back in creds, edit Hosts to `127.0.0.2` (or delete the credential). 5. Select 127.0.0.3 and 127.0.0.2 again, wait 5 s.
Expected: the credential leaves 127.0.0.3 and appears on 127.0.0.2 (or disappears after delete).
Actual: 127.0.0.3 still shows `Credentials 1 · cred1` (also after delete); 127.0.0.2 shows none. The classic Target › Graph view is right in the same session (`scripts/qa/eg2_cred2.py`), so only the Map card cache is stale: `surface_notice` (tools/target/surface_ops.rs) calls `card_invalidate()` for findings, imports, scope and history changes but not for a credential change.

### QA-EG2-2: Map card "these N requests in Traffic" keeps the pre-delete count after history rows are deleted   [open]  severity: minor
Item: EG2 (pre-existing, not caused by EG2)   Build: 66ab8ced + uncommitted EG2 tree (same on the main binary)   Env: tmux 160x45, lens shell, `scripts/qa/eg2_hist.py mine|ref`
Steps: 1. 30 requests to localhost:18901 and 30 to 127.0.0.2:18902 through the proxy; Map, select localhost (card cached), pivot menu says (30). 2. Traffic: delete 1 + 10 rows. 3. Map, select localhost.
Expected: Services row `25 requests`, card line `these 25 requests in Traffic`, pivot `requests to localhost (25)`.
Actual: Services row and pivot say 25, but the card line still says `these 30 requests in Traffic`, also after reselecting and waiting 4 s. A card never shown before the delete (127.0.0.2) is right (24). One earlier run showed 25, so it is timing dependent.

### QA-EG2-3: service row keeps its severity chip (`INFO`) in the Map card after the finding is deleted   [open]  severity: minor
Item: EG2 (pre-existing, not caused by EG2)   Build: 66ab8ced + uncommitted EG2 tree (same on the main binary)   Env: tmux 160x45, lens shell, `scripts/qa/eg2_find.py mine|ref`
Steps: 1. Import scan, send a request via localhost, Alt+F on it (finding on the host). 2. Findings: delete it (`Del`, `y`). 3. Map, select localhost, reselect.
Expected: no `INFO` chip on `18901 http`, as in the surface list's Sev. column and the missing Findings section.
Actual: the card's service row still reads `18901 http  SimpleHTTP 1.0 · 1 request  INFO`.

### QA-EG2-4: pivot Enrich lines and Graph view say "tcp open" for a port nmap reported closed   [open]  severity: minor
Item: EG2 (pre-existing wording in `graph/derive.rs` `host_pivots`: `"→ {} open ({})"`)   Build: 66ab8ced + uncommitted EG2 tree   Env: tmux, lens shell
Steps: import an nmap XML whose host has `<port portid="22"><state state="closed"/>`; open the host's pivot menu (`.`).
Expected: closed ports are not listed as open (Services and the card list only 18901).
Actual: `→ 22 tcp open (ssh)` appears in the pivot and the Graph view's `open port (2)` group.

### QA-EG2-5: EG2 real-app run (no EG2 defect found)   [info]
Build: 66ab8ced + uncommitted EG2 tree, compared screen by screen with a main binary (`scripts/qa/eg2_*.py`, byte-identical apart from ms timings): imports (second scan adds a port and a host), traffic by name and by address, finding create/edit/delete, credential add/edit/delete in the Graph view, history delete, Logger clear, project reopen at +0.5/3/10/25 s on a 12k-row project, classic and lens shells. Idle CPU 0.05 %, 3000-request burst +7 MB RSS vs main, quit 0.5 s even during the background build, kill -9 then reopen fine, no warnings in the log.

### QA-2560: a plugin's toast shows the host name raw (`│`, `◇`, NBSP and U+3000 runs) while the row escapes them   [fixed]  severity: trivial
Fixed (TV5): a plugin's own words in a toast (`Notify`, a finding's title) go through the row rule (`plugin_tab::text::row_text`): the glyphs hexe draws as structure are escapes, every run of blanks is one space, none at either end. Regression: `tools::plugin_tab::tests::a_plugins_toast_text_gets_the_row_rule`.
Item: TV4   Build: da7934db   Env: tmux 120x40, lens shell, Linux, demo plugin, loopback proxy (`scripts/qa/tv4_hostile.py`)
Steps: 1. Load the demo plugin, open Hosts seen. 2. Send through the proxy requests with `Host: pipe│bar.test`, `dia◇mond.test` and `nb<4x U+00A0>sp.test<3x U+3000>99999`. 3. Select each and press `n`.
Expected: the toast text follows the row rule of QA-2540/2552 (structure glyphs escaped, blank runs one space), or the spec says toasts are exempt.
Actual: rows are right (`pipe\u{2502}bar.test`, `nb sp.test 99999`), the toast reads `◇ hexe.demo: noted dia◇mond.test`, `noted pipe│bar.test`, `noted nb    sp.test　　　99999` (raw). Controls, ESC/OSC, bidi, zero-width, combining marks, `{app.quit}`/`{ca_path}`/`{config_dir}` are all safe (escapes or literal, never expanded) and the `◇ <plugin>:` prefix stays first, so this is cosmetic.

### QA-2561: first-visit tour card for a plugin tab: copy hard-codes `◇` in plain glyphs, tail points at the first strip button   [fixed]  severity: trivial
Fixed (TV5), the marker: tutorial words that name the plugin marker say the one on screen (`AppState::live_fill` writes `~` under plain glyphs). The tail: not reproduced. The card's anchor resolves to `[ ⋯ ]` and the tail is drawn in one of its columns at 80x24, 120x40 and 160x45 with the demo's three buttons, in both glyph sets; `tools::plugin_tab::tests::the_tour_card_points_at_the_more_button_and_names_the_marker_on_screen` holds both. If the tester sees the tail elsewhere again, the screen of that frame is wanted (a tour drawn before the first model has no buttons and lights the strip, whose middle is near column 60).
Item: TV4 (tutorial)   Build: da7934db   Env: tmux 120x40, lens shell, `[ui] glyphs = "plain"`
Steps: 1. Plain glyphs, answer the first-start question (Live tips only), load plugins, go to Hosts seen. 2. Read the `Tour · Plugin tab` card.
Expected: the card says `~` when the marker is `~`; its tail points at `[ ⋯ ]` (anchor `button:plugin_view.actions`).
Actual: text `the ◇ and the name here say whose` while the tab shows `~`; at 120x40 the tail sits at column 64, under `[ Note this host ]`, not under `[ ⋯ ]` (column 107). Also: while the first-start tutorial question is unanswered no first-visit tour shows at all (after answering Live tips only it shows; classic shell: none, as the tutorial spec says).

### QA-2562: the actions menu opens at the far left of the screen, away from `[ ⋯ ]` and the pane   [fixed]  severity: trivial
Fixed (TV5): the frame records where `[ ⋯ ]` is and the menu opens under it by every route (the button, a key, the palette); kept on screen. The six `plugin_actions_menu_*` snapshots changed for it.
Item: TV4   Build: da7934db   Env: tmux 120x40 and 220x50, lens and classic
Steps: 1. Hosts seen with rows. 2. Click `[ ⋯ ]` (right end of the strip), or palette `Plugin actions`.
Expected: the menu opens next to the button (the row menu opens at the pointer, the menu key's menu centred on the pane).
Actual: the menu is drawn at column 0 just under the strip, 100+ columns from the button. All routes do the same thing; only the anchor differs.

### QA-2563: `--config-dir/--data-dir/--log-dir` do not isolate the tutorial state: `~/.local/state/hexe/tutorial.toml` is written   [fixed]  severity: minor
Fixed (TV5): `tutorial.toml` lives in the data directory (`--data-dir`, by default the platform state directory, where it was), so the three flags together isolate a run. `--help`, the man page and CONFIG.md say so. Regressions: `tests/pty_default_shell.rs::an_existing_user_is_told_once_and_enter_keeps_lens` (the file is written under `--data-dir` and the scratch `XDG_STATE_HOME` stays untouched), `tutorial::progress::tests::the_file_lives_in_the_directory_it_is_given`.
Item: TV4 (QA harness finding)   Build: da7934db
Steps: 1. Run hexe with the three dir flags pointing at a throwaway tree and no `XDG_STATE_HOME`. 2. Visit tabs, trigger a tip.
Expected: a throwaway run leaves the user's own tutorial progress alone (or the docs name `XDG_STATE_HOME` as the way to isolate).
Actual: `tours_seen` and `tips.*` of the real `~/.local/state/hexe/tutorial.toml` changed. The first minutes of this TV4 test ran without `XDG_STATE_HOME` and so touched that file (tour `plugin-tab` added, tip `plugin-key-lost` shown 1); later runs used a throwaway `XDG_STATE_HOME` (`scripts/qa/tv4lib.py`). The user may want to delete those two entries.

### QA-2564: notes from the TV4 real-app run (no blocker)   [info]
TV5: the first note is documented (KEYBINDINGS.md `[plugin-<plugin>-<view>]`, CONFIG.md `keymap.toml`: a binding the user writes in the table is innermost and may shadow `[global]`; only a plugin's suggestions always lose). The third: the error pane and the waiting state can be seen with `HEXE_DEMO_PLUGINS=faulty` (`docs/PLUGIN_VIEWS.md` "Testing the failure states"), and Disable/Unload work from the palette on a plugin tab.
Build: da7934db. Both shells, 60x16 / 80x24 / 120x40 / 160x45 / 220x50 where noted, loopback only (`scripts/qa/tv4_*.py`).
- A user binding in `[plugin-<plugin>-<view>]` shadows `[global]` on that tab (`"to_recast" = "ctrl+q"` made `Ctrl+Q` cast-to-Recast instead of Quit; `"flag" = "f8"` replaced the Mode menu key). This matches `docs/arch/tabs-and-views.md` ("a user binding may shadow `[global]`") and Extensions lists them as `yours`, but nothing tells the user the key hides a global one. Only a plugin suggestion loses to `[global]` (checked with `[global] "app.help" = [..., "n"]`: Extensions `✗ n → Note this host / taken · used by Show keyboard shortcuts`, whole at 80 and 120; help row `Note this host · n taken by Show keyboard shortcuts`).
- Demo `Send to Recast` guesses the target `https://<Host header>:443`; casting that tab by hand sends to that name. The action itself sent nothing (server log unchanged after 33 + 30 invocations).
- Not exercised: the `plugin-error` tip and error pane (no way to fault the native demo), disable/unload while a plugin menu is open (menus are modal; palette answers `Disable plugin: not available yet` on a plugin tab, QA-2541a), the 2 s waiting state.

### QA-2570: plugin tabs, left for a follow-up after TV5   [open]  severity: trivial
Item: TV5 (implementation notes; each is described in `docs/ux/plugin-views.md` "As built: TV5")
- Per-action status-bar hints (spec §5.2 item 5): the status bar's hints are static verb tables; only `{plugin_view.actions} actions` shows.
- The `+N cols` menu of a Table (spec §4.3): the header cell is drawn, a press does nothing; `Copy row text` copies every cell.
- Drag selection in Text and KeyValue panes (spec §4.4): they are not editor widgets; the whole pane is copied.
- Plugin tables in the Settings › Keymap context picker: edited in `keymap.toml`, shown in Extensions and the help.
- A hinted view's own context line does not show its lens's view switcher (spec §7); the item is in the switcher of the lens's other tabs. (TV5 fix round: the line now names the lens in a crumb, `in <Lens>`, that goes back to it; the switcher itself stays out, as the UX review decided.)
- Extensions view rows are hit targets only while no line above them wraps (a narrow detail pane): `Enter` goes to the plugin's first view.
- No practice task and no last-card row for plugin tabs (Tutorial checklist: decided `none`, with the reasons).

### QA-2571: notes from the TV5 implementation   [info]
- A plugin that blocks in `register` after it registered a view: unloading it removes the row, but the view it already registered stays in the registry (and its tab on screen) until `register` returns, when everything is dropped. A `register` that never returns keeps that tab; its provider is never called.
- A load that meets a plugin stuck in `register` does not load the plugins that come after it in the same pass (one thread per load); pressing `Load plugins` again loads them (the stuck one is skipped).
- `scripts/check-names.sh` fails on this branch for a file TV5 did not touch (`docs/ui-audit/2026-11-24/brief-common.md`, from the merge of `main`).
- The UX re-check's sample `◇ hexe.demo: Note this ho… · select a host` "at 44 cells" is 42 cells wide and its uncut form 43: at the 44-cell budget the demo's toast fits whole. The cut order is as asked (id whole, label first, reason kept, id last) and the sample is what a 42-cell budget gives.


### QA-2580: a Rhai script's store held gigabytes through curried function pointers   [fixed]  severity: major
Item: TV5 review (qa-engineer)
`Store::set` (`crates/hexe-core/src/plugin/rhai_bridge.rs`, `rough_size`) counted any value that is not text, a blob, an array or a map as 16 bytes. A function pointer carries its curried arguments, which neither `rough_size` nor Rhai's own data-size check (`calc_data_sizes` returns 0 for an `FnPtr`) sees: `let f = Fn("views"); for i in 0..2000 { f = f.curry(s + i); } state_set("k", f)` with a 200 KB `s` kept ~400 MB per key (measured: RSS 30 MB → 424 MB → 862 MB after two calls), so 64 keys could hold ~25 GB and OOM the box from one plugin.
Fixed: the store keeps only values it can measure (unit, bool, int, float, char, text, blob, and arrays/maps of those); anything else (function pointer, closure, timestamp) fails the call with the reason, like any other bound. Regression: `plugin::tests_tv5::the_store_refuses_values_it_cannot_measure`. `docs/PLUGIN_VIEWS.md` says what a value may be.

### QA-2581: a reload or enable whose `register` fails leaves the plugin ENABLED with nothing registered   [fixed]  severity: minor
Item: TV5 review (qa-engineer)
`PluginHost::finish` (`crates/hexe-core/src/plugin/host.rs`, the `registered.outcome?` line) returns the error but, for a reload/enable (`entry.load == false`), leaves the plugin in `loaded` with empty handles, `user_disabled = false` and no fault: `state()` says `ENABLED`, `surfaces` is empty, `fault` is `None`. Reproduced: load a script view, `begin_reload` with a replacement whose `views()` throws → `finish = Err(Registration("view_specs panicked: …"))`, `state = Enabled`, 0 views. The toast says the error once; the row then lies. TV5 makes this reachable from every state (Reload is now enabled on an ENABLED row and on a plugin tab). Same shape as `enable` before TV5, but now common.
Expected: a failed re-register records a fault (FAULTED with the reason, so Enable/Reload retry and the row says why), e.g. a `PluginFault` with the register message kept in `faults` and the registry's disabled set. Regression test over `begin_reload` + `finish` with a `views()` that throws.
Fixed (TV5 fix round): `PluginHost::finish` records the failure of a reload or an enable as a fault (`register_failed`: no handles, no surfaces, the registry's disabled set, a `PluginFault` on the new `Surface::Register` with the message), so the row is `FAULTED` with the reason and exposes no surface and no view; a later good reload or enable recovers it; a first load that fails still leaves no row. Regression: `plugin::tests_tv5::a_reload_whose_register_fails_faults_the_plugin_and_a_good_one_recovers_it`, `a_first_load_that_fails_leaves_no_row`, and through the engine with a script file, `engine::plugins::tests::a_reload_whose_register_fails_is_a_faulted_row_with_the_reason`.

### QA-2582: the author guide's native example and every shipped example script are tested   [fixed]  severity: trivial
Item: TV5 review (qa-engineer)
No test compiled `docs/PLUGIN_VIEWS.md`'s native example, and only three of the five `docs/examples/plugins/*.rhai` were loaded by a test (`csp-note`, `server-header` were not). Added `crates/hexe-core/tests/plugin_views_docs.rs`: the example is kept verbatim in `tests/plugin_views_docs/native_example.rs` (a test fails when the guide's block and the copy differ), compiled, registered and invoked (`greet` → `hello from alpha`); every `.rhai` in the folder is loaded and registered with no refusal or fault. The example compiled as written.

### QA-2583: Rhai function pointers and closures carry data past the sandbox's size limits in any hook   [open]  severity: minor
Item: TV5 review (qa-engineer); pre-existing since I1, not a TV5 regression
Rhai's data-size check does not count an `FnPtr`'s curried arguments (`rhai-1.27.0/src/eval/data_check.rs`, `calc_data_sizes`: `_ => (0, 0, 0)`). Within one call's 250 ms budget a script built ~400 MB that way (debug build; a release build gets further). QA-2580 stops it persisting in the store; a single call (any hook: `inspect`, `on_response`, `view`) can still allocate that much transiently.
Expected (follow-up): bound it, e.g. build rhai with `no_closure` if no shipped script needs closures, refuse `curry` past a small count (an `on_var`/`on_def_var` hook or a registered `curry` override), or run hooks under an allocation cap.

### QA-2584: two TV5 UI tests lean on fixed time windows   [fixed]  severity: minor
Item: TV5 review (qa-engineer)
- `crates/hexe-tui/src/tools/plugin_tab/tests_tv5.rs` `the_error_pane_reloads_and_the_waiting_state_shows_and_ends`: the faulty demo stalls 2600 ms and the test must see `waiting for …` (shown from 2 s) before the answer: a 600 ms window that a loaded machine can miss (the screen goes straight to `answered late` and the wait times out). Expected: a stall the test releases (a gate, as `Stuck` does), or a stall far past 2 s with the answer awaited separately.
- Same file, the stuck-plugin test's end: after releasing `register` it pumps 300 ms and asserts `Stuck` is absent. An absence after a fixed wait passes whether or not the late `finish` ran. Expected: wait for the load thread's answer (or for `is_busy` to clear), then assert the row stays gone.
Fixed (TV5 fix round): the waiting state has its own test, `the_waiting_state_shows_while_a_plugin_is_silent_and_ends_when_it_answers`, with a test plugin whose action blocks on a gate the test opens (it stays silent for as long as the test looks, then answers); the error-pane test (`the_error_pane_reloads_the_plugin_that_failed`) no longer stalls. The stuck-plugin test waits for the late `finish` itself (the load thread drops the last reference to the plugin, seen through a `Weak`), then asks the engine for the list and asserts the plugin is in neither the list nor the screen. Each test ran 30 times in a row without a failure.

### QA-2585: notes from the TV5 review   [info]
- Palette `Disable plugin` / `Unload plugin` on a built-in tab other than Extensions shows Extensions and runs at once on whatever row is selected there, which the user had not seen when choosing the command (design §6.9 "elsewhere Extensions is shown and the command runs on its selection"). Recoverable (Load), but worth a UX look. **Fixed (TV5 fix round):** Enable, Disable, Reload and Unload act only on a plugin the user can see: the owner of the plugin tab on screen, or the selected row while Extensions is on screen. From any other tab nothing runs: Extensions is shown, its selection untouched, with the toast `<Command>: select a plugin here first` (`plugin_tab::tests::elsewhere_a_lifecycle_command_only_goes_to_extensions_and_says_to_pick`, `tests_tv5::elsewhere_the_lifecycle_rows_go_to_extensions_and_wait_for_a_pick`).
- `plugin_closing` (`AppState`) is set before the request is answered; a disable refused as busy leaves it set, so a later unrelated close of that plugin's tab says `disabled` instead of `stopped`. **Fixed (TV5 fix round):** a busy refusal (and any failed request) clears it, and it is never kept past the tab it was about (`plugin_tab::tests::a_busy_refusal_forgets_the_closing_reason`).
- `docs/PLUGIN_VIEWS.md` says the store is gone on reload; a reload whose script file vanished re-registers the same code and keeps its store. **Fixed (TV5 fix round):** every reload empties the store (`Plugin::forget_state`, called before `register` on a reload only); an unload drops it; a disable and enable keeps it; the guide says so (`plugin::tests_tv5::a_reload_empties_a_scripts_store_and_an_enable_keeps_it`, `engine::plugins::tests::a_reload_empties_the_store_when_the_script_file_is_gone`).
- `read_scripts` checks the size by `metadata` and then `read_to_string`s the whole file: a file that grows between the two, or a FIFO named `*.rhai`, is read without the 256 KiB bound (or blocks). Pre-existing; now on a plugin thread, so it no longer blocks the UI. A `take(MAX_SCRIPT_BYTES + 1)` read would close it. **Fixed (TV5 fix round):** `read_script` opens regular files only and reads through `take(MAX_SCRIPT_BYTES + 1)` (`engine::plugins::tests::a_script_is_read_under_a_hard_cap`, `a_fifo_named_like_a_script_is_not_opened`).
- Checked and fine: the conversion takes at most one past each cap and Rhai's own limits (10 000 elements, 256 KiB text per value) bound what reaches it; deep nesting (thousands of levels) ends on the time budget as a contained fault; unknown kinds become the placeholder; `HEXE_DEMO_PLUGINS` is read only from the environment; layout keys cannot collide with a built-in (`plugin-` prefix, `KeyTaken` for `a.b`/`a-b`); `tutorial.toml` default location unchanged (`logging::default_base_dir` is the `--data-dir` default); no snapshot outside `plugin_tab` changed, keymap defaults unchanged, no `match` on `ToolId` outside the tool modules.

### QA-2590: Resize panes readout says `0/100 %` in the lens shell's stacked form   [fixed]  severity: minor
Item: TV5   Build: 8ee52a0c   Env: tmux 80x30, lens shell (found in the TV5 real-app test, `scripts/qa/tv5_*`)
Steps: 1. Load the demo plugin, open `Hosts seen`, resize the terminal to 80x30 (stacked panes). 2. `F8`, `r` (Resize panes). 3. Read the status line; press `Down`/`Up`.
Expected: the first pane's share, like `40/60 %` side by side at 120 columns.
Actual: `Resize panes · 0/100 %` all the time, also after `Down`/`Up` moved the About rule (rows 13 to 15 to 17). The split itself resizes, saves (`[layout.plugin-hexe-demo-hosts.stacked]`) and resets (`0`) correctly; only the readout is wrong. Not checked on built-in tools.
Fixed (TV5): general to the lens shell's stacked form, built-in tabs included (Extensions below 80 columns said `0/100 %` too). Under the lens a stacked splitter is the lower pane's header rule, trimmed to its runs of rule fill (`HitMap::trim_rule_gutters`); `─ Title ───` starts with a one-cell run at the pane's left edge, and the readout took the first region of the boundary and read its shape: one cell is not wider than high, so it was read as a side-by-side splitter at column 0. The readout (`ui::status_bar::render_mode_bar`) now takes every region of the boundary together (`gutter_span`), and when one cell of fill is all that is left it asks the tool which way the boundary runs (`split_boundary_horizontal`, what a drag is measured along). No snapshot changed. Tests: `plugin_tab::tests::the_resize_readout_reads_the_stacked_form_of_a_plugin_tab` (80x30), `shell::quick_tests::resize_panes_percentage_reads_a_stacked_built_in_tab` (Extensions, 78x30); both fail on the old readout with `0/100 %`.

### QA-2591: a reloaded, re-enabled or re-loaded plugin changes its place in the Extensions list   [fixed]  severity: trivial
Item: TV5   Build: 8ee52a0c   Env: tmux 120x40, lens and classic
Steps: 1. Load the three demo plugins. 2. Reload (`r`), or unload and `l`, or disable and enable the first row. 3. Look at the list order.
Expected: a stable order (the row keeps its place, or the list is sorted).
Actual: the order differs after every such step (`Demo, Demo (Rhai), Demo HTTP` became `Demo HTTP, Demo, Demo (Rhai)` and later `Demo (Rhai), Demo HTTP, Demo`; in a 35-plugin list the reloaded `Demo` sat after `server-header` at the end). The selection marker stays on a row index, so the next `d`/`x` can hit a different plugin than the one just worked on.
Fixed (TV5): the order is stable. The host (`hexe_core::plugin::PluginHost`) remembers the order in which each plugin id was first loaded (`order`, at most 4096 ids) and a plugin that is unloaded and loaded again goes back to its old place (`place_of`) instead of the end; a plugin the host never had goes last. In the code a reload, a disable and an enable already left the row where it was (they change the loaded entry in place); what moved rows was unload followed by load, which the three listed orders are consistent with (not reproduced for a plain reload). The Extensions selection already followed the plugin by id across `PluginsReply::List` and `PluginsChanged` (`Extensions::apply_rows`: the same id wherever it moved, else the same row number clamped); that had no test for a reordered list and has now. Tests: core `plugin::tests_tv5::a_plugin_keeps_its_place_in_the_list_across_the_lifecycle`; `extensions::tests::the_selection_follows_the_plugin_when_the_list_is_reordered`, `the_selection_lands_on_a_neighbour_when_its_plugin_is_gone`; through a real engine, classic and lens, `plugin_tab::tests_tv5::the_selection_stays_on_its_plugin_through_reload_unload_and_load` (select the middle plugin; reload: still selected, `d` disables it and nothing else; unload: the row below is selected and shown in the detail pane, the keyboard row menu's Disable acts on it; load: the plugin is back in its place and the selection has not moved).

### QA-2592: notes from the TV5 real-app run (no blocker)   [info]
Build: 8ee52a0c. Lens and classic, 20x8 to 300x80 (abuse), 60/80/120/160 (tabs), loopback only, scripts `scripts/qa/tv5_*`.
- QA-2563 confirmed fixed: with only `--config-dir/--data-dir/--log-dir` set (HOME and all XDG dirs pointing at an empty throwaway home) `tutorial.toml` was written to `<data-dir>/tutorial.toml` and nothing was created under the fake home.
- The real `~/.local/state/hexe/tutorial.toml` changed during the run (12:20:48), but only with tips and tours that no run of this test triggered (`curl`, `out-of-scope`, `selection`, `scan-done`, `rail-hidden`); every hexe of this test ran with `--data-dir` plus its own `XDG_STATE_HOME` and wrote its own `<data-dir>/tutorial.toml`. Other sessions' hexe processes without a state-dir override were running (the EG4 QA run), the likely writer. Not a TV5 defect.
- A reload whose script file was deleted re-registers the old code without saying the file is gone (documented in the guide).
- `[layout.proxy] ratio = [55, 50, 55]` (a built-in Proxy resize) has three values where the CONFIG table says two; not TV5, not investigated.
- `HEXE_DEMO_PLUGINS=faulty` plugins do not exist without the variable (3 rows only).

### QA-EG4-1: implementer's notes on the EG4 systems (known limits, nothing user-visible)   [info]
Item: EG4   Build: branch `worktree-entity-graph-ecs`
- **A stored row's response is read whole to get at its head.** SQLite cannot read the start of a value without the `blob` API, which the `rusqlite` features in the tree do not include. The rebuild therefore reads each response of at most 256 KiB (`observe::RESPONSE_SNIFF_MAX`; a larger one is treated as having no head, on the live path too, so both give the same world). On a project of many mid-sized responses the opening pass is slower than EG3's 2.0 s per 100,000 rows (measured there with 4 KiB responses). Follow-up: enable `rusqlite`'s `blob` feature (no new crate) and read 8 KiB incrementally; the request read would gain as well.
- **Finding linking is a safety net in practice.** EG2's findings sync still upserts the host, port and endpoint a finding names (its test requires it), so an entity "appearing later" is the one the sync made. The system's own cases: a target that was removed and came back, a host that gains the name a finding uses, a target the sync could not make. Dropping the placeholders is an EG5 question (the facade reads `Finding.hosts`, not the relations).
- **Scope: the scheme of an endpoint is inferred** (TLS tunnel from a scan or port 443: https; port 80: http; otherwise both are tried) because the scheme is in no key. An exclude limited to one scheme can therefore mark an endpoint on an unknown port that was only ever reached over the other scheme.
- **A scope edit made on `SharedScope` directly** (not through `EngineHandle::set_scope`) is noticed at the world task's next turn, not at once: the scope has no change signal of its own.
- **`Tech` only grows between rebuilds**: when a scan later reports another product for a port, the old item stays until the world is rebuilt.
- **Late overlay rows** (`world_overlay::read_late`, written by the overlay's writer task) still do not hand their change log to the systems; they carry saved components only (`tags`, `note`, `plugin.*`), which no built-in system subscribes to. EG6 must route them through the task if a plugin system subscribes.
- **World-wide endpoint cap** (200,000) counts every endpoint entity, discovered URLs included; which endpoints are kept past the cap depends on arrival order, so a capped world and its rebuild may differ.
- Not done here: EG3's note on a re-keyed dynamic row of an unloaded plugin being re-serialised.

### QA-EG4-2: endpoint count dropped twice when a merge cascade re-keyed a keyless endpoint   [fixed in review]
Item: EG4   Build: branch `worktree-entity-graph-ecs` (uncommitted)
`World::merge_entities` decremented the world-wide endpoint count when a child endpoint went keyless (`forget_keyless`) and again when it was freed, but a keyless child can get a key back from a later pair of the same cascade (host merge → port merges → endpoint merges). After `the_endpoint_count_equals_the_live_endpoints` (proptest) found it, the count read 0 with one live endpoint; on a real project the count drifts low and the 200,000 cap lets more endpoints in than it should. Fix (`graph/world/apply.rs`): the kind of a child that went keyless is recorded per call and the count drops only when an entity is freed. Regression: `an_endpoint_keyless_mid_merge_is_counted_out_once` + the property test (`graph/world/systems_tests.rs`).

### QA-EG4-3: an endpoint on an unknown port was marked in scope when only one of its two possible schemes was   [fixed in review]
Item: EG4
`components/scope.rs` folded the http and https readings of a port of unknown scheme with "any in scope ⇒ InScope", so an `https://`-only rule marked `shop.example:8443/x` in scope although the request really sent may have been plain http. Now per key the schemes fold to the more restrictive answer (excluded if either, in scope only if both); across a host's names and addresses the rule stays "excluded wins, else any in scope". Markers are display data only (nothing that sends, scans, runs a tool or gates the Apprentice reads them; verified by grep). Tests: `the_scheme_comes_from_what_is_known_of_the_port` (updated, new in EG4) and the property `a_re_mark_equals_a_fresh_mark` (re-mark after a rule change equals a fresh mark; every `InScope` endpoint is in scope under every possible scheme per `Scope::url_status`).

### QA-EG4-4: finding linking removed the findings sync's relations past 64 targets   [fixed in review]
Item: EG4
`FindingTargets` keeps at most 64 targets, but `reconcile` removed every `FoundOn` not among them, so a finding on 100 hosts ended found on 64 right after its own sync. `FindingTargets::truncated` now records a dropped target and `reconcile` only adds relations then (the sync already removes the ones it no longer names). Regression: `a_finding_past_the_target_cap_keeps_every_relation_of_the_sync`.

### QA-EG4-5: one request parse per Canary hit   [fixed in review]
Item: EG4
`canary_hit::from_hits` called `feed::param_at` (a full `discover` of a request of up to 128 KiB) for every request-side hit; a request repeating a token N times cost N parses on the world task. `feed::RequestParams` parses once per row.

### QA-EG4-6: review notes, not fixed   [open, low]
Item: EG4
- A cut cascade is carried and re-run every 50 ms (`CARRY_TICK`), and on every loop turn while the opening pass yields, so two systems that answer each other for ever keep the world task busy indefinitely (spread out, not stopped). No built-in system pair can do this (scope, tech, finding linking and Canary write components/relations no system subscribes to, except `reflect` on `CanaryHit`, which writes only relations). EG6 should disable a plugin system involved in N consecutive cuts.
- `CanaryReset` (`Task::sync_canary`) is applied with `apply_chunked` on the async world task, so its `READER_WINDOW` sleeps (200 µs per 4,000 commands) block a tokio worker; the scope re-mark and asset sync do it on `spawn_blocking`. Small, but the reset should go through `spawn_blocking` like `sync_scope`.
- A Canary transaction whose history read fails transiently is skipped and the cursor moves on, so its counts are lower than a rebuild's until the next rebuild. The read (`exchanges(From(txn), 1, …)`) also reads the response start, which the Canary system does not use.
- `reflect` caps `Reflects` at 64 per parameter in `world.iter` order, so past the cap a live world and its rebuild may keep different endpoints.
- Whole-blob read on rebuild (QA-EG4-1): `substr()` on a BLOB column loads the whole value (SQLite only skips the load for `length()`/`typeof()`), so the 256 KiB cap is what bounds it; no cheaper bounded read exists without `rusqlite`'s `blob` feature (incremental I/O) or a stored head column (a format change).

### QA-EG4-7: fix round for three notes of QA-EG4-6 and QA-EG4-1   [fixed]
Item: EG4   Build: branch `worktree-entity-graph-ecs` (uncommitted)
- **`CanaryReset` on an async worker** (QA-EG4-6, second note): the reset runs in `spawn_blocking` (`Task::reset_canary`), awaited by the world task before it touches the world again. A job that does not finish is logged, the cursor stays put, and the next Canary change or rebuild resets again before any hit is counted. Found in the same audit: `Scheduler::settle` also writes a long buffer in chunks with the `READER_WINDOW` sleep, and was called on the task after a findings sync (up to 100,000 findings), after a Canary turn, for a carried cascade and before the scope/asset jobs; those go through `Task::settle_off` (`spawn_blocking`) now. Left on the task: the systems' reaction to one page or burst of rows (256), to submitted commands and to the credential list, all bounded.
- **A failed history read lost a Canary hit until the next rebuild** (QA-EG4-6, third note): the transaction and its hits wait in `Task::canary_retry` and are read again after 500 ms, doubling to 30 s while retries fail; only a row that is gone (`Ok(None)`) is dropped. After four failed reads in one turn the turn's other transactions wait unread. Bound: 1,024 transactions or 16,384 hits; past it the list is dropped and a world rebuild is scheduled 5 s later (it reads every hit again). A Canary reset and a rebuild forget the list. Tests (`engine/world_systems_tests.rs`): `a_canary_read_that_fails_once_gives_the_world_of_one_that_never_failed`, `retries_that_keep_failing_wait_longer_and_lose_nothing`, `more_failed_canary_reads_than_the_list_holds_rebuild_the_world`, `a_canary_reset_forgets_the_rows_that_wait_for_a_retry`.
- **Whole-blob read on rebuild** (QA-EG4-1 first note, QA-EG4-6 last note): `rusqlite`'s `blob` feature is on (no new crate, `Cargo.lock` unchanged; `blobs` is a rowid table and its bytes are stored uncompressed). `HistoryStore::exchanges` returns a message that fits its cap with the row and reads only the start of a longer one through one blob handle moved from row to row, while the statement is stepping (one snapshot). Requests past the 128 KiB copy cap gain the same way. The 256 KiB rule (`RESPONSE_SNIFF_MAX`) is unchanged on both paths, so a rebuilt world still equals a live one; it no longer bounds a cost and could be lifted in a later item. Measured: 500 rows with 200 KiB responses, all pages read, 15–17 ms before and 3 ms after (debug build, SQLite at `opt-level = 3`, hot cache; `exchange_pages_timing_over_mid_sized_responses`, ignored). The 100,000-row release timing has ~550-byte responses, which take the unchanged inline path: history complete at 2.6 s before, 2.4 s after (noise). Test: `a_long_request_and_a_shared_long_response_are_read_back_as_their_start`.
- Still open from QA-EG4-6: the carried-cascade note (EG6) and the `reflect` cap order.

### QA-EG4-8: Canary tab with thousands of hits idles at about 7 % CPU   [open]  severity: minor  (pre-existing, same on the reference binary)
Item: EG4   Build: branch `worktree-entity-graph-ecs` (uncommitted)   Env: tmux 160x45, Linux, classic shell
Steps: 1. Create a canary, send 3,000 requests carrying its token (and a custom `hex -> base64` form so the sweep adds 6,000 hits). 2. Stay on the Canary tab, send nothing, measure 20 s of CPU.
Expected: near 0 % like every other tab (0.05 % on Proxy/Target).
Actual: 6.7 % (this tree) and 6.8 % (reference); drops back to 0.05 % on other tabs. Not caused by EG4. Script: `scripts/qa/eg4_canary2.py`.

### QA-EG4-9: EG4 real-app run   [pass]
Item: EG4   Scope edits under load, Canary, hostile Server/X-Powered-By, findings with late entities, 25k-request load, lifecycle (quit during build, SIGTERM, kill -9) were compared with the reference binary in both shells with `scripts/qa/eg4_*.py`: no visible difference beyond timestamps and concurrent row order, no hang, no warning or error in the log other than the expected keychain notice.

### QA-EG5-1: a join by scan import marks every existing Graph-view endpoint row new   [fixed]  severity: minor  (regression, this branch only)
Item: EG5 (P6/P1)   Build: c5593475   Env: tmux 200x50, Linux 6.12, classic shell
Steps: 1. Proxy traffic to `localhost:18901` (10 endpoints). 2. Target › Graph, focus `localhost`. 3. Import an nmap XML for 127.0.0.1 with PTR `localhost` (`scripts/qa/eg5lib.py` `SCAN_A`) and return to the Graph view.
Expected: the join adds `open port (2)` above; only those rows carry `+` and count in `N new`.
Actual: all ten `endpoint (10)` rows, present before the import, carry `+` (the merge re-keys them); the badge counts them too. Selection and its screen row are kept (correct).
Fixed (EG5 fix round, lane F2): a Graph-view row under the standing host is keyed by its durable key **below** that host (`DurableKey::below_host`, the host taken from the focus's resolved key, or a path's method endpoints), so a merge that changes the host's primary key keeps every child's row key. Regressions: `tools::target::tests::graph_view::world::a_host_merge_marks_only_what_the_join_added`, `graph::feed::tests::a_childs_key_below_its_host_survives_a_host_merge`.
Re-checked at b98c160e: **fixed**. Scan import joining `localhost` in the classic Graph view: only the two `open port` rows are new; none of the ten existing `endpoint` rows carries `+`.

### QA-EG5-2: some holds of P6 rule 4 are partial   [fixed]  severity: minor  (regression)
Item: EG5 (P6)   Build: c5593475   Env: tmux 160x45, classic shell   Script: `scripts/qa/eg5_hold.py`
Steps: 1. Target › Graph on a host. 2. Open the command palette (`ctrl+shift+p`), send 3 requests to new paths, wait 2.5 s. 3. Separately, open the pivot menu (`.`) and send 3 requests.
Expected: nothing in the view changes while the overlay is open; one refresh after it closes.
Actual: with the palette open the groups refresh under it (`+ → GET /pal0  1 request` appears). With the pivot menu open the groups hold, but the left `Facets` column updates (`endpoints 12→15`, `requests 14→17`), so the view shows two different counts. Holding a mouse button, the help overlay, a scope dialog and typing in the Map filter hold correctly; a click that lands during an update acts on the pressed row (checked).
Fixed (EG5 fix round, lane F2): a live focus answer is parked whole with its rows (facets, card facts, crumb label) and shown when the rows are, so the Facets column holds with the groups. The palette hold (QA review, `AppState::live_holds` text entry) reaches the Graph view through `Target::on_tick`; confirmed by test. Regressions: `tools::target::tests::graph_view::world::the_facets_hold_with_the_groups`, `the_palette_holds_the_refresh`.
Re-checked at b98c160e: **fixed**. With the palette open and with the pivot menu open, 3 requests changed only the status-line count; the groups and the Facets refreshed once on close (`eg5_hold.py`).

### QA-EG5-3: control characters in card text are dropped or drawn as `·`, not as visible escapes   [fixed]  severity: minor  (regression)
Item: EG5 (P4/P5, acceptance 14 and 18)   Build: c5593475   Env: tmux 160x45, lens shell
Steps: 1. Origin answers `Server: nginx/1.24.0<ESC>[2J<U+202E>evil` (`scripts/qa/eg5_origin.py`). 2. Open the service card. 3. Plant a note/tag with ESC and U+202E in a closed project (`scripts/qa/eg5_overlay.py`) and open the host card.
Expected: visible escapes like the editor's `nginx/1.24.0\x1b[2J\u{202e}evil`; marked `claimed`.
Actual: `nginx 1.24.0[2J·evil · Server header · claimed`; tag `#x·bad`, note `second ·[2J line·evil`. The ESC is silently removed (the leftover `[2J` looks like literal text) and U+202E becomes `·`, the same glyph as the row separator. Safe (nothing reaches the terminal) but not the spec's escape model.
Fixed (EG5 fix round, lane F1): every card value goes through the project escape model (`card::escaped_cut` over core `http::display` glyphs, the editor's and the Graph view's model): `\x1b`, `\x09` for a tab, `\u{202e}`; the 48-cell cut never splits an escape, and no content turns into the ` · ` separator. Tag and note now read `#x\x1bbad`, `second \x1b[2J line\u{202e}evil`. Tests: `card_world::world_text_uses_visible_escapes_cut_on_a_glyph`, `tech_canary_and_scope_rows_are_escaped_capped_and_quiet` (`nginx/1.24.0\x1b[2J · Server header · claimed`). Left for core (lane F2): in the live run the Tech item reached the card as `nginx 1.24.0[2J…` with the ESC already gone and `/` as a space, so the product/version split drops it before the card sees it.
Re-checked at b98c160e: **still open (partly)**. Tags, note, PTR name and canary label now show `\x1b`, `\u{202e}`, `\u{200b}` on the card and in the Graph view (`scripts/qa/eg5b_hostile.py`). The Tech item from the `Server` header still reads `nginx 1.24.0[2J\u{202e}evil` on the host and service cards and in the `get_entity` digest: core still drops the ESC before the card sees it (the "left for core" note was not taken by lane F2), so the leftover `[2J` still looks like literal text. Wire bytes checked: `nginx/1.24.0 033 [2J …`.
Fixed (EG5 last fix lane): the `Tech` component stores the header and scan values raw (core `graph::world::components::tech::clean` no longer drops control characters; still lossy UTF-8, each name and version at most 128 bytes cut on a character boundary, at most 8 items per port), so the escape model every surface already applies sees the ESC: card and Apprentice digest read `nginx 1.24.0\x1b[2J\u{202e}evil · Server header · claimed` (the Graph view shows no Tech). The product/version split is unchanged. Regressions: `engine::graph::entity_tests::a_hostile_server_header_reaches_card_and_digest_as_visible_escapes` (history row → world → host and service card text and `get_entity` JSON, no raw control/bidi character), `tech::tests::hostile_header_values_are_bounded_and_cleaned`, the Tech assertion in `graph::view::tests::a_digest_escapes_hostile_world_text`.

### QA-EG5-4: the Apprentice's `get_entity` digest carries raw bidi and ESC characters   [fixed]  severity: minor  (regression)
Item: EG5 (section 3)   Build: c5593475   Script: `scripts/qa/eg5_mcp.py` (Tier 1, loopback 8072)
Steps: 1. Host whose `Server` header holds ESC + U+202E, a tag with ESC. 2. `tools/call get_entity {"node": "host:localhost"}`.
Expected: tech items "escaped, same caps as the card".
Actual: `"tech": [... "nginx 1.24.0[2J‮evil · Server header · claimed"]` with a raw U+202E, and `"tags": ["x\u001bbad"]` with a raw ESC. The error text for a bad ref also echoes a raw U+202E (`bad method \`‮GET\``). Otherwise good: all old refs (`host:`, `service:…:22/18901`, `endpoint:http://…/path`, `param:id`, `cookie:`, `request:`) and new ones (`endpoint:GET …`, `endpoint:get …/x`, `endpoint:DELETE …`) resolve, both host spellings give the same entity, a 5,000-char ref is cut, bad refs give `isError`, and the planted notes never appear in any output.
Fixed (EG5 fix round, lane F2): every text value of the digest (node label, detail and kind, neighbour samples, pivots, enrichment, tech, scope, sources, tags, canary ids) leaves through the editor's escape model (`transmuter::selection::escape_display`: control/ESC as `\xNN`, bidi/zero-width as `\u{…}`), at most 128 chars; a ref string is kept whole unless it needs an escape (then ≤512). A bad ref's error text is escaped the same way (≤512), and `list_insertion_points` escapes point names. Regressions: `graph::view::tests::a_digest_escapes_hostile_world_text` (every field, hostile tags/source/param/`Server`, note absent), `apprentice::tools::tests::a_bad_entity_ref_error_is_escaped`.
Re-checked at b98c160e: **fixed**. `get_entity host:127.0.0.2` returns tags `x\\x1bbad`, `r\\u{202e}tl`, `zw\\u{200b}sp`; a bad ref's error reads ``bad method `\u{202e}GET` ``; canary rows carry the id; `SECRETNOTE` never appears (`eg5_mcp.py`). Residue: the Tech ESC loss of QA-EG5-3 (core), same text as the card.

### QA-EG5-5: a folder row's card says `Not tracked per method`   [fixed]  severity: minor  (regression; the `endpoint` title is pre-existing)
Item: EG5 (P2, acceptance 8)   Build: c5593475   Env: tmux 120x40, lens shell, example project
Steps: 1. Map › select the folder `/api/v1` (never requested itself, 9 requests below).
Expected: the "not tracked per method" note only for a path past the 5,000-endpoint cap.
Actual: Facts reads `Not tracked per method · 9 requests` (title `/api/v1  endpoint · …`). Main shows the same title without that line.
Fixed (EG5 fix round, lane F1): a folder row (a path row with no methods of its own, not an unseen found path, requests below; `card_ops::is_folder`) has the kind `folder` and the fact `Folder  not requested itself · N requests below` (N from the card's Requests answer) in place of the cap note, which stays for a path past the per-method cap. Test: `card_world::a_folder_row_shows_a_folder_card`. Core still sends the cap note for a folder (it cannot tell the two apart); the TUI tells them apart by the tree row.
Re-checked at b98c160e: **fixed**. `/api/v1` card: kind `folder`, `Folder  not requested itself · 4 requests below`.

### QA-EG5-6: a live card's `Requests` sample slides and drops the selected row   [fixed]  severity: minor  (regression, design)
Item: EG5 (P6 rules 1 and 2)   Build: c5593475   Env: tmux 160x30, lens shell
Steps: 1. Map › path `/x` (GET + `get`), Enter, select request `#36` in the card. 2. Send 15 more `GET /x`.
Expected: shown rows stay; new ones are added with `+`; the count reads `N+` past the cap.
Actual: the section keeps the newest 25, so `#35…#38` vanish, the selection falls to the Methods row `get`, the view jumps to the top, and `15 new ↓` shows. The rule `Requests 48 · GET` folds the method column as GET although the `get` request is in the set (under `+8 more`).
Fixed (EG5 fix round, lane F1): a selected request that a live answer's newest sample no longer lists stays in the list after the section's last request with the note `kept while selected` (`CardState::pin_selected`), so the selection, its screen row and the preview stay on it; it goes at the next update once the selection has left it. The rule folds the method column only for the whole set (an endpoint's own requests, a path whose Methods section has that one method, or a list with nothing hidden), never from the shown rows alone. Tests: `card_world::a_selected_request_stays_selected_when_newer_ones_push_it_out`, `the_requests_rule_folds_the_method_only_for_the_whole_set`. The newest-25 sample itself is core's and unchanged.
Re-checked at b98c160e: **fixed**. `/x` card, `#10 get` selected, 30 more `GET /x`: `#10` stays selected with `kept while selected`, the preview stays on it. See QA-EG5-12 for the Methods row's status.

### QA-EG5-7: the host card's Services row lags one change behind   [open]  severity: minor  (pre-existing, same on the reference binary)
Item: EG5 (P6)   Build: c5593475 and main's binary   Script: `scripts/qa/eg5_sev.py`, `scripts/qa/eg5_stale.py`
Steps: 1. Import a scan, send traffic, create a finding (INFO) from Traffic. 2. Set its severity to High in Findings. 3. Back to the Map host card, wait, reselect.
Expected: the `18901 http …` row shows HIGH like the tree and the Findings section.
Actual: it shows INFO until the next change; after deleting the finding it shows HIGH. Also, right after import + a burst of 12 requests, the row lacks `· 12 requests` in 3 of 4 runs until the next request (the service card has the count). Both binaries; the row comes from the old database card (`graph.card`) that `host_card` still calls.

### QA-EG5-8: the wheel moves the selection in the classic Graph view   [open]  severity: minor  (pre-existing, same on the reference binary)
Item: EG5 (section 6, item 5)   Build: c5593475 and main's binary
Steps: Target › Graph on a host, select `GET /other`, wheel down 4 times.
Expected: the view scrolls, selection stays.
Actual: the selection moves to `get /x`.

### QA-EG5-9: replaying the Map chapter with the card focused skips step 2's start state   [fixed]  severity: minor  (pre-existing, same on the reference binary)
Item: EG5 (tutorial)   Build: c5593475 and main's binary   Script: `scripts/qa/eg5_tut_replay.py`
Steps: 1. Example project: Map, select cart, Enter (card focused), go to Traffic. 2. Reset tutorial progress, start the tutorial, Skip three times, Next.
Expected: step 2 with the host selected and collapsed, tree focused, text `→ opens a row`.
Actual: `/api/v1` stays selected and expanded, the text reads `palette › Expand site map item opens a row`; collapsing the host by its arrow completes the step and step 3 then points at a hidden `unseen` row. A fresh first run is fine.
Fixed (EG5 fix round, lane F3): step 2's setup and restore start with `act target.show_site_map`, which gives the Map's tree the focus, so `nav.top`/`target.collapse` act on the tree and the step's key is read in the tree's chain. Regression `tutorial::headless_tests::the_map_chapter_replays_from_a_focused_card` (fails on the old data with `/api/v1` selected).
Re-checked at b98c160e: **fixed**. `eg5_tut_replay.py mine`: step 2 starts with the host selected and collapsed, the tree focused, text `→ opens a row`.

### QA-EG5-10: wording and consistency nits   [partly fixed]  severity: minor  (regression unless marked)
Status after the EG5 fix round (F1 card, F2 core): fixed: the cookie wording, Methods rows with a status, `1 time`, `1 other endpoint`, one set of param-location labels, one method order, the contained-panic log line. Still open: the card's `in 1 requests`, and the plugin log line `plugin hook panicked; plugin disabled`.
Item: EG5/EG6   Build: c5593475
- The path card's Params say `body.form.value` / `body.json.value`; the method card says `form` / `json`.
- The path card's Methods are alphabetical (`DELETE GET PUT`), the tree's are in first-seen order (`GET PUT DELETE`); Methods rows have no status (the spec shows `200`).
- `in 1 requests on this host` (cookie row), `id seen 1 times here` (Proxy `derived ·`).
- `Sources` reads `scan · proxy`, not `nmap import scanA.xml · proxy` as in the spec mock.
- The log calls a plugin budget overrun `contained panic in a decoder`, and a refused-write strike `plugin hook panicked; plugin disabled`.
Fixed (EG5 fix round, lane F1, the card's copy only): `in 1 request on this host` on a cookie row; Methods rows carry the status of their newest listed request (`GET     1 request  200`). Test: `card_world::one_time_and_singular_words`, `request_and_method_rows_align_and_show_their_status`. Still open, not card text: the param location words and the method order and Sources provenance (core, lane F2), `id seen 1 times here` and `1 other endpoints` (core `graph::view::enrich`, the Proxy `derived ·` line), the plugin log wording.

Fixed (EG5 fix round, lane F2), core and Graph view only: param locations are one label set (`graph::view::location_label` = `ParamLocation::as_str`; a path card's old Params rows are converted to it); methods come in the Map tree's order in the world read API (path card Methods, every `endpoint (n)` group); `Sources` names `nmap` / the asset row's own source (`ffuf import`) instead of `scan` (the import's file name is not carried); `id seen 1 time here · same name on 1 other endpoint`; the contained-panic log line reads `contained panic: only that call failed`. Still open: the Methods rows' status and the cookie row's `in 1 requests` (card lane), and `plugin hook panicked; plugin disabled` for a refused-write strike (`plugin/registry.rs`, outside this lane). Regressions: `graph::view::tests::methods_come_in_the_map_trees_order`, `every_card_names_param_locations_in_one_label_set`, `graph::feed::tests::asset_provenance_names_the_import_that_reported_it`.
Re-checked at b98c160e: **partly fixed**, as stated. Seen live: `in 1 request on this host`, `id seen 1 time here`, one param label set (`json name` on path and method cards), one method order (tree, card Methods, Graph view: `GET PUT PATCH DELETE OPTIONS`), Methods rows with status, `Sources  proxy · ffuf import` (no longer `scan`). Still open: the plugin strike log line (not re-checked), and Sources names no import file (`ffuf import`, the spec mock says `ffuf import example-ffuf.json`; the Imports section names it).

### QA-EG5-11: EG5/EG6 real-app run   [pass, minors open]
Item: EG5, EG6   Build: c5593475   Env: tmux 60x16 to 300x80, Linux 6.12, DISPLAY unset, both shells, loopback origin `scripts/qa/eg5_origin.py`
Passed by keyboard and mouse: P1 one host (`Joined … (ptr · claimed): scan + traffic`, same pivots from either spelling); P2 multi-method rows by `→`, arrow click and double-click, `cart` stays one row; Show in Traffic from `get` gives exactly 1 of 12, from `GET /x` 2 and from the path 3; P3 `+2 elsewhere`, `Same name elsewhere` drill-in and back; P4 Tech/Seen/Sources/Scope (live after `a`); P5 tags and note shown, kept on reopen, not sent to the Apprentice; P6 holds, `+` marks clear, `N new ↓` click, `↻ reading history` on a 10k-row open; the two new tutorial steps by keyboard and mouse. EG6: `graph-risk.rhai` pivot `Explain risk (low, 1 findings)` → notice; gone on disable/unload, back on enable/load, component row persisted; hostile loop and 256 KiB writes struck to FAULTED with the reason, a self-feeding chain cut and struck, an ESC/bidi/300-char label cleaned and cut; the UI stayed responsive throughout. Load: 6,000 requests while navigating, RSS 138 MB, idle 0.0 % CPU over 20 s, quit 0.31 s; quit during a 10k-row build 0.21 s; kill -9 and reopen fine. Builder report "a fresh Map under load sits on a partial tree": not reproduced (4 runs opened 1 to 5 s into a 3,000-request stream, plus a 10k-row open; the tree settles to the full count each time). Scripts: `scripts/qa/eg5_*.py`, `scripts/qa/eg5_plugins/`.

### QA-EG5-12: a Methods row loses its status once its requests leave the card's sample   [fixed]  severity: minor  (regression, EG5 fix round)
Item: EG5 (UX §10 item 7, P6)   Build: b98c160e   Env: tmux 160x30, Linux 6.12, lens shell
Steps: 1. Map › `/x` (one `get`, two `GET`), Enter; the Methods rows read `GET  2 requests  200`, `get  1 request  200`. 2. Select `#10 get` in Requests. 3. Send 30 `GET /x`.
Expected: `get  1 request  200` (its status is known; `#10 get 200` is still on screen, pinned).
Actual: `get  1 request` with no status, beside `GET  32 requests  200`. The row takes the status of its newest *listed* request, and the newest-25 sample no longer lists `get` (the pinned row does not count). Moving the selection does not bring it back. Also while `#10` is pinned the hidden-row note reads `+8 more` above 25 listed rows (`#18`–`#42`) under `Requests 33`: the pinned row is both shown and counted as hidden (`+7 more` once it goes).
Fixed (EG5 last fix lane): the world read API's `MethodRow` gains `status`, the status of that method's own newest request (one one-row history read per requested method, at most 32, the same rows the method's own card lists); the card shows it, falling back to the newest listed request's only when the answer has none. A pinned request (`kept while selected`) is no longer counted in the section's exact `+N more` (a `+1 more` that only meant the pinned row goes; a bounded `more…` stays). Regressions: `graph::view::tests::a_methods_row_has_its_own_status_past_the_sample`, `card_world::a_methods_row_keeps_its_status_and_more_skips_the_pinned_row`.

### QA-EG5-13: the Map chapter's method step completes on opening any folder   [open]  severity: minor  (pre-existing; the fix round chose the anchor half of UX §10 item 14)
Item: EG5 (tutorial, Map chapter step 4)   Build: b98c160e   Env: tmux 120x40, lens shell, example project
Steps: 1. Play the Map chapter to step 4 (`This path was sent with several methods`). 2. Click `/favicon.ico` (the light stays on `42`, correct). 3. Click the `▶` arrow of `/static`.
Expected: the step waits until `42` opens into its methods (a state check), or ignores a different folder.
Actual: the step completes (`5 of 9`, `Select cart`) although `42` was never opened; its "Opened its methods" claim is then untrue. Anchor fix confirmed; the completion is still the bare `target.expand | mouse.target_toggle` action.

### QA-EG5-14: a Findings row's pivot menu has no graph section   [open]  severity: minor  (pre-existing, same on main 050f8e4f)
Item: EG5 regression pass (pivot popups)   Build: b98c160e and main's binary   Script: `scripts/qa/eg5b_findpivot.py mine|ref`
Steps: 1. Classic shell, seed traffic, Create finding from `GET /other?id=1` (`Alt+F`). 2. Findings, click `F-1`, press `.`.
Expected: the menu leads with the graph pivots (Related / Evidence → the request, M9b "Findings rows → Finding").
Actual: `Pivot · F-1` starts with `New finding`; no Related/Evidence rows, also after 2.5 s. Proxy, Logger and Target › Graph rows show their graph section (and the `graph-risk.rhai` row `Explain risk (low, 1 findings)`).

### QA-EG5-15: the card's masked cookie row butts its hint against the text at 60 columns   [open]  severity: minor  (pre-existing, same on main 050f8e4f)
Item: EG5 (UX §10 item 3 sizes)   Build: b98c160e and main's binary   Env: tmux 60x16, lens shell, example project
Steps: Map › `cart`, Enter.
Expected: a gap before `click reveals` (or the count text cut with `…`).
Actual: `sid    ••• (9)  in 16 requests on this hostclick reveals` (the `prefs` row is cut with `…` correctly).

### QA-EG5-16: `--data-dir`/`--log-dir` throwaway runs still write the real tutorial progress   [open]  severity: minor  (pre-existing)
Item: EG5 (tutorial)   Build: b98c160e   Env: tmux, Linux, XDG_STATE_HOME unset
Steps: Start hexe with `--config-dir`, `--data-dir`, `--log-dir` all in a scratch dir; play a tutorial chapter or see a tour.
Expected: either a documented state-dir override or the progress beside the given data dir, so a throwaway run leaves the user's own state alone.
Actual: `~/.local/state/hexe/tutorial.toml` (`$XDG_STATE_HOME/hexe`) is rewritten (`current`, `tours_seen`, tip counts). The QA harness (`eg2lib.py`, used by every `eg*` script) never set `XDG_STATE_HOME`, so earlier QA runs and the first half of this one changed this box's real tutorial state; the harness and `eg5b_start.py` now set `XDG_STATE_HOME=<scratch>/state`. The file as left by this run is copied to `target/qa-eg5b/real-state-tutorial.toml.after` (not committed); its earlier content is unknown.

### QA-EG5-17: re-check of the EG5 fix round   [pass with minors; one must-fix residue]
Item: EG5   Build: b98c160e   Env: tmux 60x16 to 200x50, Linux 6.12, DISPLAY unset, both shells, loopback origin `eg5_origin.py`, example project; scripts `scripts/qa/eg5b_*.py` plus the `eg5_*.py` ones (scratch `EG5_QA=qa-eg5b`)
Confirmed by keyboard and mouse: UX §10 1 (after PATCH + OPTIONS live on `/api/v1/users/42`: `Requests 5`, `these 5 requests in Traffic`, Traffic `5 of 22`, by `t` and by clicking the row), 2 (no `+` on Next rows; `+` only on the new Methods/Requests rows), 3 (80x24 and 60x16: `OPTIONS /api/v1/users/42 ── endpoint · in scope`, `where` goes first), 5, 6, 7 (but QA-EG5-12), 8 (Map tour on the context line; a separate Facts tour card on the next Map visit), 9, 10 (partly: `ffuf import`, no file name), 11, 12, 13 (`probe\x1b[2J\u{202e}evil\u{200b}  cnry_QaHostile7x  2 hits`), 14 (anchor; completion: QA-EG5-13), 15, 16 not seen live (unit test only). Must-fix 4: fixed for names, tags, note and canary labels; still open for the Tech item (QA-EG5-3). Map chapter played from the start twice (mouse: Next, arrow, cart click, double-click, Next-row click; keys: Enter, `→`, arrows, `t`). QA-EG5-1, -2, -4, -5, -6, -9 fixed; -10 partly. Regression pass: pivot popups on Proxy, Logger, Target › Graph (Findings: QA-EG5-14, pre-existing); Show in Traffic from `get` gives `1 of 42`; `graph-risk.rhai` pivot present. Load: 3,000 requests, idle 0.05 % CPU over 20 s, RSS 112 MiB; quit 0.14 s after a 3,000-request burst.

### QA-EG5-18: `a_selected_param_resolves_to_its_endpoint_or_falls_back_to_the_name` flaky (`+N elsewhere` 0 instead of 1)   [fixed]  severity: minor  (test-only)
Item: EG5   Build: main 4e7ddbec   Env: Linux, DISPLAY unset, RUST_TEST_THREADS=4, the test alone
Steps: run `engine::graph_select::tests::a_selected_param_resolves_to_its_endpoint_or_falls_back_to_the_name` alone, repeatedly.
Expected: passes every run.
Actual: failed about 1 run in 3 at `graph_select.rs:157` (elsewhere count `Some(0)`). Cause: the poll stopped once the world resolved the param of the first row (`/user?id=1`), sometimes before the world had folded in the second row (`/other?id=2`), so `+N elsewhere` was read early. Fix: the poll waits (bounded 10 s, failure names what it waited for) until the param resolves and the elsewhere count is 1. Product: the answer is eventually consistent; a row still in the world's live queue is not counted and `building` is false then (`building()` does not look at queued live rows); a re-ask shows the new count.

### QA-2593: CONFIG.md `cell_px` measuring tip gives tmux's own guess when run inside tmux   [fixed]  severity: minor
Item: render-cell-px   Build: b0615c06   Env: tmux 3.5a 123x66, Linux
Steps: 1. Inside a tmux pane run the documented `printf '\033[16t'`.
Expected: a way to learn the real cell size; `cell_px` exists for exactly the case where tmux/SSH answers wrongly or not at all.
Actual: tmux answers itself (`^[[6;32;16t`, the same 16 × 32 hexe logs as `cell_source="reported"`), so a user following the row inside tmux copies the wrong value. The reply also lands on the prompt as typed text, which the row does not say. Suggest: "run it in the terminal itself, outside tmux/SSH (the reply is typed onto the prompt: `ESC[6;<h>;<w>t`)", and point at the log line `render graphics … cell_source=…` (documented only in `docs/ux/render.md`) so the user can confirm `[render] cell_px` took effect.
Fixed: CONFIG.md `cell_px` row now says to measure outside tmux, explains the typed reply and points at the `render graphics` log line.

### QA-2594: a bad project `[settings.render] cell_px` silently drops the global `cell_px`; warning is log-only   [open]  severity: minor
Item: render-cell-px   Build: b0615c06   Env: tmux 3.5a 120x40, Linux
Steps: 1. Global `[render] cell_px = [20, 40]`, `protocol = "kitty"`. 2. Project `project.toml` `[settings.render] cell_px = [12, 0]`. 3. `hexe --project <dir>`, open an image response in Render, open Settings › Problems.
Expected: the bad project value is reported in the UI (Settings › Problems or a status toast, as a bad global value is) and/or falls back to the global `[20, 40]`.
Actual: picture encoded for the probe's 16 × 32 (`cell_source="reported"`); the only trace is the log line `project render override: [render] cell_px = [12, 0] … using auto` (which names `[render]`, not `[settings.render]`); Problems says "Nothing here". Same pattern as the other `[settings.render]` keys (pre-existing in the layered resolver), but for `cell_px` it quietly undoes the user's tmux workaround. A good project value works (`[12, 24]` → `c=17,r=4,s=204,v=96`, source `[render] cell_px`).

### QA-2595: render-cell-px real-app run   [pass]
Item: render-cell-px   Build: b0615c06   Env: tmux 3.5a, Linux, lens shell, debug build; scratch XDG dirs; helper `scripts/qa/cell_px_run.sh` (not committed)
- Startup: unset/`"auto"` → `cell_source="reported"` (tmux answers 16 × 32); `[20, 40]` → `[render] cell_px`. `[0,20]`, `[20,65]`, `"20x40"`, `[20]`, `[[20,40],[1,2]]`, a 12 KB string with U+202E (shown `·`, cut at 40 chars + `…`), a 100k-element array (cut `[20, 20, …,…`): one warning each in the log + Settings › Problems (keyboard and mouse), app starts. An i64-overflowing number is a TOML error → the usual "Config file not loaded" dialog.
- Pictures (builtin kitty, passthrough on, kitty escapes from `tmux pipe-pane -O`, 200 × 100 PNG through the proxy from a loopback `http.server`, Render opened by clicking `render` and by `Alt+R`): `[20, 40]` → `c=10,r=3,s=200,v=120`; unset → `c=13,r=3,s=208,v=96` (16 × 32). Hot reload to `[8, 16]` → `c=25,r=6,s=200,v=96` at once; a bad value on reload → status toast, back to 16 × 32. `[64, 64]` at 300 × 80 with a 3000 × 2000 PNG → `s=2048,v=1344`; resize to 20×8 / 60×15 / 300×80 fine.
- Settings › Render edits (mouse) keep the `cell_px` line, also with a bad `cell_px` present.
- Not run: Chromium viewport (`render-chromium` not in the default build). Notes, not filed: reload does not re-log `render graphics`; a 300 KB config takes ~70 s to start in the debug build whatever the key (control with an unknown key: same), not caused by this item.

### QA-EG5b-1: a tag or note edit shows as saved but is never written when the stored row is not understood   [fixed: over-cap rows load cut; a frozen row refuses the edit with its reason (card, Graph view, menu, toast); engine test; re-checked 61300c59: fixed]  severity: major  (regression, this branch)
Item: EG5b   Build: 1f327bd4   Env: tmux 160x45, lens shell, Linux 6.12, DISPLAY unset, scratch XDG dirs; scripts `scripts/qa/eg5c_plant.py`, `eg5c_start.py`
Steps: 1. Quit a project with a scanned host `127.0.0.1`. 2. `eg5c_plant.py <proj> all` (300+ tags and a 20 KiB note on `host:ip:127.0.0.1`, as a plugin or an imported project could leave; `cap` or `bignote` alone is enough). 3. Reopen, Map, host card: `Tags`/`Note` are empty. 4. Click `Tags`, add `fresh`, Done; click `Note`, type `mine`, Tab, Enter. 5. The card shows `#fresh` and `mine`, no toast. 6. Quit and reopen.
Expected: P5b: "on failure a toast `Could not save the note · <reason>` and the dialog stays open with your text (never lost)"; or the dialog refuses to open on a row it cannot save (like the unavailable overlay).
Actual: nothing is written (`graph_components` still holds the planted values); the log says `graph overlay: a stored row of this component is not understood by this build and is kept; the new value is not saved component="tags"` (and `"note"`). After the reopen `Tags` and `Note` are empty again: the user's tag and note are lost without any sign in the UI.
Fix (EG5b fix round): see 5.14 in `docs/arch/entity-graph-ecs.md`. Sweep of other paths where the overlay can skip a write while the world keeps the value: (a) `Tracker::flush` onto a frozen primary row: now refused up front for user edits (`plan_edit` reads `OverlayLoad::kept_rows` in the same lock as the world); (b) the read-first path (partial load: a frozen row found by `apply_read_first`): the row joins `kept_rows`, the coverage is re-announced (version moves, `tags`/`note` touched) so the card and Graph view re-ask and say `saved by a newer HEXE`, and the next edit is refused; the one edit that ran into it stays in memory only, logged; (c) `component_removed` skipping a frozen delete: `TagRemove`/clearing a note on a kept part are refused the same way; (d) the write backlog after a failure: kept and retried every 30 s and at shutdown until it saves (not dropped); `write_error` is in the coverage but not drawn yet (follow-up); (e) `PutComponent`'s `version <=` guard can only skip a row newer than any this session read (partial loads, covered by b); (f) plugin writes to a frozen `plugin.*` row stay suppressed and logged (plugins are not told a write was saved; unchanged EG3 rule).

### QA-EG5b-2: an over-cap stored tag list or note is hidden whole instead of cut   [fixed: cut on load as on save, next write saves the cut value; re-checked 61300c59: fixed]  severity: minor  (pre-existing, EG3/EG5 overlay load)
Item: EG5 P5 (display), seen in the EG5b test   Build: 1f327bd4   Env: as QA-EG5b-1
Steps: 1. `eg5c_plant.py <proj> cap` (300 valid tags) or `bignote` (20 011-byte note). 2. Open the host card.
Expected: P5 States: "Over-cap values are cut when loaded (256 tags, 16 KiB note)"; the first 256 tags / 16 KiB show.
Actual: the row is frozen (log `frozen=N`) and shown empty; with 7 rule-breaking but in-cap tags (`hostile`) they show escaped, as specified. Together with QA-EG5b-1 the user sees an editable empty row.

### QA-EG5b-3: an unavailable overlay shows no `tags unavailable`; the card rows still say `click to edit`   [fixed: the rows say `tags unavailable` / `note unavailable`, always; re-checked 61300c59: fixed]  severity: minor  (regression, this branch)
Item: EG5b (acceptance line 19)   Build: 1f327bd4   Env: tmux 160x45, lens shell
Steps: 1. Quit a project; `update subsystem_schema set version=99 where name='graph'`. 2. Reopen, Map, host card.
Expected: the card's context line shows `tags unavailable` (`warn`) and the rows are not drawn (P5), or drawn disabled with the reason.
Actual: no marker anywhere; `Tags`/`Note` are drawn as buttons with `click to edit`; a click toasts `Tags and notes are not saved here · the graph overlay is schema version 99, …` (the toast is fine). The context menu's Edit rows are correctly disabled `tags unavailable`; the palette toasts.

### QA-EG5b-4: the `untagged-host` tip is lost on the first host card because the Map tour is up   [fixed: the edge stays armed until the tip shows or may not show any more; re-checked 61300c59: fixed]  severity: minor  (regression, this branch)
Item: EG5b (tutorial live tip)   Build: 1f327bd4   Env: tmux 160x45, lens shell, `[tutorial] mode = "tips"`, 12 requests on `localhost`
Steps: 1. Fresh project, seed traffic, go to Map (the first-visit tour opens over the host card). 2. Close the tour (`[ OK ]` or a key).
Expected: the tip shows once the tour is gone (the card is still on screen; the moment came while a tour hid it, as `apprentice_moment` handles).
Actual: no tip; `untagged_host_moment` is a rising edge consumed while `offer_tip` refused (tour on). It shows only after selecting another row and the host again. Count (3 showings) and `Don't show again` then work.

### QA-EG5b-5: keys typed while a tag add is in flight are dropped silently   [fixed: keys typed while waiting are queued (256) and replayed after the answer; dropped only on a failed request; re-checked 61300c59: fixed]  severity: minor  (regression, this branch)
Item: EG5b   Build: 1f327bd4   Env: tmux 160x45
Steps: 1. Tags dialog, field focused. 2. Send `alpha` Enter `bravo` Enter in one burst (fast typing or a script).
Expected: both tags added, or the second kept in the field.
Actual: only `alpha`; `bravo` and its Enter vanish (`EditDialog::handle` returns `Edited` for every action while `waiting`). Same for a burst of `Delete` in the list: 252 presses removed 13 tags.

### QA-EG5b-6: small copy and caret nits in the dialogs and the facts tour   [fixed: one stop after a `…` route, focus-aware status hints, click places the note caret, `émoji` names the charset rule; re-checked 61300c59: fixed]  severity: minor  (regression, this branch)
Item: EG5b   Build: 1f327bd4   Env: tmux 80x24 and 160x45
Steps / Actual: (a) with no key bound the Map facts tour reads `…or palette › Add a tag….` (two final stops). (b) In `Remove the note?` the status line still says `Tab to Save · Esc cancel`; in the Tags list it says `Enter add`. (c) A click inside the note text focuses the field but does not move the caret (typing goes on at the old place). (d) `émoji` is refused with `A tag starts with a letter`; `A tag holds only a-z 0-9 - _ . :` would be the true reason.
Expected: one stop; hints that match the focused control; click places the caret; the charset reason for a non-ASCII letter.

### QA-EG5b-7: real-app test of EG5b   [pass except QA-EG5b-1]
Item: EG5b   Build: 1f327bd4   Env: tmux 20x8 to 300x80, Linux 6.12, DISPLAY unset, both shells, `XDG_STATE_HOME`/`XDG_CONFIG_HOME`/`XDG_DATA_HOME`/`XDG_CACHE_HOME` under `target/qa-eg5b-real/`, loopback origin `eg5_origin.py`; scripts `scripts/qa/eg5c_*.py` (+ `eg5clib.py`)
Passed by keyboard and mouse: from the card (click and Enter on `Tags`/`Note`), the Graph view (`tags · note` line click; `none · click to edit` merged), the context menu (right-click and `.`, rows by click and End+Enter) and the palette (Add/Remove a tag, Edit the note): add, `Prod` → `prod`, `Shared` → `shared`; duplicate `PROD` (`Tag already set`), `a b`/`x!y` (charset), 33 characters, `1x`; 256-cap (`256 tags is the limit`); remove by `Delete` and `[ Remove ]`; multi-line note (Enter = new line, byte count right for `ü`), Tab+Enter and `[ Save ]`, reopen, clear (`Remove the note?`, Enter = Cancel, `[ Remove ]` by click), `616 bytes over the limit` for 17 000 bytes; host, service, endpoint (`GET /login`) and param (`q` on `GET /search`). Disabled Edit rows: multi-method `/login` (`pick one method`, click toasts, menu stays), unavailable overlay (`tags unavailable`); palette toasts. No Edit group on request rows, Services host/service menus, Run ▸ at 80x24. Persistence across quit/reopen; merge: tags by name + by address united (`#byaddr #byname #shared`), notes joined, stored under `host:ip:127.0.0.1`, back after reopen. Live: card and Graph view update from menu/palette edits without reopening, no `+` on own edits (the two views cannot be on screen together: Graph view is classic only, the card lens only). Apprentice `get_entity`: tags folded, no note text. Tutorial: tip at most 3 times, `Don't show again` sticks (QA-EG5b-4), practice `tag-host` completes in the example project, help `Tags and notes` shows `no key · click Tags · palette`, and `F7`/`F12` from a scratch keymap in help, menu and as keys; facts tour sentence shown (QA-EG5b-6a). Hostile: 1 MiB paste (kept bounded, no hang), ESC/bidi/zero-width in tags and note shown escaped with the caret right, invalid UTF-8 paste as U+FFFD. Pivots, Show in Traffic and `graph-risk.rhai`'s `Explain risk` work. Idle 1 tick (0.05 % CPU) over 20 s, RSS 81 MiB; quit 0.46-0.51 s. No panic in any log; nothing written to `~/.local/state`, `~/.config`, `~/.local/share`. Not provoked: a failed save other than QA-EG5b-1, the `still loading` state, a read-only project dir.

### QA-EG5b-8: classic Graph view: the context menu is headed with the highlighted neighbour but its Edit rows edit the standing node   [open]  severity: minor  (new in EG5b; not a regression of the fix round)
Item: EG5b   Build: 61300c59   Env: tmux 160x45, classic shell, Linux 6.12, DISPLAY unset, scratch XDG dirs (`target/qa-eg5b-re/`)
Steps: 1. Target › Graph, open host `localhost` (Enter); the neighbour column highlights `22 tcp` (Detail shows `22 tcp`). 2. Right-click the host's `tags` line (or anywhere in the left column). 3. The menu is `Pivot · localhost:22` (`requests to localhost:22`, `requests mentioning OpenSSH`), then `Edit › Tags…` / `Note…`. 4. Choose `Tags…` (End, Up, Enter, or a click).
Expected: the Edit rows act on the entity the menu names (`localhost:22`), or the menu says which entity Edit applies to (e.g. an `Edit · localhost` header), so a menu headed by the service never edits the host unannounced.
Actual: the dialog is `Tags · localhost`: the pivots follow the highlighted row (`graph_node` → `GraphView::selected_ref`, QA-1260), the Edit rows the standing node. The dialog title names the host, so nothing is written unseen, but the menu reads as editing `:22`; the frozen-row reasons in that menu are likewise the host's. The lens Map card menu is consistent (`Pivot · localhost`).

### QA-EG5b-9: re-check of the EG5b fix round   [pass; one new minor (QA-EG5b-8)]
Item: EG5b   Build: 61300c59   Env: tmux 160x45, lens and classic shells, Linux 6.12, DISPLAY unset, `XDG_STATE_HOME`/`XDG_CONFIG_HOME`/`XDG_DATA_HOME`/`XDG_CACHE_HOME` under `target/qa-eg5b-re/`, loopback origin `eg5_origin.py`; scripts `scripts/qa/eg5c_*.py`, `eg5re_plant.py` (over/frozen/dump/schema99), `eg5re_t.py` (driver)
Confirmed by keyboard and mouse: QA-EG5b-1/-2: 300 tags + a 20 011-byte note load cut (`256 of 256 tags`, `16 384 of 16 384 bytes`); `[ Remove ]` by click, `fresh` added, note edited at a clicked caret, saved (DB: 256 tags, 16 382 bytes), back after reopen. Frozen rows (host tags at version 99, host note `not json`, service 18901 tags `{broken`): card rows `saved by a newer HEXE` / `saved data unreadable`; Graph view `tags  saved by a newer HEXE` / `note  saved data unreadable`; menu rows disabled with the reason (click toasts `Note…: saved data unreadable`, menu stays); card click, Enter, F7/F12 and palette `Add a tag…`/`Remove a tag…`/`Edit the note…` toast `Can't edit the … · … · not changed`; the service's own note still saves. Frozen row bytes (sha256) identical before, after the session and after a second (classic) reopen. QA-EG5b-3: `tags unavailable` / `note unavailable` at schema 99, a click toasts the schema reason. QA-EG5b-4 (`mode = "tips"`): tip `Tags stay with this project…` shows as soon as the Map tour's `[ OK ]` is clicked. QA-EG5b-5: `alpha⏎bravo⏎charlie⏎` in one burst adds all three; a `Delete Delete` burst removes two. QA-EG5b-6: facts tour `…or palette › Add a tag…` (no key bound, one stop) / `…or F7.`; hints `Enter add` / `Enter remove` / `Enter done` / `Enter save` / `Enter choose · Tab switch` follow focus; a click places the caret; `émoji` → `A tag holds only a-z 0-9 - _ . :`. Regression: add/remove/note from the card, menu (`[ Save ]` by click), palette and Graph view line; card and Graph view update live; Apprentice `get_entity` gives `tags: ["mcptag"]`, no note text (`NOTE LEAK: False`). Idle 0 ticks over 20 s (RSS 96 MiB); quit 0.16 s. No panic or ERROR in any log; nothing under `~/.local/state`, `~/.config`, `~/.local/share`, `~/.cache` changed. Side note: the note dialog opens with the caret at the start of the text (not specified; not filed).

### QA-CQ1-1: the engine's start-up tool warm-up (QA-1375) looks for nothing   [open]  severity: minor  (found fixing CQ-6)
Cause: `Engine::start` spawns `ActionsSlot::warm_availability` before the app installs the config's registry (`App::attach_engine` → `actions().configure`), so it runs on the default, empty registry and returns at once. CQ-6 is fixed on the Jobs side (Jobs asks for its form's tools with `ActionsApi::warm`); the first entity-graph pivot still pays the probe QA-1375 meant to spare it.
Not done here: warming in `configure` makes `engine::actions_tests`' "a request pivot probes no tool" assertion false, and the graph is another lane's.

### QA-CQ1-2: the Map's `Scan with nmap…` confirm of a wide range keeps Run one Enter away when in scope   [fixed]  severity: minor  (found fixing CQ-2)
The Jobs review (Run a tool, Run job again) now makes Cancel the default for a block of more than 65,536 addresses and notes host bits (`127.0.0.1/0` means `0.0.0.0/0`). Target's scan confirm shares `jobs::run_dialog` but builds its own `! Large scan: … · N addresses` line (QA-312, above 4,096) and was left as it is: in scope, Enter still runs it, and host bits are not noted. `hexe_core::tools::CidrBlock` is there to reuse.
Fix (CQ fix round): `jobs::guard_wide_range` is shared; the scan confirm of a block above 65,536 addresses has Cancel as its default and no letter runs it. Host bits are still not noted there. Test: `tools::target::tests::l9::the_confirm_warns_about_large_ranges_and_limited_includes`.

### QA-CQ1-3: Jobs `Add to scope` has no "run again to review" toast   [wontfix]  severity: trivial  (UX fix-round item 7)
Target's include path toasts `In scope · <host>` after the click (or first asks `Start the target scope?`) and that toast replaces any Jobs toast queued before it; a Jobs toast would also be untrue while Target's first-include question is still open. The dialog's body line `Add to scope adds the host · nothing runs` and the still-open form say it instead.

## Real-app test of lane 1 (qa-tester, a41e180f, tmux 120x40 and 80x24, lens and classic, NO_COLOR=1)

### QA-CQ1-T1: `u undoes` is promised nowhere after a dialog's `Add to scope`, and `u` does nothing there   [partly fixed; rest deferred]  severity: minor
Item: CQ-4   Build: a41e180f   Env: tmux 120x40 lens, 80x24 classic, Linux
Steps: 1. Rule-less project. Ritual (Numbers 1..10) F4 › `A` › Enter (or Jobs `r` › `A` › Enter). 2. Read the status line. 3. Press `u`.
Expected: the next step and the undo key (the brief: "says what to do next, `u` undoes").
Actual: `✓ In scope · 127.0.0.1` only (no `· u undoes`, no "press Start again"). In Jobs `u` does nothing; in Ritual with the template focused `u` is typed into the request (it put `uu` into the template). Undo works only from Map › scope (`Scope change undone`). The Jobs dialog also does not show the `A` hint the Ritual one has (`A adds to scope`). See also QA-CQ1-3 (wontfix, same toast).
Status (wrap-up round): the Jobs dialog now shows the `A` hint (`Tab, Enter runs it · A adds to scope · Esc cancels`). The toast is left as it is: it promises no `u`, and both dialogs say the next step in their body (`then press Start again`, `nothing runs`). Deferred: an undo from Jobs or Ritual. `u` is Target's scope undo and its stack lives in Target; a cross-tool undo needs a new action and a key decision, which is the user's.

### QA-CQ1-T2: Ritual Numbers: "Too large · max N" shows only in the status line; an invalid value stays in the field and a re-edit appends   [partly fixed; rest deferred]  severity: minor
Item: CQ-7   Build: a41e180f   Env: tmux 120x40 lens
Steps: 1. Payloads › Type Numbers › To: Enter, `99999999999999999999999`, Enter. 2. Enter, type `abc`, Enter.
Expected: the message beside the field; a field that holds rejected text selects it on re-edit.
Actual: status line `! Too large · max 9,223,372,036,854,775,807`; the row keeps showing the rejected text and the Requests row the old count; step 2 appends (`99999999999999999999999abc`, `! Must be a whole number`) whereas a valid value is replaced by typing. Esc restores the last good value.
Status (wrap-up round): the rejected text is now selected, so typing replaces it. Test: `tools::ritual::tests::a_too_large_number_names_the_maximum_and_a_valid_one_clears_it`. Deferred: the message beside the field (a per-row error slot in the Ritual form is a layout change for the form's owner; the status line carries it meanwhile).

### QA-CQ1-T3: Ritual Numbers Step `-1` says "must be a whole number"   [fixed]  severity: trivial
Item: CQ-7   Build: a41e180f   Env: tmux 120x40 lens
Steps: Payloads › Numbers › Step: `-1` Enter (then `0`).
Expected: the same `Step must be at least 1` as for 0.
Actual: `-1` gives `! Step must be a whole number`; `0` gives `! Step must be at least 1`.
Status (wrap-up round): a negative Step says `Step must be at least 1`. Test: `tools::ritual::form::tests::numbers_out_of_range_name_the_limit`.

### QA-CQ1-T4: Jobs empty state advertises tools that are missing   [fixed]  severity: minor
Item: CQ-6   Build: a41e180f   Env: tmux 120x40 lens, fake nmap only on PATH
Steps: PATH with only a fake `nmap`, no jobs, open Jobs.
Expected: copy names only what is installed.
Actual: `n runs nmap, ffuf or subfinder on a target` while the picker marks `ffuf ✗   subfinder ✗`. (With none installed the copy is right: `No tool is installed yet`.) Also at 80 columns the missing-tool hint is cut (`sudo apt …` in the `r` toast, `sudo apt install nmap…` in the form).
Status (wrap-up round): with some tools missing the empty state reads `{jobs.new} runs nmap on a target` / `Not installed: ffuf, subfinder`; one-line places show the hint's first way only (`sudo apt install nmap`), which fits at 80 columns. Test: `tools::jobs::tests::the_empty_state_names_only_the_installed_tools`.

### QA-CQ17-1: classic shell, 80x24: no menu hint in a read-only message (follow-up of CQ-17)   [open]  severity: minor
Item: CQ-17 fix round   Build: fix/cq-screen-render   Env: tmux 80x24, classic shell, DISPLAY unset, scratch XDG dirs
Steps: 1. Proxy › HTTP history, select a row, Tab into the Request pane. 2. Press Space. 3. Select text (Shift+Right).
Expected: the status line names a key that opens a menu for the message (the lens shows `M-; menu` pinned, before and after a selection, at 80x24 and 120x40).
Actual: Space toasts `Read-only message`; the status line reads `^R Recast · M-I Ritual · M-R render · ^P palette` with no menu hint, with or without a selection. The lens shell could not be made to show the report's "only after a selection" at 80x24 or 120x40.

### QA-CQ2-T1: a bad `[ui] color` value drops the whole config.toml with no message anywhere   [fixed]  severity: major
Item: CQ-19 neighbourhood (found while testing it)   Build: bf22d760   Env: tmux 120x40, Linux
Steps: 1. config.toml = `[proxy]\nlisten = "127.0.0.1:29422"\n[ui]\ncolor = "purple"`. 2. `hexe --temp`, wait 3 s.
Expected: `Config: … [ui] color "purple" ignored` on the status line (docs: any other value is a warning), other keys still applied.
Actual: log says `config loaded … files=[]`, no dialog, no `Config:` warning; the proxy runs on 8080 (`Proxy not started: port in use`), so every other key was lost. `color = "none"` / `"16"` load fine. Whether this predates lane 2 was not checked.
Status: fixed on fix/cq-screen-render (wrap-up commit). Predates lane 2: an unknown `[ui] color` was a `ConfigError::Parse`, so `config.toml` ran on its defaults; that does get the `Config file not loaded` dialog at start (seen at 120x40 with `--temp`, proxy port free or taken), but the log only said `files=[]`. Now the value is ignored with a `Config: … [ui] color "purple" ignored; use …` warning and the rest of the file loads; a file that does not load is also logged.

### QA-CQ2-T2: Alt+; (legacy `ESC ;`) does not open the Space menu; in an opened message it types `;` ("Read-only message")   [not a bug]  severity: minor
Item: CQ-17   Build: bf22d760   Env: tmux 3.x, TERM=tmux-256color, kitty keyboard off, 120x40
Steps: 1. Traffic row, Enter (opened read-only message), double-click a token (status shows `M-; menu`). 2. `tmux send-keys M-;` (sends ESC ;).
Expected: Space menu opens (docs: Alt+; anywhere), so the now-enabled `cast a check…`/`pipe to shell…` rows are reachable.
Actual: toast `Read-only message`, selection cleared; in the list also nothing. `ESC[59;3u` (CSI-u) does open it, and the palette's "Open Space menu" works (rows enabled with a selection, `z` opens Quick Cast).
Status: not a bug in hexe. `tmux send-keys M-;` does not send `ESC ;`: tmux takes the trailing `;` as its command separator. `tmux send-keys -H 1b 3b` (the real legacy bytes) opens the Space menu from the list and from an opened read-only message. Tests added: `ESC ;` decodes to Alt+`;`, and Alt+`;` maps to the Space menu in list, editor and text-input chains.

### QA-CQ2-T3: `cell_px = [8, 16, 32]` warning loses the word "ignored" at 80 columns   [fixed]  severity: minor
Item: CQ-19   Build: bf22d760   Env: tmux 80x40
Steps: 1. `[render] cell_px = [8, 16, 32]`, `hexe --temp`.
Expected: key and "ignored" visible.
Actual: ` 0/0 │ Intercept off ! Config: config.toml: [render] cell_px [8, 16, 32] ignor…`. Shorter values (`[65, 65]`) show `ignored;…`. Key is named, so cosmetic.
Status: fixed on fix/cq-screen-render (wrap-up commit): a list past two items is shown as `[8, 16, …]`, other values cut to ten cells, so `ignored` is on screen at 80 columns.

### QA-CQ2-T4: a truncated PDF in the `PDF (hayro)` view draws nothing and says nothing   [cannot reproduce]  severity: minor
Item: CQ-13   Build: bf22d760   Env: tmux 120x40, `[render] protocol="halfblocks"`
Steps: 1. Proxy a PDF cut in half. 2. Open it, Alt+R, Alt+N until `PDF · PDF (hayro)`.
Expected: a one-line reason (cannot read the PDF) or fall back to text.
Actual: header `PDF · PDF (hayro)` over an empty pane (still empty after 6 s).
Status: not reproduced. A PDF cut at 300, 450, 520, 580 and 605 of 611 bytes, `[render] protocol = "halfblocks"`, `pdf = "pdf.hayro"`, 120x40: each shows `✗ could not parse the PDF` with the `Alt+N` / `Alt+R` lines, centred in the pane (rows below the header are blank above it). Test added that the failure draws in panes 3 to 10 rows high. Needs the tester's file if it shows again.

### CQ-18-F1: design follow-up: a demo model for the Apprentice (`HEXE_DEMO_APPRENTICE=mock`)   [open]  severity: minor  (from chaos finding CQ-18; not built in the fix lane)

**What exists.** No scripted model outside `#[cfg(test)]`. The only non-test `ModelTransport` (`apprentice::driver::run`) is `driver::http::HttpTransport`. Every scripted one is private to a test module and written for that test: `Script` in `driver/run_tests.rs`, `tier3/planner.rs` and `tier3/decompose.rs` (a queue of canned SSE bodies), `StepTransport` in `tier3/orchestrator.rs` and `engine/apprentice.rs`, `FinishTransport`/`HangTransport` in `engine/apprentice_tier3.rs`, `Scripted` in `apprentice/tier3_app_tests.rs`. `ApprenticeApi::start_tier3` is already generic over the transport (`start_tier3<M>(req, Arc<M>)`); the main thread's driver (`engine/apprentice_driver.rs`) builds `HttpTransport` from the checked endpoint and is not.

**What a demo model needs.** (1) A non-test `DemoTransport` in `hexe-core` that never opens a socket and answers from a fixed script chosen by the request (main thread: a short prose answer plus one tool call of each card kind; planner, decomposer and worker: their JSON envelopes, with one mutating step so the Tier 3 approval shows). The reply must be real SSE in the wire format `driver::sse` reads. (2) A switch read once at start, `HEXE_DEMO_APPRENTICE=mock`, never a config key and never the default; with it the driver takes `DemoTransport` instead of resolving an endpoint, `endpoint_configured` is true and the posture is a new `demo` one (not `local`, not `remote`). (3) Loud labelling: the window edge, the Tier 3 banner and the lens trust line read `demo model · scripted · nothing leaves this box`; the namer and the observer stay off with it. (4) The scope cage, confirm queue and attribution are unchanged, so a demo send still needs an in-scope target and the user's key. (5) Docs: `docs/CONFIG.md`, `--help` environment list, `docs/ux/apprentice.md`; tests: no connection is opened (a loopback sink counts 0), the label is on every surface, the variable unset changes nothing.

**Why not in the fix lane.** It is a new driver with its own scripts for four roles, a new posture and copy on three surfaces: not a small, contained change. Done instead: the Tier 3 banner now says where the endpoint is set, and `docs/CONFIG.md` says plainly that there is no demo model and shows a local endpoint.

### QA-CQ3-1: a client that pipelines 16+ lines behind a held send can still hang up unnoticed   [fixed: the read-ahead is 64 lines / 1 MiB, and when a client queues more than that behind a running call the facade is told (`client_unwatched`) and denies the held sends of that connection (`denied · client backlog`), so a send never waits where a hang-up cannot be seen; watching the socket instead does not work, a close behind unsent input is never delivered. Regression tests: 40 lines then the client dies; 400 lines]  severity: minor  (qa-engineer review of lane 3, CQ-10)
`protocol::serve_connection` stops watching the reader once `MAX_QUEUED_LINES` (16) lines are read ahead (`crates/hexe-core/src/apprentice/protocol.rs`, the `queued.len() >= MAX_QUEUED_LINES` break). A client that sends a held `send_request` POST followed by 16 more lines (pings, notifications) and then dies leaves the card approvable, exactly as CQ-10 reported; `y` sends it. Documented on the constant, but not in `docs/ux/apprentice.md` ("denied at once"). Expected: either the UX doc names the limit, or the read-ahead overflow itself counts as the client misbehaving (deny the held confirm via `client_gone`, keep serving in order). Needs a regression test with 17 lines behind a parked call.

### QA-CQ3-2: the lens keeps the old `check it first` rule for an approve key   [deferred: documented in docs/ux/apprentice.md as deliberate (the lens shows many cards at once); tracking it like the window needs the "was ever pending while selected" state across every selection change]  severity: minor  (qa-engineer review of lane 3, CQ-10)
`crates/hexe-tui/src/tools/apprentice/mod.rs:652` passes `left_request = true` to `check_first`, so in the Apprentice lens the first `y`/Run on the only pending request after a finished card left still says `Another request is selected now · check it first`; the window (CQ-10) acts at once. Not unsafe (it fails toward an extra key), but the two surfaces now disagree and `docs/ux/apprentice.md` (CQ-10 bullet) does not say the lens differs. Expected: track `left_request` in the lens like `Window::pin` does, or document the difference.

### QA-CQ3-3: half-closing clients can never get a held send approved; user-facing MCP docs do not say so   [fixed: docs/CONFIG.md `[apprentice]` says it]  severity: minor  (qa-engineer review of lane 3, CQ-10)
By decision (decisions.md CQ-10 line) a client that shuts down its sending side counts as gone, so `printf '…send_request POST…' | socat - TCP:127.0.0.1:8072` always gets `the request was denied · client disconnected`. Fail-closed is the right call, but only `docs/ux/apprentice.md` and decisions.md say it; the docs an MCP client author reads (`docs/CONFIG.md` `[apprentice]` / the MCP section) should name it in one line ("keep the connection open until a held send is answered").

### QA-CQ3-T1: `get_entity` still makes up a node for an empty `param:` / `jwt:` and for `value:=` / `value:a=`   [fixed: an id with an empty part (`param:`, `jwt:`, `value:=`, …) is an `isError` for every kind; `value:a=` (an empty value is a real value) is not found unless the world holds a param `a`; test over all kinds × empty, malformed, unknown]  severity: minor
Item: CQ-20   Build: 968ad2b6   Env: tmux 120x40, Linux, Tier 2, loopback only
Steps: 1. Start the Apprentice (Tier 2). 2. Over 127.0.0.1:8072 call `get_entity` with `{"node":"param:"}`, `{"node":"jwt:"}`, `{"node":"value:="}`, `{"node":"value:a="}`.
Expected: `not found` like `host:`, `cookie:`, `param:zzzz`, `value:zz=yy` (all fixed).
Actual: `isError:false`, text ` (param)`, ` (jwt)`, `= (value)`, `a= (value)`: an empty or half-empty node that does not exist.

### QA-CQ3-T2: first `y` on a new pending send still says `check it first` when the card that was selected had been sent   [fixed in the window: the card that left counts as a request only if it was pending when it left, so one `y` approves after a `sent` card; the lens keeps its rule (QA-CQ3-2)]  severity: minor
Item: CQ-10   Build: 968ad2b6   Env: tmux 120x40, Linux, classic shell and lens, Tier 2
Steps: 1. Hold a send from a live MCP client, press `y` (sent). 2. Selection is the `sent` card. 3. Hold a second send, press `y` once.
Expected: docs/ux/apprentice.md (CQ-10 bullet) says a finished card (sent, denied...) making room means the first `y` approves.
Actual: `! Another request is focused now · check it first`; the second `y` sends. A fresh window (no earlier card) approves with one `y`. A card that was itself pending then sent counts as "had been pending". Either the rule or the doc bullet needs to change.

### QA-CQ3-T3: `Esc` right after a burst of tags drops the not yet saved ones silently   [fixed: the way out takes its turn behind typed input and the dialog says it is saving; a second press closes now with a toast naming what was not saved; the engine also applies edits in the order sent]  severity: minor
Item: CQ-12   Build: 968ad2b6   Env: tmux 120x40, lens Map card Tags dialog
Steps: 1. Open Tags on 127.0.0.1. 2. In one `tmux send-keys`: `y1` Enter ... `y30` Enter Escape. 3. Look at Facts › Tags.
Expected: all 30 saved, or a message naming how many were not added.
Actual: only `#y1` kept (reproduced twice); with a 50 ms wait before Esc a partial set. No message. With a 1 s wait all 30 are kept.

### CQ3-FLAKE-1: `browser::process::tests::the_whole_group_is_terminated_and_reaped` failed once in a full gate run   [open]  severity: minor  (pre-existing, hexe-core, not touched by lane 3)
Seen once in the full gate on fix/cq-apprentice-graph (2026-11-29, RUST_TEST_THREADS=4, other sessions building): `no orphan left in the group` at `crates/hexe-core/src/browser/process.rs:302`. Passes 5 of 5 alone. Looks like a timing assumption under load (the group's orphan is checked before it is reaped).

### QA-CQ3-T4: the approve-grace message loses its last words at 80 columns   [fixed: `New request · approve after 1 s · n denies now`, tested whole at 80 columns]  severity: minor
Item: CQ-10   Build: 60a71a84   Env: tmux 80x24, Linux, Tier 2, window open
Steps: 1. Start Tier 2 (palette), scope 127.0.0.1. 2. Hold one POST from a loopback MCP client. 3. Press `y` within 1 s of the card appearing.
Expected: the whole `New request · approve works after 1 s · n denies now` (the part about `n` matters: it says deny works at once).
Actual: status bar shows `! New request · approve works after 1 s · n denies…` (cut at 80 columns). At 120x40 the full text shows.

### QA-CQ3-T5: `Esc` pressed behind a refused tag is swallowed without saying so   [fixed: input typed behind a refused tag is dropped and counted on the hint line with the reason; the dialog stays open on the refused text; Ctrl+Q in the modal not changed]  severity: minor
Item: CQ-12   Build: 60a71a84   Env: tmux 120x40, Map Tags dialog (endpoint row)
Steps: 1. Open Tags. 2. In one send-keys: `m1` Enter `m2` Enter `m3` Enter `m1` Enter (duplicate), 33 `q` Enter, `m4` Enter `m5` Enter `m6` Enter, then Esc.
Expected: Esc closes after the queue, or the hint says why it stayed open.
Actual: m1..m3 saved; the dialog stays open, the hint says `A tag is 1 to 32 characters`, the Add field holds the 33 q's followed by `m4m5m6` (typed after the refusal, appended), and the Esc did nothing visible; a second Esc closed it. A clean burst closes by itself (all saved). Side note: Ctrl+Q inside the Tags dialog is ignored silently (modal), so "quit during a burst" cannot be done by key.

### QA-CQ4-1: `engine::graph::edit_tests::quick_edits_sent_together_are_all_kept` fails in the full workspace run   [open]  severity: minor (test flake)

Seen 2026-11-29 on `fix/cq-projects-proxy-tutorial` (chaos lane 4): in two full gate runs (`RUST_TEST_THREADS=4`) the test failed at `graph_edit_tests.rs:228` with `Err("Tag not set")` (`EditRefused::TagNotSet`): the `entity_tag_remove(host, "one")` sent fifth was planned before the `entity_tag_add(host, "one")` sent first had landed. Alone, and in five runs of the `engine::` group, it passes. The lane touches no graph or world code; whether main fails the same way under a full run was not checked. Either the world task does not always plan back-to-back edits in send order (the property the test states), or the test needs to tolerate it.

**QA-CQ4-1 update (qa-engineer, 2026-11-29): not a lane-4 regression; reproduced alone.** Run as the only test in its process (so the CQ-1 `fsutil` registry holds one entry and nothing else shares it) it passed 10/10 idle, 48/48 with six copies in parallel, and failed **8/40** with six CPU busy loops beside it, every time with `Err("Tag not set")` at `graph_edit_tests.rs:228`. Cause (code from before this lane, unchanged by it): `GraphApi::edit` (`crates/hexe-tui/src/engine/graph.rs:256-270`) `tokio::spawn`s one task per edit and each task calls `submit_covered` on its own, so on the 2-worker runtime the fifth task (`tag_remove "one"`) can reach the world inbox before the first (`tag_add "one"`). The test states a property the engine does not have under load. Owner: graph lane (`fix/cq-apprentice-graph` or a follow-up): put the edit in the inbox in send order (submit synchronously in `edit`, or one ordered channel to a single task) and keep this test; do not loosen the test. The lower pass count of the lane gate (7393) is because `cargo test` stopped after the failing `hexe` bin target (no `--no-fail-fast`): the `hexe-tui` integration tests and doc tests after it never ran.

### QA-CQ4-2: the CQ-1 guard checks, then creates recursively   [fixed]  severity: minor
`fsutil::create_private_dir_all` (`crates/hexe-core/src/project/fsutil.rs:100-110`) runs `refuse_if_project_gone` and then `DirBuilder::recursive(true)`: a rename between the two rebuilds the open project folder (the CQ-1 husk) after all. `create_private_dir(root)` has the same window for the folder itself. Fix: inside a guarded root create one level at a time below the root and never mkdir the root (patch with two regression tests: `/home/user/.claude/jobs/f490d9e6/tmp/cq4qa/cq1-toctou.patch`).

### QA-CQ4-3: "Changes are not saved" is too broad once the project folder moved   [fixed]  severity: minor
`project_gone_text` (`crates/hexe-tui/src/engine/mod.rs`, CQ-1) says `Changes are not saved`, but the open SQLite stores (history, findings, OAST, WAL mode) keep writing through their open descriptors into the moved folder: traffic is saved, there. Say what is not saved (`Settings and tabs are not saved here`) or name the moved folder when known.

### QA-CQ4-4: CQ-5 pending Traffic row has no follow-up entry   [fixed: built, docs/design/pending-rows.md]  severity: minor (tracking)
The pending row from the moment of forwarding was honestly left out (commit c282d0a3, decisions.md lane-4 line) but is filed only there. Track it here: a forwarded edited request shows no row until its exchange ends; needs insert-then-update in the history store, the recorder and the list.

### QA-CQ4-5: the proxy address is still advertised while the proxy is starting, and on the walkthrough's Proxy step   [partly fixed: stopped, retry and walkthrough; the first start's Starting state still shows the configured address]  severity: minor
CQ-3 hides the address only for `ProxyRun::Stopped`. During `Starting` (first start, `Restart proxy` on a port still taken) the Traffic empty state says `Point your browser at <configured>` until the bind fails, and the first-start walkthrough's Proxy step (`crates/hexe-tui/src/onboarding.rs:673-700`, copy action at :803) gives and copies the configured address while the proxy is stopped.

### QA-CQ4-6: the Map counts a pending row as "no status" and never corrects it   [fixed: a pending row is counted as a request only; its end rebuilds the map]  severity: major (must-fix)
`SiteMap::apply` (`crates/hexe-core/src/sitemap/mod.rs:998`) inserts a `HistoryEvent::Pending` row, and `NodeStats::count` takes its status (`None`), MIME (`None`), 404 and static-asset flags and the per-method status into every node on the path. `HistoryEvent::Completed` falls into `_ => Applied::Ignored`, and the Target tool's `HistoryUpdated` arm (`crates/hexe-tui/src/tools/target/mod.rs:1097`) updates only the contents list. Since `insert` ignores rows below the map's newest, the row cannot simply be inserted at its end either. Result: every node above a slow request shows one row in the "no status" class (G2 status counts, `status` bit set), a slow static asset is not hidden by "hide static", a slow 404 is not counted as not-found, until the next tree rebuild (delete, clear, reopen). The engine-side rebuild (`crates/hexe-tui/src/engine/mod.rs:830`) counts pending rows the same way, so a rebuild during traffic has the same effect. Expected: the node stats describe the row as it ended. Fix options: (a) `SiteMap::complete(&HistorySummary)`: walk the existing path chain and move the row's contribution from class 5 / no MIME to the real status and MIME (`status_counts[5]` tells when the no-status bit may be cleared; `by_method` needs the same), applied from `HistoryUpdated`; or (b) the cheap one: `self.tree.request_rebuild(api)` on `HistoryUpdated` (coalesced by `pending`/`rebuild_again`, runs off the UI thread), accepting a rebuild per burst. Regression test (not compiled): apply `Pending(s)` with `status: None`, then `Completed(s)` with `status: Some(200), mime: Some(Html)`; assert the path's nodes have `status_counts == [0,1,0,0,0,0]`, `!status.has_other()`, `requests == 1`.

### QA-CQ4-7: a world rebuild or catch-up that reads a pending row loses its end   [fixed: QA patch applied]  severity: minor (should-fix)
The implementer's named gap, confirmed. `Task::stored`/`page`/`catch_up` (`crates/hexe-tui/src/engine/world.rs:1750,1798,1835`) fold a pending row in without its response and cover its id, so the observer call at its end is dropped by `live()`. Impact is smaller than feared: the only response-derived fact in the world is `Tech` from `Server`/`X-Powered-By` (`graph/world/components/tech.rs:197`); request facts (host, port, endpoint, params, cookies sent, Seen counts) are already right. Likelihood: a delete/clear (rebuild) or an observer-channel overflow (catch-up) while a slow request is in flight, both common in heavy proxying. Fix: `StoredExchange::pending` (`e.outcome = 'pending'` in `exchanges()`); `stored()` skips such rows and returns their ids; the page/catch-up covers its range and takes those ids back out (`IdRanges::remove`), so the end is folded in once as a live row. Patch with regression tests (compiled, fmt/clippy clean, core graph+history and tui `engine::world` tests green): `/home/user/.claude/jobs/f490d9e6/tmp/cq4qa2/cq5-world-pending.patch` (new tests `a_row_read_while_pending_is_folded_in_at_its_end`, fails without the fix on both the covered and the Tech assertion; `id_ranges_with_removals_agree_with_a_plain_set` proptest). Graph code belongs to lane 3; the change is small and local.

### QA-CQ4-8: the recorder scans the whole batch for every exchange end   [fixed]  severity: minor (should-fix)
`Recorder::end` (`crates/hexe-core/src/history/recorder.rs:205-208`) runs `batch.iter_mut().find(..)` for every `ProxyExchange`/`ProxyError`. A normal batch is small, but a degraded recorder takes everything queued (`batch_cap` = `usize::MAX`), so a lock-failure storm under heavy traffic makes ingest quadratic. Keep a count (or a `HashMap<u64, usize>`) of pending entries in the batch and skip the scan when it is zero.

### QA-CQ4-9: a pending row's end is not retried on a lock failure   [fixed]  severity: minor (should-fix)
`flush_ends` (`recorder.rs:224-243`) calls `HistoryStore::complete` once per row; on an error (SQLITE_BUSY from the findings connection on the same engagement file, a full disk that recovers) the end is dropped and the row stays `pending` until the next open turns it into `failed · interrupted`, losing a response hexe had. `flush_entries` retries lock failures with backoff; ends should too (or complete them in one transaction with the same retry).

### QA-CQ4-10: closing pending rows on open scans the whole entries table   [fixed]  severity: minor (should-fix)
`UPDATE entries ... WHERE outcome = 'pending'` (`crates/hexe-core/src/history/store.rs:301-304`) has no index on `outcome`: every project open reads every row (seconds on a million-row project, before the store is usable). Without a schema change: `WHERE status IS NULL AND outcome = 'pending'` uses `entries_status` and touches only rows with no status.

### QA-CQ4-11: small CQ-5 follow-ups   [partly fixed: 1 done; 2 done for the response write, not the 101 write, no test; 3 done except a Target test]  severity: trivial
1. `PendingMark::drop` (`crates/hexe-core/src/proxy/mod.rs:167`) reports `client-gone` "the connection closed before the answer was relayed" also when hexe itself stops (grace expired, tasks aborted); the request-hook path skips that on shutdown. Say `hexe stopped before the answer arrived` when `cancel.is_cancelled()`, or leave the row for the open-time `interrupted`.
2. HTTP/1: when the response is in hand but writing it to the client fails (`session.rs:722`, and the 101 write) the row ends as `client-gone` without the response; record the response with the failure (pre-existing data, now visible because the row exists).
3. `HistoryTable::on_updated` (`crates/hexe-tui/src/tools/proxy/table.rs:1468`): the filtered/sorted path (refresh) has no test that the selection and scroll stay put; the Logger and Target arms and the lens `···` cell have none (implementer noted).

### QA-CQ4-T1: Scope header keeps saying "Saved to <project>/scope.toml" after the project folder is gone   [fixed: the scope header and Save project as… say the folder is gone; no rescue]  severity: minor
Item: CQ-1   Build: 93972f2c   Env: tmux 120x40, lens, Linux
Steps: 1. Temporary project, Save project as... CON. 2. mv projects/CON projects/CON-moved while running. 3. Map > scope tab (click), `a`, 127.0.0.1, Enter.
Expected: the scope pane header stops claiming a path that no longer exists.
Actual: toast is right (`Scope not saved · project folder is gone: reopen the project`, no husk re-created, also on quit), but the pane header still reads `Saved to .../projects/CON/scope.toml`. Same after rm -rf of the folder: traffic keeps recording into the unlinked DB and Save project as... answers `CON is saved as it goes`; the only warning is on a config write.

### QA-CQ4-T2: Restart proxy ignores a Listen address changed in Settings   [fixed: Restart proxy binds the address configured now]  severity: minor
Item: CQ-3   Build: 93972f2c   Env: tmux 80x24, lens
Steps: 1. Second `hexe --temp` on a taken port (Proxy stopped · port in use). 2. Settings > Proxy > Listen address = 127.0.0.1:0 (toast: `Saved · applies on next start`). 3. palette: Restart proxy.
Expected: the empty state names Settings as the way out and "Restart proxy retries"; the retry uses the new address.
Actual: `Proxy not started: port in use` (still the old 127.0.0.1:28084). Only quitting and restarting hexe picks up port 0 (then the real port is shown correctly).

### QA-CQ4-T3: client abort on a slow exchange ends as a normal 200 row   [as designed: the answer arrived, only the write to the client failed, the response is kept (QA-CQ4-11); follow-up open: the quit dialog does not mention requests still in flight]  severity: trivial (observation)
Item: CQ-5   Build: 93972f2c
Steps: `curl -m 1 -x ... http://127.0.0.1:29441/d5abort` (server answers after 5 s).
Actual: exactly one row, no pending left, but it completes as `200` with the response (client left, upstream finished). Fine for evidence; differs from "ending as an error" in the brief. Quit dialog does not mention requests still in flight.

## TX-T8 recipe view: real-app test (qa-tester, 2026-11-30, build e8a5075d)

Env for all: tmux 3.x private server, xterm-256color (also TERM=xterm + NO_COLOR=1), Linux, lens and classic, 160x45 / 120x40 / 80x24 / 70x24 / 60x16 / 300x80. Helpers: `scripts/qa/tx8t.sh`, `scripts/qa/tx8t_garbage.sh`.

### QA-TX8-T1: first-visit tour card drops the end of its sentence ("keeps it.")   [fixed: the card is two facts (add, save) and fits its three lines; spec §13 and the checklist updated]  severity: minor
Item: TX-T8 tutorial   Build: e8a5075d   Env: lens, 80x24 / 120x40 / 160x45 (fresh scratch root)
Steps: 1. Fresh root, open Transmuter › recipe the first time.
Expected: the whole card text, or an ellipsis.
Actual: three lines end `... palette › Save recipe`, then `any key carries on`; the words `keeps it.` are silently cut (`draw_tour` truncates to TOUR_LINES; the unbound placeholders expand to `palette › …` routes). The tutorial test does not catch it. Also: the Enter that dismisses the card runs in the Recipe pane (`Select a step first`).

### QA-TX8-T2: the expanded argument form stays on an old step index after undo / Recipe from panels   [fixed: undo, redo, New, Open, Import and Recipe from panels collapse the form; test]  severity: minor
Item: TX-T8 §3.4 (UX "form collapses")   Build: e8a5075d   Env: lens 80x24 and 120x40
Steps: 1. Steps Base64 decode, URL decode, Find & replace (expanded), Base64 encode. 2. Drag Find & replace to the end. 3. Undo twice. Or: with a form open, run palette `Recipe from panels`.
Expected: the form collapses or follows its step.
Actual: step 3 (Find & replace) is selected but `Alphabet ‹ Standard ›` / `Padding [x]` (Base64 encode's form) is drawn under step 4; after Recipe from panels the URL encode form shows under step 2 while step 1 is selected. Clicks on that form edit the step it is drawn under.

### QA-TX8-T3: secret byte arguments never show their format; cramped fields at 160 cols   [fixed: the format chip stays while the value keeps 4 cells, a format that needs control characters is passed over, the label column is at most a third of the row and the button reads `random`, so PBKDF2 Salt and random fit at 80; tests]  severity: minor
Item: TX-T8 §3.4   Build: e8a5075d   Env: lens 80x24 and 160x45
Steps: 1. Add HMAC, type key `0011223344`. 2. Palette `Change byte format` repeatedly.
Expected: `hex ▾` chip shows the current format.
Actual: once the key has a value the chip is gone at every common width (`chip_fits` needs 18 cells after an 8-cell reserve; the Recipe column is ≤ 43 below ~180 cols), so formats cycle blind: `ABEiM0Q=` → `"3D` (utf8 with raw control bytes \x00 \x11 drawn invisibly) → ` 17 34 51 68` → hex. PBKDF2 at 160x45: `Salt  fil… [ rando` (button cut), a random salt shows 3 cells (` 32`).

### QA-TX8-T4: preview does not follow the cursor: the rule says "after step N", the bytes are another step's   [fixed: the preview follows the selection with a bake; while it bakes the Output says `Baking the output after step N…`, never another step's bytes, and the rule names the step of the bytes shown; tests by keys, mouse and off-thread]  severity: major
Item: TX-T8 §4   Build: e8a5075d   Env: lens 160x45
Steps: 1. Recipe Base64 decode, Find & replace, HMAC, Split, Head, Count. Input `eyJ0aGVtZSI6ImxpZ2h0In0=`. 2. Select step 3, palette `Preview step output` (`after step 3 of 6 · 64 B`, HMAC hex). 3. Up, Up (or click row 1).
Expected: Output shows the bytes after step 2 / step 1 (`{"theme":"light"}`, 17 B).
Actual: rule reads `Output · after step 2 of 6 · 64 B` / `after step 1 of 6 · 64 B` but still shows the HMAC hex; rows below stay `– skipped`. Waiting does not help. Turning preview off and on bakes the right bytes. Cause: `RecipeView::select` (mod.rs ~1170) sets `self.preview` without a re-bake.

### QA-TX8-T5: Esc does not cancel a step drag   [fixed: Esc ends the drag, its release moves nothing; test]  severity: minor
Item: TX-T8 §7.3   Build: e8a5075d   Env: lens 160x45
Steps: 1. Press on a step's `≡`, drag down (drop line shows). 2. Esc. 3. Release.
Expected: drag cancelled (spec: `nav.cancel` cancels).
Actual: the step moves to the drop line on release.

### QA-TX8-T6: Open picker: a filter with no match says "No saved recipes yet · Save one with (unbound)"   [fixed in part: `No recipe matches "zzz"` / `Backspace edits the filter`, the palette route instead of `(unbound)`, Enter on an unreadable row says why in the help line; deferred: symlinks, subfolders and non-UTF-8 names stay out of the list (the library scan rules of cauldron.md §3.5), recorded in spec §13]  severity: minor
Item: TX-T8 §6, §8   Build: e8a5075d   Env: lens 160x45
Steps: 1. Library with 4 recipes. 2. Open recipe from library, type `zzz`.
Expected: "No recipe matches "zzz"" (and a live key or palette route, never `(unbound)`).
Actual: `No saved recipes yet` / `Save one with (unbound)` over `3 recipes, 4 unreadable`. Also: Enter on an unreadable (`!`) row does nothing, no message; a non-UTF-8 file name, symlinks and a `dir.toml` directory are left out silently (spec: unreadable files listed disabled with a reason). No panic, the FIFO does not hang, 10 MB / binary / 0-byte files listed with reasons.

### QA-TX8-T7: the bake timer stays "↻ baking 0.0 s"   [fixed: the timer's deadline counts from the bake's start (it was `now + tick`, never due), so it advances; `Baking …` shows on an empty Output; test]  severity: minor
Item: TX-T8 §5   Build: e8a5075d   Env: lens 160x45
Steps: 1. 5 MB Input (tmux paste-buffer), recipe … PBKDF2 8,000,000 iterations. 2. Watch the Output rule (~8 s bake).
Expected: `↻ baking 1.4 s` advancing; empty Output shows `Baking 5.0 MiB…`.
Actual: `0.0 s` for the whole bake; empty Output is blank. Cancel (rule button) works: `cancelled · last bake shown`, toast `Bake cancelled`.

### QA-TX8-T8: no Enter/Esc hint on an empty recipe or during a bake; Enter on an empty recipe is a dead end   [fixed: Enter on an empty recipe opens the picker (`Enter add step` hint); Esc in Recipe or Output cancels a bake (`Esc cancel bake` hint); test]  severity: minor
Item: TX-T8 §11 (UX U1)   Build: e8a5075d   Env: lens 80x24, classic 120x40
Steps: 1. Recipe view, no steps, Recipe focused. 2. Look at the status line; press Enter. 3. Start a long bake.
Expected: at least Enter/Esc hints in every recipe pane.
Actual: `^G go to · F8 mode · ^P palette · Space menu` only (HINTS_EMPTY, HINTS_BAKING, HINTS_SLOW hold only unbound actions); Enter toasts `Select a step first` instead of opening the picker.

### QA-TX8-T9: Export onto an existing file gives no reason   [fixed: `Not exported · the file already exists · give another name`; test]  severity: minor
Item: TX-T8 §6   Build: e8a5075d   Env: lens 160x45
Steps: Export to `~/hmacy.toml` twice.
Actual: `Not exported · /…/home/hmacy.toml` (the "already exists" part is missing).

### QA-TX8-T10: a withheld secret shows a "secret ▾" format chip, not "withheld · fill in"   [fixed: a withheld secret shows `withheld · fill in` and its default format chip; test]  severity: minor
Item: TX-T8 §3.4, §6 fill-in   Build: e8a5075d   Env: lens 160x45
Steps: Import a share string with the HMAC key withheld; click `1 to fill in`.
Actual: field reads `Key  secret ▾` (blank value), help line `Key`; the flow works (typing a key bakes, chip count drops). Spec: `withheld · fill in` (warn).

### QA-TX8-T11: picker opens with the highlighted operation scrolled out of view after a resize   [fixed: opening the picker brings the highlight on screen; test]  severity: minor
Item: TX-T8 §2   Build: e8a5075d   Env: lens 160x45 → 70x24 / 80x24
Steps: 1. At 160 select HMAC in Operations. 2. Resize to 70x24, open Add step….
Actual: list shows HTML encode … Fang URL, footer describes HMAC, no `▸` on screen until Down.

### QA-TX8-T12: right-click on empty Recipe space opens the step menu once steps exist   [fixed: right-click below the steps is the recipe menu; the keyboard menu stays the selected step's; test]  severity: minor
Item: TX-T8 §7.4   Build: e8a5075d   Env: lens 120x40
Steps: recipe with 3 steps, right-click below the last row.
Expected: the recipe menu (Add step…, New, Open…, Save, Save as…, Details…, Share…, Import…, Export…).
Actual: the selected step's menu; New / Import / Export have no mouse route once there are steps (empty recipe: correct menu).

### QA-TX8-T13: small copy and polish items   [fixed in part: 1 the recipe view ranks Transmuter rows first for a query (test); 5 `Name is over 80 characters` (test). Deferred: 1 `from-base64` alias spelling (core search matcher), 2 a row menu opens on its first row app-wide (opening it on the ticked row changed the Recast group chip menu; left as is), 3 and 4 fork/loop meta (core BranchStats and summed sizes, design §5), 6 lens chip give-way order (the shell drops rightmost first), 7 help lists bound keys only (the palette lists every action), 8 not reproduced: the row is disabled for an operation with no arguments (operations with optional arguments enable it)]  severity: trivial
Item: TX-T8   Build: e8a5075d
1. Palette: `import recipe` and `copy recipe share` rank the Apprentice rows first even inside the recipe view (running the top row opens the Apprentice window). `from-base64` matches nothing (alias is `From Base64`; `from base64` works).
2. Choice menu opens with the cursor on the first item, not on the current (✓) one.
3. A Fork whose branch failed shows `· not run` (spec `✗ … 1 of 3 failed`); the failing branch step shows `error`, not `1 of 3 failed`.
4. Jump-loop rows sum sizes over runs: `URL en…×10001  190.8 MiB` for a 39.1 KiB output. Titles cut below 6 cells (`Jum…`) at 80 cols.
5. Details with a 120-char name: `"id" is over 80 characters` (the field is Name).
6. 80-col lens context line: `… payload-safe  open` (save/share gone; spec drops share and open before save).
7. Help overlay (F1, filter `recipe`/`preview`) lists no `transmuter.recipe.*` action (all unbound); the tutorial checklist says help lists every one.
8. Edit arguments is enabled in the step menu for steps with no arguments (spec: `no arguments`).

### QA-TX9-T1: insertion-mode check with a gone/refused armed recipe fails silently (toast hidden by the INSERTION status line)   [fixed: a toast (Success/Warn/Error) shows in the INSERTION bar beside `Esc leave`; the refusal toast is short and whole (`Not scanned · recipe "upper" is gone`), the full reason in the insertion legend and the log (test an_insertion_refusal_is_visible_in_the_mode)]  severity: major
Item: TX-T9   Build: 2e66bb67   Env: tmux, 120x40, Linux, lens shell
Steps: 1. Recast tab, F8 › Insertion points, Tab to `param.value user=alice`, Enter › `Checks with recipe ▸` › `upper` (legend reads `· recipe upper`). 2. Fire `Reflected input` once (4 requests, payload `HEXER3FL3CT0RZ9`, fine). 3. Delete `recipes/upper.toml`. 4. Press `s` (or fire from the dropdown, keyboard or mouse).
Expected: `Not scanned · recipe upper: no saved recipe "upper" … (renamed or deleted?)` visible; nothing sent.
Actual: nothing sent (server log 420 → 420), but the status line keeps `INSERTION 2/8 param.value  Tab next · Enter checks …`; no feedback at all while the user stays in the mode. Only after Esc does `! Not scanned · recipe upper: no saved recipe "up…` show, cut at 48 cells (`ellipsize(&why, 48)` in `armed_resolved`), so `(renamed or deleted?)` is never readable. The success toast (watch the Scanner tab) is hidden the same way. The user sees "press s, nothing happens" and may think the scan ran.

### QA-TX9-T2: Ritual / insertion recipe lists never re-read the library (stale shelf); a typed name that exists is refused   [fixed: Ritual's `Saved recipe` and the insertion dropdown read the library when they open (off the UI thread; an open dropdown re-shows with the new list); a typed name is checked against that read; the empty field shows `Recipe (library name)` (test the_saved_recipe_field_uses_a_fresh_library_read)]  severity: minor
Item: TX-T9   Build: 2e66bb67   Env: tmux, 120x40, Linux, lens
Steps: A. With hexe running, create `recipes/fresh.toml`; Ritual › Payloads › `+ ‹ Saved recipe ›` Enter, and the insertion dropdown's `Checks with recipe ▸`: `fresh` missing from both (the Transmute-with picker re-reads and lists it). B. Move every recipe out, open Transmute with recipe… (shows `No saved recipes`), move them back; Ritual `Saved recipe` Enter now asks for a name; type `upper`.
Expected: §14.1: the list is read again when a picker opens; an existing recipe is accepted.
Actual: A: stale list until some Transmuter picker runs. B: `! No saved recipe "upper" · saved: none` although `upper.toml` is on disk; the rule cannot be added until another picker refreshes the shelf. Also the typed-name field shows no `Recipe (library name)` label (an empty row with `▸`).

### QA-TX9-T3: review dialog offers Replace on a read-only binary (hex view) body   [fixed: a selection in a hex-view body is not editable for the verbs, so no Replace (test a_hex_view_body_is_not_editable)]  severity: minor
Item: TX-T9   Build: 2e66bb67   Env: tmux, 120x40 and 80x24, Linux, lens
Steps: 1. Proxy an 8 MiB `application/octet-stream` POST, send it to Recast (body shows as read-only hex, status `Binary body · read-only hex`). 2. Click body, Ctrl+A, palette › Transmute with recipe… › `upper`.
Expected: read-only buffer row of the §14.2 table (no Replace; `Read-only here · Enter copies`).
Actual: `[ Replace ]` default and `Enter replaces the selection`; pressing r toasts `The hex view is read-only` (nothing changed). Rest fine: preview shows escaped lines and `… 32828 more lines`, bake ~2 s, UI responsive meanwhile, RSS ≈ 229 MB.

### QA-TX9-T4: Space menu Act group does not list Transmute with recipe…   [spec fixed: the Act group is a fixed, lettered set (every row needs a letter, and letters are the user's keymap call); the verb stays in the editor menus' `Selection ▸`, Quick Cast and the palette; §14.2/§14.4 say so (test the_space_act_group_keeps_its_lettered_set)]  severity: minor
Item: TX-T9   Build: 2e66bb67   Env: tmux, 120x40, lens
Steps: Traffic, select row 1, Space.
Expected: §14.2: "it is a selection verb, so the Space menu's Act group lists it too" (like `v pipe…  on text`).
Actual: Act has `recast, ritual, pick scan points…, z cast check, d compare with…, x transmute…, v pipe…, copy as…, make a finding`; no recipe row. `space_act_rows()` in `shell/quick_menu.rs` has no `transmuter.recipe.on_selection`.

### QA-TX9-T5: To Transmuter / "N to fill in" open a saved recipe as an unsaved copy   [fixed: To Transmuter / `N to fill in` open the saved recipe with its file and stamp: clean until edited, Save writes back to the same file (test to_transmuter_opens_the_saved_recipe_as_itself)]  severity: minor
Item: TX-T9   Build: 2e66bb67   Env: tmux, 120x40 lens and 80x24 classic
Steps: Recast, select `alice`, Transmute with recipe… › `Hex It` (file `hexit.toml`) › `t`; then palette › Save recipe.
Expected: the saved recipe opened as itself (Open from library shows `recipe · Hex It` with no `•`, and Save writes `hexit.toml`).
Actual: title `recipe · Hex It •` (dirty with no change) and Save opens `Save recipe as` proposing `hex-it.toml`, a duplicate next to `hexit.toml`. Same `•` after picking `prefs-dark  2 to fill in`.

### QA-TX9-T6: menu label cells cut while the menu has room; disabled reasons unreadable   [fixed: a list with run-time reasons may grow to 96 cells, the reason gives way before the label, those disabled rows can be highlighted and the status line shows the whole reason (test long_reasons_widen_the_menu_and_show_whole_in_the_status_line)]  severity: minor
Item: TX-T9   Build: 2e66bb67   Env: tmux, 120x40 lens
Steps: Transmute with recipe… with a working recipe needing values / with `recipes/` chmod 000; Ritual `Saved recipe` menu; insertion `Checks with recipe ▸`.
Actual: `Current recipe ·…  step 1 (AES encrypt): fill in k…` (the recipe name gone), `Recipe library un…  Permission denied (os error 13)`, `brute  not for payloads · step 2: key …`, `prefs-dark  step 1 (AES encrypt): fill in k…` in a 48-cell menu on a 120-col screen; disabled rows are skipped by the cursor, so the full reason is never shown anywhere.
Expected: the label kept whole (the menu widens, or the reason is cut first), full reason reachable (help line on the row).

### QA-TX9-T7: review dialog bottom border drawn over the status line   [fixed: the recipe preview leaves the status line, the `Transmuting…` toast is cleared when it opens, lines are cut between escapes with `…`, timeouts and cancels read `Step N · <title>: …` (tests a_timed_out_bake_names_the_step, shown_cut_…)]  severity: trivial
Item: TX-T9   Build: 2e66bb67   Env: tmux, 120x40 (8 MiB binary result) and 80x24 (187 B selection)
Actual: the dialog's `┗━━┛` lands on the last row, over the status bar, leaving the stale `…ransmuting 8.0 MiB with upper…` toast visible beside it. Also a cut escape at the 200-cell line cut reads `\xd` (half of `\xd8`) with no cut mark; failed-bake banners differ (`! Step 30: timed out` has no op name, `! Step 3 · Hex encode: output exceeds 64 MiB` does).

### QA-TX10-T1: an operation panic disables the plugin but Extensions keeps showing ENABLED; the panic reason is never shown   [fixed: TX-T10 last round; op faults wake the engine (FAULTED row with the reason), steps read `plugin <id> panicked: …`]  severity: major
Item: TX-T10   Build: 3ecfd93b   Env: tmux 120x40, lens shell, Linux, `HEXE_DEMO_PLUGINS=faulty`
Steps: 1. Load plugins. 2. Recipe view, input `abc`, add `Misbehave (test aid)` (default mode Panic). 3. Open Extensions, select `Demo faults (HEXE_DEMO_PLUGINS)`.
Expected (EXTENSIONS.md "Containment"): the step fails with `plugin hexe.demo.faulty: panicked: …`; the plugin reads FAULTED (surface `operation`) with its reason in Extensions.
Actual: the log has `contained panic … plugin hook panicked; plugin disabled plugin="hexe.demo.faulty" surface=Operation`, the op leaves the picker (`0 of 98`), and the step at once reads `✗ plugin hexe.demo.faulty not loaded or off · load it in Extensions`: the panic text is never on screen. Extensions still shows `● ENABLED`, `state ENABLED`, `ops ◇ plugin.hexe.demo.faulty.misbehave`, after re-entering the tab, re-selecting and waiting 10 s. `e` and `r` clear it silently and the recipe bakes again and re-panics (3 panics in the log, never a FAULTED row). Cause (read, not changed): the op fault path (`registry_ops.rs` `FaultSink::record` → `ops.touch()`) never reaches `host.poll_faults()` + `EngineNotice::PluginsChanged`, which only the hook dispatcher, the graph notifier and `rows()` call.

### QA-TX10-T2: the workbench reports an over-time or over-operations plugin step as "needs N work units, the workbench allows 268 M"   [fixed: TX-T10 last round; only work-unit costs use the workbench wording]  severity: minor
Item: TX-T10   Build: 3ecfd93b   Env: tmux 120x40/250x40 and 80x24 classic
Steps: 1. Recipe view, step `Misbehave (test aid)` mode `Spin past the time budget` (or a Rhai op `loop { }`), any input.
Expected: what payload runs already say, e.g. `plugin time (ms): 5003 is over the budget of 5000` / `plugin operations: 500001 is over the budget of 500000`.
Actual: native spin: `✗ Step 1 · Misbehave (test aid): needs 5005 work units, the workbench allows 268 M`; Rhai infinite loop: `needs 500 k work units, the workbench allows 268 M`. It contradicts itself (5005 < 268 M) and does not say time or plugin. The same recipe in Ritual (opt-in on) reads correctly: `plugin time (ms): 253 is over the budget of 250` and `plugin operations: 500001 is over the budget of 500000`. Containment itself is fine (the bake ends, `cancel` works, the UI keeps up).

### QA-TX10-T3: the payload refusal cuts off the config key name it is meant to show   [fixed: TX-T10 last round; the key leads every refusal text (toasts at 48 cells still cut the tail)]  severity: minor
Item: TX-T10 (UX fix "refusals name the config key")   Build: 3ecfd93b   Env: tmux 80x24, 120x40, 160x45, 250x40
Steps: 1. Save a recipe with a plugin op (key unset/false). 2. Ritual: `Saved recipe` rule with it (or arm it in insertion mode `Checks with recipe ▸`), F4 / fire a check.
Expected: `[transmutations] plugin_ops_outside_workbench` readable somewhere.
Actual: Ritual Results: `… is off outside the recipe view · set [transmutations] plugin_ops_out…` (even at 250 cols: a fixed cut), 80x24 `[transmutations] plugin_…`; status toast `✗ Not started · payload set 1: rule 1 (recipe…`; Ritual's recipe picker status `… config.toml [transmutations] plugin_ops_outside_workbe` at 160; insertion legend `! Not scanne` at 120 and `… [transmutations] plu` at 250. The recipe view's step detail is cut too (`⊘ plugin ops off in payloads · …` at 120x40, the Recipe column is 43 wide). Refusal and request count are right (0 requests).

### QA-TX10-T4: a Rhai argument's `secret: true` is silently ignored: shown in clear and written into share strings   [fixed: TX-T10 last round; `secret`/`required`/`names`/`keywords` honoured, unknown keys refused]  severity: major (raised)
Item: TX-T10   Build: 3ecfd93b   Env: tmux 120x40
Steps: 1. Rhai op arg `#{ key: "tok", label: "Token", help: "A secret", kind: "text", max: 100, "default": "hunter2", secret: true }`. 2. Add the step, set Token to `s3cr3tTOKEN`. 3. Copy recipe share string.
Expected: masked in the row and withheld from share/export (EXTENSIONS.md "Registration": "An argument with `secret: true` is shown masked … and withheld from share strings"), or the declaration refused.
Actual: the row shows `Token   s3cr3tTOKEN`; the share string decodes to `tok = "s3cr3tTOKEN"`. `rhai_ops.rs` `arg_spec` hard-codes `secret: false` (and `required: false`). The Rhai argument-map paragraph does not list `secret`, but nothing refuses or warns about it, so a plugin author following the general paragraph leaks the value.

### QA-TX10-T5: a recipe whose plugin steps are not loaded is badged `payload-safe`   [fixed: TX-T10 last round; not-loaded or faulted steps count as not for payloads]  severity: trivial
Item: TX-T10   Build: 3ecfd93b   Env: tmux 120x40, fresh session, no plugins loaded
Steps: import a recipe of two plugin steps without loading plugins.
Expected: `not for payloads · 2` (as once loaded), or no badge.
Actual: the bar reads `payload-safe` while both steps show `✗ plugin … not loaded or off`; after `Load plugins` it flips to `not for payloads · 2`.

## TX-T17 Magic, real-app test (qa-tester on 5c30d948, 2026-12-02)

Fixed in the TX-T17 final round, each with a regression test: T1 a right
press on a step selects it first (`RecipeView::point_at` also reads the
step-row buttons); T2 the app routes the wheel to a tool's open modal
overlay; T3 a candidate with a brute-force step is kept only when clearly
readable (a language, a file type or the crib), so junk XOR keys never evict
a real decode (§16 updated: Intensive runs at the root too); T4 the
placeholder reads `‹…›` in italic and tags start with `·` two cells after the
steps; T5 one size wording (`ops::magic::size_text`) and `next:` lists
display names; T6 an empty Input toasts `Nothing to examine · the Input is
empty` and the report says `Nothing to examine`; T7 `N results over 4 MiB not
kept` in the report and the overlay; T8 Magic's refusal is `Magic runs in
the recipe view only` and a payload picker's toast drops the `not for
payloads ·` prefix.

### QA-TX17-T1: right-click on a step that is not selected opens that step's menu, but its items act on the selected step   [fixed, TX-T17 final round]  severity: major
Item: TX-T17 (inherited from TX-T8)   Build: 5c30d948   Env: tmux 120x40, lens shell, Linux
Steps: 1. Recipe `Hex decode`, `XOR` with step 2 selected. 2. Right-click step 1: the menu shows `Move up  already first` (step 1's menu). 3. Pick `Suggest steps after…`; again, pick `Delete`.
Expected: the right-clicked step is selected first (as `point_at`'s doc says) and the items act on it: title `after step 1`; step 1 deleted.
Actual: the overlay title reads `Suggest recipe · after step 2`, and `Delete` deletes step 2 (`Deleted XOR`). `RecipeView::point_at` selects only on `HitTarget::Row { pane: RECIPE }`, but step rows are hit as `HitTarget::Button(Click::Step)` (the arm `context_menu` handles), so nothing is selected. Undo recovers.

### QA-TX17-T2: the mouse wheel does not move the Suggest highlight; it scrolls the pane behind the overlay   [fixed, TX-T17 final round]  severity: minor
Item: TX-T17   Build: 5c30d948   Env: tmux 80x24 classic and 120x40 lens
Steps: open Suggest with two or more rows; wheel down over the rows.
Expected: the highlight moves (UX §16 "↑↓ / PgUp PgDn / wheel choose").
Actual: the highlight stays; ↓ moves it. `Transmuter::scroll_pane` passes the wheel to `RecipeView::scroll` (recipe/catalog/input/output panes) and never to `suggest_action`'s `ScrollUp`/`ScrollDown` arms, so the hidden pane under the modal scrolls instead.

### QA-TX17-T3: with Intensive on, junk 1-byte XOR rows push the right answer off the list   [fixed, TX-T17 final round]  severity: minor
Item: TX-T17   Build: 5c30d948   Env: tmux 120x40 lens
Steps: Input 900 KiB of space-separated decimals (`51 74 81 47 …`). Suggest: `Decimal decode 17.3` is the only row. Turn Intensive on.
Expected: Decimal decode stays in the list (ideally near the top); a key that only maps printable text to printable text with no language gain ranks below a real decode.
Actual: `XOR (Key 01)` … `XOR (Key 08)` all `UTF-8 30.7` lead, then `XOR (Key 05) → URL decode → …`, `Decimal decode → XOR (Key 69)`…; plain `Decimal decode` is not among the 20 rows. Same on hex-of-hex text (XOR 01–08 at 35.1 above `Hex decode` 33.8) and on plain ROT13 text (eight XOR rows, all junk). XOR of printable text with keys 1–8 keeps it printable and its entropy unchanged, so it scores like the input. Also: §16 says brute force runs "per node reached by a check", but the root node gets XOR children too.

### QA-TX17-T4: under NO_COLOR the crib placeholder reads like a typed crib, and row tags run into step names   [fixed, TX-T17 final round]  severity: minor
Item: TX-T17   Build: 5c30d948   Env: tmux 80x24 classic, NO_COLOR=1; also 60x16
Steps: 1. NO_COLOR=1; open Suggest, Tab off the crib. 2. Use a crib with a three-step candidate, or narrow to 60 columns.
Expected: the placeholder is set apart from a value (e.g. brackets or `…`), and tags are kept apart from the steps.
Actual: 1. `Crib  text the result holds · any case, not a regex` with no attribute (capture -e: plain), the same as a real crib `Crib  quick`. 2. `Base64 decode → Gzip decompress → Hex decode crib ✓ · English …` (120x40) and `LZMA decompress (.xz) crib ✓…` (60x16): one space between the last step and the tags, which reads as a step named `Hex decode crib`.

### QA-TX17-T5: the "first 1 MiB examined" note and the `next:` list use different words in the overlay and the `magic` report   [fixed, TX-T17 final round]  severity: trivial
Item: TX-T17   Build: 5c30d948   Env: tmux 120x40 lens
Steps: Input 1.3 MiB of base64 (random bytes). Open Suggest; also add a `magic` step.
Expected: one wording (UX §16: `first 1 MiB examined`).
Actual: overlay `first 1.0 MiB examined`; report `Only the first 1048576 of 1398104 bytes were examined.`. Both list `next: base64-decode, base85-decode, hex-decode` as operation ids while rows and steps use display names (`Base64 decode`). The report also puts `(the input as it is) score 34.8` last, below candidate 3 at 27.4, without saying why.

### QA-TX17-T6: on an empty Input Suggest says "Try intensive mode, or a crib"   [fixed, TX-T17 final round]  severity: trivial
Item: TX-T17   Build: 5c30d948   Env: tmux 120x40 classic
Steps: New recipe, Clear input, palette › Suggest recipe (Magic)….
Expected: `Nothing to examine · the Input is empty` (or the action disabled with that reason).
Actual: `Nothing of interest found` / `Try intensive mode, or a crib you expect in the result`.

### QA-TX17-T7: the gzip bomb's decompress child disappears without a reason   [fixed, TX-T17 final round]  severity: trivial
Item: TX-T17   Build: 5c30d948   Env: tmux 120x40 lens
Steps: Input = base64 (265 KiB) or hex (398 KiB) of gzip(200 MiB of zeros). Suggest.
Expected: the candidate list or the help row says the decompress went over the 4 MiB inner cap (as `N calls skipped · over the budget` does for skipped calls).
Actual: only `Base64 decode  file GZIP`, properties `next: gzip-decode`; no row and no note for Gzip decompress. Memory stays sane (143 MB), so the cap works; the user just isn't told why.

### QA-TX17-T8: the payload refusal is never readable in full   [fixed, TX-T17 final round]  severity: trivial
Item: TX-T17   Build: 5c30d948   Env: tmux 120x40 and 200x40 lens
Steps: save a recipe with a `magic` step; Ritual › Payloads › Processing › `‹ Saved recipe ›` › Enter on it.
Expected: the whole reason, `step 1: Magic only suggests, in the recipe view`.
Actual: picker row `not for payloads · step 1: Magic only suggests, in the reci…`; the toast `not for payloads · step 1: Magic only suggests,…` at 120 and at 200 columns (the toast width is fixed). The step is named, which is the important part.

### QA-2596: scanner matchers read the content-encoded body; a gzip response hides every reflection and error text   [fixed 4ab57077, re-verified SC1 Phase 4]  severity: major
Item: SC1   Build: c8e2e2d3   Env: `cargo test -p hexe-core --test scanner_gt adv_var_gzip`
Steps: fixture answers with `Content-Encoding: gzip` (real compression) and echoes the marker / prints a stack trace.
Expected: `reflected-input` firm, `reflection-context` fires, `error-dialect-stacktrace` fires (templates from the proxy carry the browser's `Accept-Encoding`).
Actual: reflection-context and stacktrace not matched; reflected-input only a 0.30 diff lead. `reflect`/`signature` search `HttpMessage::body()` (wire bytes). Detail: `docs/design/scanner-checks-sc1-qa.md` F1.

### QA-2597: a marker split across a chunk boundary is not found   [fixed 4ab57077, re-verified SC1 Phase 4]  severity: minor
Item: SC1   Build: c8e2e2d3   Env: `adv_var_chunked_split` (reflected-input, reflection-context)
Expected: the echo found and the span on the marker's raw bytes. Actual: reflection-context not matched, reflected-input a 0.32 diff-only lead. Same root as QA-2596 (search the de-chunked body).

### QA-2598: path-traversal reports high/certain on a page that always quotes passwd and echoes the input   [fixed c8933bff, re-verified SC1 Phase 4]  severity: major
Item: SC1   Build: c8e2e2d3   Env: `path_traversal_tests::adv_trap_quoted_file_echo`
Expected: quiet (plan §4: the file signature is `new_only`). Actual: high, 0.95 — no `new_only` in the TOML, the echo makes `diff` fire, `corroborate` raises it.

### QA-2599: open-redirect matches the marker host as a subdomain, as userinfo and as a relative path (all certain), misses it after userinfo   [fixed c5e50f2d, re-verified SC1 Phase 4]  severity: major
Item: SC1   Build: c8e2e2d3   Env: `open_redirect_tests::adv_*`
Actual: `Location: https://<marker>.shop.test/`, `https://<marker>@shop.test/`, `<marker>/home` → medium, 1.00; `https://shop.test@<marker>/` → not matched. The pattern `(https?:)?/{0,2}hexe-redirect-probe\.example` needs a parsed authority (host after an optional userinfo, ended by `[:/?#]` or end).

### QA-2600: boundary-input fires on one value-independent 500; json-type-confusion on two in a row   [fixed fbbf115a, re-verified SC1 Phase 4]  severity: minor
Item: SC1   Build: c8e2e2d3   Env: `adv_trap_two_500s_in_a_row` (boundary-input, json-type-confusion)
Expected: quiet. Actual: both fire. boundary-input has no repeat at all (its `random-500` trap passes by seed); the json-type-confusion repeat is back to back with the probe. Interleave a control or repeat after one.

### QA-2601: reflection leads the baseline guard and response type do not catch   [fixed ed48ccb9, re-verified SC1 Phase 4]  severity: minor
Item: SC1   Build: c8e2e2d3
1. `reflected_input_tests::adv_trap_marker_sometimes`: the marker on every other response whatever the input fires 0.85 — the "already shown" guard reads the baseline only, not the controls. 2. Demo shop: `reflection-context` reports low/0.85 at `PUT /api/v1/users/42 name`, reflected inside a JSON string of an `application/json` response.

### QA-2602: cache-key-candidate ignores s-maxage and fires on no-cache   [fixed 74f6a9bd, re-verified SC1 Phase 4]  severity: minor
Item: SC1   Build: c8e2e2d3   Env: `cache_key_candidate_tests::adv_*`
`Cache-Control: s-maxage=300` and `max-age=0, s-maxage=600` → not matched (shared-cache directives); `public, no-cache, max-age=60` → fires (judgement call: must revalidate on every use).

### QA-2603: session-not-enforced reports non-session cookies   [fixed 52c85823, re-verified SC1 Phase 4]  severity: major
Item: SC1   Build: c8e2e2d3   Env: `demo_shop::sc1_checks_against_the_demo_shop`
Actual: info/0.50 leads at the demo shop's `prefs` cookie on 7 of 20 requests. Offered at every `cookie.value`; needs a session-name filter or a precondition that the cookie matters.

### QA-2604: identifier-enumeration fires when the template is a successful login   [fixed 87e46f39, re-verified SC1 Phase 4]  severity: minor
Item: SC1   Build: c8e2e2d3   Env: demo shop `POST /login user=ada&pass=demo`
Actual: info/0.50 — the reference is the 302 success, the probe the failure page. Expected: not applicable unless the template response is itself a failed attempt.

### QA-2605: time-blind `tp` failed once in 11 full scanner_gt runs (unreproduced)   [fixed (test scale 0.04 -> 0.1), 10x + 1x under a parallel build green]  severity: minor
Item: SC1 review round   Build: a57db238   Env: dev box under parallel-agent load, `cargo test -p hexe-core --test scanner_gt`
Actual: `checks::timing::time_blind_tests::tp --- FAILED` once (quiet run, message not captured); 30 runs of `timing::` alone and 6 further full runs green. Suspected: the new noise tolerance is 0.1x the threshold = 20 ms at the 0.04 test scale, so load jitter on the baseline adds a noise term and caps the TP at tentative (it expects Firm). Expected: a scaled TP's grade does not depend on box load (raise the scale for grade-checked time fixtures, or floor the tolerance at a few tens of ms).

### QA-2606: runner.rs doc comment for TRUNCATED_REASON moved onto BUDGET_REASON   [open]  severity: trivial
Item: SC1 review round   Build: 85340d72
Actual: `/// Why a cut-off response is not judged (SC1, T9).` now sits above `BUDGET_REASON`'s own doc, and `TRUNCATED_REASON` has none (crates/hexe-core/src/scanner/runner.rs ~L61).

### QA-2607: `warm_fills_the_presence_the_run_a_tool_form_reads` flakes under load   [open, not fixed]  severity: minor
Item: SC2 part 1 review   Build: 271f625e   Env: dev box under parallel-agent load, `cargo test -p hexe-tui --bin hexe`
Actual: failed once in a full run (message not captured); passes alone and 12/12 in `engine::` runs here. Pre-existing: neither `engine/actions.rs` nor `engine/actions_tests.rs` differs from `main`. Suspected: `true --version` is probed under the 3 s `VERSION_PROBE_TIMEOUT`; under load it can time out, be cached as missing, and fail the `Present` assertion (the 20 s `WAIT` does not help, the probe runs once). Also: the fixed 200 ms "start-up warm-up finished" sleep. Expected: the result does not depend on box load (probe a tool without the version timeout, or accept a timed-out probe as "answered").

### QA-2608: `a_simulated_hit_reaches_the_ui_and_is_persisted` flaked once under load   [open, not fixed]  severity: minor
Item: SC2 part 1 review   Build: 271f625e   Env: `cargo test -p hexe-tui --bin hexe -- engine::` (1 of 12 runs)
Actual: panicked at `engine/oast_tests.rs:186` (message not captured; the first assert there is `list.len() == 1`). Suspected: the payload list is read before the simulated hit is stored. No OAST file differs from `main`, so this is pre-existing. Expected: the test waits for the hit to be persisted before listing payloads.

### QA-2609: three SC2 part-2 tests cannot pass as written (test-side)   [resolved by QA b10b5992: the three tests corrected, see scanner-checks-sc2-qa.md §2]  severity: minor
Item: SC2 part 2   Build: e81857af
1. `sc2_tests::a_click_on_stop_cancels_the_sweep`: `testkit::App::actions()` records key-derived actions only (`event_as(event, None)` for mouse), so no click is ever listed. `[ Stop ]` carries `HitTarget::Button(scanner.passive_sweep_cancel)`. Fix: record the action a click resolves to in the driver, or assert the sweep line is gone.
2. `sc2_tests::the_filter_hides_rows_and_the_title_counts_them`: asserts no screen line holds `Reflected input` under `source: passive`, but the Scan tasks pane names its task's check (`Reflected input`) on the same screen; §3 says the filter hides issue rows only. Fix: look inside the Issues pane.
3. `tutorial::model::tests::the_shipped_data_parses` pins tips 17 / practice 9 / moments 17; the spec's tip and practice task (which `sc2_tests::practice_has_a_passive_task…` requires) make them 18 / 10 / 18.

### QA-2610: SC2 tutorial items placed differently from the checklist   [open, for UX]  severity: trivial
Item: SC2 part 2   Build: e81857af
1. Step 4b: a new step after step 4 moves the step indices `mouse_tests::plan` pins; after the rerun Look it makes two Looks before the closing line (`the_words_follow_the_rules`). Its words are folded into the rerun Look instead.
2. First-visit tour: `TourWhen` cannot gain a Scanner trigger (exhaustive match in `headless_tests`), and a tour is one card (`playtest_tests`); the source/count words are added to the Jobs tour's card.
3. Passive rows are held back in the Scanner while a chapter runs (chapter 6's "One issue" and `last_fix_tests` read `Issues (1)`); they show when it ends.
4. The rail cannot fit `passive N · active M` (17 cells); it is a context-line badge at three columns.
5. The Settings rows `Passive checks`/`Trusted origins` say "on restart" (`applies_matches_the_docs` pins every `[scanner]` key as restart) though the engine applies them at once.
6. The Scanner has no `Lifecycle` hooks (`lifecycle_pins` pins it hookless): the engine sends `PassiveSwitched` and sweeps itself on off→on.

### QA-2611: passive checks read the raw chunked / gzip body   [resolved 48d19836]  severity: major
Item: SC2 Phase 4   Build: 6aa5b338   Env: `cargo test -p hexe-core --test scanner_gt -- adv_var_chunk_split adv_var_pem_chunk_split a_gzip_encoded_body_is_read_decoded`
Expected: body-reading passive checks (TOML signatures without `header`, the native body readers) see the decoded body, as SC1 F1/F2 made the active matchers do (R1 `http::decode`, bounded). Actual: `rules::capped_body` / `util::body` hand the wire bytes over: an SQL error or a PEM block split by a chunk boundary, or any gzip-encoded body (most real responses), is never seen. `passive_adv::a_corrupt_gzip_body_does_not_panic` already guards a corrupt body and a 64 MiB gzip bomb for the fix.
Re-test (QA, after 8e6b81de): `adv_var_chunk_split`, `adv_var_pem_chunk_split`, `a_gzip_encoded_body_is_read_decoded` pass; added `a_hit_in_a_chunked_body_names_the_raw_bytes` (evidence spans map back onto the stored bytes; killed the "no span mapping" mutant that survived).

### QA-2612: a re-sweep counts rows already booked as new occurrences (×N grows on every sweep)   [partly resolved 0e81b6e6, rest QA-2618]  severity: major
Item: SC2 Phase 4   Build: 6aa5b338   Env: `passive_adv::a_sweep_after_live_traffic_does_not_count_rows_twice`, `engine::passive_tests::switching_passive_off_and_on_does_not_grow_the_counts`
Expected: a sweep over rows the book already counted changes nothing (plan §5 "idempotent"). Actual: 50 live rows of one flaw → ×50; one sweep → ×99 (engine: passive off→on over 5 rows → ×9). `Core::observe` only skips a row equal to the stored issue's `hit.txns` (the best occurrence's row); every other row is recorded again as a `Repeat`, and its listener sends a `PassiveIssue` notice per row. The 10k-row test passed because it checks entry count and `issues` (new), not occurrences. Hits every off→on switch, every user check reload sweep and every manual sweep.
Re-test: the live/sweep tests pass (×50 stays ×50, engine off→on stays put). The reload case is still open: QA-2618.

### QA-2613: secret-in-response drops a real key when "sample" is in the 160 bytes before it   [partly resolved 2321cbb9, rest QA-2619]  severity: minor
Item: SC2 Phase 4   Build: 6aa5b338   Env: `secret_in_response_tests::adv_var_sample_rate_nearby`
Expected: fire. Actual: quiet. `labelled_example` looks for `example|sample|not valid|placeholder|dummy` anywhere in the preceding 160 bytes, so `{"tracesSampleRate":0.2,"storage":{"accessKeyId":"AKIA…"}}` (an ordinary analytics config) suppresses the key. Tie the label to the token (same JSON key/line, or the word next to it).
Re-test: `adv_var_sample_rate_nearby` passes; added `adv_var_resample_nearby`/`adv_var_sampler_nearby` (each side of the word boundary, both pass, kill the two boundary mutants). snake_case is still open: QA-2619.

### QA-2614: one response can book thousands of cookie-flags issues (no per-row cap)   [resolved 5ed1232d]  severity: minor
Item: SC2 Phase 4   Build: 6aa5b338   Env: `passive_adv::one_response_with_5000_session_cookies_cannot_flood_the_book`
Expected: a bounded number of keys per row (other natives cap at 16/64). Actual: 5,000 `Set-Cookie: session_<n>=…` lines → 5,000 keys; the book keeps 10,000 and evicts the oldest, so one hostile or broken host can push every other issue out. Same shape for any native that keys by an item taken from the response.
Re-test: the 5,000-cookie test passes; added `the_per_row_key_cap_is_per_check` (exactly 16 cookie-flags keys, another check still booked; killed the "one cap for all checks" mutant).

### QA-2615: the Issues list merges different passive book keys into one row   [resolved bfa2ed39]  severity: major
Item: SC2 Phase 4   Build: 6aa5b338   Env: `tools::scanner::sc2_tests::two_book_keys_of_one_check_and_host_are_two_rows`
Expected (`scanner-issues.md` §1): one row per `IssueBook` key. Actual: two session cookies missing flags on one host (two keys: `sessionid`, `auth_token`) show as one row "×2". `rows.rs::key_of` keys a passive row by (check, scheme://host:port) only; `ScanIssueView`/`EngineNotice::PassiveIssue` carry no path template or item, so per-cookie (`cookie-flags`), per-path (`error-text-in-traffic`, `cors-reflected-origin`, `cacheable-sensitive`), per-parameter (`reflection-inventory`) and per-secret keys all collapse; the second flaw is hidden as an "occurrence" of the first. Carry the key (or its path/item) on the notice.
Re-test: `two_book_keys_of_one_check_and_host_are_two_rows` passes; dropping the key from `RowKey::Passive` is killed by it.

### QA-2616: demo shop: cookie-flags reports the `prefs` preference cookie   [resolved c042d34f]  severity: minor
Item: SC2 Phase 4   Build: 6aa5b338   Env: `demo_shop::sc2_demo_shop_recorded_session` (`--nocapture`)
Actual: `cookie-flags` low/0.45 on `prefs=eyJ0aGVtZSI6ImxpZ2h0In0=` (base64 of `{"theme":"light"}`). Plan §17.3 keeps preference cookies quiet; base64 makes the value look high-entropy. Decode base64/JSON-looking values before the entropy test (or treat a value that decodes to short JSON as a preference). Everything else the run booked is a true lead (see `docs/design/scanner-checks-sc2-qa.md` §5).
Re-test: the demo-shop recorded session no longer books `prefs` (see the SC2 QA doc).

### QA-2617: small SC2 nits   [resolved 3a4b8d19]  severity: trivial
Item: SC2 Phase 4   Build: 6aa5b338
1. `jwt.rs` token regex caps the payload at 16,384 chars: a larger JWT is silently not a JWT (no note; `adv_var_huge_claims` uses ~16 KB, inside the cap). 2. Stale `#[allow(dead_code)] // SC2 part 2 …` on `EngineHandle::passive_sweep_cancel` and `scan_issue_book` (both now used). 3. `PassiveRunner::observe_insert` and `Core::reads` both skip Scanner/Ritual rows; only the second matters for a sweep (now pinned by `scanner_and_ritual_probe_rows_are_not_judged`).

Re-test: 1–3 done (the JWT payload is unbounded but the body is capped at 1 MiB and `regex` is linear).

### QA-2618: a re-sweep after reopening a project counts rows again (×N)   [resolved 2444ceb0]  severity: major
Item: SC2 fix round   Build: 8e6b81de   Env: `cargo test -p hexe-core --test scanner_gt -- a_sweep_after_reloading_the_book_does_not_count_rows_twice`
Expected: a book written and reloaded (project reopened) and then re-swept (passive off→on, a check edit, a manual sweep) keeps its counts. Actual: 50 rows → ×50 → write + reload → one sweep → ×99. `StoredEntry` → `BookEntry` rebuilds `rows` only from `issue.hit.txns` (the kept evidence's row), and the row set is "not stored" (`dedup.rs`), so every other counted row is counted again. Store the row ranges (≤64, already bounded) in the JSONL entry, or rebuild them on load from the history rows the check reads.

### QA-2619: secret-in-response still drops a real key near `traces_sample_rate` (snake_case)   [resolved aedb22fa, rest QA-2620]  severity: minor
Item: SC2 fix round   Build: 8e6b81de   Env: `secret_in_response_tests::adv_var_sample_rate_snake_case`
Expected: fire (the server-side spelling of the QA-2613 case). Actual: quiet; `has_word` treats `_` as a boundary, so `traces_sample_rate` reads as the label `sample` (control: `traces_rate` fires). Making `_` a word character would break the intended `sample_key` label, so tie the label to the token's own JSON key / `name=` (as QA-2613 suggested) rather than to any word in the 160 bytes before it.

### QA-2620: secret-in-response: a label word in a neighbouring HTML tag still silences a key   [resolved 558bacf0]  severity: minor
Item: SC2 review re-check   Build: 467fa6ab   Env: `secret_in_response_tests::adv_var_sample_meta_tag`
Expected: fire. Actual: quiet for `<meta name="sample-rate" content="0.2"><meta name="aws-key" content="AKIA…">` (control: `trace-rate` fires). The QA-2619 field rule ends a field only at `,` `;` `{` `[` or a line break, so in minified HTML (no separator between tags) `sample` in another tag's attribute reads as the key's label. Treat `<` `>` (and `"`-delimited attribute boundaries) as field ends too. `?sample=1&amp;key=…` (`adv_var_sample_query_param`) already fires.

### QA-2621: stored passive issues are not listed after a restart   [resolved 28dec1a5]  severity: major
Item: SC2 review re-check   Build: 467fa6ab   Env: `engine::passive_review_tests::passive_issues_in_the_stored_book_are_listed_after_a_restart`
Expected (`scanner-issues.md` §1: "Issue rows are now **kept** (`IssueBook` persists with the scan tasks)"): a passive issue booked before a restart is in the Issues list after it. Actual: the book reloads (and V2 keeps its counts), but the engine tells the UI about passive issues only through live `EngineNotice::PassiveIssue`; nothing sends the stored passive entries at start, so a reopened project's Issues list has no passive rows until each flaw is seen again. Send the stored passive entries once the book has loaded (or let the Scanner read the book). A burst of new keys through a 64-slot channel was not lost in the same pass (`a_burst_of_new_passive_keys_is_not_lost_to_a_full_channel`, guard).

### QA-2622: `a_full_write_queue_drops_nothing_and_keeps_the_order` fails under load ("the queue overflowed")   [fixed]  severity: minor (test bug)
Item: SC2 review re-check   Build: 467fa6ab   Env: `taskset -c 0,1 <test binary> engine::world --test-threads=16` (4 of 4 failed; alone it passes)
Cause: the test's precondition, not the product. The overlay writer joins up to `WRITE_BATCH` (2,000) queued ops into one group before it blocks on the locked database; polled late on a loaded box, its first group swallowed ~1,000 of the test's 1,224 one-change batches, so the 1,024-batch queue never filled and `overlay_overflows() > 0` failed. With that assertion turned into a probe the same contended runs stored every value in order (overflows = 0), so nothing was dropped: no product bug. Fix (test only, plus a `#[cfg(test)]` `overlay_holding()` seam): the test parks the writer on the first change (waits until it holds it against the lock) before submitting the rest, so the queue overflows every time; contended 5 of 5 green.

### QA-2623: a passive issue booked before the book finishes loading is counted twice in the list   [open]  severity: minor
Item: SC2 QA-2621 re-check   Build: 854da917   Env: `engine::passive_review_tests::a_live_issue_booked_before_the_load_is_not_counted_twice_on_screen`
Expected: the list shows the book's count. Actual: stored ×3, one live occurrence booked before the load finished → the book (V3 merge) says ×4, the list says ×5. The live occurrence reached the UI as its own coalesced notice (count 1), then `TaskSlot::load` delivers each stored passive entry with its *merged* count (`28dec1a5`), which already includes it; the Scanner adds both. Reachable whenever proxied traffic is judged in the moment between engine start and the end of the book read. The book and file are right; only the on-screen count is high until the next restart. Send the stored entries' counts as they were on disk (before the merge), or have the stored notice set rather than add the count.

Re-check of QA-2620/2621 (854da917): `adv_var_sample_meta_tag` and the new `adv_var_sample_table_cell` fire; the restart test passes and `a_stored_passive_issue_comes_back_with_its_count` shows ×3. The coalescer's `deliver` waits only in its spawned flush task (`add` never awaits; the pending lock is released before the await): with a 4-slot channel nobody reads, 200 rows were inserted and judged and the engine shut down within bounds (`a_stalled_ui_blocks_neither_inserts_nor_passive_checks_nor_shutdown`). Residual, not filed: while the UI does not read, each 100 ms window spawns one more parked flush task holding its keys (bounded per window by distinct keys, unbounded over time).

### QA-2624: scope question at 20x8 clips the buttons; Cancel is not clickable   [open]  severity: minor
(Filed as QA-2607 on feat/scope-confirms; renumbered at merge 51, where the scanner's QA-2607 already held that number.)
Item: SCOPE-MAN   Build: d00353af   Env: pty harness, 20x8 (resized from 120x40 with the question open), Linux
Steps: 1. Recast to an out-of-scope target, cast (Ctrl+Space). 2. Resize to 20x8.
Expected: all three choices reachable, or the keys named.
Actual: the box is clipped to `[ Send once ]  [`; Turn enforcement off and Cancel are off-box, so unreachable by mouse. Esc/Enter (Cancel) and Y still work, so nothing is sent unasked. Unaffected at 80x24 and 300x80. [SCOPE-MAN]

### QA-2625: `hostile_scripts_are_bounded_reported_and_do_not_stop_the_others` fails under load   [open]  severity: minor
Item: merge 52 gate (coordinator)   Build: 5566de62   Env: `cargo test --workspace` with four other cargo runs on the box
Actual: `crates/hexe-core/tests/hook_scripts.rs:409` — the `many` hook kept 64 flags, expected 96 (3 x 32): one of the three exchanges lost its findings. Failed once; passed in the merge-51 gate 30 minutes earlier and 10 of 10 alone on the same commit. The merge changed neither the test nor `crates/hexe-core/src`. Suspected: a wall-clock bound in the script sandbox trips for one call when the box is loaded. Expected: the result does not depend on box load.
