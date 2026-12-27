# Packaging and releasing HEXE

How to install `hexe` from source, build a shipping binary, install the man
page, and (eventually) ship prebuilt binaries. See [`CONTRIBUTING.md`](../CONTRIBUTING.md)
for the development build and the test gate.

## Release feature set

A shipped `hexe` is built with **default features only** (`native-clipboard`).
Everything else stays opt-in and is deliberately excluded from release builds,
`cargo install` defaults, and the prebuilt-binary workflow:

| Feature | In release? | Why |
|---|---|---|
| `native-clipboard` | **yes** (default) | Pure-Rust clipboard; no system libs. |
| `render-chromium` | no | Heavy, pulls a system Chromium; opt-in only. |
| `render-pdf-hayro` | no | Opt-in PDF rasteriser. |
| `render-ratatui-image` | no | Needs Rust ≥ 1.90, above our MSRV 1.88. |
| `render-pdf-mupdf` (future, R8) | **never** | AGPL-3.0 — must never ship in a binary or `cargo install` default. |

The AGPL `render-pdf-mupdf` engine is not implemented yet; when it lands it
stays an explicit opt-in a *user* builds from source, never something a
distributed binary or `cargo install` enables. See
[`docs/SUPPLY_CHAIN.md`](SUPPLY_CHAIN.md).

## Install from source

HEXE is a two-crate Cargo workspace; the MSRV is **1.88**. You need a C
compiler and `pkg-config` (the bundled SQLite is compiled by `cc`).

```sh
cargo build --release          # target/release/hexe
./target/release/hexe --help
```

The `[profile.release]` in the workspace `Cargo.toml` is tuned for a shipping
binary: `opt-level = 3`, thin cross-crate LTO, `codegen-units = 1`, and
`strip = "symbols"` for a smaller download. Panic messages still print.

`panic` is kept at **`unwind`** on purpose and must not be changed to `abort`:
the terminal-restore panic hook (raw mode / alt screen / mouse capture guard)
runs while the stack unwinds, so `abort` would leave the user's terminal
wedged after any panic. Packagers wanting a few percent more may override with
`lto = "fat"` at the cost of much longer build times.

## `cargo install`

```sh
cargo install --path crates/hexe-tui          # from a checkout
cargo install --git https://github.com/w4tchd0ge/hexe hexe-tui   # from git
```

This installs the `hexe` binary into `~/.cargo/bin` with default features
only (no chromium/pdf/mupdf/1.90 features). The binary crate `hexe-tui`
carries the publish metadata (description, `license = "Apache-2.0"`,
repository, categories, keywords); `--release` is implied by `cargo install`.

To opt into a render backend at install time:

```sh
cargo install --path crates/hexe-tui --features render-chromium
```

## Man page

A roff man page ships at [`docs/hexe.1`](hexe.1). Preview it without
installing:

```sh
man ./docs/hexe.1        # or: mandoc -a docs/hexe.1
```

Install it to a man path (distro packaging, or a manual local install):

```sh
install -Dm644 docs/hexe.1 "$PREFIX/share/man/man1/hexe.1"
```

Keep the `.TH` version line in step with the crate version on a release.

## Desktop entry

`crates/hexe-tui/assets/hexe.desktop` runs `hexe launch` (HEXE in its own
kitty, Ghostty, WezTerm or Konsole window, see the README) with `StartupWMClass=hexe`.
Ghostty's window has the app id `io.hexe.Hexe` (GTK refuses a bare `hexe`)
and the X11 instance name `hexe`.

```sh
install -Dm644 crates/hexe-tui/assets/hexe.desktop "$PREFIX/share/applications/hexe.desktop"
```

## Prebuilt binaries (scaffold — not yet shipped)

[`.github/workflows/release.yml`](../.github/workflows/release.yml) is a
**scaffold**. On a `v*` tag it builds the default-feature `hexe` for

- `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` (cross-compiled),
- `x86_64-apple-darwin`, `aarch64-apple-darwin`,
- `x86_64-pc-windows-msvc`,

packages each with the README, LICENSE and man page plus a SHA-256, and
attaches them to a **draft** GitHub Release.

It has **not** been run against a real tagged release, and the produced
archives are **unsigned**. Before advertising official downloads:

- **TODO (signing):** macOS `codesign`/notarytool (Developer ID secret),
  Windows Authenticode `signtool` (certificate secret), and/or detached
  `cosign`/`minisign` signatures over the archives. None are configured.
- **TODO:** validate the `aarch64-unknown-linux-gnu` cross build on real
  hardware.
- Consider `cargo-dist` to generate and maintain this matrix instead of the
  hand-written workflow once the release process is settled.

Until that work is done, build from source or `cargo install` is the supported
path; do not claim prebuilt binaries exist.
