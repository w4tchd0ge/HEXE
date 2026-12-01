# Target tab overhaul: services and actions — design (Phase S)

Status: **S1 built** (`hexe_core::assets`: model, store, nmap XML/gnmap
import, `assets::validate`); **S2 built** (Target › Services:
`tools/target/services/`, UX in `docs/ux/target.md` §15; service menus
gain S3's `Run ▸` and scope rows); **S3 built** (`hexe_core::actions`:
registry, templates, validation, scope gate, confirmations; engine
`EngineHandle::actions`); **S4 built** (`hexe_core::jobs`, Tools tab
Jobs panel, `docs/ux/jobs.md`); **S5 built** (`actions::example_request`,
`actions::replay`, strict `tools::parse_ffuf_json` /
`tools::parse_sslscan_xml`, `assets::{DiscoveredUrl, TlsResult}` filed in
`finish_job`'s transaction, Services URLs/TLS detail and menu rows, UX
`docs/ux/target.md` §15.13); **S6 built** (credential store); **S7
built** (nxc SMB actions, strict best-effort `tools::parse_nxc_smb`,
`assets::{SmbResult, SmbSummary}` in `smb_results` (v5), Services SMB
block and Create finding, `cred_kinds`, UX §15.16); S8 planned. Roadmap items:
`PROJECT_CHECKLIST.md` → Phase S.
Depends on Phase V's project model (V0) and creates findings (V1/V3).

## 1. Summary and motivation

The Target tab today (G1) is a web **Site map** + **Scope**: a tree of
origins and paths built from proxy history (`hexe_core::sitemap::SiteMap`,
`tools/target/`). Infrastructure tests start one step earlier, from an nmap
scan: hosts, open ports, services. Testers then run the same follow-ups by
hand per service (ffuf on every web port, sslscan on every TLS port, nxc on
SMB, swaks on SMTP) and lose track of what ran where.

The overhaul adds an **asset/service view** fed by nmap imports, with
service-aware context actions that run external tools as background jobs,
store every run in the project and feed results back into the tree
(discovered URLs, TLS results, findings).

## 2. Where this fits in the current codebase

| Concern | Today | Consequence |
|---|---|---|
| Target tab | `tools/target/` (G1): strip `Site map` \| `Scope`; `tree::Tree` over `sitemap::SiteMap`; `actions.rs`, `scope.rs`; UX in `docs/ux/target.md`. G1's UX fix round is **in progress**. | Add a third view, **Services**, to the strip (`Site map` \| `Services` \| `Scope`); the Site map stays. HTTP services link to their sitemap origin (`sitemap::Origin`). Start S2 only after G1 is ticked. |
| nmap | `tools::nmap` (G4a): runs `nmap -oX -`, parses with `quick-xml` into `NmapRun { hosts: Vec<NmapHost { state, addresses, hostnames, ports: Vec<NmapPort { protocol, port, state, service, product, version }> }> }`. **Missing:** `tunnel="ssl"`, `extrainfo`, `ostype`, CPE, hostname `type` (PTR/user), `<script>` output, `<hostscript>`, `<os>`, run metadata (start, args), gnmap. | S1 extends the parser (still `quick-xml`, which does not expand DTD entities, plus file/record caps) and adds an optional gnmap parser. Import reads a file; running nmap stays a G4 tool. |
| Tool runner | `tools::{Tool, ToolRunner, CommandSpec, ToolEvent, Captured}`: argv only, no shell, `kill_on_drop`, bounded event channel, 64 MiB capture; `CommandSpec`'s `Display` is the exact, POSIX-quoted command; `presence::detect` (binary + version, off-thread); `GenericToolConfig` (`[tools.<id>]`, placeholders `{target}`/`{host}`, one argv element per template element). | The action registry (S3) generalises `GenericToolConfig`; actions are built on `CommandSpec` + `ToolRunner` + `presence`. **Overlap:** `[tools.*]` keeps working and each entry is surfaced as an action with `match = any` (migration note in CONFIG.md), or is folded into `[[actions]]`. See open questions. |
| Scope guard | `scope::check_tool_target(&dyn TargetPolicy, &ToolTarget) -> Decision` (`Allowed`/`NeedsConfirmation`/`Denied`), `Scope::target_status` (CIDR as ranges), `fuzz_in_authority` refusal. | Every action calls it on the **address actually connected to** and, if a hostname argument is used, on the hostname as well. |
| Jobs UI | `ToolId::Tools` exists; its tab UI (G4-UI) is **not built**; follow-ups G4+/G4-UI (process-group kill, private 0700 temp dir per ffuf run, forwarding task into bounded scrollback). | **S4 subsumes G4-UI:** the Tools tab becomes the **Jobs** panel. G4+ hardening items are prerequisites folded into S4. |
| Menus | E3 `Menu` of `Action`s from `ToolView::context_menu`; `nav.context_menu` (`M-M`) opens it at the caret; disabled rows carry a reason. | Service actions appear in a "Run" submenu built from the registry; missing tools are disabled rows with an install hint (`Tool::install_hint`). Every action also goes into the palette as `target.run:<action-id>` (rule 3). |
| Credentials | None. The interactsh token lives in plain `config.toml` (`[oracle] token`). | New credential store in the OS keychain (`hexe_core::creds`, crate `keyring`); the project stores only references. Also fix the interactsh token as a follow-up (K7). |
| Send to Recast | Rule 9: opens a preloaded tab, never sends. | "Send example request" builds the request and opens a Recast tab; nothing is sent. |

## 3. Data model (`hexe_core::assets`, `<project>/assets.sqlite`)

```text
Host     { id, addresses: Vec<IpAddr>, hostnames: Vec<Hostname { name, source: Ptr|User|Scan|Cert, validated: bool }>,
           os: Option<String>, state, first_seen, last_seen, notes }
Service  { id, host_id, proto: Tcp|Udp|Sctp, port: u16, state,
           name: Option<String> /* nmap service name */, product, version, extrainfo,
           tunnel: Option<Ssl>, cpe: Vec<String>, tls: Option<TlsSummary>,
           scripts: Vec<ScriptOutput { id, output /* capped */ }>,
           first_seen, last_seen }
ImportRecord { id, file_name, sha256, format: NmapXml|Gnmap, nmap_args, started, imported_at,
               counts { hosts_new, hosts_updated, services_new, services_updated } }
Observation  { import_id, service_id, state, product, version }   // per-import history, no data lost
DiscoveredUrl { service_id, url, status, length, words, lines, content_type, redirect, job_id }
JobRecord    { id, action_id, action_version, service_id?, host_id?, argv_redacted: Vec<String>,
               display_command: String, started, ended, exit: Option<i32>, cancelled,
               scope_decision, scope_override: Option<Override { by, at, reason }>,
               output: BlobRef /* zstd, capped */, parsed: Json, truncated: bool }
TlsResult    { job_id, service_id, protocols, ciphers{name, bits, strength}, cert{subject, issuer, not_after, key, sig_alg, self_signed},
               issues: Vec<TlsIssue> }
```

**Merge on re-import:** hosts are keyed by IP address (a host with no address
is keyed by validated hostname); services by `(host, proto, port)`. A
re-import updates fields that changed, appends an `Observation`, records an
`ImportRecord`, and never deletes: a port missing from a later scan is shown
as "not seen in last import". Importing the same file twice (same sha256)
is a no-op with a toast.

## 4. Action registry (`hexe_core::actions`)

```toml
# assets/actions.default.toml (built-ins); users add [[actions]] in config.toml
[[actions]]
id      = "http.ffuf.common"
label   = "ffuf: common paths"
tool    = "ffuf"                      # binary, resolved via presence::detect / [tools.ffuf] path
class   = "active"                    # passive | active | intrusive
match   = { service = ["http", "https", "http-proxy", "http-alt", "ssl/http"], tls = "any" }
args    = ["-u", "{scheme}://{host}:{port}/FUZZ", "-w", "{wordlist}", "-of", "json", "-o", "{output_file}", "-noninteractive"]
output  = "ffuf-json"                 # parser id: ffuf-json | sslscan-xml | nmap-xml | nxc-text | lines | none
wordlist = "common"                   # named wordlist from [wordlists]
```

- **Matching:** service name (nmap `name`, with `tunnel=ssl` adding `ssl/`
  prefix semantics), port list/ranges, proto, TLS (yes/no/any). The menu
  lists matching actions, grouped by class.
- **Templates:** `{host}` (validated hostname, else IP), `{ip}`, `{port}`,
  `{scheme}` (`https` if TLS), `{wordlist}`, `{output_file}` (inside the
  job's private 0700 dir), `{creds.user}`, `{creds.password}`, `{creds.domain}`,
  `{creds.file}` (see §6). A template element becomes **exactly one** argv
  element; placeholders may sit inside an element with a literal prefix
  (`{scheme}://{host}`) but never split or add elements. Unknown
  placeholders are a config error (file:line:col as A5 does).
- **Classes:** `intrusive` (brute force, password spraying, anything that
  writes or can lock accounts) is **never** in the built-in set (test) and
  always confirms, even with "don't ask again".
- **Built-in defaults** (all passive/active):

| Service | Actions (tool) |
|---|---|
| http/https (any port nmap calls http, `ssl/http`) | Send example request to Recast (internal, no network); Run scan profile (H1 scanner when it exists, else disabled with reason); ffuf common/raft-small (`ffuf`); sslscan (`sslscan --xml=-`) for TLS |
| any TLS service | sslscan (`--starttls-*` per service: smtp, ftp, ldap, psql, mysql, rdp, imap, pop3) |
| smb 139/445 | nxc host info (`nxc smb {ip}`), signing check, null session, guest session, share enumeration (optional stored creds) |
| smtp 25/465/587 | banner + STARTTLS (`swaks --quit-after EHLO [-tls]`), open-relay check (`swaks --quit-after RCPT` to an Oracle SMTP payload, so no mail is delivered), user enumeration (`smtp-user-enum` VRFY/EXPN/RCPT, small list) |
| ssh | `nmap -sV -p {port} --script ssh2-enum-algos,ssh-hostkey,ssh-auth-methods {ip}` |
| ftp | nmap `ftp-anon,ftp-syst`; sslscan `--starttls-ftp` |
| ldap | nmap `ldap-rootdse`; sslscan for ldaps / `--starttls-ldap` |
| rdp | nmap `rdp-enum-encryption,rdp-ntlm-info` |
| mssql / mysql / postgres | nmap `ms-sql-info,ms-sql-ntlm-info` / `mysql-info`; sslscan `--starttls-mysql` / `--starttls-psql` |

## 5. Jobs (`hexe_core::jobs`)

`JobManager` on tokio: a global semaphore (`[jobs] max_concurrent`, default 4)
plus a per-host limiter (`per_host_concurrent` default 1, `per_host_min_interval_ms`);
queued → running → done/failed/cancelled. Each job runs a `CommandSpec` via
`ToolRunner` in its own process group (G4+), stdin closed, inherited
environment filtered (drop `HTTP(S)_PROXY` unless the action asks for them),
cwd = private 0700 temp dir that is deleted after the result is stored.
Output streams as `EngineNotice::Job{id, line}` through a forwarding task into
a bounded scrollback (G4-UI); the final capture (≤ 64 MiB, zstd) and parsed
result are written to `JobRecord` in one transaction, linked to host/service.

**Jobs panel** (the Tools tab): table (status, action, target, started,
duration, exit code), live output pane, cancel (`Del`/menu; SIGTERM to the
group, SIGKILL after grace), re-run (re-confirms if scope changed), open
results, "Create finding from this" (Phase V).

## 6. Credentials (`hexe_core::creds`)

- Stored in the OS keychain through `keyring` (Secret Service with the
  pure-Rust crypto feature on Linux, Keychain on macOS, Credential Manager on
  Windows). The project keeps `CredentialRef { id, label, username, domain }`.
- **Never in argv.** A password in argv is readable via `/proc/<pid>/cmdline`
  by other local users and ends up in logs. `{creds.password}` is only
  allowed for tools that can read secrets from a file or env var; the
  runner writes the secret to a 0600 file in the job's private dir
  (`{creds.file}`) or a per-child env var, and deletes it after exit.
  Actions that can only take a password in argv are refused unless the
  user accepts that risk per action (setting, logged). nxc caveat: `-p <path>`
  is read as a password *list* when the path exists, so the one-line 0600
  file works as a single password; documented and tested.
- **As built (S6):** `keyring` 3.6 (Linux: `async-secret-service` +
  `async-io` + `crypto-rust`, i.e. zbus and pure-Rust DH/AES, no libdbus,
  no openssl). References (`CredentialRef { id, label, kind, username,
  domain, key_file, hosts }`, kinds password / NTLM hash / token / key
  file) live in `<project>/credentials.toml` (0600); the keychain account
  is `<project id>/<credential id>` under service `hexe`. No keychain →
  the store is unavailable with the reason; no plaintext and no
  encrypted-file fallback (open question 2: refused; `HEXE_KEYCHAIN=memory`
  exists for testing only). Placeholders `{creds.user}`, `{creds.domain}`,
  `{creds.file}`, `{creds.password}` (only with `secret_in_argv = true`,
  warned every run) and `secret_env = "NAME"`. Secret files are tracked
  and wiped on job end, quit and panic; job directories of a killed
  session are swept at the next start (owner pid file). UI: Target ›
  Credentials (add, edit, delete with confirm, test unlock); the Run ▸ row
  of an action that needs a credential is a submenu of them.
- **Redaction:** the stored argv and display command replace secret values
  with `«cred:<label>»`; job output is scrubbed of the exact secret bytes
  (nxc prints `user:password` on success) **before** scrollback, storage or
  Coven. Credentials are never sent to Coven unless the user explicitly
  includes them (and then only as references, never secret values).

## 7. Threat model

**Attacker:** controls the scanned hosts: PTR records, service banners, NSE
script output, TLS certificate fields, HTTP responses to ffuf; may also hand
the tester a crafted nmap XML file.

| Threat | Mitigation |
|---|---|
| Argument injection via PTR hostname / banner (`-oX /tmp/x`, `--script=…`, `;rm -rf /`) | No shell, ever (`Command` argv only, `CommandSpec::validate`). Every template value is validated **before** substitution: IPs parse as `IpAddr`; hostnames must be strict LDH DNS names (≤253, labels ≤63, no leading `-` in any label, ASCII only after IDNA check); ports `1..=65535`; anything with a leading `-`, whitespace, control chars, NUL, `/`, `\`, `:` (except IPv6 in `{ip}`) or shell metacharacters is rejected → the action is **blocked with a reason**, never run. |
| Hostname steering (PTR name in scope, IP not; name resolves elsewhere at run time) | Scope is checked on the IP connected to **and** on any hostname passed to the tool; PTR-sourced names never bring an IP into scope. Hostnames from nmap are `validated: false` until they pass validation. |
| Terminal injection (ANSI/OSC in banners, script output, cert subjects) | All untrusted text is rendered through the C3 escape model (`\xNN`, no raw control bytes reach the terminal); snapshot tests with ESC/OSC 52 payloads. |
| Malicious nmap XML (billion laughs, huge files, deep nesting) | `quick-xml` does not expand custom entities; import caps (file ≤ 256 MiB, hosts ≤ 65 536, ports per host ≤ 65 536, script output ≤ 64 KiB each); parse off-thread; malformed input → error toast, partial import discarded (one transaction). |
| Running against out-of-scope targets | `check_tool_target` before every run and re-run; `Denied` blocks; `NeedsConfirmation` requires an explicit per-run override in a destructive-style dialog (Cancel default, no accelerator), logged in `JobRecord.scope_override`. |
| Surprise commands | First run of each action per project shows the exact command (`CommandSpec` Display, redacted) with "Don't ask again for this action in this project"; intrusive actions and scope overrides always ask. |
| Credential leakage | §6. |
| Resource exhaustion / runaway tools | Concurrency + per-host limits, capture cap, timeout per action (`timeout_secs`), process-group kill, kill on drop. |
| ffuf hit replay hitting other hosts | Default (L11a): hits are re-requested by hexe itself (`net::Client`, scope-checked per URL and per address connected to, names pinned to the asset host's scanned addresses, no redirects followed, rate-limited, stopped after 5 failures in a row and on shutdown, recorded with history source `ffuf`). Live recording (L11b, opt-in in the run confirm) still never points ffuf's `-replay-proxy` at the intercepting listener: hexe starts a **private, per-job recorder** on an ephemeral `127.0.0.1` port that exists only for that job (`recorder::Recorder`, `-replay-proxy http://127.0.0.1:<port>`; the `{recorder}` marker is hexe's own and skipped by `jobs::vet` only in its exact shape — a user-typed `-replay-proxy` still retargets and is refused). The recorder is confined to the job's single origin (scheme, host, port) and the live scope: a plain-HTTP request off that origin or out of scope is dropped (`RequestDecision::Drop` — never forwarded), and a `CONNECT` to anything but the origin, or out of scope, is refused with the new `ConnectDecision::Refuse` (answered `403`, no tunnel opened, so no bytes — TLS or not — are relayed off-origin). Kept hits are written to history tagged `tool:ffuf`; it never intercepts for the user, never edits traffic, and is torn down when the job ends (and on cancel, quit and panic). Secrets never hit argv (the session goes in the `-request` file, the recorder URL is loopback) and the recorder stores recorded traffic the same as proxy history (masked at read time). |

## 8. Acceptance criteria

- [ ] nmap XML with hostnames `-oX /tmp/x`, `;rm -rf ~`, `--script=evil`, `a\x1b]52;c;…\x07`, `foo bar`, 300-char names → each **action is blocked with a reason**; no process is spawned (test asserts the spawner was not called); the hostname renders escaped.
- [ ] Re-importing an updated scan updates services and appends observations; importing the same file twice changes nothing; import history lists both.
- [ ] gnmap import produces the same hosts/ports as the XML of the same scan (fixture pair).
- [ ] Billion-laughs / 1 GiB / deeply nested XML is rejected within caps, UI responsive.
- [ ] An ffuf run is persisted (argv, output, parsed hits as DiscoveredUrls under the service) and **survives a project reload**.
- [ ] sslscan output is parsed (protocols, ciphers, cert issues); "Create finding from this" on a weak result prefills title, CWE-326/327, asset, evidence (job run).
- [ ] Out-of-scope target: action blocked with a clear message; override requires confirmation and is logged.
- [ ] First run shows the exact command; "don't ask again" is per action per project; intrusive actions always ask.
- [ ] No built-in action is `intrusive` (test over `actions.default.toml`).
- [ ] Missing binary → action greyed out with an install hint; version shown when present.
- [ ] Credentials never appear in stored argv, display command, job output, logs or Coven payloads (test with a canary password echoed by a fake tool).
- [ ] Cancel kills the whole process group; concurrency and per-host limits hold under 50 queued jobs.
- [ ] Context menu by right click **and** by `M-M`; every action in the palette; works at 80×24.

## 9. Milestones

S1 asset model + nmap XML/gnmap import → S2 Services view (tree host → service → URLs/jobs/findings) → S3 action registry + validation + scope gate + first-run confirm → S4 jobs manager + Jobs panel (subsumes G4-UI, folds G4+) → S5 HTTP actions (Recast example, scan profile, ffuf with persistence + optional replay, sslscan + create finding) → S6 credential store (keychain) → S7 SMB actions (nxc) → S8 SMTP actions + remaining defaults (ssh/ftp/ldap/rdp/db).

## 10. Open questions

1. ~~Fold `[tools.<id>]` into `[[actions]]` (one concept) or keep both with tools surfaced as generic actions?~~ **Decided (S3):** keep both, separate. `[tools.*]` are not surfaced on services; an `[[actions]]` entry may name one as its `tool` (binary, version args, install hint). See CLAUDE.md and `docs/CONFIG.md`.
2. ~~Linux without a Secret Service (headless boxes): refuse stored credentials, or allow session-only in-memory credentials?~~ **Decided (S6):** refuse, with the reason shown; `HEXE_KEYCHAIN=memory` is a testing switch, not a fallback.
3. Wordlists: ship small lists in-repo (licence check, e.g. SecLists is MIT) or only reference user paths?
4. ~~nxc output is human-oriented text; is `--log`/JSON output stable enough to parse, or keep best-effort parsing + raw output?~~ **Decided (S7):** best-effort, strict and capped parsing of stdout (ANSI stripped; banner, login lines, share table by header columns) + raw output always kept. nxc has no JSON output for `smb`; `--log` is the same text.
5. Should services discovered by ffuf/passive traffic (not nmap) also appear in the Services view (e.g. every proxy origin as an HTTP service)?
