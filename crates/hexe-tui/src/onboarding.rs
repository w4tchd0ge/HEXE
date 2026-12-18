//! First-run walkthrough (J3, `docs/ux/onboarding.md`): four steps shown
//! once after the project is chosen, and again from the palette or the
//! help overlay.
//!
//! 1. **Authorized use**: a statement the user acknowledges. The
//!    acknowledgement is what is remembered (`[startup] walkthrough_seen`,
//!    written through the J5 queue); closing before it shows the
//!    walkthrough again at the next start.
//! 2. **Trust the CA**: where the certificate file is and how to trust it,
//!    per browser and per OS, as copyable commands. hexe never runs them
//!    and never touches a trust store.
//! 3. **Proxy settings**: the listener address, and `http://hexe/cert` to
//!    download the CA through the proxy.
//! 4. **Check**: passive. It shows what the proxy has seen this session
//!    (a request, an HTTPS request, a refused handshake); hexe makes no
//!    connection of its own.
//!
//! This module is the state and the content (pure, testable); drawing is
//! [`crate::ui::onboarding`]. Input reaches it only as [`Action`]s: the
//! overlay reads keys through the bare `[global]` context (`Enter` next,
//! `Esc` close, `Tab` platform, `Ctrl+C` copy) plus a few unbound keys
//! (`←`/`→`, `1`–`4`, `c`); every control is a [`WalkCmd`] button.

use crate::action::{Action, ScrollDir};
use crate::hit::HitTarget;
use crate::keymap::chord::Key;

pub mod colours;
pub mod terminal;

/// A step of the walkthrough.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Step {
    /// The authorized-use statement.
    Authorized,
    /// Trusting the CA certificate.
    TrustCa,
    /// Pointing a browser at the proxy.
    Proxy,
    /// What the proxy has seen.
    Check,
}

impl Step {
    /// Every step, in order.
    pub const ALL: [Step; 4] = [Step::Authorized, Step::TrustCa, Step::Proxy, Step::Check];

    /// Name in the step strip.
    pub fn title(self) -> &'static str {
        match self {
            Step::Authorized => "Authorized use",
            Step::TrustCa => "Trust the CA",
            Step::Proxy => "Proxy settings",
            Step::Check => "Check",
        }
    }

    /// Zero-based position.
    pub fn index(self) -> usize {
        match self {
            Step::Authorized => 0,
            Step::TrustCa => 1,
            Step::Proxy => 2,
            Step::Check => 3,
        }
    }

    fn at(i: usize) -> Option<Step> {
        Self::ALL.get(i).copied()
    }
}

/// Where the CA is trusted: one tab of step 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Platform {
    /// Firefox's own store (any OS).
    Firefox,
    /// Chrome, Chromium and Edge on Linux (the NSS database).
    ChromeLinux,
    /// Debian and Ubuntu system store.
    Debian,
    /// Fedora, RHEL and Arch system store (p11-kit).
    Fedora,
    /// The macOS keychain.
    MacOs,
    /// The Windows certificate store.
    Windows,
}

impl Platform {
    /// Every tab, in order.
    pub const ALL: [Platform; 6] = [
        Platform::Firefox,
        Platform::ChromeLinux,
        Platform::Debian,
        Platform::Fedora,
        Platform::MacOs,
        Platform::Windows,
    ];

    /// Tab label.
    pub fn title(self) -> &'static str {
        match self {
            Platform::Firefox => "Firefox",
            Platform::ChromeLinux => "Chrome (Linux)",
            Platform::Debian => "Debian/Ubuntu",
            Platform::Fedora => "Fedora/Arch",
            Platform::MacOs => "macOS",
            Platform::Windows => "Windows",
        }
    }

    /// The tab shown first on this OS: the browser most likely to need
    /// its own store on Linux, the system store elsewhere.
    pub fn for_this_os() -> Platform {
        if cfg!(target_os = "macos") {
            Platform::MacOs
        } else if cfg!(windows) {
            Platform::Windows
        } else {
            Platform::Firefox
        }
    }

    fn index(self) -> usize {
        Self::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }

    fn step(self, forward: bool) -> Platform {
        let n = Self::ALL.len();
        let i = if forward {
            (self.index() + 1) % n
        } else {
            (self.index() + n - 1) % n
        };
        Self::ALL.get(i).copied().unwrap_or(self)
    }
}

/// A walkthrough control (buttons, the step strip, platform tabs). Only
/// [`WalkCmd::Open`] is bindable; the rest carry the overlay's mouse
/// paths and are handled only while it is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WalkCmd {
    /// Open the walkthrough (palette, help).
    Open,
    /// Next step; on step 1 it acknowledges the statement.
    Next,
    /// Previous step.
    Back,
    /// Go to a step (after the acknowledgement).
    Go(Step),
    /// Show a platform's instructions.
    Platform(Platform),
    /// Copy what the step offers (commands, the proxy address).
    Copy,
    /// Open HEXE's own browser instead of setting one up (playtest B4;
    /// the certificate and proxy steps): closes the walkthrough and runs
    /// `browser.launch`.
    Browser,
    /// Close the walkthrough.
    Close,
}

impl WalkCmd {
    /// Every bindable command, in palette order.
    pub fn all() -> Vec<WalkCmd> {
        vec![WalkCmd::Open]
    }

    /// Keymap id, title and category.
    pub fn meta(&self) -> (&'static str, &'static str, crate::action::Category) {
        use crate::action::Category as C;
        match self {
            WalkCmd::Open => (
                "app.walkthrough",
                "First-run walkthrough: trust the CA, set up the proxy",
                C::App,
            ),
            WalkCmd::Next => ("walkthrough.next", "Next step", C::Mouse),
            WalkCmd::Back => ("walkthrough.back", "Previous step", C::Mouse),
            WalkCmd::Go(_) => ("walkthrough.go", "Go to step", C::Mouse),
            WalkCmd::Platform(_) => ("walkthrough.platform", "Show platform", C::Mouse),
            WalkCmd::Copy => ("walkthrough.copy", "Copy", C::Mouse),
            WalkCmd::Browser => ("walkthrough.browser", "Open HEXE's browser", C::Mouse),
            WalkCmd::Close => ("walkthrough.close", "Close walkthrough", C::Mouse),
        }
    }
}

/// What the proxy has seen this session, for the Check step. Fed from
/// engine notices; never from a request of hexe's own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProxySeen {
    /// Host of the first request through the proxy (any scheme).
    pub first: Option<String>,
    /// Host of the first HTTPS request decrypted by the proxy.
    pub https: Option<String>,
    /// Client TLS handshakes refused (the browser does not trust the CA).
    pub refused: u64,
    /// `refused` when the last HTTPS request was seen: refusals after it
    /// are news.
    pub refused_before_https: u64,
}

impl ProxySeen {
    /// Records a request that came through the proxy.
    pub fn request(&mut self, host: &str, https: bool) {
        let host = clean_host(host);
        if self.first.is_none() {
            self.first = Some(host.clone());
        }
        if https {
            if self.https.is_none() {
                self.https = Some(host);
            }
            self.refused_before_https = self.refused;
        }
    }

    /// Records a client TLS handshake the proxy lost.
    pub fn refused(&mut self) {
        self.refused = self.refused.saturating_add(1);
    }

    /// Refusals since the last HTTPS request got through.
    pub fn refused_lately(&self) -> u64 {
        self.refused.saturating_sub(self.refused_before_https)
    }
}

/// `host` safe to show: hidden characters as `·`, at most 60 characters.
fn clean_host(host: &str) -> String {
    host.chars()
        .take(60)
        .map(|c| {
            if hexe_core::http::display::is_hidden_char(c) || c.is_control() {
                '·'
            } else {
                c
            }
        })
        .collect()
}

/// The proxy listener as the Check step reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listener {
    /// Not reported yet.
    Starting,
    /// Accepting connections.
    Running,
    /// Not listening, and why.
    Stopped(String),
}

/// Whether HEXE's own browser can be offered before the manual setup
/// (playtest B4): the tutorial's last card and the certificate and proxy
/// steps lead with it, or say why it is not there.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum BrowserOffer {
    /// Not looked for yet (no engine): offered; the launch says more.
    #[default]
    Unknown,
    /// A browser HEXE can start was found.
    Available,
    /// None can be started: why, in a few words.
    Unavailable(String),
}

impl BrowserOffer {
    /// True unless a look found no browser to start.
    pub fn offered(&self) -> bool {
        !matches!(self, BrowserOffer::Unavailable(_))
    }
}

/// The offer line that leads the certificate and proxy steps.
fn browser_offer_block(offer: &BrowserOffer) -> Block {
    match offer {
        BrowserOffer::Unavailable(why) => Block::Note(format!(
            "HEXE's own browser is not available here ({why}). Set up your own browser:"
        )),
        _ => Block::Text(
            "HEXE's own browser needs no setup: b opens it. Or set up your own:".to_owned(),
        ),
    }
}

/// The live facts the content is built from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// The CA certificate file (absolute), once the engine reported it.
    pub ca_file: Option<String>,
    /// The listener address (`127.0.0.1:8080`).
    pub listener: String,
    /// The listener state.
    pub run: Listener,
    /// What the proxy has seen.
    pub seen: ProxySeen,
    /// Whether HEXE's own browser is offered first (playtest B4).
    pub browser: BrowserOffer,
}

/// One piece of a step's body, before wrapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// A paragraph, word-wrapped.
    Text(String),
    /// A dimmer paragraph (asides, undo hints).
    Note(String),
    /// A label and a value on one row (`CA file  ~/…/hexe-ca-cert.pem`).
    Field(&'static str, String),
    /// A command, shown exactly (wrapped, never cut) and copied by Copy.
    Command(String),
    /// A status row of the Check step.
    Status(Mark, &'static str, String),
    /// An empty row.
    Blank,
}

/// The mark of a Check status row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// Done: `✓`.
    Ok,
    /// Waiting: `…`.
    Wait,
    /// Something to fix: `✗`.
    Bad,
}

/// `s` quoted for a POSIX shell and for fish: as is when it needs no
/// quoting, else runs of ordinary characters in single quotes with `'` and
/// `\` escaped between them (`'it'\''s'`). fish reads `\'` and `\\` even
/// inside single quotes, so neither ever appears inside them; no empty
/// `''` is emitted either (zsh's `RC_QUOTES` reads it as a quote).
pub fn sh_quote(s: &str) -> String {
    let plain = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+:,@%~".contains(c))
        && !s.starts_with('~');
    if plain {
        return s.to_owned();
    }
    if s.is_empty() {
        return "''".to_owned();
    }
    let mut out = String::with_capacity(s.len() + 2);
    let mut open = false;
    for c in s.chars() {
        if c == '\'' || c == '\\' {
            if open {
                out.push('\'');
                open = false;
            }
            out.push('\\');
            out.push(c);
        } else {
            if !open {
                out.push('\'');
                open = true;
            }
            out.push(c);
        }
    }
    if open {
        out.push('\'');
    }
    out
}

/// True if `s` needs no quoting on Windows (PowerShell and cmd.exe).
fn win_plain(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "\\/:._-".contains(c))
}

/// `s` quoted for PowerShell: as is when plain, else a single-quoted
/// literal (no `$(…)`, `$var` or backtick expansion, which double quotes
/// would do), every character PowerShell reads as a single quote (`'` and
/// the typographic `‘ ’ ‚ ‛`) doubled.
pub fn ps_quote(s: &str) -> String {
    if win_plain(s) {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}') {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// `s` quoted for cmd.exe, or `None` when cmd.exe cannot take it safely:
/// `%` (and `!` under delayed expansion) expand even inside double quotes,
/// and a `"` would end them.
pub fn cmd_quote(s: &str) -> Option<String> {
    if s.is_empty() || s.chars().any(|c| c.is_control() || "%!\"".contains(c)) {
        return None;
    }
    if win_plain(s) {
        Some(s.to_owned())
    } else {
        Some(format!("\"{s}\""))
    }
}

/// Name of the file `http://hexe/cert` downloads.
pub const DOWNLOADED: &str = "hexe-ca.pem";

/// True if `platform`'s commands run on this machine (so they name the
/// CA file here); the others name the downloaded file.
fn local(platform: Platform) -> bool {
    match platform {
        Platform::Firefox => true,
        Platform::ChromeLinux | Platform::Debian | Platform::Fedora => {
            cfg!(unix) && !cfg!(target_os = "macos")
        }
        Platform::MacOs => cfg!(target_os = "macos"),
        Platform::Windows => cfg!(windows),
    }
}

/// True if `platform`'s commands name the CA file here: they run here
/// and its path is fit for a command line (no control characters, which
/// a paste hands to the shell's line editor before any quoting counts).
fn names_local_file(platform: Platform, facts: &Facts) -> bool {
    local(platform)
        && facts
            .ca_file
            .as_deref()
            .is_some_and(|f| !f.chars().any(char::is_control))
}

/// The CA file `platform`'s commands name, never readable as an option.
fn ca_file(platform: Platform, facts: &Facts) -> String {
    let file = match &facts.ca_file {
        Some(f) if names_local_file(platform, facts) => f.as_str(),
        _ => DOWNLOADED,
    };
    if file.starts_with('-') {
        format!("./{file}")
    } else {
        file.to_owned()
    }
}

/// The CA file as `platform`'s commands name it, quoted for its shell.
fn ca_arg(platform: Platform, facts: &Facts) -> String {
    let file = ca_file(platform, facts);
    if platform == Platform::Windows {
        ps_quote(&file)
    } else {
        sh_quote(&file)
    }
}

/// Firefox's profile directory on this OS, for the certutil line.
fn firefox_profiles() -> &'static str {
    if cfg!(target_os = "macos") {
        "$HOME/Library/Application Support/Firefox/Profiles/<profile>"
    } else {
        "$HOME/.mozilla/firefox/<profile>"
    }
}

/// The commands of `platform`, in order (what Copy copies).
pub fn commands(platform: Platform, facts: &Facts) -> Vec<String> {
    let ca = ca_arg(platform, facts);
    match platform {
        Platform::Firefox => {
            if cfg!(windows) {
                Vec::new()
            } else {
                vec![format!(
                    "certutil -A -n 'hexe CA' -t C,, -i {ca} -d sql:\"{}\"",
                    firefox_profiles()
                )]
            }
        }
        Platform::ChromeLinux => vec![format!(
            "certutil -A -n 'hexe CA' -t C,, -i {ca} -d sql:\"$HOME/.pki/nssdb\""
        )],
        Platform::Debian => vec![
            format!("sudo cp {ca} /usr/local/share/ca-certificates/hexe-ca.crt"),
            "sudo update-ca-certificates".to_owned(),
        ],
        Platform::Fedora => vec![format!("sudo trust anchor --store {ca}")],
        Platform::MacOs => vec![format!(
            "security add-trusted-cert -r trustRoot -k ~/Library/Keychains/login.keychain-db {ca}"
        )],
        Platform::Windows => vec![format!(
            "Import-Certificate -FilePath {ca} -CertStoreLocation Cert:\\CurrentUser\\Root"
        )],
    }
}

/// Who trusts the CA once `platform`'s steps are done, and the reminder
/// to remove it (J3 UX review #1): whoever holds hexe's CA key can read
/// what trusts it.
pub fn caution(platform: Platform) -> &'static str {
    match platform {
        Platform::Firefox => {
            "Trust it only in a Firefox profile kept for testing, and remove it \
             after testing: whoever holds hexe's CA key can read its HTTPS."
        }
        Platform::ChromeLinux => {
            "~/.pki/nssdb is shared by every Chrome and Chromium profile of this \
             user: all of them trust it. Remove it after testing."
        }
        Platform::Debian | Platform::Fedora => {
            "System-wide: every user and tool on this machine trusts it. Remove \
             it after testing."
        }
        Platform::MacOs => {
            "User-wide: every app that uses your keychain trusts it. Remove it \
             after testing."
        }
        Platform::Windows => {
            "User-wide: Edge, Chrome and every app using the Windows store trust \
             it. Remove it after testing."
        }
    }
}

/// Step 2's platform text around its commands.
fn platform_blocks(platform: Platform, facts: &Facts) -> Vec<Block> {
    let cmds = commands(platform, facts).into_iter().map(Block::Command);
    let downloaded = if names_local_file(platform, facts) {
        None
    } else {
        Some(Block::Note(format!(
            "{DOWNLOADED} is the file http://hexe/cert downloads on that machine."
        )))
    };
    let mut out = Vec::new();
    match platform {
        Platform::Firefox => {
            out.push(Block::Text(
                "Firefox keeps its own store. Settings › Privacy & Security › \
                 Certificates › View Certificates › Authorities › Import…, pick the \
                 file, tick \"Trust this CA to identify websites\"."
                    .to_owned(),
            ));
            if !cfg!(windows) {
                out.push(Block::Text(
                    "Or with NSS certutil, Firefox closed, <profile> your test profile:".to_owned(),
                ));
            }
            out.extend(cmds);
            if !cfg!(windows) {
                out.push(Block::Note(format!(
                    "Undo: certutil -D -n 'hexe CA' -d sql:\"{}\"",
                    firefox_profiles()
                )));
            }
        }
        Platform::ChromeLinux => {
            out.push(Block::Text(
                "On Linux, Chrome, Chromium and Edge read the NSS database in \
                 ~/.pki/nssdb (or Settings › Privacy and security › Security › \
                 Manage certificates):"
                    .to_owned(),
            ));
            out.extend(cmds);
            out.push(Block::Note(
                "Undo: certutil -D -n 'hexe CA' -d sql:\"$HOME/.pki/nssdb\"".to_owned(),
            ));
            out.push(Block::Note(
                "certutil is in libnss3-tools (Debian) or nss-tools (Fedora). \
                 On macOS and Windows, Chrome uses the system store."
                    .to_owned(),
            ));
        }
        Platform::Debian => {
            out.push(Block::Text(
                "The system store serves curl, wget, Python and most command-line \
                 tools; Firefox and Chrome on Linux do not read it."
                    .to_owned(),
            ));
            out.extend(cmds);
            out.push(Block::Note(
                "Undo: sudo rm /usr/local/share/ca-certificates/hexe-ca.crt, then \
                 sudo update-ca-certificates --fresh"
                    .to_owned(),
            ));
        }
        Platform::Fedora => {
            out.push(Block::Text(
                "The system store (p11-kit) serves curl and most command-line tools:".to_owned(),
            ));
            out.extend(cmds);
            out.push(Block::Note(format!(
                "Or copy it to /etc/pki/ca-trust/source/anchors/ and run sudo \
                 update-ca-trust. Undo: sudo trust anchor --remove {}",
                ca_arg(platform, facts)
            )));
        }
        Platform::MacOs => {
            out.push(Block::Text(
                "Safari and Chrome use the keychain (or Keychain Access: import \
                 into login, then Trust › Always Trust). macOS asks for your password:"
                    .to_owned(),
            ));
            out.extend(cmds);
            out.push(Block::Note(format!(
                "Undo: security remove-trusted-cert {}, then delete the \
                 certificate from the login keychain (Keychain Access).",
                ca_arg(platform, facts)
            )));
        }
        Platform::Windows => {
            out.push(Block::Text(
                "Edge and Chrome use the current user's Trusted Root store \
                 (PowerShell; Windows asks to confirm):"
                    .to_owned(),
            ));
            out.extend(cmds);
            // cmd.exe expands `%` even in quotes: no line for such a path.
            if let Some(file) = cmd_quote(&ca_file(platform, facts)) {
                out.push(Block::Note(format!(
                    "Or in cmd.exe: certutil -user -addstore Root {file}"
                )));
            }
            // By the file's thumbprint: only this CA goes, whatever its name.
            out.push(Block::Note(format!(
                "Undo: Remove-Item ('Cert:\\CurrentUser\\Root\\' + \
                 (Get-PfxCertificate -FilePath {}).Thumbprint)",
                ca_arg(platform, facts)
            )));
        }
    }
    out.extend(downloaded);
    out
}

/// The address a browser on this machine uses for the listener: an
/// unspecified bind (`0.0.0.0`, `::`) is reached on loopback.
pub fn browser_address(listener: &str) -> String {
    match listener.parse::<std::net::SocketAddr>() {
        Ok(a) if a.ip().is_unspecified() => {
            let ip = if a.is_ipv4() { "127.0.0.1" } else { "[::1]" };
            format!("{ip}:{}", a.port())
        }
        Ok(a) => a.to_string(),
        Err(_) => listener.to_owned(),
    }
}

/// Host and port of `browser_address`, for the proxy fields.
fn host_port(addr: &str) -> (String, String) {
    match addr.rsplit_once(':') {
        Some((h, p)) => (h.trim_matches(['[', ']']).to_owned(), p.to_owned()),
        None => (addr.to_owned(), String::new()),
    }
}

/// The body of `step` for `facts`; `acknowledged` says how step 1 reads.
pub fn content(step: Step, platform: Platform, facts: &Facts, acknowledged: bool) -> Vec<Block> {
    match step {
        Step::Authorized => {
            let mut v = vec![
                Block::Text(
                    "hexe intercepts, changes and replays web traffic, and runs \
                     scanners and external tools against the targets you give it."
                        .to_owned(),
                ),
                Block::Blank,
                Block::Text(
                    "Use it only on systems you own or have written permission to \
                     test. Testing anything else may be illegal where you are. hexe \
                     keeps to scope and asks before it runs a tool against a target, \
                     but you are responsible for what you point it at."
                        .to_owned(),
                ),
                Block::Blank,
                Block::Text(
                    "The next steps show how to trust hexe's CA and use its proxy. \
                     hexe never changes a trust store or your proxy settings: you \
                     run the commands yourself."
                        .to_owned(),
                ),
            ];
            if acknowledged {
                v.push(Block::Blank);
                v.push(Block::Status(
                    Mark::Ok,
                    "",
                    "You acknowledged this statement".to_owned(),
                ));
            }
            v
        }
        Step::TrustCa => {
            let file = facts
                .ca_file
                .clone()
                .unwrap_or_else(|| "not created yet (hexe creates it at start)".to_owned());
            // Playtest B4: HEXE's own browser first; the manual way second.
            let mut v = vec![
                browser_offer_block(&facts.browser),
                Block::Field("CA file", file),
                Block::Note(caution(platform).to_owned()),
                Block::Blank,
            ];
            v.extend(platform_blocks(platform, facts));
            v
        }
        // CQ-3: a stopped proxy owns no address to give a browser (another
        // program may hold that port).
        Step::Proxy if matches!(facts.run, Listener::Stopped(_)) => {
            let why = match &facts.run {
                Listener::Stopped(why) => why.as_str(),
                _ => "",
            };
            vec![
                Block::Status(Mark::Bad, "Proxy", format!("stopped ({why})")),
                Block::Note(format!("hexe is not listening on {}.", facts.listener)),
                Block::Blank,
                Block::Text(
                    "Settings › Proxy › Listen address changes the port; port 0 picks a \
                     free port. Restart proxy in the palette retries. The address to \
                     give your browser is shown here once the proxy listens."
                        .to_owned(),
                ),
            ]
        }
        Step::Proxy => {
            let addr = browser_address(&facts.listener);
            let (host, port) = host_port(&addr);
            let mut v = vec![
                browser_offer_block(&facts.browser),
                Block::Field("HTTP proxy", format!("{host} · port {port}")),
                Block::Note(
                    "Use it for HTTPS too. hexe changes no proxy settings itself.".to_owned(),
                ),
                Block::Blank,
                Block::Text(format!(
                    "Firefox: Settings › General › Network Settings › Manual proxy \
                     configuration, HTTP Proxy {host} Port {port}, tick \"Also use \
                     this proxy for HTTPS\"."
                )),
                Block::Text("Chromium, with a profile of its own for testing:".to_owned()),
                Block::Command(format!(
                    "chromium --proxy-server={} --user-data-dir=\"$HOME/.cache/hexe-chromium\"",
                    sh_quote(&addr)
                )),
                Block::Blank,
                Block::Text(
                    "Then download the CA through the proxy at http://hexe/cert \
                     (http://hexe/ says whether the proxy is reached), or use the \
                     file from step 2."
                        .to_owned(),
                ),
            ];
            if addr != facts.listener {
                v.push(Block::Note(format!(
                    "hexe listens on {} (every interface).",
                    facts.listener
                )));
            }
            v
        }
        Step::Check => {
            let seen = &facts.seen;
            let proxy = match &facts.run {
                Listener::Starting => Block::Status(
                    Mark::Wait,
                    "Proxy",
                    format!("starting on {}", facts.listener),
                ),
                Listener::Running => Block::Status(
                    Mark::Ok,
                    "Proxy",
                    format!("listening on {}", facts.listener),
                ),
                Listener::Stopped(why) => Block::Status(
                    Mark::Bad,
                    "Proxy",
                    format!("stopped ({why}) · palette: Restart proxy"),
                ),
            };
            let browser = match &seen.first {
                Some(host) => {
                    Block::Status(Mark::Ok, "Browser", format!("first request seen · {host}"))
                }
                None => Block::Status(
                    Mark::Wait,
                    "Browser",
                    "Waiting for your browser…".to_owned(),
                ),
            };
            let https = match (&seen.https, seen.refused_lately()) {
                (_, n) if n > 0 => Block::Status(
                    Mark::Bad,
                    "HTTPS",
                    format!(
                        "a client refused hexe's certificate{} · trust the CA (step 2)",
                        if n > 1 {
                            format!(" {n} times")
                        } else {
                            String::new()
                        }
                    ),
                ),
                (Some(host), _) => Block::Status(
                    Mark::Ok,
                    "HTTPS",
                    format!("decrypted · {host} · the CA is trusted"),
                ),
                (None, _) => Block::Status(
                    Mark::Wait,
                    "HTTPS",
                    "Waiting for an https:// page".to_owned(),
                ),
            };
            let waiting = seen.first.is_none();
            let mut v = vec![
                Block::Text(
                    "Browse to any site through the proxy. This step only watches: \
                     hexe sends nothing itself."
                        .to_owned(),
                ),
                Block::Blank,
                proxy,
                browser,
                https,
            ];
            if waiting {
                v.push(Block::Note(
                    "Nothing yet? Check the browser's proxy settings (step 3).".to_owned(),
                ));
            }
            v.extend([
                Block::Blank,
                Block::Note(
                    "Requests show up in Traffic. Set the scope in Map › scope \
                     before you test. The palette reopens this walkthrough."
                        .to_owned(),
                ),
            ]);
            v
        }
    }
}

/// What Copy copies on `step`, with what the toast calls it.
pub fn copy_text(step: Step, platform: Platform, facts: &Facts) -> Option<(String, &'static str)> {
    match step {
        Step::Authorized => None,
        Step::TrustCa => {
            let cmds = commands(platform, facts);
            if cmds.is_empty() {
                facts.ca_file.clone().map(|f| (f, "CA file path"))
            } else {
                Some((cmds.join("\n"), "commands"))
            }
        }
        Step::Proxy if matches!(facts.run, Listener::Stopped(_)) => None,
        Step::Proxy => Some((browser_address(&facts.listener), "proxy address")),
        Step::Check => None,
    }
}

/// Result of feeding the walkthrough an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Stay open.
    Open,
    /// Close.
    Close,
    /// The statement was acknowledged now: remember it (stays open).
    Acknowledged,
    /// Copy this text (what the toast calls it).
    Copy(String, &'static str),
    /// Close and run this action (the palette, quit).
    Run(Action),
}

/// The walkthrough overlay's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Walkthrough {
    /// The step shown.
    pub step: Step,
    /// The platform tab of step 2.
    pub platform: Platform,
    /// The statement has been acknowledged (now or before).
    pub acknowledged: bool,
    /// First body line shown.
    pub scroll: usize,
    /// Largest useful `scroll` for the last frame; `usize::MAX` until a
    /// frame was drawn.
    pub max_scroll: usize,
    /// Body rows of the last frame (the page step).
    pub page: usize,
}

impl Walkthrough {
    /// A walkthrough at step 1; `acknowledged` when the statement was
    /// acknowledged before (a reopen).
    pub fn new(acknowledged: bool) -> Self {
        Self {
            step: Step::Authorized,
            platform: Platform::for_this_os(),
            acknowledged,
            scroll: 0,
            max_scroll: usize::MAX,
            page: 10,
        }
    }

    /// Records the last frame's geometry: `lines` body lines in a body
    /// `rows` tall. Clamps the scroll offset to it.
    pub fn laid_out(&mut self, lines: usize, rows: usize) {
        self.page = rows.max(1);
        self.max_scroll = lines.saturating_sub(rows);
        self.scroll = self.scroll.min(self.max_scroll);
    }

    fn scroll_by(&mut self, delta: isize) {
        let cur = isize::try_from(self.scroll).unwrap_or(isize::MAX);
        let max = isize::try_from(self.max_scroll).unwrap_or(isize::MAX);
        self.scroll = usize::try_from(cur.saturating_add(delta).clamp(0, max)).unwrap_or(0);
    }

    fn go(&mut self, step: Step) {
        // Nothing past step 1 before the acknowledgement.
        if step != Step::Authorized && !self.acknowledged {
            return;
        }
        if step != self.step {
            self.step = step;
            self.scroll = 0;
            self.max_scroll = usize::MAX;
        }
    }

    fn platform(&mut self, platform: Platform) {
        if platform != self.platform {
            self.platform = platform;
            self.scroll = 0;
            self.max_scroll = usize::MAX;
        }
    }

    /// Enter / `[ Next ]`: acknowledges on step 1, closes on the last.
    fn next(&mut self) -> Outcome {
        if self.step == Step::Authorized && !self.acknowledged {
            self.acknowledged = true;
            self.go(Step::TrustCa);
            return Outcome::Acknowledged;
        }
        match Step::at(self.step.index() + 1) {
            Some(s) => {
                self.go(s);
                Outcome::Open
            }
            None => Outcome::Close,
        }
    }

    fn back(&mut self) {
        if let Some(i) = self.step.index().checked_sub(1) {
            if let Some(s) = Step::at(i) {
                self.go(s);
            }
        }
    }

    fn command(&mut self, cmd: WalkCmd, facts: &Facts) -> Outcome {
        match cmd {
            WalkCmd::Open => {}
            WalkCmd::Next => return self.next(),
            WalkCmd::Back => self.back(),
            WalkCmd::Go(s) => self.go(s),
            WalkCmd::Platform(p) => {
                if self.step == Step::TrustCa {
                    self.platform(p);
                }
            }
            WalkCmd::Copy => {
                if let Some((text, what)) = copy_text(self.step, self.platform, facts) {
                    return Outcome::Copy(text, what);
                }
            }
            WalkCmd::Browser => {
                if self.offers_browser(facts) {
                    return Outcome::Run(Action::Browser(
                        crate::tools::jobs::browser::BrowserCmd::Launch,
                    ));
                }
            }
            WalkCmd::Close => return Outcome::Close,
        }
        Outcome::Open
    }

    /// True on the steps that set a browser up by hand, once the
    /// statement is acknowledged and while HEXE's own browser can be
    /// offered instead (playtest B4).
    pub fn offers_browser(&self, facts: &Facts) -> bool {
        self.acknowledged
            && matches!(self.step, Step::TrustCa | Step::Proxy)
            && facts.browser.offered()
    }

    /// Handles an action while the walkthrough is open; it traps
    /// everything. `scroll_lines` is the wheel step.
    pub fn handle(&mut self, action: &Action, facts: &Facts, scroll_lines: u16) -> Outcome {
        let wheel = isize::try_from(scroll_lines).unwrap_or(1).max(1);
        let page = isize::try_from(self.page.saturating_sub(1).max(1)).unwrap_or(1);
        match action {
            Action::Walkthrough(cmd) => return self.command(*cmd, facts),
            Action::Confirm => return self.next(),
            Action::Cancel => return Outcome::Close,
            Action::CommandPalette | Action::Quit => return Outcome::Run(action.clone()),
            Action::FocusNext | Action::FocusPrev if self.step == Step::TrustCa => {
                let forward = *action == Action::FocusNext;
                self.platform(self.platform.step(forward));
            }
            Action::Copy => return self.command(WalkCmd::Copy, facts),
            Action::ScrollUp => self.scroll_by(-1),
            Action::ScrollDown => self.scroll_by(1),
            Action::PageUp => self.scroll_by(-page),
            Action::PageDown => self.scroll_by(page),
            Action::ScrollTop => self.scroll = 0,
            Action::ScrollBottom => self.scroll = self.max_scroll,
            // A3: the body's scroll bar.
            Action::ScrollTo { offset, .. } => self.scroll = (*offset).min(self.max_scroll),
            Action::Key(chord) if !(chord.mods.ctrl || chord.mods.alt || chord.mods.super_) => {
                match chord.key {
                    Key::Right => return self.next_unless_last(),
                    Key::Left | Key::Backspace => self.back(),
                    Key::Up => self.scroll_by(-1),
                    Key::Down => self.scroll_by(1),
                    Key::PageUp => self.scroll_by(-page),
                    Key::PageDown => self.scroll_by(page),
                    Key::Home => self.scroll = 0,
                    Key::End => self.scroll = self.max_scroll,
                    Key::Char('c' | 'C' | 'y') => return self.command(WalkCmd::Copy, facts),
                    Key::Char('b' | 'B') => return self.command(WalkCmd::Browser, facts),
                    Key::Char(d @ '1'..='4') => {
                        let i = d.to_digit(10).and_then(|n| usize::try_from(n).ok());
                        if let Some(s) = i.and_then(|i| Step::at(i.saturating_sub(1))) {
                            self.go(s);
                        }
                    }
                    _ => {}
                }
            }
            Action::Scroll { at, dir } if at.target != Some(HitTarget::Backdrop) => match dir {
                ScrollDir::Up => self.scroll_by(-wheel),
                ScrollDir::Down => self.scroll_by(wheel),
                ScrollDir::Left | ScrollDir::Right => {}
            },
            // A click outside does nothing: a walkthrough lost to a stray
            // click would be a nuisance (Esc and [ Close ] close it).
            _ => {}
        }
        Outcome::Open
    }

    /// `→`: the next step, but never closes (only Enter and Done do) and
    /// never acknowledges (that takes Enter or the button).
    fn next_unless_last(&mut self) -> Outcome {
        if self.step == Step::Authorized && !self.acknowledged {
            return Outcome::Open;
        }
        if let Some(s) = Step::at(self.step.index() + 1) {
            self.go(s);
        }
        Outcome::Open
    }
}

#[cfg(test)]
mod tests;
