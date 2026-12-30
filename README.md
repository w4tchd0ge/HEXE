# HEXE

**A web security workbench that lives in your terminal.** Intercept, replay, fuzz and scan web traffic with keyboard and mouse. Free and open source, written in Rust.

[**Download**](https://github.com/w4tchd0ge/HEXE/releases/latest) · [Website](https://www.hexe-proxy.com) · [Docs](https://www.hexe-proxy.com/docs) · [Report a bug](https://github.com/w4tchd0ge/HEXE/issues)

![A short tour of HEXE: traffic, a request sent again, and a scan that finds an injection](docs/media/tour.gif)

> **Use HEXE only on systems you own or are allowed to test.** You are responsible for every request you send.

## Try it in two minutes

1. Install HEXE with [Homebrew](https://brew.sh) on macOS or Linux:

   ```sh
   brew install w4tchd0ge/hexe/hexe
   ```

   Or download the file for your system from the [latest release](https://github.com/w4tchd0ge/HEXE/releases/latest), unpack it and use `./hexe` below.

2. Start the example project. It runs a small demo shop on your own machine, so there is no setup and nothing leaves your computer:

   ```sh
   hexe --example
   ```

Press `?` for help, `Ctrl+Shift+P` for every command, or `Ctrl+G` to go to another view.

| System | File ends in |
|---|---|
| Linux x86_64 | `x86_64-unknown-linux-gnu.tar.gz` |
| Linux x86_64, with all optional renderers | `x86_64-unknown-linux-gnu-full.tar.gz` |
| Linux ARM64 | `aarch64-unknown-linux-gnu.tar.gz` |
| macOS, Apple Silicon | `aarch64-apple-darwin.tar.gz` |
| macOS, Intel | `x86_64-apple-darwin.tar.gz` |
| Windows x86_64 | `x86_64-pc-windows-msvc.zip` |

The files are unsigned, so macOS and Windows will warn you. On macOS, install with Homebrew, or run `xattr -d com.apple.quarantine hexe` after a direct download. The macOS versions pass a [short automated test](https://github.com/w4tchd0ge/homebrew-hexe/actions/workflows/mac.yml) on Intel and Apple Silicon Macs. The Windows and Linux ARM64 versions have not been tried on real machines yet. Reports are very welcome, for macOS too.

Or build it yourself with Rust 1.88 or newer and a C compiler:

```sh
cargo install --git https://github.com/w4tchd0ge/HEXE hexe-tui
```

## What it does

### See everything your browser sends

The intercepting proxy records all traffic in one log. Filters show their counts, so you know what is there before you filter.

![Filtering traffic by host and status](docs/media/traffic.gif)

### Stop and change requests on the way

Waiting messages are grouped by kind. Forward or drop a whole group, or let one kind pass from now on.

![Held requests, grouped by kind](docs/media/held.gif)

### Fuzz, and spot the odd one out

Mark a value, pick payloads and run. **Ritual** groups the answers by kind, so the different one stands out.

![A fuzzing run that groups its answers](docs/media/ritual.gif)

### And the rest of the job

- **Recast:** edit a request and send it again, in as many tabs as you like. Vim mode is one `F7` away.
- **Scanner:** passive checks run by themselves. Active checks stay off until you turn them on.
- **Map:** hosts, services, paths and parameters, also from nmap imports.
- **Oracle:** catch DNS, HTTP and SMTP callbacks from a target, with answers you can edit on your own server. Off by default.
- **Jobs:** run nmap, ffuf, subfinder and others from HEXE. It shows the exact command and asks first.
- **Transmuter and Scry:** decode and transform bytes step by step, and compare two messages.
- **Findings:** notes, CVSS 4.0, evidence and Markdown export.

## Use it with your browser

On its first start, HEXE walks you through trusting its certificate and setting your browser's proxy to `127.0.0.1:8080`. It shows the commands but never runs them or changes your settings.

**Trust the certificate only in a browser profile you keep for testing.**

If your terminal keeps some shortcuts for itself, `hexe launch` opens HEXE in its own kitty, Ghostty, WezTerm or Konsole window. See [`hexe launch`](docs/LAUNCH.md).

## Good to know

- **HEXE is young.** Features and keys can still change between versions.
- **Your data stays with you.** Projects, history and the certificate are stored on your machine.
- **Exact bytes.** HEXE shows and sends what was really on the wire, broken requests included.
- **Only open projects from people you trust.** A prepared history file can make HEXE use a lot of memory.
- **Built with AI.** Much of the code was written with Claude, under human direction. More than 14,000 automated tests check every release.

## Documentation

- [Keys](docs/KEYBINDINGS.md) and [settings](docs/CONFIG.md)
- [Install, build options and packaging](docs/PACKAGING.md)
- [How HEXE is built](docs/ARCHITECTURE.md) and [how to contribute](CONTRIBUTING.md)

## License

[Apache-2.0](LICENSE)
