# Proposal L4 — opt-in, anonymised performance statistics
Status: approved 2026-12-13 (user: all as recommended; decision 1 yes and decision 4 changed by the user's own words the same day, see §Decisions). No code. Playtest item L4 and question Q1
(`docs/playtest-2026-12.md`). Built on the counters of L5 (`playtest-L5-dev-mode.md`).

**This reverses a written decision.** `docs/BUILD_PROMPT.md` §15 says "No telemetry", and
`docs/ux/onboarding.md` says "hexe makes no connection of its own." With the design
recommended here the second sentence stays true. The first is replaced by this guarantee:

> HEXE records statistics only after you say yes. They are numbers from a fixed, published
> list. They are a file on your machine that you can read. They leave your machine only
> when you send them yourself.

## 1. The ask
Opt-in, anonymised performance statistics, so the author learns how HEXE performs on real
machines and terminals.

## 2. Today
- Nothing is collected and nothing is measured (L5 §2). No code makes a connection the user
  did not ask for: no update check, no crash upload. Crash reports are local files
  (`<state dir>/crash`).
- First start asks, in order: the authorized-use statement, "Your terminal", the tutorial
  question. Answers live in `[startup]` and `[tutorial]`.
- Terminal detection yields a closed list of 13 ids and 3 multiplexers
  (`crates/hexe-tui/src/terminal/profile.rs`).

## 3. Constraints
- The users are security testers on client engagements. Their machines sit in client
  networks, under contract terms about what may leave them. An unexpected outbound
  connection from a testing tool is an incident for them, whatever it carries.
- A statistic that can name a client is a breach. Host names, paths and project names are
  the obvious ones; error strings and file paths carry them too.
- Rule 5 (never block the UI thread); "Never commit captured traffic, project files".

## 4. Design
### 4.1 Recommendation on sending
**No network sending. Export a file and send it by hand.** `hexe stats export` writes the
readable file; the user attaches it to an e-mail or an issue. Reasons: the guarantee above
stays one sentence; "hexe makes no connection of its own" stays true; the author's server
never sees an IP address; there is no endpoint to run, secure or have seized; a tester can
show the file to a client. The price is fewer reports. For a tool with a small, technical
audience that is the right trade. A network variant is described in 4.7 for the decision.

### 4.2 Opting in
- **First start:** one more card after the tutorial question, default `[ No ]`, `Esc` = no.

```
┏ Performance statistics ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┓
┃ HEXE can keep performance numbers in a file on this machine: how long        ┃
┃ frames, searches and inserts take, your terminal type and HEXE version.      ┃
┃                                                                              ┃
┃ Never: hosts, URLs, paths, project names, requests, payloads, error text.    ┃
┃ Nothing is sent. You can read the file (hexe stats show) and send it to the  ┃
┃ author yourself if you want to help.                                         ┃
┃                                                                              ┃
┃              [ No ]      [ Show the full list ]      [ Yes, keep them ]      ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- The answer is `[stats] enabled = false | true` plus `[startup] stats_asked = true`.
  **After a no it is never asked again**, not on upgrade and not when the list grows.
- **After a yes, a longer list needs a new yes.** `[stats] accepted_schema = 1` records
  what was agreed to. A HEXE with schema 2 keeps recording schema-1 fields only and shows
  one line in Settings until the user accepts.
- Settings › General: `Performance statistics` (Bool) and buttons `Show`, `Export…`,
  `Delete`. Actions: `stats.toggle`, `stats.show`, `stats.export`, `stats.delete`.
- In dev mode (L5) the counters run regardless; that file is the developer's own.

### 4.3 What is collected: the closed list (`hexe.stats/v1`)
| Group | Field | Type |
|---|---|---|
| build | `hexe_version` (release number), `os` (linux, macos, windows, other), `arch` (x86_64, aarch64, other) | enum |
| terminal | `terminal` (the 13 ids), `multiplexer` (4), `colour` (truecolor, 256, 16, none), `kitty_keys` (bool), `graphics` (kitty, iterm2, sixel, none), `size` (60, 80, 120, 200 class) | enum, bool |
| period | `week` (ISO year-week), `sessions` (count), `hours` (bucket: <1, 1–8, 8–40, >40) | enum, count |
| timing | `frame.total`, `frame.tree`, `frame.draw`, `frame.flush`, `input.to_draw`, `history.insert`, `history.query`, `history.search`, `history.wait`, `action.apply`, `startup.ms` | histogram: counts in fixed power-of-two millisecond buckets |
| load | `redraw.cause` (5 counts), `loop.events`, `loop.notices`, `notice.dropped`, `notice.resync`, `slow_frames` | counts, histograms |
| size | `history_rows`, `db_bytes`, `findings` | power-of-ten bucket (`10^3`–`10^4`) |

That is the whole list. Every value is a count, a bucket or a word from a fixed list.

### 4.4 What is never collected
Hosts, IP addresses, URLs, paths, parameters, headers, bodies, payloads, scope rules.
Project names, ids and file paths. Finding titles and text. Error and panic messages. User
name, machine name, locale, time zone, exact dates and times. Environment variables.
Plugin names, recipe names, key bindings, config values. Which tools or features were
used (decision 6). No field is free text. No identifier of the install (decision 3).

### 4.5 The file
- `<state dir>/stats.json`, 0600: one record per ISO week, at most 12 weeks, the oldest
  dropped. Written off the UI thread at most once a minute and at quit, atomically.
- Machine-wide: no record says which project the numbers came from. The example project
  and `--temp` projects count like any other.
- `hexe stats show` prints it as a table with the field descriptions. `hexe stats export
  <file>` copies it. `hexe stats delete` removes it. `hexe stats off` turns recording off.
  All four work without starting the UI.
- Turning statistics off stops recording and offers to delete the file.

### 4.6 Keeping the code honest
- **One module**, `crates/hexe-tui/src/stats/`, is the only code that builds or writes a
  record. It takes the L5 counter snapshot and the terminal profile. It has no access to
  the engine, a project or the history store.
- **Types refuse strings.** A record is built only from `u64`, `bool` and enums that derive
  a `ClosedWord` marker. `String` and `&str` do not implement the record's value trait, so
  a text field does not compile.
- **A schema test** serialises a record filled with every enum value and fails when any
  JSON string is not in the published word list, when a key is not in `docs/STATS.md`, or
  when the field list changed without the schema number changing.
- `docs/STATS.md` is the published list (shipped, linked from the first-start card).
- A second test runs a session against the demo shop and greps the file for the demo's
  host name, paths and payload markers.
- The author's side: received files are kept 12 months, then only sums. This is a promise
  in `docs/STATS.md`, not something the code can enforce.

### 4.7 If sending over the network is wanted anyway
Not recommended. If chosen, only as a separate explicit act:

- `hexe stats send` (and a Settings button). It prints the exact bytes, asks `Send these N
  bytes to <host>? [ No ]`, then makes one HTTPS POST of the same file to a host run by the
  author. No third-party SDK or service. No cookies. A fixed `User-Agent` with no version
  detail beyond the file's own.
- It goes through the system's network as the user's other tools do, never through HEXE's
  proxy listener or a project's upstream proxy, and it is refused while a project with a
  scope is open unless the user confirms a second time.
- The server stores the body only: no IP address, no request log kept beyond 24 hours.
- **Never periodic.** A periodic upload is the variant that surprises a client's network
  team, and it cannot be made to fit the guarantee.

### 4.8 Tree schema (brief)
First-start card: `AlertDialog stats.ask` with three `Button`s (`stats.decline`,
`stats.show_list`, `stats.accept`). Settings row: `Field(Bool) stats.enabled` plus
`Button`s. `stats.show` opens a `Table` (field, description, value). All text is HEXE's
own. None of these actions is on the tree's agent surface: an agent cannot opt the user in.

## 5. Security and failure modes
- Re-identification from the terminal and OS combination: with no install id and weekly
  buckets, a file says "one kitty user on Linux", which is not a person. Rare combinations
  fall under `other` by construction (the lists are closed).
- `hexe_version` could single out a private build: only release numbers are written; any
  other build writes `dev`.
- A full or unwritable state dir: recording stops for the session, one log line, no dialog.
- A corrupt file is renamed aside and started fresh; it is never parsed leniently.
- Plugins and the Apprentice cannot read or write the file or the setting.
- Coven (shared projects) never carries statistics.

## 6. Out of scope
Crash reporting. Feature-usage analytics. An update check. A dashboard for the author.
Any statistic about targets, traffic content or findings content.

## 7. Plan
| Step | Content | Size |
|---|---|---|
| S0 | L5 D1–D3 (the counters) | see L5 |
| S1 | `stats` module, record types, file, schema test, `docs/STATS.md` | M |
| S2 | `hexe stats show/export/delete/off`, Settings row, first-start card | M |
| S3 | the demo-shop leak test; doc changes (`BUILD_PROMPT` §15, onboarding, README) | S |
| S4 | `hexe stats send` and the endpoint (only after decision 2) | M + a server to run |

## 8. Decisions for you
1. Lift "No telemetry" and replace it with the guarantee at the top? yes / no.
   → decided 2026-12-13 (user): yes. "No telemetry" is replaced by: statistics exist, are off by default, are opt-in only, and HEXE never sends them.
2. Sending: (a) by hand only, HEXE never connects (**recommended**); (b) also an explicit
   `hexe stats send`; (c) also a periodic upload (not recommended).
   → decided: (a) by hand only, HEXE never connects (step S4 is not built).
3. Identifier: (a) none (**recommended**; the author cannot tell two files from one
   machine apart); (b) a random install id that `hexe stats delete` resets.
   → decided: (a) none.
4. Ask at first start: (a) one card, default No, never again after a no (**recommended**,
   as asked); (b) Settings only, never asked.
   → decided 2026-12-13 (user, replaces the recommendation): NO yes/no card. The first start shows a notice only: HEXE respects the user's privacy, statistics are off, and the switch is in Settings. The only place to turn them on is Settings, so that nobody turns them on by accident.
5. Local retention 12 weeks? **Recommended: yes.** → decided: yes, 12 weeks.
6. Keep the list to performance only (no feature-use counts)? **Recommended: yes.**
   → decided: yes, performance only.
