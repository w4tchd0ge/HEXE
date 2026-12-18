//! What an edited command may not do (L5 "Edit command…", QA review).
//!
//! An edit is typed by the user, but it is also stored in `project.toml`
//! (`[settings.actions.edited]`) and so travels with a shared project: it
//! is untrusted input. [`ActionDef::with_args`](super::ActionDef::with_args)
//! checks the template rules; this module adds what an edit must never
//! add to a command (a definition in the user's own `config.toml` may):
//!
//! - **Arguments that run commands, read local files or write outside the
//!   job directory**, per tool: ffuf `-input-cmd`/`-config`/`-request`/
//!   `-od`/`-debug-log`, nmap `-iL`/`-iR`/`--datadir`/`--script <path>`/
//!   `-oN <file>`, nxc `-x`/`-X`/`--put-file`, swaks `--pipe`, sslscan
//!   `--targets`, … with the abbreviations their option parsers accept
//!   (nmap, Getopt::Long, argparse). Every comma-separated part of ffuf's
//!   `-w` must be `{wordlist}[:KEYWORD]` (ffuf splits on `,`), `-U` exactly
//!   `{wordlist}`, ffuf's `-o` exactly `{output_file}`, nmap's
//!   `-oX`/sslscan's `--xml` `-`.
//! - **Local paths and `@file`** anywhere new (`/…`, `~…`, `./…`, `../…`,
//!   `C:\…`, `file:`): a wordlist is chosen from `[wordlists]`, a file
//!   argument belongs in an `[[actions]]` entry.
//! - **Scripts that make an action intrusive or reach other hosts** (nmap
//!   `--script`): any category (`default` and `safe` included: they hold
//!   intrusive, `broadcast` and `external` scripts), patterns (`http-*`),
//!   names with intrusive markers (`brute`, `dos`, `vuln`, `exec`, …) or
//!   reaching elsewhere (`broadcast-*`, `targets-*`, `whois-*`, …),
//!   `--script-args newtargets`, `-sC`/`-A`. Items the definition names
//!   stay usable.
//!
//! [`typed_hosts`] then finds every host the rendered edit names (URLs,
//! bare addresses, CIDR blocks, names) so each one is scope-checked;
//! a host that cannot be read unambiguously (`%65vil.test`, `127.1`,
//! `0x7f000001`, a `\` in an authority) refuses the edit.
//! [`ffuf_keyword_in_host`] refuses a wordlist keyword in `-u`'s scheme
//! or authority (each word would be a host no scope check sees).
//!
//! Rules are picked by the tool id and the binary's file name, followed
//! through symlinks and matched by a known name inside it
//! (`ffuf_2.1.0_linux_amd64`); a renamed *copy* of a tool gets only the
//! generic rules.
//!
//! This is a list of known flags, not a proof; an edited run also always
//! shows its exact command first and never offers "don't ask again".

use crate::tools::ToolTarget;

/// The names whose rules apply to an action (QA L5 minor): its tool id
/// and, when it differs, the file name of the binary it runs (without a
/// `.exe`), so a user tool that points at ffuf gets ffuf's rules.
///
/// L5 re-review: the binary is also followed through symlinks (a
/// `~/bin/f -> ffuf` link), and a file name that *contains* a known tool's
/// name (`ffuf_2.1.0_linux_amd64`, `netexec`, `nmap-7.95`) gets that
/// tool's rules too. A renamed *copy* is still not recognised (see the
/// module docs). `program` is only given off the UI thread (the
/// symlink lookup reads the filesystem).
pub(crate) fn rule_names(tool: &str, program: Option<&std::path::Path>) -> Vec<String> {
    fn stem(p: &std::path::Path) -> Option<String> {
        p.file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.strip_suffix(".exe").unwrap_or(n).to_ascii_lowercase())
    }
    fn push(name: String, out: &mut Vec<String>) {
        if !out.contains(&name) {
            out.push(name);
        }
    }
    let mut out = vec![tool.to_owned()];
    let mut names: Vec<String> = Vec::new();
    if let Some(p) = program {
        names.extend(stem(p));
        // Bounded: one `realpath`, and only when a binary was found.
        if let Ok(real) = std::fs::canonicalize(p) {
            names.extend(stem(&real));
        }
    }
    for n in names {
        if let Some(known) = known_tool(&n) {
            push(known.to_owned(), &mut out);
        }
        push(n, &mut out);
    }
    out
}

/// The tool whose rules a binary named `name` gets: the first known
/// tool whose name (or alias) `name` contains.
fn known_tool(name: &str) -> Option<&'static str> {
    const KNOWN: [(&str, &str); 8] = [
        ("smtp-user-enum", "smtp-user-enum"),
        ("sslscan", "sslscan"),
        ("swaks", "swaks"),
        ("ffuf", "ffuf"),
        ("nmap", "nmap"),
        ("netexec", "nxc"),
        ("crackmapexec", "nxc"),
        ("nxc", "nxc"),
    ];
    KNOWN
        .iter()
        .find(|(alias, _)| name.contains(alias))
        .map(|(_, tool)| *tool)
}

/// A refusal: the argument at fault (from 0), if one is, and why.
pub(super) type Refusal = (Option<usize>, String);

const LOCAL_FILE: &str = "an edited command cannot name a local file (choose wordlists in \
     Settings › Wordlists; put file arguments in an [[actions]] entry in config.toml)";

/// `(flag, why)` an edit may not add, per tool. Flags are written without
/// dashes.
fn denied_flags(tool: &str) -> &'static [(&'static str, &'static str)] {
    match tool {
        "ffuf" => &[
            ("input-cmd", "runs a shell command"),
            ("input-shell", "runs a shell command"),
            ("config", "reads its options from a file"),
            ("request", "reads the request (and its target) from a file"),
            ("od", "writes every response to a directory"),
            ("debug-log", "writes a file"),
            ("scraperfile", "reads a file"),
            ("cc", "reads a client certificate file"),
            ("ck", "reads a client key file"),
        ],
        "nmap" => &[
            ("iL", "reads its targets from a file"),
            ("iR", "scans random hosts"),
            ("excludefile", "reads a file"),
            ("resume", "reads a file"),
            ("script-args-file", "reads a file"),
            ("datadir", "loads scripts and data from a directory"),
            ("servicedb", "reads a file"),
            ("versiondb", "reads a file"),
            ("stylesheet", "names a file"),
            ("script-updatedb", "rewrites nmap's script database"),
            ("oN", "writes a file"),
            ("oG", "writes a file"),
            ("oA", "writes files"),
            ("oS", "writes a file"),
            ("oM", "writes a file"),
            ("oJ", "writes a file"),
            ("A", "runs the default scripts, some of them intrusive"),
        ],
        "nxc" => &[
            ("x", "runs a command on the target"),
            ("X", "runs a command on the target"),
            ("put-file", "uploads a local file"),
            ("get-file", "downloads to a local file"),
            ("M", "runs a module"),
            ("module", "runs a module"),
            ("sam", "dumps credentials"),
            ("lsa", "dumps credentials"),
            ("ntds", "dumps credentials"),
            ("dpapi", "dumps credentials"),
            ("exec-method", "runs a command on the target"),
        ],
        "swaks" => &[
            ("pipe", "runs a local command"),
            ("socket", "connects to a local socket"),
            ("attach", "reads a local file"),
        ],
        "sslscan" => &[("targets", "reads its targets from a file")],
        // PT-G2.3: the Run a tool form's Raw arguments reach subfinder.
        "subfinder" => &[
            ("dL", "reads its domains from a file"),
            ("list", "reads its domains from a file"),
            ("o", "writes a file"),
            ("output", "writes a file"),
            ("oD", "writes files to a directory"),
            ("output-dir", "writes files to a directory"),
            ("config", "reads its options from a file"),
            ("pc", "reads its provider keys from a file"),
            ("provider-config", "reads its provider keys from a file"),
            ("rL", "reads its resolvers from a file"),
            ("rlist", "reads its resolvers from a file"),
            ("up", "updates the subfinder binary"),
            ("update", "updates the subfinder binary"),
        ],
        "smtp-user-enum" => &[("T", "reads its targets from a file")],
        _ => &[],
    }
}

/// Exact option names of tools whose parsers accept abbreviations that
/// also begin a denied option's name (`--script` begins
/// `--script-args-file`): they are not abbreviations.
fn exact_options(tool: &str) -> &'static [&'static str] {
    match tool {
        "nmap" => &[
            "script",
            "script-args",
            "script-help",
            "script-trace",
            "script-timeout",
            "data",
            "data-string",
            "data-length",
            "version",
            "version-intensity",
            "version-light",
            "version-all",
            "version-trace",
            "exclude",
            "reason",
            "osscan-limit",
            "osscan-guess",
        ],
        _ => &[],
    }
}

/// Whether `tool`'s option parser accepts unambiguous abbreviations of
/// long options (nmap's getopt_long_only, Perl Getopt::Long, Python
/// argparse); Go's `flag` (ffuf) and sslscan do not.
fn abbreviates(tool: &str) -> bool {
    matches!(tool, "nmap" | "nxc" | "swaks")
}

/// nmap options that take their value attached (`-oNfile`, `-iLhosts`).
const NMAP_ATTACHED: [&str; 8] = ["oN", "oG", "oA", "oS", "oM", "oJ", "iL", "iR"];

/// nmap script categories (and `all`) that make a run intrusive.
const INTRUSIVE_SCRIPTS: [&str; 8] = [
    "all",
    "brute",
    "dos",
    "exploit",
    "fuzzer",
    "intrusive",
    "malware",
    "vuln",
];

/// nmap's script categories: naming one runs every script in it, some
/// intrusive (`default`, `discovery`, `auth`), some reaching hosts other
/// than the target (`broadcast`, `external`; even `safe` holds both).
const SCRIPT_CATEGORIES: [&str; 15] = [
    "all",
    "auth",
    "broadcast",
    "brute",
    "default",
    "discovery",
    "dos",
    "exploit",
    "external",
    "fuzzer",
    "intrusive",
    "malware",
    "safe",
    "version",
    "vuln",
];

/// Parts of NSE script names that mark a script as intrusive (brute
/// force, denial of service, exploits, command execution, uploads).
const INTRUSIVE_SCRIPT_PARTS: [&str; 15] = [
    "brute",
    "dos",
    "slowloris",
    "flood",
    "exploit",
    "vuln",
    "fuzz",
    "backdoor",
    "cmdshell",
    "psexec",
    "shellshock",
    "exec",
    "injection",
    "http-put",
    "upload",
];

/// Prefixes of NSE scripts that reach hosts other than the target: the
/// local network (`broadcast-*`, `targets-*`, `lltd-`, `llmnr-`) or
/// third-party services (`whois-*`, `asn-query`, `ip-geolocation-*`, …).
const ELSEWHERE_SCRIPT_PREFIXES: [&str; 14] = [
    "broadcast-",
    "targets-",
    "lltd-",
    "llmnr-",
    "whois-",
    "asn-query",
    "ip-geolocation-",
    "shodan-",
    "hostmap-",
    "dns-blacklist",
    "http-virustotal",
    "http-google-malware",
    "http-robtex-",
    "http-xssed",
];

/// The `--script` items the definition itself names (lower case).
fn original_scripts(original: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for (i, a) in original.iter().enumerate() {
        let value = match flag_parts(a) {
            Some(("script", Some(v))) => Some(v),
            Some(("script", None)) => original.get(i + 1).map(String::as_str),
            _ => None,
        };
        for s in value.unwrap_or_default().split(',') {
            out.push(s.trim().trim_start_matches('+').to_ascii_lowercase());
        }
    }
    out
}

/// Why an edit may not add the `--script` item `s` (lower case, not in
/// the definition). L5 re-review: names are matched against known
/// markers, so this is a deny-list like the rest of this module; an
/// action that needs such scripts belongs in an `[[actions]]` entry.
fn script_refusal(s: &str) -> Option<&'static str> {
    if s.contains(['*', '?', '[', ']']) {
        return Some(
            "a script pattern runs scripts you did not pick: name each script from nmap's database",
        );
    }
    if SCRIPT_CATEGORIES.contains(&s) {
        return Some(
            "a script category runs scripts you did not pick (some intrusive, some reaching other hosts): name each script",
        );
    }
    if ELSEWHERE_SCRIPT_PREFIXES.iter().any(|p| s.starts_with(p)) {
        return Some(
            "this script reaches hosts other than the target: not allowed in an edited command",
        );
    }
    if INTRUSIVE_SCRIPT_PARTS.iter().any(|p| s.contains(p)) {
        return Some(
            "this script would make the action intrusive: define an [[actions]] entry with class = \"intrusive\"",
        );
    }
    None
}

/// A flag element split into its name and inline value (`--x=v`).
fn flag_parts(element: &str) -> Option<(&str, Option<&str>)> {
    let body = element
        .strip_prefix("--")
        .or_else(|| element.strip_prefix('-'))?;
    if body.is_empty() {
        return None;
    }
    Some(match body.split_once('=') {
        Some((n, v)) => (n, Some(v)),
        None => (body, None),
    })
}

/// Whether `s` names a local file (or a file to read, `@file`).
fn names_local_file(s: &str) -> bool {
    let s = s.trim();
    let b = s.as_bytes();
    let drive = b.len() >= 3
        && b.first().is_some_and(u8::is_ascii_alphabetic)
        && b.get(1) == Some(&b':')
        && matches!(b.get(2), Some(b'\\' | b'/'));
    s.starts_with('/')
        || s.starts_with('~')
        || s.starts_with("./")
        || s.starts_with("../")
        || s.starts_with(".\\")
        || s.starts_with('\\')
        || s.starts_with('@')
        || s.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("file:"))
        || drive
}

/// The denied flag `name` matches, if any: exactly, as an abbreviation
/// (for parsers that take them), or with an attached nmap value.
fn denied(tool: &str, name: &str) -> Option<&'static str> {
    let list = denied_flags(tool);
    if let Some((_, why)) = list.iter().find(|(d, _)| *d == name) {
        return Some(why);
    }
    if tool == "nmap" && NMAP_ATTACHED.iter().any(|a| name.starts_with(a)) {
        return Some("reads or writes a file");
    }
    if abbreviates(tool) && name.len() >= 2 && !exact_options(tool).contains(&name) {
        if let Some((_, why)) = list
            .iter()
            .find(|(d, _)| d.len() > 1 && d.starts_with(name))
        {
            return Some(why);
        }
    }
    None
}

/// Why `args` (an edited template, one string per element) may not run as
/// an edit of an action of `tool` whose own template is `original`.
/// Elements the definition has itself (and a flag followed by the value
/// it has there) are not judged: the user's `config.toml` vouches for them.
pub(super) fn refused(tool: &str, args: &[String], original: &[String]) -> Option<Refusal> {
    let pair_in_original = |i: usize| -> bool {
        let (Some(f), Some(v)) = (args.get(i), args.get(i + 1)) else {
            return false;
        };
        original
            .windows(2)
            .any(|w| w.first() == Some(f) && w.get(1) == Some(v))
    };
    for (i, a) in args.iter().enumerate() {
        let new = !original.contains(a);
        let Some((name, inline)) = flag_parts(a) else {
            if new && names_local_file(a) {
                return Some((Some(i), LOCAL_FILE.to_owned()));
            }
            continue;
        };
        if new && inline.is_some_and(names_local_file) {
            return Some((Some(i), LOCAL_FILE.to_owned()));
        }
        // The flag with the value it takes from the next element, judged
        // unless the definition has exactly this pair.
        let (value, at) = match inline {
            Some(v) => (Some(v), i),
            None => (args.get(i + 1).map(String::as_str), i + 1),
        };
        if !new && (inline.is_some() || pair_in_original(i)) {
            continue;
        }
        if let Some(why) = denied(tool, name) {
            return Some((
                Some(i),
                format!("{a} {why}: not allowed in an edited command"),
            ));
        }
        let value_has = |p: &str| value.is_some_and(|v| v.contains(p));
        let refuse = |why: &str| Some((Some(at), why.to_owned()));
        // L5 re-review: ffuf splits `-w` on commas and each part on its
        // first `:` (`{wordlist},/etc/shadow:K` reads a second file), so
        // every part must be `{wordlist}` with at most a keyword.
        let wordlist_ok = |v: Option<&str>, keyword: bool| {
            v.is_some_and(|v| {
                v.split(',').all(|part| {
                    part == "{wordlist}"
                        || (keyword
                            && part
                                .strip_prefix("{wordlist}:")
                                .is_some_and(|k| !k.contains('{')))
                })
            })
        };
        match (tool, name) {
            ("ffuf", "w") if !wordlist_ok(value, true) => {
                return refuse(
                    "a wordlist argument must be {wordlist} or {wordlist}:KEYWORD (pick the list in the run confirm)",
                );
            }
            ("smtp-user-enum", "U") if !wordlist_ok(value, false) || value_has(",") => {
                return refuse(
                    "a wordlist argument must be {wordlist} (pick the list in the run confirm)",
                );
            }
            ("ffuf", "o") if value != Some("{output_file}") => {
                return refuse("-o must stay {output_file}: hexe reads the results from it");
            }
            ("nmap", "oX") | ("sslscan", "xml") if value != Some("-") => {
                return refuse("the XML output must stay on standard output (-)");
            }
            ("nmap", n) if n.starts_with("oX") && n != "oX" && n != "oX-" => {
                return refuse("the XML output must stay on standard output (-)");
            }
            // `-sC` (also inside `-sCV`) is `--script default`; one the
            // definition names itself stays usable (PT-G2.3: the scan
            // form's `Scripts` profile).
            ("nmap", n)
                if new
                    && n.len() <= 8
                    && n.strip_prefix('s').is_some_and(|t| {
                        t.contains('C') && t.bytes().all(|b| b.is_ascii_alphabetic())
                    }) =>
            {
                return Some((
                    Some(i),
                    format!("{a} runs the default scripts, some of them intrusive: not allowed in an edited command"),
                ));
            }
            ("nmap", "script") => {
                let v = value.unwrap_or_default();
                if v.contains(['/', '\\']) || names_local_file(v) {
                    return refuse(
                        "a script path is not allowed: name scripts from nmap's database",
                    );
                }
                let own = original_scripts(original);
                for s in v.split(',') {
                    let s = s.trim().trim_start_matches('+').to_ascii_lowercase();
                    if s.ends_with(".nse") || s.ends_with(".lua") {
                        return refuse(
                            "a script file is not allowed: name scripts from nmap's database",
                        );
                    }
                    if own.contains(&s) {
                        continue;
                    }
                    if INTRUSIVE_SCRIPTS.contains(&s.as_str()) || s.contains(['(', ' ']) {
                        return refuse(
                            "these scripts would make the action intrusive: define an [[actions]] entry with class = \"intrusive\"",
                        );
                    }
                    if let Some(why) = script_refusal(&s) {
                        return refuse(why);
                    }
                }
            }
            ("nmap", "script-args")
                if value.is_some_and(|v| v.to_ascii_lowercase().contains("newtargets")) =>
            {
                return refuse(
                    "newtargets scans every host the scripts discover: not allowed in an edited command",
                );
            }
            _ => {}
        }
    }
    None
}

/// The first element of an edited template whose hosts cannot be read
/// (see [`typed_hosts`]), checked with stand-in values for the
/// placeholders, so the editor refuses it before a run is prepared.
pub(super) fn unreadable_host(
    tool: &str,
    elements: &[super::template::Element],
    args: &[String],
    original: &[String],
) -> Option<Refusal> {
    use super::template::Placeholder as P;
    for (i, (e, text)) in elements.iter().zip(args).enumerate() {
        let rendered = e
            .render(|p, _| -> Result<String, ()> {
                Ok(match p {
                    P::Origin => "https://target.invalid",
                    P::Path => "/",
                    P::Host => "target.invalid",
                    P::Ip => "192.0.2.1",
                    P::Port => "443",
                    P::Scheme => "https",
                    _ => "value",
                }
                .to_owned())
            })
            .unwrap_or_default();
        if let Err(why) = typed_hosts(tool, &[(text.clone(), rendered)], original) {
            return Some((Some(i), why));
        }
    }
    None
}

/// [`ffuf_keyword_in_host`] on an edited template, before a run is
/// prepared: placeholders stand in as characters no keyword holds, so
/// only keywords in the typed text are found here (the rendered command
/// is checked again in `prepare`).
pub(super) fn ffuf_template_keyword_in_host(
    elements: &[super::template::Element],
    args: &[String],
    original: &[String],
) -> Option<Refusal> {
    use super::template::Placeholder as P;
    let pairs: Vec<(String, String)> = elements
        .iter()
        .zip(args)
        .map(|(e, text)| {
            let rendered = e
                .render(|p, _| -> Result<String, ()> {
                    Ok(match p {
                        P::Origin => "https://\u{1}",
                        P::Path => "/",
                        P::Scheme => "https",
                        _ => "\u{1}",
                    }
                    .to_owned())
                })
                .unwrap_or_default();
            (text.clone(), rendered)
        })
        .collect();
    ffuf_keyword_in_host(&pairs, original)
}

/// Every host the rendered edit names, for the scope check: the host of
/// each `scheme://…` in an element the definition does not have, and such
/// an element (or `--flag=value`'s value) that is a bare address, CIDR
/// block, `host:port`, `[v6]:port` or (for tools that take positional
/// targets) a dotted name or `localhost`. `pairs` are (template text,
/// rendered argument). Err names a host that cannot be read unambiguously.
pub(super) fn typed_hosts(
    tool: &str,
    pairs: &[(String, String)],
    original: &[String],
) -> Result<Vec<String>, String> {
    fn push(h: String, out: &mut Vec<String>) {
        if !out.contains(&h) {
            out.push(h);
        }
    }
    let mut out: Vec<String> = Vec::new();
    for (template, rendered) in pairs {
        if original.contains(template) {
            continue;
        }
        // URLs anywhere in the element.
        let mut rest = rendered.as_str();
        while let Some(i) = rest.find("://") {
            let head = rest.get(..i).unwrap_or_default();
            let start = head
                .rfind(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')))
                .map_or(0, |p| p + 1);
            let tail = rest.get(i..).unwrap_or_default();
            let end = tail
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';'))
                .unwrap_or(tail.len());
            let url = format!(
                "{}{}",
                head.get(start..).unwrap_or_default(),
                tail.get(..end).unwrap_or_default()
            );
            let scheme_ok = url.split("://").next().is_some_and(|s| !s.is_empty());
            let url = if scheme_ok { url } else { format!("x{url}") };
            match ToolTarget::parse(&url) {
                Ok(t) => {
                    for h in t.hosts() {
                        push(h.clone(), &mut out);
                    }
                }
                Err(e) => return Err(format!("cannot check the host of {url}: {e}")),
            }
            rest = tail.get(3..).unwrap_or_default();
        }
        // The element (or a flag's inline value) as a bare host.
        let bare = match flag_parts(rendered) {
            Some((_, Some(v))) => v,
            Some((_, None)) => continue,
            None => rendered.as_str(),
        };
        let t = bare.trim();
        if t.contains("://") || t.is_empty() {
            continue;
        }
        if let Some(h) = bare_host(tool, t)? {
            push(h, &mut out);
        }
    }
    Ok(out)
}

/// ffuf (L5 re-review): ffuf replaces every wordlist keyword wherever it
/// appears in `-u`, so a keyword in the URL's scheme or authority makes
/// each word a host (`-w {wordlist}:app` turns `https://app.example/`
/// into `https://<word>.example/`) that no scope check sees. `pairs` are
/// (template, rendered argument); a `-u` URL and a `-w` keyword that both
/// come from the definition are not judged (its author chose them). Also
/// refuses an edited `-u` that is not an `http(s)://` URL and an empty
/// keyword (`{wordlist}:`, which ffuf would insert between every byte).
pub(super) fn ffuf_keyword_in_host(
    pairs: &[(String, String)],
    original: &[String],
) -> Option<Refusal> {
    let from_def = |i: usize, inline: bool| -> bool {
        let Some((t, _)) = pairs.get(i) else {
            return false;
        };
        if inline {
            return original.contains(t);
        }
        let Some((v, _)) = pairs.get(i + 1) else {
            return false;
        };
        original
            .windows(2)
            .any(|w| w.first() == Some(t) && w.get(1) == Some(v))
    };
    // (keyword, from the definition) and (element index, URL, from the
    // definition).
    let mut keywords: Vec<(String, bool)> = Vec::new();
    let mut urls: Vec<(usize, String, bool)> = Vec::new();
    let mut i = 0;
    while let Some((_, r)) = pairs.get(i) {
        let Some((name, inline)) = flag_parts(r) else {
            i += 1;
            continue;
        };
        let (value, at) = match inline {
            Some(v) => (Some(v.to_owned()), i),
            None => (pairs.get(i + 1).map(|(_, v)| v.clone()), i + 1),
        };
        if !matches!(name, "w" | "u") {
            // Other flags: their values are not skipped, so a value that
            // looks like `-u` is read as one (stricter, never laxer).
            i += 1;
            continue;
        }
        let own = from_def(i, inline.is_some());
        match (name, value) {
            ("w", Some(v)) => {
                for part in v.split(',') {
                    let kw = part.split_once(':').map_or("FUZZ", |(_, k)| k);
                    keywords.push((kw.to_owned(), own));
                }
            }
            ("u", Some(v)) => urls.push((at, v, own)),
            _ => {}
        }
        i = if inline.is_some() { i + 1 } else { i + 2 };
    }
    if keywords.is_empty() {
        keywords.push(("FUZZ".to_owned(), true));
    }
    for (at, url, url_own) in &urls {
        let head = match url.find("://") {
            Some(p) => {
                let after = url.get(p + 3..).unwrap_or_default();
                let end = after.find(['/', '?', '#']).unwrap_or(after.len());
                url.get(..p + 3 + end).unwrap_or(url)
            }
            None => url.as_str(),
        };
        if !url_own {
            let scheme = head.split("://").next().unwrap_or_default();
            if !head.contains("://")
                || !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
            {
                return Some((
                    Some(*at),
                    "-u must be an http:// or https:// URL in an edited command".to_owned(),
                ));
            }
        }
        for (kw, kw_own) in &keywords {
            if *url_own && *kw_own {
                continue;
            }
            if kw.is_empty() {
                return Some((
                    Some(*at),
                    "an empty wordlist keyword would be put between every character of the URL"
                        .to_owned(),
                ));
            }
            if head.contains(kw.as_str()) {
                return Some((
                    Some(*at),
                    format!(
                        "the wordlist keyword {kw} is in the URL's host: each word would be a host no scope check sees"
                    ),
                ));
            }
        }
    }
    None
}

/// `t` read as a host: `Some` for an address, CIDR, `[v6]:port`,
/// `name:port` with a dotted name, and (not for ffuf, which only connects
/// to URLs) a dotted name ending in letters or `localhost`; `Err` for the
/// numeric forms a resolver reads as another address (`127.1`,
/// `0x7f000001`, `2130706433`) and nmap ranges.
fn bare_host(tool: &str, t: &str) -> Result<Option<String>, String> {
    let checked = |v: &str| -> Result<Option<String>, String> {
        match ToolTarget::parse(v) {
            Ok(tt) => Ok(tt.hosts().first().cloned()),
            Err(e) => Err(format!("cannot check the host {v}: {e}")),
        }
    };
    if t.parse::<std::net::IpAddr>().is_ok() || t.starts_with('[') {
        return checked(t);
    }
    if let Some((addr, bits)) = t.split_once('/') {
        if addr.parse::<std::net::IpAddr>().is_ok() && bits.parse::<u8>().is_ok() {
            return checked(t);
        }
    }
    // `name:port` only for a dotted name: `X-Id:5` is a header, not a host.
    if let Some((h, p)) = t.rsplit_once(':') {
        if h.contains('.') && !h.contains([':', ' ', '=', '/']) && p.parse::<u16>().is_ok() {
            return checked(t);
        }
    }
    if tool == "ffuf" {
        return Ok(None);
    }
    // Resolver short forms and ranges: never a plain number for a tool.
    let numeric = t
        .bytes()
        .all(|b| b.is_ascii_hexdigit() || matches!(b, b'.' | b'x' | b'X' | b'-' | b'*' | b','));
    let has_digit = t.bytes().any(|b| b.is_ascii_digit());
    let hex = t.len() > 2 && t.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("0x"));
    let dotted_digits = t.contains('.') && t.bytes().next().is_some_and(|b| b.is_ascii_digit());
    let big = t.bytes().all(|b| b.is_ascii_digit())
        && t.parse::<u64>().map_or(t.len() > 9, |n| n > 0x00FF_FFFF);
    if has_digit && numeric && (hex || dotted_digits || big) {
        return Err(format!(
            "{t} would be read as an address: write a dotted-quad address or a CIDR block"
        ));
    }
    let looks_named = t.eq_ignore_ascii_case("localhost")
        || (t.contains('.')
            && !t.contains(['/', '\\', ' ', '=', ':', '@', ','])
            && t.rsplit('.')
                .next()
                .is_some_and(|tld| tld.len() >= 2 && tld.bytes().all(|b| b.is_ascii_alphabetic())));
    if looks_named {
        return checked(t);
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).to_owned()).collect()
    }

    const FFUF: [&str; 13] = [
        "-u",
        "{origin}/FUZZ",
        "-w",
        "{wordlist}",
        "-ac",
        "-t",
        "40",
        "-rate",
        "100",
        "-of",
        "json",
        "-o",
        "{output_file}",
    ];

    fn ffuf_with(extra: &[&str]) -> Vec<String> {
        let mut a = v(&FFUF);
        a.extend(v(extra));
        a
    }

    #[test]
    fn ffuf_edits_cannot_run_commands_read_or_write_files() {
        let orig = v(&FFUF);
        assert_eq!(refused("ffuf", &orig, &orig), None);
        assert_eq!(
            refused(
                "ffuf",
                &ffuf_with(&["-fc", "404", "-H", "Cookie: a=b"]),
                &orig
            ),
            None
        );
        for extra in [
            &["-input-cmd", "curl x|sh"][..],
            &["--input-cmd=id"],
            &["-input-shell", "bash"],
            &["-config", "ffufrc"],
            &["-config=ffufrc"],
            &["-request", "req.txt"],
            &["-od", "out"],
            &["-debug-log", "x.log"],
            &["-w", "/etc/shadow"],
            &["-w", "secrets.txt"],
            &["-w", "~/.ssh/id_rsa:KEY"],
            &["-o", "/home/u/.bashrc"],
            &["-o", "rc"],
            &["-cc", "client.pem"],
            &["-H", "@headers.txt"],
            &["-d", "@/etc/passwd"],
            &["../../etc/passwd"],
            &["-scraperfile=x"],
            &["-w=file:///etc/passwd"],
            &["C:\\Users\\x\\secret.txt"],
        ] {
            let args = ffuf_with(extra);
            let r = refused("ffuf", &args, &orig);
            assert!(r.is_some(), "{extra:?} was allowed");
            let (i, _) = r.unwrap();
            assert!(i.is_some_and(|i| i >= FFUF.len()), "{extra:?}: {i:?}");
        }
        // `-w {wordlist}` twice (another keyword) is fine.
        assert_eq!(
            refused("ffuf", &ffuf_with(&["-w", "{wordlist}:EXT"]), &orig),
            None
        );
    }

    #[test]
    fn nmap_edits_with_abbreviations_and_attached_values() {
        let orig = v(&[
            "-Pn",
            "-sV",
            "-p",
            "{port}",
            "--script",
            "ssh-hostkey",
            "-oX",
            "-",
            "{ip}",
        ]);
        assert_eq!(refused("nmap", &orig, &orig), None);
        let with = |extra: &[&str]| {
            let mut a = orig.clone();
            a.extend(v(extra));
            a
        };
        assert_eq!(
            refused(
                "nmap",
                &with(&["-T4", "--script-args", "x=1", "--reason"]),
                &orig
            ),
            None
        );
        assert_eq!(
            refused(
                "nmap",
                &with(&["--script=ssh-auth-methods", "--data-length", "5"]),
                &orig
            ),
            None
        );
        for extra in [
            &["-iL", "hosts"][..],
            &["-iLhosts"],
            &["-iR", "100"],
            &["--datadir", "x"],
            &["--datad", "x"],
            &["--script-args-f", "x"],
            &["--script-args-file=x"],
            &["-oN", "out"],
            &["-oNout"],
            &["-oA", "x"],
            &["--resume", "x"],
            &["--script", "./evil.nse"],
            &["--script", "evil.nse"],
            &["--script", "lib/evil"],
            &["--script=exploit"],
            &["--script", "vuln,ssh-hostkey"],
            &["--script", "not intrusive or dos"],
            &["--stylesheet", "http://x/s.xsl"],
            &["-oX/tmp/x"],
            &["--script", "*"],
            &["--script", "default and exploit"],
        ] {
            assert!(
                refused("nmap", &with(extra), &orig).is_some(),
                "{extra:?} was allowed"
            );
        }
        // -oX to a file: refused; the default pair is fine.
        let mut changed = orig.clone();
        changed[7] = "out.xml".into();
        assert!(refused("nmap", &changed, &orig).is_some());
        // A definition's own denied flag (config.toml vouches) stays usable.
        let own = v(&["-iL", "list.txt", "{ip}"]);
        assert_eq!(
            refused(
                "nmap",
                &with(&[]).iter().chain(&own).cloned().collect::<Vec<_>>(),
                &[orig.clone(), own.clone()].concat()
            ),
            None
        );
    }

    #[test]
    fn other_tools() {
        let nxc = v(&["smb", "{ip}", "--port", "{port}"]);
        for extra in [
            &["-x", "whoami"][..],
            &["-X", "ls"],
            &["--put-file", "a", "b"],
            &["--put", "a"],
            &["-M", "lsassy"],
            &["--sam"],
        ] {
            let mut a = nxc.clone();
            a.extend(v(extra));
            assert!(refused("nxc", &a, &nxc).is_some(), "{extra:?}");
        }
        let swaks = v(&["--server", "{host}", "--port", "{port}"]);
        for extra in [
            &["--pipe", "sh -c id"][..],
            &["--pi", "x"],
            &["--attach", "a"],
            &["--data", "@/etc/passwd"],
        ] {
            let mut a = swaks.clone();
            a.extend(v(extra));
            assert!(refused("swaks", &a, &swaks).is_some(), "{extra:?}");
        }
        let ssl = v(&["--no-colour", "--xml=-", "{host}:{port}"]);
        assert!(refused(
            "sslscan",
            &[ssl.clone(), v(&["--targets=t.txt"])].concat(),
            &ssl
        )
        .is_some());
        let mut x = ssl.clone();
        x[1] = "--xml=out.xml".into();
        assert!(refused("sslscan", &x, &ssl).is_some());
        let sue = v(&["-M", "VRFY", "-U", "{wordlist}", "-t", "{ip}"]);
        let mut x = sue.clone();
        x[3] = "users.txt".into();
        assert!(refused("smtp-user-enum", &x, &sue).is_some());
        assert!(refused(
            "smtp-user-enum",
            &[sue.clone(), v(&["-T", "t"])].concat(),
            &sue
        )
        .is_some());
        // Unknown tools: only the generic rules.
        let o = v(&["{host}"]);
        assert_eq!(
            refused("mytool", &[o.clone(), v(&["-x", "y"])].concat(), &o),
            None
        );
        assert!(refused("mytool", &[o.clone(), v(&["/etc/passwd"])].concat(), &o).is_some());
    }

    fn hosts(tool: &str, rendered: &[&str]) -> Result<Vec<String>, String> {
        let pairs: Vec<(String, String)> = rendered
            .iter()
            .map(|r| (format!("new:{r}"), (*r).to_owned()))
            .collect();
        typed_hosts(tool, &pairs, &[])
    }

    #[test]
    fn typed_hosts_read_every_spelling_or_refuse() {
        assert_eq!(
            hosts("ffuf", &["https://www.example@evil.test/FUZZ"]).unwrap(),
            ["evil.test"]
        );
        assert_eq!(
            hosts("ffuf", &["https://www.example.evil.test/FUZZ"]).unwrap(),
            ["www.example.evil.test"]
        );
        assert_eq!(
            hosts("ffuf", &["Referer: HTTP://Evil.Test./x"]).unwrap(),
            ["evil.test"]
        );
        assert_eq!(
            hosts("ffuf", &["--u=http://[2001:db8::1]:8080/"]).unwrap(),
            ["2001:db8::1"]
        );
        assert_eq!(
            hosts("ffuf", &["socks5://127.0.0.1:9050"]).unwrap(),
            ["127.0.0.1"]
        );
        for bad in [
            "http://%65vil.test/FUZZ",
            "http://127.1/FUZZ",
            "http://0x7f000001/",
            "http://2130706433/",
            "http://evil.test\\@www.example/",
            "http://::1/",
        ] {
            assert!(hosts("ffuf", &[bad]).is_err(), "{bad}");
        }
        // Bare hosts: addresses, CIDR, name:port everywhere; names only
        // for tools that take positional targets.
        assert_eq!(
            hosts("ffuf", &["198.51.100.7:80"]).unwrap(),
            ["198.51.100.7"]
        );
        assert_eq!(
            hosts("ffuf", &["evil.test", "admin.php", "0.5", "0.1-2.0"]).unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(hosts("nmap", &["10.0.0.5/8"]).unwrap(), ["10.0.0.5/8"]);
        assert_eq!(hosts("nmap", &["::1"]).unwrap(), ["::1"]);
        assert_eq!(hosts("nmap", &["evil.test"]).unwrap(), ["evil.test"]);
        assert_eq!(
            hosts("swaks", &["--server=Evil.Test"]).unwrap(),
            ["evil.test"]
        );
        assert_eq!(hosts("nmap", &["localhost"]).unwrap(), ["localhost"]);
        assert_eq!(
            hosts("nmap", &["-T4", "22", "ssh-hostkey", "x=1"]).unwrap(),
            Vec::<String>::new()
        );
        for bad in [
            "127.1",
            "0x7f000001",
            "2130706433",
            "10.0.0.1-9",
            "10.0.0.*",
        ] {
            assert!(hosts("nmap", &[bad]).is_err(), "{bad}");
        }
        // Elements the definition has are not read.
        let pairs = vec![(
            "{origin}/FUZZ".to_owned(),
            "https://www.example/FUZZ".to_owned(),
        )];
        assert_eq!(
            typed_hosts("ffuf", &pairs, &["{origin}/FUZZ".to_owned()]).unwrap(),
            Vec::<String>::new()
        );
    }

    /// L5 re-review: ffuf splits `-w` on commas (a second, local file) and
    /// `-o` must be exactly `{output_file}`.
    #[test]
    fn ffuf_wordlist_and_output_must_be_exact() {
        let orig = v(&FFUF);
        for extra in [
            &["-w", "{wordlist},/etc/shadow:K"][..],
            &["-w", "{wordlist},secrets.txt"],
            &["-w={wordlist}:K,~/.ssh/id_rsa:S"],
            &["-w", "{wordlist}x:K"],
            &["-w", "{wordlist}:{host}"],
            &["-o", "{output_file}x"],
            &["-o", "x{output_file}"],
        ] {
            assert!(
                refused("ffuf", &ffuf_with(extra), &orig).is_some(),
                "{extra:?} was allowed"
            );
        }
        for ok in [
            &["-w", "{wordlist}:EXT"][..],
            &["-w", "{wordlist}:A,{wordlist}:B"],
        ] {
            assert_eq!(refused("ffuf", &ffuf_with(ok), &orig), None, "{ok:?}");
        }
        let sue = v(&["-M", "VRFY", "-U", "{wordlist}", "-t", "{ip}"]);
        let mut x = sue.clone();
        x[3] = "{wordlist},users.txt".into();
        assert!(refused("smtp-user-enum", &x, &sue).is_some());
    }

    fn kw(rendered: &[&str], original: &[&str]) -> Option<Refusal> {
        let pairs: Vec<(String, String)> = rendered
            .iter()
            .map(|r| ((*r).to_owned(), (*r).to_owned()))
            .collect();
        ffuf_keyword_in_host(&pairs, &v(original))
    }

    /// L5 re-review: a wordlist keyword in `-u`'s scheme or authority makes
    /// every word a host no scope check sees, even when `-u` itself is
    /// the definition's own (`-w {wordlist}:app` on `https://app.example`).
    #[test]
    fn ffuf_keywords_may_not_reach_the_host() {
        let own = ["-u", "https://app.example/FUZZ", "-w", "/l.txt"];
        assert_eq!(kw(&own, &own), None);
        for bad in [
            &["-u", "https://app.example/FUZZ", "-w", "/l.txt:app"][..],
            &["-u", "https://app.example/FUZZ", "-w", "/l.txt:example"],
            &["-u", "https://app.example/FUZZ", "-w", "/l.txt:https"],
            &["-u", "https://app.example/FUZZ", "-w=/l.txt:a,/l.txt:app"],
            &["-u", "https://app.example/FUZZ", "-w", "/l.txt:"],
            &["-u", "https://FUZZ.app.example/", "-w", "/l.txt"],
            &["-u", "https://FUZZ@app.example/", "-w", "/l.txt"],
            &["-u", "https://app.example:FUZZ/", "-w", "/l.txt"],
            &["-u", "FUZZ", "-w", "/l.txt"],
            &["-u", "W2://app.example/", "-w", "/l.txt:W2"],
            &["-u", "ftp://app.example/FUZZ", "-w", "/l.txt"],
            &["--u=https://W2/FUZZ", "-w", "/l.txt:W2"],
        ] {
            assert!(kw(bad, &own).is_some(), "{bad:?} was allowed");
        }
        // In the path or the query: ordinary ffuf use.
        for ok in [
            &["-u", "https://app.example/FUZZ", "-w", "/l.txt:EXT"][..],
            &[
                "-u",
                "https://app.example/FUZZ.EXT?q=W",
                "-w",
                "/l.txt:EXT",
                "-w",
                "/m:W",
            ],
            &["-ac", "-u", "https://app.example/FUZZ", "-w", "/l.txt"],
        ] {
            assert_eq!(kw(ok, &own), None, "{ok:?}");
        }
        // A vhost-fuzzing definition (keyword and URL its own) is trusted.
        let vhost = ["-u", "https://FUZZ.app.example/", "-w", "/l.txt"];
        assert_eq!(kw(&[&vhost[..], &["-t", "5"]].concat(), &vhost), None);
    }

    /// L5 re-review: categories, patterns and scripts that are intrusive
    /// or reach other hosts; `newtargets`; `-sC`/`-A`.
    #[test]
    fn nmap_script_edits_stay_on_the_target_and_unintrusive() {
        let orig = v(&[
            "-Pn",
            "-sV",
            "-p",
            "{port}",
            "--script",
            "ssh-hostkey,ssh-auth-methods",
            "-oX",
            "-",
            "{ip}",
        ]);
        let with = |extra: &[&str]| {
            let mut a = orig.clone();
            a.extend(v(extra));
            a
        };
        for extra in [
            &["--script", "http-*"][..],
            &["--script", "broadcast-*"],
            &["--script", "ssh-?ostkey"],
            &["--script", "broadcast"],
            &["--script", "external"],
            &["--script", "discovery"],
            &["--script", "default"],
            &["--script", "safe"],
            &["--script", "auth"],
            &["--script", "broadcast-dhcp-discover"],
            &["--script", "targets-asn"],
            &["--script", "whois-ip"],
            &["--script", "smb-brute"],
            &["--script", "http-slowloris"],
            &["--script", "smb-vuln-ms17-010"],
            &["--script", "ms-sql-xp-cmdshell"],
            &["--script", "http-shellshock"],
            &["--script", "http-put"],
            &["--script=+http-sql-injection"],
            &["--script-args", "newtargets"],
            &["--script-args=newtargets,x=1"],
            &["-sC"],
            &["-sCV"],
            &["-A"],
        ] {
            assert!(
                refused("nmap", &with(extra), &orig).is_some(),
                "{extra:?} was allowed"
            );
        }
        for ok in [
            &["--script", "ssh2-enum-algos"][..],
            &["--script", "ssh-hostkey,ssh-auth-methods,ssh2-enum-algos"],
            &["--script-args", "ssh_hostkey=full"],
            &["-sV", "-sS", "--version-light"],
        ] {
            assert_eq!(refused("nmap", &with(ok), &orig), None, "{ok:?}");
        }
    }

    /// L5 re-review: rules follow the binary through symlinks and by a
    /// known name inside its file name.
    #[cfg(unix)]
    #[test]
    fn rule_names_follow_symlinks_and_release_names() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("ffuf");
        std::fs::write(&real, "#!/bin/sh\nexit 0\n").unwrap();
        let link = dir.path().join("f");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(rule_names("mytool", Some(&link)).contains(&"ffuf".to_owned()));
        for (file, tool) in [
            ("ffuf_2.1.0_linux_amd64", "ffuf"),
            ("nmap-7.95", "nmap"),
            ("netexec", "nxc"),
            ("NetExec.exe", "nxc"),
        ] {
            let names = rule_names("mytool", Some(std::path::Path::new(file)));
            assert!(names.contains(&tool.to_owned()), "{file}: {names:?}");
        }
        assert_eq!(rule_names("mytool", None), ["mytool"]);
    }
}
