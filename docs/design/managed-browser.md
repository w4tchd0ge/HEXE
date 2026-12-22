# Managed browser: design note (Q10)

**Status: approved; steps 1–4 built (Q10, 2026-11-19), Linux only — see "Built and measured" at the end.** Research date 2026-11-18. Every claim about Chromium is marked **V** (verified today against the source or official docs listed in §16) or **U** (UNVERIFIED: from memory or from a secondary source, to be confirmed by the step-1 spike or the egress tests before it is relied on).

## 1. Summary

One action, `browser.launch`, starts a Chromium the tester browses the target with. It is:

- **pre-wired to HEXE's proxy** through its own loopback listener, with loopback proxied too (the demo shop works);
- **trusting HEXE's CA in that profile only**, with no write to any system or user trust store;
- **silent**: flags plus a pre-seeded profile switch off every self-initiated connection, and the listener **refuses whatever is left**, so a setting Chromium renames next year becomes a counted block, not a leak;
- **a normal browsing sandbox**: Chromium's own sandbox on, no debugging port or pipe, extensions off.

Flags alone are not enough (§6). The guarantee is three layers: flags, seeded preferences, and the listener's rule. The tests in §11 assert the result, not the settings.

## 2. What exists and is reused

| Piece | Where | Use here |
|---|---|---|
| Browser discovery, `FORBIDDEN` flags, `check_argv`, namespace wrappers | `render/chromium/args.rs` (`BROWSER_NAMES`, `find_browser`, `FORBIDDEN`, `Isolation`) | lifted to an always-compiled module (§13); the same refusal list applies |
| R5 hardening flags | `args.rs` `FLAGS`, `DISABLED_FEATURES` | the network-silencing subset is reused (§5); the headless/CDP/no-script ones are not |
| Profile seeding | `render/chromium/profile.rs` (`PREFERENCES`, 0700 dir, socket-path cap, `TMPDIR` inside the profile) | same pattern, larger preference set |
| The CA | `cert/mod.rs`: `hexe-ca-key.pem` (0600) and `hexe-ca-cert.pem` in the config `ca/` dir; per-host leaves with **a fresh key each** (`leaf_for`, line 442); chain presented = leaf + CA (`cert_chain`, line 163) | the CA's public key hash; the key file is never read by this feature |
| Proxy listener and self-host | `proxy/mod.rs` (`ProxyConfig::listen`), `proxy/session.rs` (`http://hexe/`, `/cert`) | a second listener; a landing page for the managed browser |
| Scope hooks with a per-listener mode | `scope/hooks.rs` (`ScopeMode::{Operator, AgentCage}`) | a third mode (§8) |
| `listener_port` column | history schema v7 (F1) | tells managed-browser rows apart |
| Argv review and Jobs | `RunConfirm` (`tools/target/run.rs`), `jobs/`, `docs/ux/jobs.md` | the confirm dialog and the running item |
| Egress tests with a sink | `render/chromium/tests.rs` (`Sink`, `skip`) | the test style in §11 |

## 3. User-visible behaviour

Keys are placeholders: no default binding is proposed; the user's keymap pass decides.

| Surface | What it shows |
|---|---|
| Action `browser.launch` | navigation menu, palette, and the Jobs "Run" list. Status-bar hint only while a browser runs |
| Tutorial last card | `[ Open HEXE's browser ]` (primary when a browser is available) next to `[ Set up my browser ]`, which keeps opening the walkthrough at step 2 |
| Walkthrough steps 2 and 3 | one line under the manual steps: `Or let HEXE open a browser that is already set up · {browser.launch}` |
| Example project | the browser opens on the demo shop's real address instead of the landing page |
| Other actions | `browser.close`, `browser.reset_profile` (confirm; refused while it runs), `browser.show` (focus its Jobs row) |

**Confirm dialog** (the argv-review pattern, every launch; §15 question 5):

```
Open HEXE's browser
  Browser   /usr/bin/chromium · Chromium 141.0.7390.54
  Proxy     127.0.0.1:41873 (this browser only)
  Profile   <project>/browser/profile · kept with the project
  Trust     HEXE's CA, in this profile only (key pin) · Chromium shows a flag warning bar
  Outside scope   refused (3 hosts in scope)
  $ /usr/bin/chromium --user-data-dir=… --proxy-server=http://127.0.0.1:41873 …   (full argv, wrapped, never cut)
  [ Launch ]  [ Cancel ]
```

Warnings appear as their own lines: a branded build (§9), an empty scope (§8), no `certutil` (§4).

**While it runs:** one Jobs item `Browser · :41873 · 214 requests · 12 refused`, with the browser's stderr as bounded scrollback. A chip on the proxy status shows the second listener. Refused hosts are listed in the item with `{scope.add_host}` on the selected one.

**Closing:** the user closes the window (job ends `closed`), or `browser.close` / quitting HEXE / closing the project sends SIGTERM to the process group, then SIGKILL after 3 s. HEXE never leaves the browser running: a browser that outlives its listener would keep talking to a dead or reused port.

**Missing browser:** the action stays listed, dimmed, with the reason, and running it shows an honest state instead of a dialog:
`No Chromium found · looked for chromium, chromium-browser, google-chrome, … on PATH · install your distribution's chromium package, or set [browser] binary`. Other reasons use the same line: `Snap/Flatpak build cannot use a profile outside its sandbox`, `version too old (N < minimum)`, `no display (DISPLAY and WAYLAND_DISPLAY unset)`.

## 4. CA trust

### 4.1 Options examined

| Mechanism | Real behaviour today | Verdict |
|---|---|---|
| `--ignore-certificate-errors-spki-list=<base64 SHA-256 of an SPKI>` | **V**: no effect without `--user-data-dir`. **V**: the verifier hashes the SPKI of **every certificate the server presents** (leaf and the rest of the chain) and, on a match, returns OK with a clean certificate status. So pinning **the CA's key** works because HEXE's proxy sends leaf + CA; pinning a leaf cannot work (a fresh key per host). **V**: the flag is in Chromium's bad-flags list, so a warning bar is shown at every start (wording **U**: "You are using an unsupported command-line flag … Stability and security will suffer"). Whether `--test-type` hides it is **U** and it is not used (it changes other behaviour). | **Primary, all platforms** |
| Private NSS database (Linux) | **V**: Chromium on Linux trusts roots added to the NSS shared DB with `certutil -d sql:<dir> -A -t "C,," -n <nick> -i <cert>`. **V**: the directory is `$HOME/.pki/nssdb` if it exists, else `${XDG_DATA_HOME:-$HOME/.local/share}/pki/nssdb` (the default since M146); there is no flag or variable for it. It is **per user, not per profile** — so the only way to scope it is to launch the browser with a private `HOME` (and `XDG_DATA_HOME`) inside the profile. Needs `certutil` (`libnss3-tools` / `nss-tools`). Side effects of a private `HOME` (X11 auth file, fonts, themes, sound) are **U**. | **Linux upgrade** behind the step-5 spike: no warning bar, real path validation |
| Profile certificate store (`chrome://certificate-manager`, Chrome 134+) | **V**: a built-in manager for adding trust exists. Its on-disk format and any non-interactive import are **U**. | not now; revisit |
| Enterprise policy (`CACertificates`, active from M132 per the enabling commit, **U** for the official page) | **V**: Linux policy files live in `/etc/opt/chrome/policies/{managed,recommended}` and `/etc/chromium/policies` (root-only, machine-wide); no per-user or per-profile location is documented. macOS/Windows equivalents are user- or machine-wide (**U**). The browser then shows "Managed by your organization". | **rejected**: needs root, affects the user's own browser |
| System / user trust store (`update-ca-certificates`, login keychain, `CurrentUser\Root`, the user's real `~/.pki/nssdb`) | works, and is what the walkthrough describes for the user's own browser | **never done by HEXE** |
| `--ignore-certificate-errors` | accepts any certificate from anyone | **forbidden** (added to the refusal list) |

### 4.2 Decision

- **All platforms, first build: pin the CA's SPKI.** Reason: verified in the source, no dependency, identical on Linux/macOS/Windows, nothing written outside the profile, and the CA private key is not involved (only `SHA-256(SubjectPublicKeyInfo)` of the CA certificate, base64).
- **Linux, later step: private NSS database when `certutil` is found**, falling back to the pin with the reason shown in the confirm dialog. Reason: removes the warning bar and restores real chain validation.
- **macOS and Windows: the pin only.** Reason: there, user trust anchors come from the OS stores (**V**: keychain, Windows root stores), which HEXE never writes.

**The pin's weakness, and how it is closed.** The check is "does the presented chain *contain* a certificate with this key", not "does the chain validate to it". A server that knows the user's CA certificate could present it and have its own errors ignored. The CA certificate is not secret. So **the managed listener never blind-tunnels**: every TLS connection from this browser ends at HEXE (intercepted, or answered with HEXE's refusal page), and the browser only ever sees chains HEXE minted. This is a code rule with a test (§11 T7), and it is why the managed browser gets its own listener mode rather than the operator's pass-through.

**What the browser shows:** pin mode — the flag warning bar at start, a normal padlock, no interstitial; the certificate viewer shows the HEXE leaf and CA. NSS mode — no bar. Neither shows "Managed by your organization", because no policy is written.

**Never:** a write to a system or user trust store; the CA key leaving HEXE's `ca/` directory or appearing in argv, the profile or the environment; trust that outlives the profile (deleting the profile removes it; the pin lives only in the command line).

## 5. The command line

`<P>` = profile dir, `<port>` = the managed listener's port, `<pin>` = the CA SPKI hash. One `--disable-features` (Chromium keeps only the last one, per `args.rs`).

**Changed by Hexglass (BX2, `docs/design/hexglass.md` §4):** with `[browser] extension = true` (the default) `--disable-extensions` is replaced by one `--disable-extensions-except=<P>/hexglass` + `--load-extension=<P>/hexglass` pair (HEXE's own extension, nothing else; still refused in `extra_flags`), and the bypass list becomes `<-loopback>;127.0.0.1:<bridge port>`. `extension = false` gives the same flags as below (in a slightly different order). Which egress tests were re-run with the extension loaded, and why the others are unaffected: `docs/design/hexglass.md` §4.

**Changed by user extensions (BX-E, 2026-12-15, `docs/design/proposals/playtest-BX-browser-extensions.md`):** the user's allowed unpacked folders are copied into `<P>/extensions/<name>` (hashed while copied; a hash that differs from the one allowed removes the copy and is reported `changed while launching`) and join the **same single pair**: `--disable-extensions-except=<P>/hexglass,<P>/extensions/<a>,…` and `--load-extension=` with the identical list, Hexglass first when on; with `extension = false` the pair lists only the user extensions (the bridge bypass is added only with Hexglass). Chromium keeps one of each flag, so a second pair is never added. `check_managed_argv_with` accepts the pair only when both flags carry the same value and it equals the list built from the launch's allowed names (with or without Hexglass); a name that is not 1–32 of `[A-Za-z0-9_-]`, a repeated name, or a comma in the profile path is refused. `--load-extension` stays refused in `extra_flags`. Refused manifest permissions: `proxy`, `privacy`, `nativeMessaging`, `debugger`, `management`, `certificateProvider`, `enterprise.*` (in `permissions` or `optional_permissions`, strings or object keys).

Egress with a probe extension (MV3 service worker fetching `bg.ext.test` and a direct `127.0.0.1:<sentinel>` every 5 s, an `update_url`, a content script fetching `cs.ext.test`; Chromium 156, headless, 2026-12-19; `crates/hexe-core/src/browser/user_ext_egress_tests.rs`): **T2/T4** idle 8 s and 60 s — every extension request reached the listener (refused there as out of scope or unresolvable), the sentinel saw **0** direct connections, peers were only the listener and the bridge; **T3** WebRTC with the extension: 0 STUN packets (control 10), typing: only the extension's own hosts besides the page; **T10** a `proxy` or `privacy` extension (also optional) is refused and never loaded; run once with the check off, the `proxy` extension's `chrome.proxy.settings` override reached the sentinel **directly** (2 connections, none proxied) — **V** that the refusal is what keeps the guarantee. T0 is the argv/guard unit tests (`args.rs`, `guard.rs`, `user_ext_tests.rs`, `launch.rs`).

| Flag | Why | |
|---|---|---|
| `--user-data-dir=<P>` | never the user's own profile; required for the pin | V |
| `--proxy-server=http://127.0.0.1:<port>` | everything through HEXE; with an HTTP proxy name resolution is deferred to the proxy | V |
| `--proxy-bypass-list=<-loopback>` | subtracts the implicit localhost/link-local bypass, so the demo shop and local targets are proxied | V (exact syntax) |
| `--ignore-certificate-errors-spki-list=<pin>` | §4 (absent in NSS mode) | V |
| `--disable-quic` | QUIC cannot ride an HTTP proxy; never try it | U (also seeded as `net.quic_allowed`) |
| `--force-webrtc-ip-handling-policy=disable_non_proxied_udp` | no WebRTC UDP (STUN/TURN) around the proxy | U (reused from R5) |
| `--no-first-run`, `--no-default-browser-check`, `--disable-search-engine-choice-screen` | no first-run flows or prompts | V (tools flag list) |
| `--disable-background-networking` | extension updates, Safe Browsing, upgrade checks, translate, UMA | V (tools flag list) |
| `--disable-component-update` | component updater (not on-demand installs, QA-1970) | V |
| `--component-updater=url-source=https://update.hexe.invalid/service/update2` | QA-1970: on-demand component installs (Chromium 156 asks for the optimization-guide models manifest, appid `ceofaddefefcbblgcgnibnonglccbfja`, at start and at +60 s; `--disable-component-update` does not cover on-demand installs) name a reserved, never-resolving host instead of `update.googleapis.com`; the listener refuses it as self-traffic, never dialled | V (measured 2026-11-20) |
| `--gaia-url=https://accounts.hexe.invalid/` | QA-1970: the sign-in cookie manager's `ListAccounts` (at start, then +1, +4, +11, +38 s…, despite `signin.allowed = false` and every sign-in feature tried) names a reserved host instead of `accounts.google.com`; refused as self-traffic, never dialled. Side effect: Chromium adds no sign-in headers to Google pages (sign-in is off anyway); a page on `accounts.google.com` stays refused as self-traffic | V (measured 2026-11-20) |
| `--disable-sync` | account sync | V |
| `--disable-domain-reliability` | reliability reports to the vendor | V |
| `--disable-client-side-phishing-detection` | phishing model and pings | V |
| `--metrics-recording-only`, `--disable-breakpad`, `--disable-crash-reporter` | no metrics upload, no crash upload | V / V / U |
| `--disable-field-trial-config`, `--disable-variations-seed-fetch`, `--no-experiments` | no field-trial seed fetch | V |
| `--disable-extensions`, `--disable-component-extensions-with-background-pages`, `--disable-default-apps` | no extensions, no default-app installs | V |
| `--dns-prefetch-disable`, `--no-pings` | no speculative DNS, no `<a ping>` | U / V |
| `--disable-notifications` | no Web Push, so no push-service registration (cost: push cannot be tested; §15 question 7) | V |
| `--password-store=basic`, `--use-mock-keychain` | no desktop keyring or keychain prompt; secrets stay in the profile | V |
| `--no-service-autorun` | no autorun registration | V |
| `--disable-features=Translate,OptimizationHints,MediaRouter,DialMediaRouteProvider,InterestFeedContentSuggestions,AutofillServerCommunication,CertificateTransparencyComponentUpdater,PrivacySandboxSettings4,NetworkTimeServiceQuerying` | translate, hints service, cast discovery (mDNS/SSDP), feed, autofill server, CT component, ad-privacy dialog, network time | V except `NetworkTimeServiceQuerying` (U) |
| start URL `http://hexe/` | HEXE's landing page through the proxy: proves the wiring, names the project and scope mode | — |

**Not carried over from R5** (they belong to a headless renderer): `--headless=new`, `--remote-debugging-pipe`, `--block-new-web-contents`, `--deny-permission-prompts`, `--blink-settings=scriptEnabled=false`, `--mute-audio`, `--hide-scrollbars`, `--disable-gpu`, `--disable-print-preview`, `--force-color-profile`, `--disable-dev-shm-usage`, the black-hole proxy.

**Refused on any argv this feature builds** (`check_argv`): R5's `FORBIDDEN` (sandbox switches, `--remote-debugging-port/-address`, `--disable-web-security`, `--enable-automation`, …) plus `--remote-debugging-pipe`, `--ignore-certificate-errors`, `--load-extension`, `--host-rules`, `--host-resolver-rules`, `--proxy-pac-url`, `--proxy-auto-detect`, `--no-proxy-server`, `--test-type`.

**Environment:** removed — the eight proxy variables, `SSLKEYLOGFILE` (would write TLS secrets), `CHROME_USER_DATA_DIR`, `GOOGLE_API_KEY`. Kept — `DISPLAY`, `WAYLAND_DISPLAY`, `XAUTHORITY`, the session bus (file dialogs). `TMPDIR=<P>/tmp` (R5 QA-544). The singleton-socket path cap (R5 QA-540) is checked before launch.

## 6. What Chromium contacts on its own, and what turns it off

"Layer" says which layer is the real switch. **F** = a flag in §5, **P** = a seeded preference in §7, **L** = only the listener rule (§8) is reliable.

| Surface | Off switch | Layer | |
|---|---|---|---|
| Omnibox suggestions while typing | preference `search.suggest_enabled = false`. **There is no command-line flag.** | **P** | V (name) |
| Omnibox preconnect / prerender / URL prediction | `net.network_prediction_options = 2`, `--dns-prefetch-disable` | **P** | V (name), as R5 QA-511 |
| Default search engine (a typed word + Enter is a navigation the user made) | seeded provider pointing at `http://hexe/search` (HEXE answers "this browser has no search engine") | P, else L | U |
| New-tab page (with the stock default engine it loads vendor content) | home and startup = `http://hexe/`; non-stock default engine gives the local page | P, else L | U |
| Safe Browsing lookups and list updates | `--disable-background-networking`, `safebrowsing.enabled/enhanced = false` | F+P | V flag, U names |
| Component updater, CRLSet, CT log list | `--disable-component-update`, feature off | F | V |
| Variations / field-trial seed | `--disable-variations-seed-fetch`, `--disable-field-trial-config` | F | V |
| Metrics (UMA), crash upload | `--metrics-recording-only`, `--disable-breakpad`; Local State reporting off | F+P | V / U |
| Sync, sign-in, account consistency | `--disable-sync`, `signin.allowed = false` | F+P | V / U |
| Push / cloud messaging | `--disable-notifications`; no extensions | F | U that nothing else registers |
| Translate, spelling service | feature off; `translate.enabled`, `spellcheck.use_spelling_service = false` | F+P | V / U |
| Optimisation hints, autofill server, feed | features off | F | V |
| Domain reliability | `--disable-domain-reliability` | F | V |
| Captive-portal probe and "resolve navigation errors" service | preference `alternate_error_pages.enabled = false`. **No switch exists**; the service reads only this preference. | **P** | V (source), U (exact pref string) |
| Network time | feature off | F | U |
| DNS-over-HTTPS and its probes | Local State `dns_over_https.mode = "off"`, `async_dns.enabled = false`; proxied requests never resolve locally | **P** | V (names) |
| Intranet-redirect probes (random host names at start) | `--disable-background-networking` | F, else L | U |
| WebRTC STUN/TURN over UDP | `webrtc.ip_handling_policy` in **Preferences** (the flag alone does not stop STUN on Chromium 156, QA-1766) | **P** | V (measured) |
| Cast / device discovery (mDNS, SSDP: LAN multicast, not HTTP) | `MediaRouter`, `DialMediaRouteProvider` off | F | V; only the netns of §10 makes it impossible |
| First run, default apps, default-browser check | flags | F | V |
| Privacy-sandbox dialog and calls | feature off + prefs | F+P | V / U |
| Password leak check | `profile.password_manager_leak_detection = false`, saving off | P | U |
| Hyperlink auditing | `--no-pings`, `enable_a_ping = false` | F+P | V |
| The vendor's **separate updater service** on macOS/Windows (not the browser process) | outside this feature; it does not use the browser's proxy | none | stated in the branded-build warning |

**Three findings that shape the design:**

1. **The URL bar is a preference, not a flag.** Suggestions and prediction are switched off only in the profile's `Preferences`. A launcher that passes flags and a fresh profile still sends keystrokes to the default search engine.
2. **Some services have no switch at all** (the captive-portal/navigation-error service: preference only) and Linux policy files are root-only and machine-wide. So the profile must be seeded, and policy is not an option.
3. **Lists age.** Feature and preference names change between Chromium versions, and branded builds add services. Only the listener's rule and the egress tests make "nothing leaves" a property instead of a hope.

## 7. The profile

**Where (decision): per project, `<project>/browser/profile`, mode 0700; a temporary project's profile goes with the project.** Reason: logins and cookies surviving across a test are useful, a project is the engagement boundary, and it is already under the project lock. `[browser] profile = "throwaway"` gives an R5-style temp dir removed when the browser exits (and swept at start like R5's).

- Never the user's own profile: `--user-data-dir` is always set by HEXE and refused in `extra_flags`.
- **One managed browser per project.** A second `browser.launch` focuses the running item (`Browser is already open`). Reason: Chromium's own single-instance hand-off would open a window in the first process and ignore the new flags.
- Project lock: the profile lives inside the locked project, so two HEXE processes cannot share it. The browser inherits no HEXE descriptor (all `O_CLOEXEC`; the lock's explicit unlock from QA-431 covers the fork window).
- A stale `SingletonLock` from a crashed browser is checked (process gone) and removed before launch; a live one refuses the launch with the pid.
- Cleanup: `browser.reset_profile` deletes it. Deleting the project deletes it. Cookies and saved logins in it are engagement data: the note in `docs/CONFIG.md` says so, and it is never committed (already covered by "never commit project files").
- Downloads go to `<P>/downloads` with a prompt (§9).

**Seeding.** Written on creation and **re-asserted before every launch** (read, set the keys below, write atomically; the browser is not running then). If the user switched something on in the browser's settings, the next launch switches it off again and the confirm dialog says `reset 1 browser setting`. Whether Chromium's preference-integrity check resets externally written tracked keys on macOS/Windows is **U** (not enforced on Linux, also **U**); step 1 measures it.

`<P>/Default/Preferences`:

| Key | Value | Why | |
|---|---|---|---|
| `search.suggest_enabled` | `false` | no keystroke leaves | V |
| `net.network_prediction_options` | `2` | no preconnect/prerender | V |
| `alternate_error_pages.enabled` | `false` | no error service, no captive-portal probe | V mechanism, U string |
| `net.quic_allowed` | `false` | no QUIC | V |
| `enable_a_ping` | `false` | no hyperlink auditing | V |
| `browser.promotions_enabled` | `false` | no promotions | V |
| `homepage` / `homepage_is_newtabpage` | `"http://hexe/"` / `false` | no vendor new-tab content | V names |
| `session.restore_on_startup` / `session.startup_urls` | `4` / `["http://hexe/"]` | start on HEXE's page | V names, U value |
| `download.prompt_for_download` / `download.default_directory` | `true` / `<P>/downloads` | downloads stay with the profile | V / U |
| `safebrowsing.enabled`, `safebrowsing.enhanced` | `false` | no lookups | U |
| `signin.allowed`, `signin.allowed_on_next_startup` | `false` | no sign-in | U |
| `translate.enabled`, `spellcheck.use_spelling_service` | `false` | no translate or spelling service | U |
| `credentials_enable_service`, `profile.password_manager_leak_detection`, `autofill.profile_enabled`, `autofill.credit_card_enabled` | `false` | no leak check; no autofill server | U |
| `default_search_provider_data.template_url_data` | a "HEXE (no search)" entry on `http://hexe/search?q={searchTerms}` | a typed word never reaches a search engine | U |
| `privacy_sandbox.*` (topics, fledge, ad measurement) | `false` | no ad-API calls | U |

`<P>/Local State`:

| Key | Value | Why | |
|---|---|---|---|
| `dns_over_https.mode` | `"off"` | no DoH, no DoH probes | V |
| `async_dns.enabled` | `false` | no built-in resolver | V |
| ~~`webrtc.ip_handling_policy`~~ | moved to `Preferences` (QA-1766: in Local State it has no effect) | | V |
| `user_experience_metrics.reporting_enabled` | `false` | no metrics upload | U |
| `background_mode.enabled` | `false` | nothing keeps running after the window closes | U |

**Policy files: none are written, on any platform.** An existing machine policy is left alone and may override the seed; the egress rule still holds.

## 8. The listener: leaks made impossible

**Decision: the managed browser gets its own listener, `127.0.0.1:0` (ephemeral), bound only while it runs.** Reason: it tells this browser's traffic apart with no marker in the traffic. A proxy token was considered and rejected: Chromium ignores credentials in `--proxy-server` and would ask the user (**V**), and a header would have to be injected by the browser.

- Loopback only; a non-loopback address is refused in code (as `apprentice.start` does). Other local processes can reach the port, as they can the main listener; they get the stricter rules below.
- Rows are ordinary `ToolSource::Proxy` rows with `listener_port = <port>`; the Logger gets a `listener:browser` filter term. Intercept, match-and-replace and WebSockets behave as on the main listener.
- New `ScopeMode::ManagedBrowser` in `scope/hooks.rs`. Per request / CONNECT, in order:

| # | Case | Result |
|---|---|---|
| 1 | host `hexe` | HEXE's own pages: landing, `/cert`, `/search` ("no search engine here") |
| 2 | on the **self-traffic list** | refused, counted as `self-traffic`, never dialled — **in scope or not** (2026-11-20) |
| 3 | in project scope | intercepted and recorded as today |
| 4 | out of scope, `block_out_of_scope = true`, and the scope has an include rule or an exclude rule matches | refused, counted, host listed in the Jobs item |
| 5 | out of scope otherwise, incl. **no scope** (no enabled include rule) | forwarded and intercepted (never tunnelled, §4.2), recorded, not held; history's scope filter applies as today |

(HEXE's own listeners and link-local / metadata addresses come before all of these: §12.)

- A refusal of an HTTPS host is answered **inside TLS** with a minted leaf and a fixed 403 page (`Refused by HEXE · <host> is outside this project's scope`), so the user sees why; no upstream socket is opened. The page has fixed text and the host escaped, nothing else reflected. **Pages (playtest D1/D2, 2026-12-12):** the refusal, landing and search pages and the proxy's error pages come from one builder in core (`hexe_core::page`: `Page` = title, cause, `What you can do`, remarks, `Technical details`; `Page::html` writes one self-contained document, inline CSS only, valid under `default-src 'none'; style-src 'unsafe-inline'`; every value is escaped when drawn, so callers pass raw text). Colours are a core-side `PageStyle` of plain RGB triples behind a `SharedPageStyle` handle (`ProxyConfig::pages`, `ListenerOptions::pages`): the TUI fills it from the theme (`theme::page::page_style`; 16-colour and `none` themes take the built-in dark or light look) in `attach_engine` and `rebuild_theme`, and both listeners read it per answer. `page::wants_html` decides HTML or the short text body (fetch metadata first, else `Accept` naming `text/html`; never `CONNECT`). The out-of-scope page names both ways out: Add to scope, and `Settings › Browser › Refuse out of scope` (applies at once).
- The **self-traffic list** is data in core (`browser/self_traffic.txt`, suffix rules): update, variations, Safe Browsing, hints, autofill, push, connectivity-check and download hosts of the browser vendors. Every host name on it is **U** until the positive-control test (§11 T5) has seen it. **The list wins over the scope** (2026-11-20, zero telemetry; before, scope won): the browser's own requests to a listed host (sign-in `ListAccounts`, the component updater) cannot be told from a user's navigation to it — no header or initiator separates them reliably — so a listed host is refused even in scope (and under an include-everything rule), with the block page saying to send it from Recast.
- **Default (recommendation): `block_out_of_scope = true`.** With an empty scope nothing would load, so the rule only takes effect once the project has an include rule; until then the confirm dialog and the landing page say `No scope · everything this browser asks for is proxied and recorded, this machine and the local network too · add a scope rule to narrow it · browser self-traffic, HEXE's own ports and link-local or metadata addresses are refused`. The cost when on: third-party hosts a target page pulls in (CDNs, single sign-on) are refused until added; the refused-hosts list with `{scope.add_host}` is the remedy.
  - **Note, 2026-12-12 (user decision, playtest B2): the default is `false`;
    refusing out of scope is an opt-in** (Settings › Browser › Refuse out of
    scope, applies to a running browser at once). The recommendation above
    was not followed: in the playtest the cost named there (third-party
    hosts a target page pulls in are refused until added) was what the user
    met first. The reasoning stays for whoever turns it on. With the key
    off, rule 4 of the table never fires (an exclude rule refuses nothing
    either) and the launch dialog and landing page say `allowed, not held`,
    naming the switch. Rule 2, HEXE's own listeners and link-local /
    metadata addresses are refused whatever the key says. The `[browser]`
    example in §14 shows the value recommended at the time.

## 9. Which binary

- **Order:** `[browser] binary` if set (a name on `PATH` or an absolute path), else `chromium`, `chromium-browser`, `ungoogled-chromium`, `brave-browser`, `google-chrome`, `google-chrome-stable`, `chrome`, `microsoft-edge`; then the standard application paths on macOS and Windows. Open-source builds first: they have the least vendor surface.
- **Version:** `<binary> --version` (off the UI thread, 2 s cap; that it opens no connection is **U**, asserted by T1). Below the lowest version the egress tests ran against, the launch is refused with the number; above the highest, it runs with `newer than tested`.
- **Branded builds** (Chrome, Edge, Brave): supported with the same profile and one warning line: `Branded build: more background services than Chromium; HEXE refuses their traffic at the proxy. Its separate updater is not covered.`
- **Snap / Flatpak** (resolved path under `/snap/`, `/var/lib/snapd/`, or a Flatpak export): unavailable with the reason. Their confinement cannot see a profile in HEXE's project directory, and a hidden path is not readable by a Snap (**U** in detail; the refusal is the safe default, `[browser] binary` overrides it).
- No display: unavailable (`DISPLAY` and `WAYLAND_DISPLAY` unset), e.g. over SSH.

## 10. Optional hardening: a network namespace (Linux)

R5 runs its Chromium in a namespace with no network at all. Here the browser needs exactly one route: HEXE's listener.

- Shape: `bwrap --unshare-net --die-with-parent … hexe --browser-relay <fd> -- <chromium> …`. The hidden `--browser-relay` mode (same binary, like `--render-worker`) brings the namespace's loopback up, listens on `127.0.0.1:<port>` **inside** it, and forwards each connection over an inherited Unix socket to the managed listener. Nothing else is reachable: no DNS, no UDP, no multicast, no LAN.
- The display still works because Wayland and the X11 file socket are Unix sockets (the X11 *abstract* socket is lost: **U**). Chromium's own sandbox nests inside the wrapper's user namespace, as it already does for R5. Whether bwrap brings loopback up itself is **U**.
- `[browser] isolation = "none" | "netns"`. Recommendation: build it after the basic launch, default `none` until qa-tester has used it on Wayland and X11, then make it the Linux default. Without it, guarantee (a) of §11 holds by test, not by construction.

## 11. Tests that prove "nothing leaves"

`B` = needs a Chromium binary (prints why it skips and passes without one, as R5's do); `N` = also needs a namespace wrapper; `D` = needs a display or `--headless=new` (the test-only builder may add it).

| # | Test | Needs |
|---|---|---|
| T0 | Pure: argv has every §5 flag, none of the refused ones, the pin equals `base64(SHA-256(SPKI))` of a test CA; `extra_flags` rules; preference merge keeps unknown keys and re-asserts ours; non-loopback listener refused; rule table of §8 over a fake scope | — |
| T1 | **Zero direct connections (a).** Launch inside the §10 namespace with a second local sink as the only other listener and a 60 s idle; the sink accepts nothing, and the relay is the only socket the namespace ever connected. Also covers `--version`. | B N |
| T2 | **Startup and idle (b).** A recording proxy double (forwards only to the local origin, records every other request and CONNECT without dialling). Launch on a fresh profile, wait 60 s: the record holds only `http://hexe/` and its favicon. Repeated on a second launch of the same profile. | B D |
| T3 | **Typing (b).** The production instance has no CDP, so typing is driven two ways: (i) a **test-only builder** adds `--remote-debugging-pipe` (refused by `check_argv` outside tests) and drives the browser's own autocomplete through its internal omnibox debug page with `ab`, `abc`, `example.c`, a full URL (that this page runs the real providers is **U**); (ii) qa-tester types in the real URL bar by hand against the same recording double. The record must hold nothing. | B D |
| T4 | **Navigation is still recorded.** Navigate to the local HTTP origin and a loopback target: both appear, proving `<-loopback>` and that the double is not simply deaf. | B D |
| T5 | **Positive control.** The same T2/T3 run with suggestions and prediction switched **on** in the seed must record at least one self-initiated CONNECT (still never dialled). Without this, T2/T3 could pass on a broken harness. Its record also feeds the self-traffic list. | B D |
| T6 | **CA accepted, stores untouched (c).** HTTPS loopback origin through HEXE's real proxy: the page loads with no interstitial (title read over the test pipe). Before/after hashes of `~/.pki/nssdb`, `${XDG_DATA_HOME}/pki/nssdb` and the system bundle are equal; with a throwaway `HOME` nothing appears outside the profile. | B D |
| T7 | **Never tunnelled.** Pass-through on and an out-of-scope HTTPS host: the managed listener returns HEXE's refusal page or an intercepted exchange, never `ConnectDecision::Tunnel`; a hostile origin presenting the CA certificate in its own chain is not reachable directly. Extends `tests/apprentice_cage.rs`'s live-sink style. | — |
| T8 | Lifecycle: quit, project close and a SIGKILL of HEXE (with the wrapper) leave no browser process; `throwaway` profiles are gone; a stale `SingletonLock` is handled. | B |
| T9 | Snapshots: confirm dialog (80×24, 60×16), unavailable states, the Jobs item, the tutorial card. | — |

CI: a job with a distribution Chromium runs the `B` tests; the default jobs run T0, T7, T9.

## 12. Threat model

| Threat | Answer |
|---|---|
| A hostile target page | it runs in Chromium's normal sandbox with site isolation: no sandbox switch is ever weakened (`check_argv`), no debugging port or pipe exists, extensions are off. HEXE reads nothing from the browser but its stderr (bounded, shown as untrusted text) and its proxied traffic (untrusted, as always) |
| The page reaching HEXE itself | the listener is a proxy, not an API; `http://hexe/` serves fixed pages. A page can ask for `http://hexe/cert` (public). **QA-1770 (fix round):** HEXE's own listeners (main proxy configured and bound, MCP server, this listener; a wildcard bind matches every address of the machine) and link-local / cloud-metadata addresses (`169.254.0.0/16`, `fe80::/10`, `fd00:ec2::254`, `100.100.100.200`, `192.0.0.192`, `metadata.google.internal`) are refused **whatever the scope says**; ~~while the scope has no include rule, loopback, `localhost`, RFC 1918, shared address space, unique-local and site-local destinations are refused too (`private-address`)~~ — **superseded 2026-11-20** (user decision below): with no scope this machine and the local network are proxied and recorded like any site; with a scope, the out-of-scope rule decides. The always-refused half is judged on the name at request time **and on every resolved address at connect time** (`ConnectPolicy::Guarded`, peer checked again), so a public name resolving to HEXE's own listener or a link-local / metadata address is refused the same way. A request naming the listener's own address is refused as `own-port`, not served the landing page (QA-1973) |
| Trust wider than intended | the pin is on one command line and one profile; the NSS database is inside the profile's private `HOME`. The user's own browser and system are untouched. The pin's containment weakness is closed by "never tunnelled" (§4.2) |
| Another local user or process | profile 0700; listener on loopback, ephemeral port, bound only while the browser runs; the browser is killed before the listener closes so a reused port never receives its traffic |
| Downloads | saved under `<P>/downloads` after a prompt; HEXE never opens or runs them; they are deleted with the profile |
| The argv as a vector | built in core from typed values; the confirm dialog shows it in full; `extra_flags` come from `config.toml` only, never `project.toml`, so a shared project cannot change the command line |
| Engagement data at rest | the profile holds cookies and saved logins in plain SQLite (`--password-store=basic`). It is protected like the rest of the project directory (0700) and documented as sensitive |
| Mistaking it for R5's Chromium | R5's is headless, script-less, network-less and fed over a pipe; this one is headful, scripts on, networked through HEXE, and has no control channel. They share discovery and the refusal list, never a profile or a process |

## 13. Module layout

Engine ⟂ TUI holds; no new crate (uses `serde_json`, `base64`, `ring`, `tempfile`, `rustix`, all present). `chromiumoxide` is **not** needed: production has no CDP; the `B` tests that drive a page sit behind the existing `render-chromium` feature and reuse its pipe bridge.

```
hexe-core/src/chromium/        always compiled; lifted from render/chromium/args.rs (which re-exports):
  locate.rs                    BROWSER_NAMES, find_browser, search_path, version parse, snap/flatpak detection
  guard.rs                     FORBIDDEN (+ managed additions), check_argv, Isolation
hexe-core/src/browser/
  mod.rs                       BrowserSpec (binary, port, profile, trust, extras) -> Launch plan; Unavailable(Why)
  args.rs                      the §5 flags and features; extra_flags rules
  profile.rs                   location, 0700, seed/merge of Preferences and Local State, SingletonLock, reset, sweep
  trust.rs                     CA SPKI hash (new CertAuthority::spki_sha256); NSS database via certutil (step 5)
  policy.rs                    the §8 rule table; self_traffic.txt; refusal page
  process.rs                   spawn, process group, stderr drain, terminate
  relay.rs                     --browser-relay (step 6)
hexe-core/src/scope/hooks.rs   ScopeMode::ManagedBrowser
hexe-tui/src/engine/browser.rs EngineHandle::{browser_plan, browser_launch, browser_close, browser_reset}; second listener; EngineNotice::Browser
hexe-tui/src/…                 Action::Browser(BrowserCmd), Category::Proxy; confirm overlay; Jobs item; tutorial/walkthrough lines
```

## 14. Config keys (proposal)

```toml
[browser]
binary = ""                  # "" = search (§9); a name or an absolute path
profile = "project"          # "project" | "throwaway"
ca_trust = "auto"            # "auto" (NSS where it works, else pin) | "pin"
block_out_of_scope = true    # §8; no effect while the scope has no include rule
isolation = "none"           # "none" | "netns" (Linux)
extra_flags = []             # appended; see below
extra_disable_features = []  # merged into the single --disable-features
```

`extra_flags` rules — stricter than "config is trusted as written", because one flag can undo the guarantee: refused are the §5 refusal list, every flag HEXE owns (`--user-data-dir`, `--proxy-*`, `--ignore-certificate-errors*`, `--disable-features`, `--enable-features`), and anything that is not a `--flag[=value]`. A refused entry blocks the launch with the entry named (it is not silently dropped). All keys are global only; none is read from `project.toml`.

## 15. Open questions for the user

1. **CA trust: ship the key pin first and add the private NSS database later?** The pin is verified and works everywhere but shows Chromium's flag warning bar on every start. *Recommendation: yes — pin in the first build, NSS as the Linux upgrade once the spike confirms a private `HOME` has no ugly side effects.*
2. **Profile per project, kept?** *Recommendation: yes (`project`); `throwaway` as the option.*
3. **Refuse everything out of scope by default?** *Recommendation: yes, effective once the scope has an include rule; browser self-traffic is refused always.* The cost is third-party hosts a target page needs.
4. **Branded builds: support with a warning, or refuse?** *Recommendation: support with the warning, prefer open-source builds in the search order.*
5. **Confirm every launch, or only the first per session?** *Recommendation: every launch; it is rare and the argv is the contract.*
6. **Network namespace: build it, and make it the Linux default later?** *Recommendation: build as step 6, default off until tested on Wayland and X11.*
7. **Web Push off (`--disable-notifications`)?** It prevents push-service registration but makes push untestable. *Recommendation: off by default; an opt-out through `extra_flags` is not possible, so add a key only if asked.*
8. **Platforms for the first build?** *Recommendation: Linux first; macOS and Windows after the Linux egress tests are green (their preference-integrity behaviour is unverified).*
9. **A typed word with no search engine** lands on HEXE's "no search engine here" page. *Recommendation: keep; never offer a real engine.*

## 16. Build plan (reviewable steps)

1. **Spike, no product code:** on current Chromium, measure the U rows — seeded keys honoured, the T5 positive control's record, the warning-bar wording, private-`HOME` side effects. Update this note's marks.
2. Core `chromium::{locate, guard}` lifted from R5 (no behaviour change, R5 tests green); `browser::{args, profile, trust(pin)}` with T0.
3. `ScopeMode::ManagedBrowser`, the second listener, refusal page, self-traffic list; T7 and the rule tests.
4. Engine + TUI: plan, confirm dialog, Jobs item, unavailable states, close/reset, tutorial and walkthrough lines; T9; T2–T6, T8 behind a browser. UX spec `docs/ux/browser.md` first.
5. Linux NSS trust (`certutil`), `ca_trust = "auto"`.
6. `--browser-relay` and `isolation = "netns"`; T1.
7. macOS, then Windows: discovery paths, process handling, the preference-integrity answer.

## Sources (read 2026-11-18)

- SPKI pin semantics: `services/network/ignore_errors_cert_verifier.cc`, `services/network/public/cpp/network_switches.cc` — https://raw.githubusercontent.com/chromium/chromium/main/services/network/ignore_errors_cert_verifier.cc , https://raw.githubusercontent.com/chromium/chromium/main/services/network/public/cpp/network_switches.cc
- Warning bar list: https://raw.githubusercontent.com/chromium/chromium/main/chrome/browser/ui/startup/bad_flags_prompt.cc
- Proxy switches, `<-loopback>`, proxy credentials: https://chromium.googlesource.com/chromium/src/+/HEAD/net/docs/proxy.md
- Linux NSS database and `certutil`: https://chromium.googlesource.com/chromium/src/+/HEAD/docs/linux/cert_management.md , https://raw.githubusercontent.com/chromium/chromium/main/crypto/nss_util.cc
- Platform trust stores, certificate manager: https://chromium.googlesource.com/chromium/src/+/main/net/data/ssl/chrome_root_store/faq.md
- Linux policy locations: https://www.chromium.org/administrators/linux-quick-start/
- Certificate policies enabled in M132 (commit): https://chromium.googlesource.com/chromium/src/+/8ad702834af1f55d217f88f62833f122a2a61608
- Variations switches: https://raw.githubusercontent.com/chromium/chromium/main/components/variations/variations_switches.cc
- Captive-portal service gate: https://raw.githubusercontent.com/chromium/chromium/main/components/captive_portal/content/captive_portal_service.cc
- Preference names: https://raw.githubusercontent.com/chromium/chromium/main/chrome/common/pref_names.h (first 100 000 characters read)
- Flag meanings (secondary, maintained by the Chrome tooling team): https://raw.githubusercontent.com/GoogleChrome/chrome-launcher/main/docs/chrome-flags-for-tools.md
- Not reachable today: `chrome/common/chrome_switches.cc` (404 at both mirrors), the official policy page for `CACertificates`.

## Decided by the user (2026-11-18)

- **A new certificate authority per project, pinned to the managed browser.**
  Each project gets its own CA key pair, created with the project. The
  managed browser is launched with that project's CA key pinned (the
  `--ignore-certificate-errors-spki-list` hash is computed per project at
  launch; nothing is baked into a binary, so the pin always matches the open
  project). Consequences to build:
  - the managed browser's **own listener signs leaves with the project CA**;
    the main proxy listener keeps HEXE's user-level CA, so a browser the user
    set up by hand keeps working across projects;
  - the project CA private key lives with the project's secrets (0600, never
    exported, never committed; keychain where available), and a temporary
    project's CA is deleted with it;
  - a pin from one project never validates another project's traffic, so a
    leaked or copied project directory does not expose other engagements;
  - the leaf cache is per CA.
- **The binary is a Chromium already installed on the machine** (user,
  2026-11-18, clarifying "shipped"): HEXE neither bundles nor downloads a
  browser. It therefore has to cope with different versions and branded
  builds (question 4: supported, with a warning; open-source builds first in
  the search order). The per-project pin is passed at launch to whichever
  binary is found.
- Questions 1 (pin first), 4 (branded builds supported) are settled by the
  above. Questions 2, 3, 5–9 keep the note's recommendations unless the user
  says otherwise.

## Built and measured (Q10, 2026-11-19; Chromium 156.0.8078.79, Debian 13, headless)

- **Module layout as built:** `hexe_core::browser::{trust, listener, policy,
  guard, locate, args, profile, launch, process}` (the R5 `render/chromium`
  module is untouched; `guard::FORBIDDEN` duplicates its list rather than
  lifting it — a follow-up). Project CA in `<project>/browser/ca/` (0700,
  both PEMs 0600), profile in `<project>/browser/profile`.
- **Launcher scripts:** Debian's `/usr/bin/chromium` sources
  `/etc/chromium.d/*`, which adds `--enable-remote-extensions` and
  `--load-extension=…`; HEXE starts `/usr/lib/chromium/chromium` directly so
  the confirmed argv is the real one (a warning line says so).
- **Seeded keys:** every §7 key survived a run unchanged (no integrity
  reset on Linux), and the seeded "HEXE (no search)" provider became the
  default (`default_search_provider.guid` names it). **Corrected:**
  `privacy_sandbox.m1.*` are dropped by Chromium 156 — not seeded (the
  feature switch stays). Not checked: macOS/Windows integrity.
- **Positive control (T5):** a stock profile with no silencing flags made
  `accounts.google.com` (×3), `update.googleapis.com` (×2),
  `clients2.google.com` (network time) and `redirector.gvt1.com` CONNECTs
  within 8 s, all refused, none dialled.
- **QA-1970 follow-up (2026-11-20):** no flag or `--disable-features`
  entry stops the two calls below (tried: the optimization-guide manifest
  broker / model execution / target prediction / prediction-model
  component delivery / on-device model download features, bound-session
  credentials, device-bound sessions). With `--gaia-url` and the
  updater's `url-source` pointed at `*.hexe.invalid` (on the self-traffic
  list), 90 s idle headless named **no vendor host at all**: 5 ×
  `accounts.hexe.invalid/ListAccounts` and 2 × `update.hexe.invalid`
  POSTs, all refused by the listener, none dialled, the browser's sockets
  to the listener only. The attempts themselves cannot be switched off
  without patching Chromium; the listener stays the backstop. A
  visible-window re-run was not possible (the forwarded X display was gone
  at the time); the earlier visible-window test (QA-1970) saw the same two
  calls as headless.
- **With every flag and the seed (T2, before QA-1970):** `accounts.google.com` and one
  `update.googleapis.com` component-update POST still appear (so
  `--disable-component-update`, `--disable-background-networking` and
  `signin.allowed = false` do not silence them in 156; `--allow-browser-signin=false`
  did not either) — refused as self-traffic. Over 8 s and 60 s idle nothing
  else; the browser's 10 processes' sockets connected only to the listener
  (`/proc` accounting). Network time, variations, Safe Browsing,
  optimisation hints and translate made no request.
- **Pin (T6):** a local HTTPS origin loads through the listener with the
  project pin and no interstitial; another project's pin does not load it;
  user/system trust stores byte-identical before and after.
- **Not measured here:** omnibox typing (T3, no CDP in production and no
  display; for qa-tester by hand), the warning-bar wording, private-`HOME`
  side effects (NSS step), the netns relay (§10).

## Decided by the user (2026-11-20)

- **No scope drops nothing for scope reasons; only the Apprentice is caged
  by an empty scope.** Verbatim: "make it so that the built in browser
  doesnt get dropped on out of scope if there is no scope. No scope should
  only drop requests from tier 2 apprentice". This **reverses QA-1770's
  `private-address` refusal**. "No scope" = no **enabled include** rule
  (`Scope::is_empty`; a scope whose include rules are all disabled is no
  scope too); exclude rules still bind (an excluded host is refused,
  `excluded`, whatever `block_out_of_scope` says: user decision 2026-12-13,
  QA-2904; its page names the rule and says the switch does not matter). With no scope everything the browser asks for —
  public hosts, loopback, `localhost`, the LAN — is proxied and recorded as
  on the main proxy. **Always refused, scope or no scope** (safety, not
  scope): HEXE's own listeners (main proxy, MCP, this listener's own
  address), link-local and cloud-metadata addresses, also when a name
  resolves to one (connect-time guard), the browser's own background
  services (the self-traffic list, which now also wins over the scope:
  zero telemetry), and in the example project everything but the demo shop
  (its client guard is kept and asked first). The listener stays
  loopback-bound. The Apprentice's Tier-2 cage is unchanged and strict
  (`ScopeMode::AgentCage`: nothing is in scope without an include rule), so
  with no scope every agent send is dropped and every agent `CONNECT`
  refused.
