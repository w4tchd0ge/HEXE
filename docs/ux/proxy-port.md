# The "port in use" dialog (playtest C1)

**Status: built (2026-12-13, `fix/playtest-2026-12`).** User decision of
2026-12-13 (playtest C1): when the proxy cannot start because its port is
taken, HEXE asks at once for another port instead of leaving the user to
find Settings › Proxy › Listen address.

Code: `crates/hexe-tui/src/port_prompt.rs` (state and input),
`ui/port_prompt.rs` (drawing), `port_prompt_app.rs` (app side),
`engine/mod.rs` `next_free_port` and `EngineNotice::ProxyPortInUse`.

## 1. When it shows

- The engine could not bind the proxy's address and the reason is "address
  in use". It then looks for the **next free port** on the same address (the
  50 ports after the taken one, each bound and released at once, on the
  engine's runtime, never on the UI thread) and sends
  `ProxyPortInUse { addr, free }` before the listener's `Stopped` notice.
- The dialog opens **as soon as nothing else is on screen**. It never
  stacks: while another overlay is up (the first-start steps: the
  authorized-use statement, Your terminal, Your colours, the tutorial
  question, the certificate steps; the project picker; a menu; a dialog) or
  a tutorial is running, it waits and opens when that closes.
- **Never for the example project.** It has its own fallback (any free
  loopback port, `tour-demo.md` §2), and the engine does not send the
  notice there.
- Once per failed start. `[ Keep stopped ]` or `Esc` closes it and it does
  not return by itself; the palette action **`proxy.choose_port`**
  (*Choose another proxy port…*, no default chord) reopens it while the
  port is still taken, and says `The proxy's port is not in use by other
  software` otherwise. A later failed start (palette: Restart proxy) asks
  again.
- Other reasons the proxy does not start (permission denied, address not
  available, the CA) keep today's toast and empty state; no dialog.
- The toast `Proxy not started: port in use`, the status line's `Proxy
  stopped · port in use` and the empty state's hints are unchanged and stay
  behind the dialog.

The title says **other software**: HEXE cannot know what holds the port
and names no product.

## 2. Layout

Centred, 58 cells wide at most (the screen minus 4 below that), 9 rows,
the frame and bold accent title of every overlay, the screen behind dimmed.

```
┏ Port 8080 is in use by other software ━━━━━━━━━━━━━━━━━┓
┃ The proxy is stopped. Pick another port:               ┃
┃ Port 8081     on 127.0.0.1                             ┃
┃                                                        ┃
┃ [x] Remember this port for next time                   ┃
┃                                                        ┃
┃ [ Use this port ]  [ Keep stopped ]                    ┃
┃                                                        ┃
┗━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━┛
```

- **Port** field: seven cells, prefilled with the free port (empty when the
  engine found none), focused at open, the caret in it. Digits only; a
  paste keeps its digits. The address (`on 127.0.0.1`) is the configured
  one and is not editable here (Settings › Proxy › Listen address changes
  it).
- **The line under the field** is empty, or `Starting the proxy on port
  N…` while the engine tries, or the reason of a refusal in `danger`:
  `Type a port from 1 to 65535` (empty, `0`, above 65535), `Port N is in
  use too` (the engine could not bind it either; the field then holds the
  next free port after N), `Port N: permission denied` (any other reason,
  in the engine's words).
- **Save checkbox**, `Remember this port for next time`, **ticked by
  default**: the user asked to be offered the change, and a port taken
  today is most likely taken tomorrow. The label says what it does, not
  the config key it writes (`[proxy] listen`; the toast after the save
  names the key). Without
  a config directory it reads `[ ] Not saved · no config file to write to`,
  muted, and is no focus stop.
- `[ Use this port ]` is the default (drawn selected unless `[ Keep
  stopped ]` has the focus); `[ Keep stopped ]`.
- **The buttons carry no shortcut letters** (no `[ Use this port · U ]`,
  no underlined letter), unlike the confirm dialogs' `y` / `n`: the port
  field has the focus when the dialog opens and takes every printable
  key (digits are typed; a letter is refused, never an answer), so a
  letter could only work from a button, where `Enter` and `Space` already
  do. `Enter` uses the port from every stop but `[ Keep stopped ]`, and
  `Esc` keeps the proxy stopped from anywhere.
- Status line: `Port in use │ Tab next · Enter use · Esc keep stopped`.
  Both answers, `Enter use` and `Esc keep stopped`, are kept at every
  width (80×24 reads `Enter use · Esc keep stopped`); `Tab next` gives
  way first. `Esc keep stopped` is a click target.

At 80×24 and 160×45 the dialog is the same box, centred.

## 3. Input

All through `Action`s (rule 3). The dialog's chain is `[text_input]`.

| Key | Does |
|---|---|
| digits, `Backspace`, `Delete`, `←` `→`, `Home` `End`, `Ctrl+U` | edit the port (field focused) |
| `Enter` | `[ Use this port ]`, from the field, the checkbox and the button; on `[ Keep stopped ]` it keeps the proxy stopped |
| `Tab` / `Shift+Tab`, `↓` / `↑` | next / previous control: port, checkbox, Use this port, Keep stopped |
| `Space` | tick or untick (checkbox focused); run the focused button |
| `←` / `→` | the other button (a button focused) |
| `Esc` | keep the proxy stopped and close |
| palette, help, quit chords | close (the proxy stays stopped) and run |

Mouse: the field (focus), the checkbox line (toggle), and both buttons
(fire on release) are click targets. A click outside does nothing.

While the engine is starting the proxy on a port, only leaving works
(`Esc`, `[ Keep stopped ]`, palette, help, quit); the dialog stays open
until the engine answers.

## 4. What choosing does

- **`[ Use this port ]`** with a valid port: `EngineHandle::
  restart_proxy_on(Some(<configured ip>:<port>))`. Whether the port is free
  is decided by that bind, never guessed in the UI.
  - The proxy runs: the dialog closes. When the checkbox is ticked the
    address is written as `[proxy] listen = "<ip>:<port>"` through the
    settings write queue (J5: only that value's bytes change, comments
    kept, dry-run through the loader, atomic, off the UI thread), the
    config is reloaded quietly and a toast says `Saved [proxy] listen =
    <addr>`; a failed write says `Port not saved · <reason>` and the proxy
    keeps running on the chosen port for this session.
  - The port is taken too, or the bind fails otherwise: the dialog stays,
    with the reason inline (§2).
- **`[ Keep stopped ]`** / `Esc`: nothing is started or written.
- Unticked: the port holds for this run only; the next start tries the
  configured port again.

## 5. Tree schema

Format of `docs/arch/semantic-tree.md` §17. The tree is not built for any
surface yet; this is the schema the port follows. Until then the dialog
records existing hit targets only (`Overlay`, `Button`, `ReleaseButton`).

```text
Window "HEXE"                                                    #root
└─ Dialog "Port 8080 is in use by other software" [modal]         #port-in-use   context=text_input
   ├─ Text «The proxy is stopped. Pick another port:»             #lead
   ├─ Field(Int 1..65535) "Port" value=«8081» [focused] {port_prompt.focus}   #port
   ├─ Text «on 127.0.0.1»                                         #address
   ├─ Alert «Port 8081 is in use too» | Status «Starting the proxy on port 8081…»   #result (absent when empty)
   ├─ Field(Bool) "Remember this port for next time" [checked] {port_prompt.toggle_save}   #save  (DISABLED without a config file)
   ├─ Button "Use this port" {port_prompt.use (Primary)}          #use
   └─ Button "Keep stopped" {port_prompt.keep, nav.cancel}        #keep
```

- Actions: `proxy.choose_port` (opens it; palette), `port_prompt.use`,
  `port_prompt.keep`, `port_prompt.toggle_save`, `port_prompt.focus`
  (mouse paths), plus the shared `nav.confirm` / `nav.cancel` / focus
  actions.
- No `EntityRef` and nothing `Origin::Target`: every string is HEXE's own
  or the configured address.
- `AgentExposure`: `Never` for `port_prompt.use` (it starts a listener and
  may write the config); `Read` for the rest.
- Layout: one box at every width class (60, 80, 120, 200), centred;
  nothing gives way but the title, which is cut with `…`.

## 6. Tests

`port_prompt.rs` (state: defaults, digits only, refusals, Tab order, the
checkbox), `port_prompt_app_tests.rs` (screens at 80×24 and 160×45, keys
and clicks, the queue behind an overlay and the first-start steps, the
example project, and against a real engine: a port held by another socket
opens the dialog on a free port, `Enter` starts the proxy there and
`config.toml` gets only the new address), `engine/tests.rs` (the notice
carries a bindable port).

## Tutorial checklist
- Main tutorial:  none (the tutorial runs in the example project, which is never asked: it falls back to a free port by itself)
- First visit:    none (the dialog explains itself and has two buttons)
- Live tip:       none (it is itself the prompt; a tip never shows over a dialog)
- Practice:       none (it needs a port held by other software, which the example project cannot stage safely)
- Last card/help: proxy.choose_port — reopens the dialog while the proxy's port is taken (palette; never a hard-coded key, it ships unbound)
- Data and test:  not needed (no tutorial step, tour, tip or task); tests as in §6
