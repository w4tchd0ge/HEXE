# Packaging and releasing HEXE

How to install `hexe` from source, build a shipping binary, install the man
page, and ship prebuilt binaries. See [`CONTRIBUTING.md`](../CONTRIBUTING.md)
for the development build and the test gate.

## Release feature set

The standard downloads are built with **default features only**
(`native-clipboard`), and so is `cargo install`. One extra Linux x86_64 download,
`-full`, adds the three optional renderers:

| Feature | In the standard downloads? | Why |
|---|---|---|
| `native-clipboard` | **yes** (default) | Pure-Rust clipboard; no system libs. |
| `render-chromium` | no, in `-full` | Heavy, uses a system Chromium. |
| `render-pdf-hayro` | no, in `-full` | Optional PDF rasteriser. |
| `render-ratatui-image` | no, in `-full` | Needs Rust ≥ 1.90, above our MSRV 1.88. |
| `render-pdf-mupdf` (future, R8) | **never** | AGPL-3.0 — must never ship in a binary or `cargo install` default. |

The AGPL `render-pdf-mupdf` engine is not implemented yet; when it lands it
stays an explicit opt-in a *user* builds from source, never something a
distributed binary or `cargo install` enables. See
[`docs/SUPPLY_CHAIN.md`](SUPPLY_CHAIN.md).

## Install from source

HEXE is a Cargo workspace (engine, terminal app and the Oracle server); the MSRV is **1.88**. You need a C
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

## Homebrew

```sh
brew install w4tchd0ge/hexe/hexe
```

The formula lives in [w4tchd0ge/homebrew-hexe](https://github.com/w4tchd0ge/homebrew-hexe)
and installs the prebuilt binary and the man page. On a release, set its version and
the four SHA-256 sums once the release page is public.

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
kitty, Ghostty, WezTerm or Konsole window, see [LAUNCH.md](LAUNCH.md)) with `StartupWMClass=hexe`.
Ghostty's window has the app id `io.hexe.Hexe` (GTK refuses a bare `hexe`)
and the X11 instance name `hexe`.

```sh
install -Dm644 crates/hexe-tui/assets/hexe.desktop "$PREFIX/share/applications/hexe.desktop"
```

## Prebuilt binaries

They are on the [releases page](https://github.com/w4tchd0ge/HEXE/releases), each
with a SHA-256 file. On a `v*` tag,
[`.github/workflows/release.yml`](../.github/workflows/release.yml) builds the
default-feature `hexe` for

- `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` (glibc 2.35 or newer),
- `x86_64-apple-darwin`, `aarch64-apple-darwin`,
- `x86_64-pc-windows-msvc`,

packages each with the README, the licence, the third-party notices and (except on
Windows) the man page, and attaches them to a **draft** GitHub Release. The
`x86_64-unknown-linux-gnu-full` archive (glibc 2.39 or newer) is built by hand and
added before the draft is published.

Known gaps:

- The archives are **unsigned**: no macOS notarization, no Windows Authenticode, no
  detached signatures.
- Linux x86_64 is used daily. The macOS builds (Intel and Apple Silicon) pass the smoke
  test in [w4tchd0ge/homebrew-hexe](https://github.com/w4tchd0ge/homebrew-hexe) on macOS 15.
  Windows and Linux ARM64 have not been started on a real machine.
- GitHub sometimes has no free macOS arm64 runner. The job is then cancelled and the
  draft is not created; run the workflow again.
