# G2 · A better "Edit command" dialog (proposal)

Status: approved 2026-12-13 (user: all as recommended). No code. Items folded in: G1 (lettered
buttons), H2 (nmap options), F3 (run from here), B5 (subfinder `-all`).

## 1. The problem

1. `Edit command…` shows one text field per argv element (`-t`, `40`, `-rate`,
   `100` are four rows). You must know the tool's flags and their order.
2. Nothing says what a flag means, what values are allowed, or why a value was
   refused until you press Enter.
3. The command is not visible as a whole, and the useful choices (wordlist,
   ports, timing) are not choices at all but text.

Today: `tools/target/args.rs` (editor), `core/actions/edit_rules.rs` (denylist),
`core/actions/edits.rs` (per-project save, keyed by the definition's
fingerprint). Jobs "Run a tool" (`tools/jobs/form.rs`) is a separate form.

## 2. Design in one paragraph

Keep the engine as it is: an edit is still a list of argv templates that
passes `ActionDef::with_args` and the edit rules. Add a **typed layer on top**.
An action definition may declare `[[actions.options]]`. The dialog builds its
fields from them: grouped, several per line, with a live command line. Anything
the schema does not cover goes in one `Raw arguments` field. The dialog turns
typed values into argv; the same rules then check the result. If a definition
declares no options, the dialog is today's one-field-per-argument list.

## 3. Mockup, ffuf, 80×24

```
 Edit command · ffuf: common paths · 10.0.0.5:443 ──────────────────────────
 Target     https://10.0.0.5/FUZZ                                   (fixed)
 ── Wordlist ────────────────────────────────────────────────────────────────
 List      [common (4.7k lines)            ▾]   Extensions [php,html,bak   ]
 ── Speed ───────────────────────────────────────────────────────────────────
 Threads   [40   ]   Rate/s [100  ]   Timeout [10 s ]   Delay [      ]
 ── Filter ──────────────────────────────────────────────────────────────────
 [x] Auto-calibrate (-ac)   Match codes [200,204,301,302,307,401,403]
 Hide codes [404        ]   Hide sizes [12,abc ]   Hide words [     ]
 ── Crawl ───────────────────────────────────────────────────────────────────
 [ ] Recursion    Depth [2 ]   [ ] Follow redirects
 ── Raw arguments (anything else) ───────────────────────────────────────────
 [-H "X-Test: 1"                                                          ]
 ✗ Hide sizes: "abc" is not a number
 ── Command ─────────────────────────────────────────────────────────────────
 ffuf -u https://10.0.0.5/FUZZ -w common -e .php,.html,.bak -ac -t 40 -rate
 100 -fc 404 -H "X-Test: 1" -of json -o {output_file} -noninteractive
 [ R̲eset ]  [ S̲ave for project ]  [ O̲nce ]  [ C̲ancel ]        1 problem
```

Rows pack by width: a group lays its fields out left to right and wraps when
the next field does not fit. At 80 columns that gives two to four fields per
line, as above. Label and value are one unit (`Threads [40 ]`).

## 4. Mockup, nmap, ≥120 columns

```
 Edit command · nmap: scan with profile · 10.0.0.0/28 ──────────────────────────────────────────────────────────
 ── Ports ─────────────────────────  ── Speed ──────────────────────  ── Detection ─────────────────────────────
 ( ) Top 100  (•) Top 1000            Timing [T3 normal      ▾]        [x] Service versions (-sV)  Intensity [7]
 ( ) All TCP  ( ) UDP top 100         Min rate [      ]  Retries [ ]   [ ] OS detection (-O)
 ( ) Custom [22,80,443,8000-8100  ]   Host timeout [30 m ]             Scripts [Safe set (profile)     ▾]
 ── Host discovery / output ──────────────────────────────────────────────────────────────────────────────────────
 [ ] Treat hosts as up (-Pn)    [ ] Reason (--reason)    [ ] Open ports only (--open)
 ── Raw arguments ────────────────────────────────────────────────────────────────────────────────────────────────
 [                                                                                                              ]
 ── Command ──────────────────────────────────────────────────────────────────────────────────────────────────────
 nmap -T3 --top-ports 1000 -sV --version-intensity 7 --script <safe set> -oX - 10.0.0.0/28
 [ R̲eset ]  [ S̲ave for project ]  [ O̲nce ]  [ C̲ancel ]
```

At 80×24 the nmap groups stack one under another and the dialog scrolls inside
its frame (group headers stay as anchors; the command line and buttons are
pinned). Below 80×24 the dialog falls back to today's list.

## 5. Behaviour

- **Command preview.** Always the exact argv that will run, built by the same
  function the engine uses (never a second formatter). Placeholders show their
  filled value; wrapped, never truncated. Secrets are masked as job rows do.
- **Validation.** Each field validates on change against its kind (int range,
  enum set, list syntax) and the whole argv against the edit rules. A refusal
  shows under the group with the field name and the rule's own reason text
  (`edit_rules` returns one today). Typing is never blocked; `Save` and `Once`
  are disabled while a problem is open.
- **Scripts (H2).** `Scripts` is an enum of **profiles** the definition names
  (`none`, `safe set`, `versions`). Script categories stay refused in raw
  arguments (edit rules unchanged); a profile is a trusted definition.
  Port presets (top 100, top 1000, all TCP, UDP top 100, custom list) are enums.
- **Wordlist.** An enum fed from `[wordlists]` (name + line count). Never a
  free path (rule today).
- **Raw arguments.** One field, split by the shell-free splitter; a quoted
  piece stays one argument. Same rules, same messages.
- **Reset.** Per field (`↺` appears when it differs from its default, and the
  row carries a `▎` mark) and one for the whole dialog (today's behaviour:
  forgets the saved edit).
- **Save.** `Save for project` keeps today's store. Typed values are stored as
  the resulting argv template (`[settings.actions.edited."<id>"]`, `base =`
  fingerprint), so old projects and the engine do not change. On open the
  dialog re-reads the argv into the fields by matching flags; leftovers go to
  Raw. A changed built-in (fingerprint differs) drops the edit as today, and
  the dialog says so once: `Saved edit dropped: the definition changed.`
  `Once` runs without saving.
- **F3, run from here.** A `{path}` placeholder (folder of a found URL,
  default `/`) joins `{origin}`. `Run again from here…` on a result row opens
  this dialog with the target row `{origin}{path}/FUZZ`; the path is the one
  editable part and is validated as a path.
- **B5.** subfinder declares `-all` as a bool `All sources (slower)`: visible,
  a visible checkbox, **on by default** (user decision B5), with a help line.

## 6. Declaring options (data, no code per tool)

```toml
[[actions.options]]
id      = "threads"          # stable key
label   = "Threads"
flag    = "-t"               # or args = ["--foo", "{value}"] for odd shapes
kind    = "int"              # bool | int | enum | list | path | text
default = 40
min = 1
max = 200
group   = "Speed"
help    = "Parallel requests."
width   = 10                 # cells hint for packing
```

`enum` carries `values = [{ label, args = [...] }]` (so `Timing T3` or a script
profile maps to argv). `list` has `sep = ","` and an item pattern. `path` is a
choice from a named registry only (`source = "wordlists"`), never a typed path.
`bool` has `flag` or `off_flag`. Every option's default must equal what `args`
already contains; a definition test checks it, so dialog and base command can
never disagree. Unknown keys are refused (as in checks). The loader refuses an
option whose rendered argv the edit rules would refuse.

## 7. Focus, mouse, actions

- Focus order: groups top to bottom, fields left to right, then Raw, then
  buttons. One focus ring (`border_focus` frame on the field, accent caret).
  Enter moves to the next field; Enter on the last applies. Esc returns to the
  run confirm (as today).
- Mouse: click focuses a field; checkbox and radio toggle on click; an enum
  opens the shared quick menu; wheel scrolls the dialog; a click on a group
  header folds it; a click on a flag in the preview focuses its field.
- Buttons use the shared lettered-button style (G1 fix): on a selected button
  the letter is `text` + underline, never accent on accent.
- Actions: `edit_command.apply`, `.once`, `.reset_field`, `.reset_all`,
  `.next_group`, `.prev_group`, `.fold_group`, `.focus_raw`, `.cancel`.
  Names only; chords are settled in `keybindings.md` §3.11.

## 8. Semantic tree (brief)

`dialog` (EditCommand) › `group` (id = option group) › `field` (id = option
id; role `checkbox | radio | combobox | textbox | spinbutton`; state: value,
default, changed, invalid + message) · `textbox` raw · `status` node `preview`
(the argv as text) · `button` × 4. Actions per node as in §7. Wordlist names and
hosts are target- or config-controlled text and go through the escape model.

## 9. Out of scope

Editing the definition's own base command; free paths, `@file`, commands or
script categories (rules unchanged); a typed option for every flag (Raw covers
the tail); the Jobs "Run a tool" form (phase 3); multi-target batch edits.

## 10. Phases and size

1. **ffuf + nmap (L).** Option schema and loader checks (S); typed dialog with
   packing, preview, validation (M); argv→field re-read (S); definitions for
   both tools; tutorial data (S).
2. **sslscan, subfinder, nxc (M).** Mostly data; B5 `-all` checkbox, on by default (could ride phase 1).
3. **Jobs form reuse and F3 `{path}` run-from-here (M).**

## Decisions for the user

1. Keep today's one-field-per-argument list as the fallback for actions with no declared options? Yes (recommended) / no. → decided: Yes.
2. Declare options inside the action definition (`[[actions.options]]`)? Yes (recommended) / in a separate file. → decided: Yes.
3. nmap scripts are a profile list only, never categories? Yes (recommended) / also allow safe categories. → decided: Yes.
4. `Save` stores the resulting argv (no format change)? Yes (recommended) / store typed values. → decided: Yes.
5. Raw arguments as one field? One field (recommended) / one per argument. → decided: One field.
6. Phase 1 covers ffuf and nmap only? Yes (recommended) / add subfinder now. → decided: Yes.
7. F3 `{path}` run-from-here lands in phase 3 or phase 1? Phase 3 (recommended) / phase 1. → decided: Phase 3.

## Tutorial checklist
- Main tutorial:  none
- First visit:    Target › Services, Run ▸ Edit command: the Command preview · a group header · `Raw arguments`
- Live tip:       first open of Edit command → "The Command line shows exactly what will run."
- Practice:       none
- Last card/help: edit_command.apply — runs the checked command (never a hard-coded key)
- Data and test:  the steps are in the tutorial data and the tutorial test passes (owed until built)
