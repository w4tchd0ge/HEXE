# HEXE — HTTP EXploitation Engine

HEXE (binary `hexe`) is a clean-room, FOSS (Apache-2.0)
terminal workbench for web application security testing, written in Rust
with `ratatui`. It bundles an intercepting MITM proxy, a request editor and
replayer (Recast), a fuzzer (Ritual), Target/Sitemap and Services views, a
byte transform tool (Transmuter), a diff tool (Scry), a Logger, an out-of-band
interaction client (Oracle / OAST), a Findings store, and a launcher for
external FOSS tools (nmap, ffuf, subfinder, …) — all driven by keyboard and
mouse inside one terminal.

## Authorized use only

**Use HEXE only against systems you own or are explicitly permitted to
test.** HEXE respects a scope you define and asks for confirmation before it
runs an external tool against a target (showing the exact command the first
time), but it cannot know what you are allowed to touch. You are responsible
for every request and every tool you point at a host. The first-run
walkthrough restates this before anything is sent.

## Build and run

HEXE is a two-crate Cargo workspace (`hexe-core` engine + `hexe-tui`
binary). The minimum supported Rust version (MSRV) is **1.88**.

```sh
cargo build --release        # the hexe binary in target/release/hexe
./target/release/hexe --help
```

A plain `cargo build` produces a debug binary. For day-to-day use the
release build is much faster; the release profile is tuned for a shipping
binary (optimised, thin LTO, stripped) while keeping `panic = unwind` so the
terminal-restore panic hook can run.

To install the `hexe` binary onto your `PATH` with default features:

```sh
cargo install --path crates/hexe-tui                 # from a checkout
cargo install --git https://github.com/w4tchd0ge/hexe hexe-tui   # from git
```

Prebuilt binaries are not shipped yet — a release-workflow scaffold exists but
is unsigned and unexercised. Build from source or `cargo install` for now.
Full detail, the man page (`docs/hexe.1`) and the release process are in
[`docs/PACKAGING.md`](docs/PACKAGING.md).

### Cargo features

The default build is self-contained and needs no system libraries beyond a C
compiler (for the bundled SQLite). Optional features:

| Feature | Default | What it adds |
|---|---|---|
| `native-clipboard` | **on** | Native clipboard via `arboard` (X11/XWayland, macOS, Windows). Without it, HEXE copies through OSC 52 and its own buffer. |
| `render-ratatui-image` | off | The `ratatui-image` picture backend for the Render view. **Needs Rust ≥ 1.90**; the default build and the 1.88 MSRV never compile it. |
| `render-chromium` | off | The sandboxed Chromium HTML renderer (`html.chromium`). Launches a system Chromium with the sandbox always on, JavaScript disabled, network isolation and a fresh profile per launch. Off by default and never in default or release builds; opt in explicitly. |
| `render-pdf-hayro` | off | The pure-Rust PDF rasteriser (`pdf.hayro`), driven in a sandboxed subprocess. Opt in explicitly; never in default or release builds. |

```sh
cargo build --release --features render-chromium   # opt in explicitly
```

Configuration lives in `~/.config/hexe/` on Linux (see [`docs/CONFIG.md`](docs/CONFIG.md);
`hexe --print-default-config` prints the commented reference). The CA,
projects and history live under `~/.local/state/hexe/`. Point HEXE at another
directory with `--config-dir <path>`, open a named workspace with
`--project <name|path>`, or run a throwaway session with `--temp`. `--example`
(or *Open example project* in the navigation menu and the palette) opens the
example project: the Acme demo shop on loopback and a made-up engagement around
it (traffic, hosts, shares, scans, findings). The tutorial runs in a smaller one.
Nothing leaves the machine there, and your own project comes back when you
close it.

### `hexe launch`: a window of its own

Terminals bind many Ctrl and Alt chords themselves (new tab, copy, font
size), and those never reach HEXE. `hexe launch` opens HEXE in a dedicated
window of **kitty**, **Ghostty**, **WezTerm** or **Konsole** (Ghostty and
Konsole not on macOS) with a
HEXE-owned terminal config that clears the terminal's shortcuts, keeping
only `Ctrl+Shift+V` for paste:

```sh
hexe launch                              # first of kitty, ghostty, wezterm, konsole on PATH
hexe launch --term konsole               # or [launch] terminal in config.toml
hexe launch --no-user-style -- --temp    # without your terminal theme; hexe gets --temp
```

Everything after `--` goes to the launched hexe. Your own terminal config
(colours, font) is loaded first unless `--no-user-style`; put overrides in
`kitty.local.conf`, `wezterm.local.lua`, `ghostty.local.conf` or
`konsole.local.profile` next to
HEXE's `config.toml` (`~/.config/hexe/` on Linux), loaded last. With none of
them installed, HEXE says so and runs in the current terminal.
`hexe.desktop` (in `crates/hexe-tui/assets/`) starts `hexe launch` from a
desktop menu; the window class is `hexe` (Ghostty: app id `io.hexe.Hexe`,
X11 instance name `hexe`).

The terminal is looked up in the absolute entries of `PATH` only (a `.` or
other relative entry is skipped, so nothing runs from the working
directory). The option names in the kitty, Ghostty and WezTerm configs were checked against each
terminal's documentation and the command lines and files are tested byte
for byte, but `hexe launch` has not yet been tried in a real kitty, Ghostty
or WezTerm window: please report anything that does not work.

### Konsole

HEXE ships a Konsole profile and tests its default keys in it (Konsole
25.04). `hexe launch --term konsole` opens a window on it where every
default key arrives, `Menu` apart, and leaves your Konsole settings alone.
To have the profile in your own Konsole as well:

```sh
hexe konsole install             # says which files it writes; asks before replacing one you changed
konsole --profile HEXE           # starts HEXE
hexe konsole remove              # undo
```

In your own Konsole its shortcuts still take a few keys first: see the
[Konsole guide](docs/site/guides/workspace/konsole.md).

One limit remains: shortcuts of the window manager, the desktop and the OS
(workspace switching, screenshots, input-method switching) are taken before
any terminal sees them. Rebind those in your desktop settings if HEXE needs
the chord.

## First run: trust the CA

On its first start (after you pick a project) HEXE opens a short walkthrough:

1. the authorized-use statement, which you acknowledge;
2. *Your terminal*: the terminal HEXE detected, preselected, so it shows
   keys, colours and pictures that work there (pick another if it guessed
   wrong);
3. one question, *Full tutorial*, *Live tips only* or *No tutorial*: the
   full tutorial restarts into the example project and the certificate and
   proxy steps below wait for its last card;
4. where its CA certificate is (`~/.local/state/hexe/ca/hexe-ca-cert.pem` on
   Linux) and how to trust it — Firefox's own store, Chrome's NSS database on
   Linux, the Debian/Ubuntu and Fedora/Arch system stores, the macOS keychain
   and Windows — shown as commands you can copy;
5. the proxy address to set in your browser (`127.0.0.1:8080` by default) and
   `http://hexe/cert` to download the CA through the proxy itself;
6. a passive check that lights up when a request, and then an HTTPS request,
   has come through the proxy.

HEXE never runs those commands and never touches your trust store or proxy
settings. **Trust the CA only in a browser profile you keep for testing.**
Reopen the walkthrough any time from the command palette (*First-run
walkthrough*) or the help overlay (`?`). It is skipped for `--temp` runs; see
[`docs/ux/onboarding.md`](docs/ux/onboarding.md) and `[startup]
walkthrough_seen` in [`docs/CONFIG.md`](docs/CONFIG.md).

## A quick tour

HEXE opens in the **lens shell**: no tool tab bar and no pane frames. The top
row is a **context line** per column (which lens you are in, its views,
filter, chips and a count), each pane has a one-row header rule (the focused
one drawn heavy, `━ ▸ Title`), side-by-side panes are split by a single `│`
you can drag, and the bottom row is the status line with the focused editor's
position and the keys that apply here. From 150 columns a **rail** on the
left lists the lenses — Traffic (Proxy and Logger history), Held (the
intercept queue), Map (Target), Findings, Signals (Oracle and Canary), Jobs
(Tools and scan tasks), Apprentice — and a bench of open Recast and Ritual
items; narrower terminals fold to two columns (list │ exchange) or one.

Getting around: `Ctrl+G` opens the **navigation menu** (one letter per lens
or tool), `Space` in a list (or `Alt+;` anywhere) the **Space menu** of what
you can do with the selection, `v` peeks at the selected request under the
list, `Enter` opens it and `Esc` goes back. The command palette is
`Ctrl+Shift+P` and the help overlay — generated from your live keymap — is
`?`. These keys are the current defaults; the default layout is still being
settled (see [`docs/KEYBINDINGS.md`](docs/KEYBINDINGS.md)).

The tools:

- **Proxy** — the MITM proxy's HTTP history, the intercept queue
  (`Ctrl+T` toggles interception; `Ctrl+Space`/`Ctrl+D` forward/drop), and the
  WebSocket history.
- **Recast** — multi-tab request editor and replayer. Send with
  `Ctrl+Space`; send a request here from any tool with `Ctrl+R`.
- **Ritual** — the fuzzer: mark injection points, pick payload sets and an
  attack type, run with concurrency control. `Ctrl+I` on a selection sends it
  to Ritual and adds that range as an injection point.
- **Target** — the site map, the scope editor, a **Services** view built from
  nmap imports (scan with nmap, run service actions like ffuf), and the
  project's credentials.
- **Transmuter** — chained byte transforms (URL, base64, hex, HTML entities,
  JWT decode, hashes).
- **Scry** — word/byte diff of two requests or responses.
- **Logger** — a unified, searchable view over proxy/Recast/Ritual traffic.
- **Oracle** — the out-of-band (OAST) interaction client (interactsh backend
  today); mint payloads, watch DNS/HTTP/SMTP callbacks. Off by default.
- **Findings** — record vulnerabilities with CVSS 4.0 scoring, pinned
  request/response evidence, and Markdown/JSON export.
- **Tools** — the Jobs panel: background runs of external tools (nmap, ffuf,
  subfinder, …), each with its exact command, live output and stored results.
- **Render** — any response pane carries a `Raw | Render` switch (`Alt+R`)
  that draws images, SVG, HTML-as-text and more, sandboxed and off the UI
  thread.

Most surfaces are fully mouse-driven as well: click lenses in the rail, the
context line's views and chips, list rows and
splitters; right-click (or `Alt+M`) for context menus; drag to select;
wheel to scroll.

## Documentation

- [`docs/KEYBINDINGS.md`](docs/KEYBINDINGS.md) — every binding, per context.
- [`docs/CONFIG.md`](docs/CONFIG.md) — every `config.toml` section.
- [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) — the engine/TUI split and the
  hard architecture rules.
- [`CONTRIBUTING.md`](CONTRIBUTING.md) — build/test/gate commands and the
  Definition of Done.
- [`docs/PACKAGING.md`](docs/PACKAGING.md) — install from source, `cargo
  install`, the man page and the release process.
- [`docs/EXTENSIONS.md`](docs/EXTENSIONS.md) — the plugin model (planned).
- [`docs/ux/`](docs/ux/) — per-tool UX specs; [`docs/design/`](docs/design/)
  — design notes.
- `PROJECT_CHECKLIST.md` — progress; `CLAUDE.md` — contributor guide.

## License

Apache-2.0, see [`LICENSE`](LICENSE).
