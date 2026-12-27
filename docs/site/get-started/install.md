---
title: Install HEXE
description: Build the hexe binary from source with Cargo and check that it runs.
sidebar:
  order: 10
---

You will build HEXE from its source code, put the `hexe` command on your `PATH` and check that it runs. Building from source is the only way to install HEXE 0.3.0: there are no release binaries, no system packages (deb, rpm, AUR, Homebrew, Nix, Flatpak, container images) and HEXE is not published on crates.io.

![A terminal after running hexe --version: one line of output, hexe 0.3.0.](../assets/shots/start-install-version.svg)

## Before you start

- A Rust toolchain, version **1.88 or newer**. Install it with [rustup](https://rustup.rs) if you do not have one, and check it with `rustc --version`.
- A C compiler (`cc`, for example from `gcc` or `clang`) and `pkg-config`. HEXE compiles its own copy of SQLite, so it needs no other system library.
- Linux is the main platform. The code also has paths and instructions for macOS and Windows, but nobody has reported a tested build there yet.
- The build is memory hungry. If it stops with exit code 137, the kernel ran out of memory: run it again with fewer parallel jobs (`cargo install -j 2 ...`).

## Steps

1. Build and install `hexe` straight from the Git repository:

   ```sh
   cargo install --git https://github.com/w4tchd0ge/hexe hexe-tui
   ```

   Cargo downloads the source, builds the release binary and installs it as `~/.cargo/bin/hexe`. `hexe-tui` is the name of the package that contains the `hexe` command. The first build takes several minutes.

2. If you already have a checkout of the repository, install from it instead. Run this in the checkout:

   ```sh
   cargo install --path crates/hexe-tui
   ```

3. Make sure `~/.cargo/bin` is on your `PATH` (rustup adds it for you). Then print the version:

   ```sh
   hexe --version
   ```

   ```text
   hexe 0.3.0
   ```

4. Print the help to see every option and the directories HEXE uses on your machine:

   ```sh
   hexe --help
   ```

   ![The output of hexe --help: the usage lines, the launch command, the options from --debug to --version, the two environment variables and the line asking you to test only systems you are authorised to test.](../assets/shots/start-install-help.svg)

5. Start HEXE in the example project, a demo shop that runs on your machine:

   ```sh
   hexe --example
   ```

   HEXE opens in your terminal with 20 recorded requests in Traffic. Press <kbd>Ctrl</kbd>+<kbd>Q</kbd>, then <kbd>Enter</kbd>, to quit. `hexe --version` and `hexe --help` work anywhere; HEXE itself needs an interactive terminal and stops with `needs an interactive terminal (stdin and stdout must be a TTY)` otherwise.

## Result

`hexe --version` prints `hexe 0.3.0` and `hexe --example` opens the example project. You are ready for [your first ten minutes](/docs/get-started/first-10-minutes).

## Other ways to build

**Without installing.** In a checkout, `cargo build --release` writes the binary to `target/release/hexe`:

```sh
cargo build --release
./target/release/hexe --version
```

**With the build script.** `scripts/build-release.sh` builds a small release binary into `dist/hexe-<commit>` and links it as `dist/hexe`:

```sh
scripts/build-release.sh
```

| Option | What it does |
|---|---|
| `--ref <ref>` | Build that branch or commit from a clean export, not the files in your checkout. |
| `--out <dir>` | Write the binary there instead of `dist/`. |
| `--smallest` | Optimise for size over speed. The file name ends in `-small`. |
| `--jobs <n>` | Parallel compiler jobs (default 2). |
| `--features <list>` | Extra Cargo features, comma separated. |

**With extra render backends.** The default build has one optional feature, `native-clipboard`. You can add backends for the Render view at build time: `render-chromium`, `render-pdf-hayro` or `render-ratatui-image` (this one needs Rust 1.90 or newer).

```sh
cargo install --path crates/hexe-tui --features render-chromium
```

**The Oracle server.** The workspace has a second program, `hexe-oracle`, a server for out-of-band interactions that you host yourself. It is not built by the commands above:

```sh
cargo build --release -p hexe-oracle
```

The binary is `target/release/hexe-oracle`. See [Oracle server](/docs/guides/tools/oracle-server).

**Continuous integration.** For contributors: the repository's CI workflow (format, lints, tests, the minimum Rust version and supply-chain checks) runs only when started by hand from the GitHub Actions tab.

## Optional: man page and desktop entry

`cargo install` installs only the binary. Two extra files are in the repository; copy them yourself from a checkout. `PREFIX` is where you install, for example `~/.local` or `/usr/local`.

1. Read the man page without installing it:

   ```sh
   man ./docs/hexe.1
   ```

2. Install it:

   ```sh
   install -Dm644 docs/hexe.1 "$PREFIX/share/man/man1/hexe.1"
   ```

   The man page is out of date: it still says version 0.1.0 and does not describe `hexe launch`. `hexe --help` and the [command line reference](/docs/reference/cli) are current.

3. Install the desktop entry, so HEXE appears in your desktop's application menu:

   ```sh
   install -Dm644 crates/hexe-tui/assets/hexe.desktop "$PREFIX/share/applications/hexe.desktop"
   ```

   The entry is named HEXE and runs `hexe launch`, which opens HEXE in its own kitty, Ghostty, WezTerm or Konsole window (window class `hexe`).

## Where files live

On Linux:

| What | Where |
|---|---|
| The program | `~/.cargo/bin/hexe` (with `cargo install`) |
| Your settings: `config.toml`, `keymap.toml`, `theme.toml` | `~/.config/hexe/` |
| Data: the CA (`ca/`), projects (`projects/`, `temporary/`), `recent-projects.toml`, `tutorial.toml`, `logs/`, `crash/` | `~/.local/state/hexe/` (`$XDG_STATE_HOME/hexe`) |
| Terminal configs written by `hexe launch` | `~/.cache/hexe/term/` |

On macOS the config directory is `~/Library/Application Support/hexe/`; on Windows it is `%APPDATA%\hexe\config\`. `hexe --help` prints the defaults of your machine. `--config-dir` and `--data-dir` move them: see [Start HEXE from the command line](/docs/guides/workspace/command-line).

HEXE can drive external tools if they are installed: `nmap`, `ffuf`, `subfinder`, `nxc`, `sslscan` and `swaks`. HEXE does not install them; it finds them on your `PATH` when you run them.

## Next

- [Your first ten minutes](/docs/get-started/first-10-minutes)
- [A tour of the interface](/docs/get-started/interface-tour)

<!-- covers: install.source, install.cargo-path, install.cargo-git, install.build-script, install.features, install.msrv, install.manpage, install.desktop, install.oracle-bin, install.ci, install.version, man.page, cli.version -->
