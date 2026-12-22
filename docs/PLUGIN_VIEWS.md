# Plugin views: a guide for plugin authors

A plugin can add **tabs** to hexe. A tab a plugin adds is called a *view*. The
plugin says what the view contains, as data; hexe draws it, handles the keys
and the mouse, and tells the plugin what the user did. A plugin never draws,
never reads a key and never touches the terminal.

This guide covers views only. Loading plugins, the other surfaces (HTTP
handler, passive check, context menu, insertion detector) and the Extensions
tab are in [EXTENSIONS.md](EXTENSIONS.md). Keys are in
[KEYBINDINGS.md](KEYBINDINGS.md), config tables in [CONFIG.md](CONFIG.md).

Contents: [What a view is](#what-a-view-is) · [The model](#the-model) ·
[Events](#events) · [Effects](#effects) · [Keys](#keys) ·
[Lifecycle](#lifecycle) · [Layout](#layout) · [When a plugin
fails](#when-a-plugin-fails) · [Versions](#versions) · [A native
example](#a-native-example) · [A Rhai example](#a-rhai-example) · [Testing the
failure states](#testing-the-failure-states)

## What a view is

A view is one tab with one to four **panes**. You declare it once, when the
plugin registers:

| Field | Meaning | Limit |
|---|---|---|
| `id` | the view's id within the plugin | `[a-z0-9_]`, 1 to 32 characters |
| `title` | the tab's title | 32 characters (longer is cut) |
| `panes` | the panes, in reading order, each with a title and a kind | 1 to 4; a pane title is 24 characters |
| `split` | side by side (`cols`) or stacked (`rows`), with one share per pane | shares of the wrong number are ignored (equal shares) |
| `lens_hint` | a lens to list the view under: `Traffic`, `Held`, `Map`, `Findings`, `Signals`, `Jobs`, `Apprentice` | 1 to 16 letters |
| `keys` | suggested keys for the view's actions | 32 |

The declaration is fixed while the plugin is registered. A model cannot change
the tab title or the keys later. This is deliberate: a title that changes on
every update could imitate hexe's own chrome.

hexe marks every plugin tab with `◇` (or `~` with `[ui] glyphs = "plain"`) and
shows the plugin's id beside it. Your title has a leading `◇` or `~` removed,
and the characters hexe draws between names (`│`, `|`, `›`, `▸`, `◇`, `◆` and
the box-drawing block) are replaced by a space.

A plugin may register at most 8 views, and hexe holds at most 32 plugin views
in all. A view that cannot be registered is **refused**, not dropped: the
Extensions tab lists it with the reason (`bad id (use a-z, 0-9, _ up to 32)`,
`no panes`, `more than 4 panes`, `too many views (8 per plugin)`, `too many
plugin tabs (32)`, `duplicate id`, `config key taken by <plugin>`, `malformed:
…`). The plugin's other views are not affected.

**Where the tab appears.** The view is a *place*: a `Go to <Title>` row under
`Plugins` in the navigation menu, in the lens menu and in the palette. If
`lens_hint` names a lens, the view is also the last item of that lens's view
switcher. While the hinted view itself is on screen, its top row shows the
crumb `in <Lens>` after the title instead of the lens's switcher: a click on
the crumb, or the lens's row in the navigation menu, goes back to the lens. A
hint that names no lens is ignored and the Extensions tab says so
(`place · lens "<hint>" unknown`).

## The model

What a view shows is its **model**. hexe asks for it when the tab is first
shown and each time the plugin says it changed.

| Part | Meaning | Limit |
|---|---|---|
| `rev` | a number; of two models the one with the greater `rev` is newer | native only, see below |
| `panes` | one pane model per declared pane, in the same order | 4 |
| `actions` | what the user can run | 32 |
| `status` | one line shown beside the plugin's id | 512 bytes |

### Widgets

| Kind | Content | Behaviour |
|---|---|---|
| `List` | rows, one line each | one row is selected; Enter or a double click activates it |
| `Table` | columns (a header each, optionally right-aligned) and rows of cells | as a list; columns that do not fit are dropped from the right and counted (`+N cols`); the first column always stays |
| `Text` | read-only lines | wrapped at words; scrolls |
| `KeyValue` | label and value pairs | values wrap; scrolls; an empty value shows `–` |

| `Rows` (API 1.9) | a list (no columns) or a table (columns) whose rows each carry **your key**, optionally the **entity** the row stands for, and the **row actions** it offers | as a list or a table; the selection stays on its key when a new model moves the row; events name the row by key |

A pane kind hexe does not know is drawn as `Unsupported widget · needs a newer
hexe` in that pane only. The rest of the view works.

**Use `Rows` for new plugins.** The v1 kinds keep working unchanged; a `Rows`
pane adds identity:

- **Key**: your id for the row, unique in the pane, 1 to 64 bytes of text
  without control characters. A missing, bad or repeated key does not hide
  the row: hexe shows it, never tells you about it (no event names it, no
  action runs on it) and says so under the pane (`! 2 rows without a usable
  key`).
- **Entity**: an entity ref (`host:a.example`, `service:a.example:443`,
  `endpoint:GET https://a.example/login`, `request:42`, `finding:…`,
  `param:id`, `entity:<durable key>`), at most 256 bytes. Any ref that parses
  is allowed. hexe gives the row its own **pivot** (the context menu's first
  section, `.`), titled with hexe's name for the entity it resolves to; you
  get no event and no data back from a pivot. A ref that does not parse is
  dropped and counted (`! 1 bad link`).
- **Row actions**: ids of the view's own actions (at most 8 per row). Running
  one on a row sends `RowInvoke { pane, key, action }`. An id the model does
  not declare, a repeat or a ninth is dropped and counted (`! 1 unknown row
  action`). A disabled view action is disabled on the row too, with its
  reason. Row actions are in the row's context menu (first, under `◇ <plugin>
  · row`) and in the palette (`… on the row`); your suggested keys still run
  the view-level action.
- **Empty**: an optional line shown under hexe's `Nothing to show` when the
  pane has no rows.

Every pane model may carry a `title` that replaces the declared one.

### Lines, spans and roles

A row, a cell, a text line and a value are each a **line**: a list of spans.
A span is text plus a **role**. The role says what the text means; the user's
theme picks the colour.

| Role | Use it for |
|---|---|
| `plain` | ordinary text |
| `muted` | secondary text |
| `accent` | something to draw the eye to |
| `ok` | a good state |
| `warn` | a state worth attention |
| `error` | a failure |
| `heading` | a heading |
| `code` | literal text: an identifier, a value |

An unknown role is drawn as `plain`. Some terminals show no colour, and in
that mode `ok`, `warn`, `error` and `code` look the same. **Put the meaning in
words, never in colour alone.**

### Your text is untrusted

Text from a plugin often comes from traffic, so hexe treats all of it as
untrusted:

- Control, bidi and zero-width characters are shown as escapes (`\x1b`,
  `\u{202e}`). They are never sent to the terminal.
- In a list row or a table cell, the glyphs hexe draws as structure (`│`,
  `▸`, `◇`, …) are shown as escapes, and a run of blanks inside a span is one
  space. So a host name cannot fake a second column. Use a `Table` for columns
  that must line up.
- A `Notify` text follows the same rule as a row.

### Limits

hexe cuts a model to these limits in core, before it reaches the UI. A cut is
never silent: the pane says what was cut.

| What | Limit | What the user sees |
|---|---|---|
| panes | 4 | a view declaring more is refused; a model's extra panes are dropped |
| rows per pane (list rows, table rows, pairs) | 5000 | `! first 5000 rows shown`, the count reads `5000+` |
| table columns | 16 | `! first 16 columns shown` |
| a row, a cell, a header, a label, a value, the status | 512 bytes | `! long cells cut`, the cell ends in `…` |
| text per pane | 256 KiB | `! cut at 256 KiB` |
| spans per line | 32 | further spans are dropped |
| actions | 32 | the actions menu ends in `! first 32 actions shown` |
| an action id | `[a-z0-9_]`, 1 to 32 | an action with another id is dropped |
| an action label, a disabled reason | 64 characters | cut |
| a `Rows` row key | 1 to 64 bytes, no control characters, unique | the row is shown but not keyed: `! N rows without a usable key` |
| a `Rows` entity ref | 256 bytes, must parse | dropped: `! N bad links` |
| `Rows` row actions | 8 per row, each a declared action id | dropped: `! N unknown row actions` |

Cuts land on character boundaries. A model over a limit is never refused as a
whole and never makes hexe fail.

## Events

hexe tells the plugin what the user did:

| Event | When | May the answer carry effects? |
|---|---|---|
| `Opened` | the tab is shown | no |
| `Closed` | the tab is left | no |
| `Select { pane, row }` | the selection moved | no |
| `Activate { pane, row }` | Enter or a double click on a row | yes |
| `Invoke { action }` | an action was run (button, key, menu, palette) | yes |
| `Input { pane, text }` | declared for later; no widget sends it yet | yes |
| `RowSelect { pane, key }` | the selection moved in a `Rows` pane (API 1.9) | no |
| `RowActivate { pane, key }` | Enter or a double click on a `Rows` row | yes |
| `RowInvoke { pane, key, action }` | a row action was run on a `Rows` row | yes |

A `Rows` pane gets only the `Row*` events (never `Select` or `Activate` by
index); a v1 pane never gets a `Row*` event, so no older plugin sees an event
it does not know. A pivot from a row's entity is hexe's and sends nothing.

The answer may carry a new model and, where the table says yes, effects.
Effects in the answer to `Opened`, `Closed` or `Select` are removed. Showing a
tab or moving the selection therefore never opens a tab, posts a notice or
records anything.

Events queue per plugin, at most 16. While the queue is full a newer `Select`
(or `RowSelect`) replaces the waiting one. An `Activate` or `Invoke` that does not fit is
refused and the user is told (`◇ <plugin>: busy · not run, try again`).

### Saying the model changed

- **Native:** `Registrar::view` returns a `ViewNotifier`. Call
  `invalidate(&view_id)` from any thread, as often as you like. hexe asks for
  the model once per batch.
- **Rhai:** write to the script's store (`state_set`). After any call that
  wrote to the store, hexe asks `view(id)` again. See [A Rhai
  example](#a-rhai-example).

A model pushed this way carries no effects. Only an answer to `Activate`,
`Invoke` or `Input` can.

## Effects

An effect asks hexe to do something. hexe carries each one out through the
path its own actions use, and only for the tab the user is looking at.

| Effect | What hexe does | What it never does |
|---|---|---|
| `Notify(text)` | shows a toast `◇ <plugin>: <text>` (120 characters at most, 44 cells on screen) | show plugin text without the marker and the plugin's id |
| `SendToRecast { request, host, port, tls }` | opens a new Recast tab preloaded with the request | **send anything.** The user casts it, or does not |
| `OpenExchange(id)` | shows that history row where exchanges are read | change it |
| `EmitFinding { title, severity, detail }` | puts a finding *draft* in the Extensions activity log and toasts `◇ <plugin>: finding draft · <title>` | write to the findings store. The user promotes a draft |

Limits: 8 effects per answer; one Recast tab and one exchange per answer; a
request of at most 1 MiB with a host and a port; a finding title of 120
characters and a detail of 16 KiB. An effect that cannot be carried out is
dropped, not cut. An effect this build does not know is skipped.

A plugin has no network, file or process access through a view. It cannot make
hexe send a request.

## Keys

Every action is reachable without a key: as a button in the tab's top row, in
the actions menu (`[ ⋯ ]`, or the action `plugin_view.actions`), at the head
of the row's context menu, in the palette and, under the lens shell, in the
Space menu.

A plugin may **suggest** keys in the declaration. A suggestion is bound only
when nothing else has the key:

1. A key in `[global]` or the list keys always beats a *suggestion*.
2. hexe's own keys for plugin tabs (`Space` opens the Space menu) beat a
   suggestion too.
3. The user's own bindings win over all of these: a binding the user writes
   in the view's `[plugin-…]` table is the innermost one on that tab and can
   shadow a `[global]` key there (Extensions lists it as `yours`).

A suggestion that loses is not bound. It is listed in the Extensions tab
(`✗ g → Export  taken · used by Move to top`) and in the help overlay. Do not
suggest `g`, `G`, `j`, `k`, `/`, `.`, `?`, the arrow keys, `Enter`, `Esc`,
`Tab`, `Space`, the function keys hexe uses or any `Ctrl` chord. Plain letters
that are free in a list work best (`n`, `s`, `m`, `c`).

The user rebinds a plugin's actions in `keymap.toml`, in a table named after
the plugin and the view, with every `.` of the plugin id written `-`:

```toml
[plugin-hexe-demo-hosts]
"note" = "f7"         # the plugin's action `note`
"to_recast" = []      # unbind the suggested key
```

A binding the user writes there is innermost on that tab and may shadow a
global key, as in any tool's table. Only suggestions always lose.

## Lifecycle

| Step | What happens to the tabs |
|---|---|
| **Load** (`extensions.load`) | the plugin registers; each view gets a tab at once. The user stays where they are |
| **Disable** | the plugin's registrations are dropped; its tabs disappear |
| **Enable** | it registers again; the tabs come back as new tabs |
| **Reload** | it is registered again from scratch; a script is read again from its file first. The tabs are replaced under the same keys and the tab on screen keeps the focus |
| **Unload** | everything is dropped; the tabs disappear |

None of these needs a restart. All five are in the Extensions tab (keys, row
menu) and in the palette on every tab. On a plugin's own tab, Disable, Enable,
Reload and Unload act on the plugin that owns the tab; in the Extensions tab
they act on the selected row. Run from any other tab they act on nothing:
hexe shows Extensions and says `<command>: select a plugin here first`. When
the tab on screen goes, hexe shows Extensions with that plugin selected and
says `◇ <plugin>: unloaded · its tab closed`.

`register` runs on a thread of its own. While it has not returned, the plugin
is listed as `LOADING`; Enable, Disable and Reload of it answer `busy`, and
Unload removes it from the list (what it registers later is dropped). The
rest of hexe, and every other plugin, keeps working.

Provider calls (`view_model`, `on_view_event`) run on one thread per plugin,
never on the UI thread and never on the thread that runs traffic hooks. Calls
to one plugin are serial.

After a reload the view is a new registration. hexe drops what the old one
still owed (a model in flight, a late answer), so start `rev` wherever you
like.

## Layout

The user can resize a view's split by dragging the gutter or with the layout
keys, in both shells. hexe saves the result in `config.toml` under
`[layout.plugin-<plugin>-<view>]` and restores it when the tab appears. The
split you declare is the default. If you later change the number of panes, a
saved layout that no longer fits is ignored.

Below 100 columns the lens shell stacks the panes. If the panes would be too
short, one pane shows at a time and Tab moves on.

## When a plugin fails

| What happens | What hexe does | What the user sees |
|---|---|---|
| a provider call **panics** | the panic is contained; the plugin is disabled (`FAULTED`) | the tab stays and shows the **error pane**: `✗ <plugin> failed`, the first line of the message, `[ Reload plugin ]` and `[ Open Extensions ]` |
| a Rhai call **errors**, returns a **malformed** map or runs **over its budget** | the same | the same; the message says what was wrong |
| a provider call takes **longer than 2 s** | nothing is stopped; frames keep drawing | the last model stays; the top row reads `waiting for <plugin>…`, the panes read `stale`, actions are refused with `◇ <plugin>: not answering`. It ends by itself when the call returns |
| a call is silent for **30 s** | nothing more | the top row adds the way to Extensions, where the plugin can be disabled or unloaded |
| `register` **panics** or returns an error | nothing of the plugin stays registered | a toast `Plugin not loaded · <reason>` |
| `register` **does not return** | see [Lifecycle](#lifecycle) | the row reads `LOADING` |

A failing plugin never blocks a frame, never stops another plugin and never
breaks the terminal.

**A stuck native call cannot be killed.** hexe cannot stop native code that
does not return. It abandons the thread: the plugin's tab can be removed, the
plugin disabled or unloaded, and its late answer is thrown away, but the
thread stays until the call returns or hexe exits. Do not block in
`register`, `view_model` or `on_view_event`. Do long work on a thread of your
own and call `invalidate` when the result is ready.

A Rhai script cannot get stuck this way: every call runs under an operation
and time budget (500 000 operations, 250 ms by default), `sleep` is an error
and there is no file, network or process access.

## Versions

- `API_VERSION` (`1.9`) is the plugin boundary's version. A plugin built for
  another major version, or a newer minor, is refused at load. **1.9** added
  the `Rows` pane and the `Row*` events (Rhai: `kind: "rows"`, `row_select`,
  `row_activate`, `row_invoke`); a bare `.rhai` script may use them too.
- `VIEW_API_VERSION` (`1`) is the version of the view types in this guide. It
  is bumped when a type changes shape. New widget kinds, events and effects
  are added to open (`#[non_exhaustive]`) enums without a bump, so match them
  with a `_` arm.

## A native example

A native plugin is Rust compiled into hexe. This one shows a list of items and
a detail pane, with one action and one effect.

```rust
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;

use hexe_core::plugin::view::{
    ActionDecl, PaneDecl, PaneKind, PaneModel, SplitDecl, StyleRole, StyledLine, ViewEffect,
    ViewEvent, ViewId, ViewModel, ViewProvider, ViewResponse, ViewSpec,
};
use hexe_core::plugin::{Plugin, PluginError, PluginMeta, Registrar, API_VERSION};

const ITEMS: [&str; 3] = ["alpha", "beta", "gamma"];

struct Notes {
    selected: AtomicUsize,
    rev: AtomicU64,
}

impl Notes {
    fn model(&self) -> ViewModel {
        let sel = self.selected.load(Ordering::Relaxed).min(ITEMS.len() - 1);
        let rows = ITEMS.iter().map(|i| StyledLine::plain(*i)).collect();
        let mut model = ViewModel::new(
            // A greater `rev` is a newer model.
            self.rev.fetch_add(1, Ordering::Relaxed),
            vec![
                PaneModel::list(rows),
                PaneModel::key_value(vec![
                    ("item".to_owned(), StyledLine::role(ITEMS[sel], StyleRole::Code)),
                    ("position".to_owned(), StyledLine::plain(format!("{} of 3", sel + 1))),
                ]),
            ],
        );
        model.status = Some(StyledLine::plain("3 items"));
        model.actions = vec![ActionDecl::new("greet", "Say hello")];
        model
    }
}

impl ViewProvider for Notes {
    fn view_specs(&self) -> Vec<ViewSpec> {
        let Ok(id) = ViewId::new("notes") else {
            return Vec::new();
        };
        let mut spec = ViewSpec::new(
            id,
            "Notes",
            vec![
                PaneDecl::new("Items", PaneKind::List),
                PaneDecl::new("About", PaneKind::KeyValue),
            ],
        )
        // A suggestion: bound only if nothing else has the key.
        .key("n", "greet");
        spec.split = SplitDecl::cols(&[40, 60]);
        vec![spec]
    }

    fn view_model(&self, _view: &ViewId) -> ViewModel {
        self.model()
    }

    fn on_view_event(&self, _view: &ViewId, event: ViewEvent) -> ViewResponse {
        match event {
            ViewEvent::Select { pane: 0, row } => {
                self.selected.store(row, Ordering::Relaxed);
                ViewResponse::model(self.model())
            }
            ViewEvent::Invoke { action } if action.as_str() == "greet" => {
                let sel = self.selected.load(Ordering::Relaxed).min(ITEMS.len() - 1);
                ViewResponse::default()
                    .effect(ViewEffect::Notify(format!("hello from {}", ITEMS[sel])))
            }
            // New events may be added: answer nothing to the rest.
            _ => ViewResponse::default(),
        }
    }
}

struct NotesPlugin;

impl Plugin for NotesPlugin {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "acme.notes".to_owned(),
            name: "Notes".to_owned(),
            version: "1.0".to_owned(),
            api_version: API_VERSION,
            description: "A list and a detail pane.".to_owned(),
        }
    }

    fn register(&self, registrar: &Registrar<'_>) -> Result<(), PluginError> {
        // The returned notifier says "my view changed" from any thread.
        let _notifier = registrar.view(Arc::new(Notes {
            selected: AtomicUsize::new(0),
            rev: AtomicU64::new(1),
        }))?;
        Ok(())
    }
}
```

The built-in demo plugin (`crates/hexe-core/src/plugin/demo.rs`, the `Hosts
seen` tab) is a longer example: its model follows the traffic, and its three
actions use `Notify`, `SendToRecast` and `EmitFinding`.

## A Rhai example

A Rhai script declares views with the same model, as maps and arrays. hexe
converts them to the types above and then checks and cuts them with the same
code.

| Function | Returns |
|---|---|
| `fn views()` | an array of view maps. Called when the script is loaded |
| `fn view(id)` | the model map of view `id` |
| `fn on_view_event(id, ev)` (optional) | a response map, or `()` for nothing |

```text
view      #{ id, title, panes: [ #{ title, kind } ], split: #{ axis, shares },
             lens, keys: [ #{ key, action } ] }
kind      "list" | "table" | "text" | "key_value" | "rows"
axis      "cols" | "rows"

model     #{ panes: [ pane ], actions: [ #{ id, label, enabled, reason } ], status: line }
pane      #{ kind: "list",      title, rows:  [ line ] }
          #{ kind: "table",     title, columns: [ "Header" | #{ header, align } ], rows: [ [ line ] ] }
          #{ kind: "text",      title, lines: [ line ] }
          #{ kind: "key_value", title, pairs: [ [ label, line ] | #{ label, value } ] }
          #{ kind: "rows",      title, columns: [ "Header" | #{ header, align } ], empty: line,
             rows: [ #{ key, cells: [ line ] | line: line, entity: "host:a.example", actions: [ "id" ] } ] }
line      "text" | 42 | #{ text, role } | [ "text" | #{ text, role } ]

ev        #{ kind, pane, row, action, text, key }
          kind: "opened" | "closed" | "select" | "activate" | "invoke" | "input"
                | "row_select" | "row_activate" | "row_invoke"   (a "rows" pane: `key`, and `action` for row_invoke)
response  #{ model: <a model map>, effects: [ effect ] }
effect    #{ effect: "notify", text }
          #{ effect: "recast", request, host, port, tls }
          #{ effect: "open_exchange", id }
          #{ effect: "finding", title, severity, detail }
```

Required: a view's `id` and `panes`, a pane's `kind`, a model's `panes`, an
action's `id`, a span map's `text`. Everything else has a default. A script
does not supply `rev`: hexe numbers the models.

**State.** A script's functions keep nothing between two calls. What the
script must remember goes into its **store**:

- `state_get(key)` returns the stored value, or `()`.
- `state_set(key, value)` stores it. `state_set(key, ())` removes the key.
  A value is text, a number, a boolean, a character, a blob, or an array or
  map of those; a function pointer or closure cannot be stored.

The store is one small map per loaded script, shared by all its functions
(a traffic hook can write what a view reads). It holds at most 64 keys and
256 KiB. It is emptied when the script is reloaded and gone when it is
unloaded: a reload always starts from an empty store, also when the script's
file is no longer there and the loaded code registers again. Disabling and
enabling the plugin keeps it.

After any call that wrote to the store, hexe asks `view(id)` again. That is
how a script says its view changed. `view(id)` itself only reads:
`state_set` is an error there.

**What a wrong shape does.**

| Mistake | Result |
|---|---|
| `views()` fails or does not return an array | the script is not loaded; a toast says why |
| a view map without `id` or `panes`, a bad id, a pane without `kind` | that view is refused and listed in Extensions; the other views stand |
| `view(id)` or `on_view_event` returns the wrong type, misses a required field, or a row is no line | a fault: the error pane with the reason |
| an error, a budget overrun, a store over its bounds | a fault |
| a pane `kind` hexe does not know | the `Unsupported widget` placeholder in that pane |
| an effect hexe does not know | skipped |
| more rows, columns or actions than the limits | cut and marked, as for a native plugin |

The complete example is
[`docs/examples/plugins/header-tally.rhai`](examples/plugins/header-tally.rhai).
Copy it into `<config>/plugins/` and run `Load plugins`. It adds the tab
`Header tally`: a table of the response header names seen through the proxy
with a count each, beside the details of the selected one. Its two actions
(`Mark this header`, `Clear the tally`) answer with a `notify` effect and
suggest the keys `m` and `c`.

After you edit a script, run `Reload plugin` on its row (or on its tab): hexe
reads the file again (at most 256 KiB of it; a larger file is skipped). A
script that no longer compiles is reported and the loaded one stays. A script
that compiles but whose `views()` fails when it registers is listed `FAULTED`
with the reason, with no views and no hooks; fix the file and reload again. A
disabled plugin is enabled, not reloaded (`Reload plugin: enable first`).

## Testing the failure states

hexe ships two plugins that misbehave on purpose, so that you can see the
error pane, the waiting state and the `LOADING` row without writing a hostile
plugin. They are **never loaded by default**. Set the environment variable
before you start hexe, then run `Load plugins`:

```sh
HEXE_DEMO_PLUGINS=faulty hexe --temp
```

| Plugin | What it does |
|---|---|
| `hexe.demo.faulty` (`Demo faults (HEXE_DEMO_PLUGINS)`), tab `Fault states · test aid` | its view starts with the line `Test aid · panics and stalls on purpose`. `[ Fail now ]` panics: the error pane, then `[ Reload plugin ]` brings the tab back. `[ Answer in 6 s ]` shows the waiting state after 2 s and ends by itself. `[ Answer in 40 s ]` shows the hint the top row adds after 30 s |
| `hexe.demo.slow_start` (`Demo slow start (HEXE_DEMO_PLUGINS)`), tab `Slow start · test aid` | takes 8 s to register: its row reads `LOADING` meanwhile, and its tab appears when it is done. Try Disable (it answers `◇ hexe.demo.slow_start: busy · still starting`) and Unload on it |

Each wait is bounded and nothing is sent anywhere. hexe reads the variable
each time plugins are loaded; without it these two plugins do not exist for
the user.

For your own plugin: a panic in `view_model` gives the error pane, a
`std::thread::sleep` of a few seconds in `on_view_event` gives the waiting
state. In a script, `throw "…"` gives the error pane.
