//! ffuf adapter (G4b): content discovery, JSON report written to a file.
//!
//! ffuf's stdout mixes banner, progress and per-hit lines, so the JSON report
//! goes to a file (`-of json -o <path>`) and [`CommandSpec::output`] tells
//! the caller to parse that file. Stdout is still streamed for live progress.
//! `-noninteractive` stops ffuf from reading the (closed) stdin console.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use super::command::{path_arg, CommandSpec, OutputSource};
use super::discovery::{Discovery, DropReason};
use super::error::ToolError;
use super::target::ToolTarget;
use super::{base_args, program_for, HostOs, Tool, ToolOptions, ToolResult};

/// Keyword ffuf replaces with wordlist entries.
pub const FUZZ_KEYWORD: &str = "FUZZ";

/// The ffuf adapter.
#[derive(Debug, Clone, Copy, Default)]
pub struct Ffuf;

/// Most hits [`parse_ffuf_json`] keeps.
pub const MAX_FFUF_HITS: usize = 10_000;
/// Longest `Content-Type` kept from a hit.
const MAX_CONTENT_TYPE: usize = 256;
/// Most `input` entries kept per hit, and their longest value.
const MAX_INPUTS: usize = 16;
const MAX_INPUT_VALUE: usize = 256;
/// Longest command line kept.
const MAX_COMMANDLINE: usize = 4096;

/// A parsed ffuf JSON report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FfufReport {
    /// Command line recorded by ffuf.
    pub commandline: Option<String>,
    /// Matched responses whose URL passed
    /// [`crate::assets::validate::http_url`].
    pub results: Vec<FfufHit>,
    /// Entries dropped: malformed, or a URL that failed validation.
    pub rejected: usize,
    /// More than [`MAX_FFUF_HITS`] hits; the rest were dropped.
    pub truncated: bool,
    /// How many hits past [`MAX_FFUF_HITS`] were dropped (L4).
    pub over_cap: usize,
}

/// One entry of `results[]`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FfufHit {
    /// Requested URL.
    pub url: String,
    /// Keyword → wordlist value used (e.g. `FUZZ` → `admin`).
    pub input: BTreeMap<String, String>,
    /// HTTP status.
    pub status: Option<u16>,
    /// Body length.
    pub length: Option<u64>,
    /// Body word count.
    pub words: Option<u64>,
    /// Body line count.
    pub lines: Option<u64>,
    /// `Content-Type`, if non-empty.
    pub content_type: Option<String>,
    /// Redirect location, if non-empty.
    pub redirect: Option<String>,
    /// Host header / authority, if reported.
    pub host: Option<String>,
}

mod raw;
use raw::{RawHit, RawReport};

fn non_empty(s: Option<String>) -> Option<String> {
    s.filter(|s| !s.is_empty())
}

/// `s` if it is at most `max` bytes of visible ASCII (spaces allowed when
/// `spaces`): tool text that is kept only when it is plainly what it
/// claims to be.
fn plain(s: Option<String>, max: usize, spaces: bool) -> Option<String> {
    non_empty(s).filter(|s| {
        s.len() <= max
            && s.bytes()
                .all(|b| b.is_ascii_graphic() || (spaces && b == b' '))
    })
}

/// The longest prefix of `s` within `max` bytes, on a char boundary.
fn cut(mut s: String, max: usize) -> String {
    if s.len() > max {
        let mut end = max;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
    }
    s
}

impl FfufHit {
    /// A hit from a raw entry, or `None` if its URL fails
    /// [`crate::assets::validate::http_url`] (stored in canonical form).
    fn from_raw(raw: RawHit) -> Option<Self> {
        let url = crate::assets::validate::http_url(&raw.url).ok()?;
        Some(Self {
            url: url.to_string(),
            input: raw.input,
            status: raw.status,
            length: raw.length,
            words: raw.words,
            lines: raw.lines,
            content_type: plain(raw.content_type, MAX_CONTENT_TYPE, true),
            redirect: plain(
                raw.redirectlocation,
                crate::assets::validate::MAX_URL,
                false,
            ),
            host: plain(raw.host, 512, false),
        })
    }
}

/// Parses an ffuf `-of json` document. Empty input is an empty report.
///
/// ffuf's report is tool output about attacker-controlled responses, so
/// it is read strictly: a `results[]` entry that is malformed or whose
/// URL fails [`crate::assets::validate::http_url`] is dropped and counted
/// ([`FfufReport::rejected`]); at most [`MAX_FFUF_HITS`] hits are kept;
/// `Content-Type` and the redirect are kept only as short visible ASCII;
/// inputs and the command line are capped.
pub fn parse_ffuf_json(output: &[u8]) -> Result<FfufReport, ToolError> {
    if output.iter().all(u8::is_ascii_whitespace) {
        return Ok(FfufReport::default());
    }
    // serde quotes the offending value whole: escape and cap it.
    let raw: RawReport = serde_json::from_slice(output).map_err(|e| {
        let e = e.to_string();
        let preview = crate::assets::validate::preview(&e, 300).to_string();
        ToolError::parse("ffuf", preview)
    })?;
    let mut report = FfufReport {
        commandline: raw.commandline.map(|c| cut(c, MAX_COMMANDLINE)),
        truncated: raw.results.truncated,
        over_cap: raw.results.over,
        ..FfufReport::default()
    };
    for hit in raw.results.hits {
        match hit.and_then(FfufHit::from_raw) {
            Some(hit) => report.results.push(hit),
            None => report.rejected += 1,
        }
    }
    Ok(report)
}

/// Longest ffuf command line [`redact_ffuf_command_line`] reads (bytes);
/// the import stores at most 4 KiB of it anyway.
pub const MAX_COMMAND_LINE: usize = 64 * 1024;

/// Every flag ffuf 2.x accepts (its `-h` listing, plus the aliases
/// `-cookie`/`-data*` and the curl-compat dummies `-i`, `-k`,
/// `-compressed`), by name. Only these start an argument when ffuf's
/// joined command line is regrouped: any other word, even one starting
/// with `-` (a token `-AbC…`), belongs to the value before it (QA-350).
const FFUF_FLAGS: &[&str] = &[
    "H",
    "X",
    "b",
    "cookie",
    "cc",
    "ck",
    "d",
    "data",
    "data-ascii",
    "data-binary",
    "http2",
    "ignore-body",
    "r",
    "raw",
    "recursion",
    "recursion-depth",
    "recursion-strategy",
    "replay-proxy",
    "sni",
    "timeout",
    "u",
    "x",
    "V",
    "ac",
    "acc",
    "ach",
    "acs",
    "c",
    "config",
    "json",
    "maxtime",
    "maxtime-job",
    "noninteractive",
    "p",
    "rate",
    "s",
    "sa",
    "scraperfile",
    "scrapers",
    "se",
    "search",
    "sf",
    "t",
    "v",
    "mc",
    "ml",
    "mmode",
    "mr",
    "ms",
    "mt",
    "mw",
    "fc",
    "fl",
    "fmode",
    "fr",
    "fs",
    "ft",
    "fw",
    "D",
    "e",
    "enc",
    "ic",
    "input-cmd",
    "input-num",
    "input-shell",
    "mode",
    "request",
    "request-proto",
    "w",
    "debug-log",
    "o",
    "od",
    "of",
    "or",
    "audit-log",
    "i",
    "k",
    "compressed",
    "h",
    "help",
    "version",
];

/// `word` as an ffuf flag (`-H`, `--H`, Go's `-H=value`): its name and
/// the value given inline, if any.
pub(crate) fn ffuf_flag(word: &str) -> Option<(&'static str, Option<&str>)> {
    let body = word.strip_prefix("--").or_else(|| word.strip_prefix('-'))?;
    let (name, value) = match body.split_once('=') {
        Some((n, v)) => (n, Some(v)),
        None => (body, None),
    };
    let name = FFUF_FLAGS.iter().find(|f| **f == name)?;
    Some((name, value))
}

/// One regrouped argument: the flag as written (`-H`, or `-H=` for an
/// inline value) and its value.
#[derive(Debug, Default)]
struct FfufArg {
    head: Option<String>,
    value: Option<String>,
}

/// ffuf's `commandline` (its argv joined by single spaces, unquoted)
/// with inline secrets masked (L8): the words are regrouped into ffuf's
/// arguments first (a word that is one of ffuf's flags, [`FFUF_FLAGS`],
/// starts an argument; every other word belongs to the value before it,
/// so `-H Authorization: Bearer -x1` is one header). Then the arguments
/// are masked by the one routine jobs use too ([`crate::jobs::redact_spec`]
/// read as ffuf, QA-400): a header (`-H`) whose name is a credential's, a
/// cookie string (`-b`) whole, a body (`-d`) by key, a URL's query values
/// by key, joined `-H=…` forms, URL passwords, `password=`, `Bearer`, ….
/// Rejoined with single spaces (QA-350).
pub fn redact_ffuf_command_line(line: &str) -> String {
    // A hostile report's command line may be hundreds of MiB; only its
    // head is ever stored. Cut at a word boundary *before* masking: a
    // word cut short could hide what marks it secret (`https://u:pw…`
    // without its `@`), so the partial last word is dropped (QA-353).
    let line = if line.len() > MAX_COMMAND_LINE {
        // The cut must be a char boundary: back off (at most 3 bytes).
        let mut end = MAX_COMMAND_LINE;
        while end > 0 && !line.is_char_boundary(end) {
            end -= 1;
        }
        let head = line.get(..end).unwrap_or_default();
        head.rfind(|c: char| c.is_ascii_whitespace())
            .and_then(|at| head.get(..at))
            .unwrap_or_default()
    } else {
        line
    };
    let mut words = line.split_ascii_whitespace();
    let Some(program) = words.next() else {
        return line.to_owned();
    };
    let mut args: Vec<FfufArg> = Vec::new();
    for w in words {
        if let Some((_, inline)) = ffuf_flag(w) {
            let head = match inline {
                Some(v) => w.get(..w.len() - v.len()).unwrap_or(w),
                None => w,
            };
            args.push(FfufArg {
                head: Some(head.to_owned()),
                value: inline.map(str::to_owned),
            });
            continue;
        }
        match args.last_mut() {
            Some(a) if a.head.is_some() => match a.value.as_mut() {
                Some(v) if !v.is_empty() => {
                    v.push(' ');
                    v.push_str(w);
                }
                _ => a.value = Some(w.to_owned()),
            },
            _ => args.push(FfufArg {
                value: Some(w.to_owned()),
                ..FfufArg::default()
            }),
        }
    }
    let mut tokens: Vec<String> = Vec::new();
    for a in args {
        match (a.head, a.value) {
            (Some(h), Some(v)) if h.ends_with('=') => tokens.push(format!("{h}{v}")),
            (h, v) => tokens.extend(h.into_iter().chain(v)),
        }
    }
    // Masked by the one argument masking jobs use (QA-400), read as ffuf
    // whatever the program word says (`/opt/ffuf/ffuf_v2`).
    let spec = super::CommandSpec::new("ffuf").args(tokens.iter().map(String::as_str));
    let masked = crate::jobs::redact_spec(&spec);
    std::iter::once(program.to_owned())
        .chain(masked.args)
        .collect::<Vec<_>>()
        .join(" ")
}

/// A fresh, unique result-file path in the system temp dir.
fn temp_output_path() -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    std::env::temp_dir().join(format!("hexe-ffuf-{}-{nanos}-{n}.json", std::process::id()))
}

impl Tool for Ffuf {
    fn id(&self) -> &str {
        "ffuf"
    }

    fn display_name(&self) -> &str {
        "ffuf"
    }

    fn binary(&self) -> &str {
        "ffuf"
    }

    fn install_hint(&self, os: HostOs) -> String {
        match os {
            HostOs::MacOs => "brew install ffuf  (or: go install github.com/ffuf/ffuf/v2@latest)",
            HostOs::Linux => {
                "go install github.com/ffuf/ffuf/v2@latest  (Kali/Debian: sudo apt install ffuf)"
            }
            HostOs::Windows | HostOs::Other => "go install github.com/ffuf/ffuf/v2@latest",
        }
        .to_owned()
    }

    fn version_args(&self) -> Vec<String> {
        vec!["-V".to_owned()]
    }

    fn command(&self, target: &ToolTarget, opts: &ToolOptions) -> Result<CommandSpec, ToolError> {
        let url = target.value();
        if !url.contains(FUZZ_KEYWORD) {
            return Err(ToolError::MissingFuzzKeyword(url.to_owned()));
        }
        let wordlist = opts
            .wordlist
            .as_deref()
            .ok_or(ToolError::MissingOption("wordlist"))?;
        let out = opts.output_file.clone().unwrap_or_else(temp_output_path);
        let mut spec = CommandSpec::new(program_for(self, opts))
            .args(["-u", url, "-w"])
            .arg(path_arg(wordlist)?)
            .args(base_args(opts, &[]))
            .args(["-noninteractive", "-of", "json", "-o"])
            .arg(path_arg(&out)?);
        spec.env.clone_from(&opts.env);
        spec.output = OutputSource::File(out);
        Ok(spec)
    }

    fn parse(&self, output: &[u8]) -> Result<ToolResult, ToolError> {
        parse_ffuf_json(output).map(ToolResult::Ffuf)
    }

    fn into_discoveries(&self, result: &ToolResult) -> Vec<Discovery> {
        let ToolResult::Ffuf(report) = result else {
            return Vec::new();
        };
        let mut out: Vec<Discovery> = report
            .results
            .iter()
            .map(|h| Discovery::Url {
                url: h.url.clone(),
                status: h.status,
                length: h.length,
                words: h.words,
                lines: h.lines,
                content_type: h.content_type.clone(),
                redirect: h.redirect.clone(),
            })
            .collect();
        // L4 (QA-176): what the report held but the parser dropped is
        // counted with the results, so the service can say so.
        if report.rejected > 0 {
            out.push(Discovery::Dropped {
                what: "ffuf hits".to_owned(),
                count: report.rejected as u64,
                reason: DropReason::Invalid,
            });
        }
        if report.truncated {
            out.push(Discovery::Dropped {
                what: "ffuf hits".to_owned(),
                count: report.over_cap as u64,
                reason: DropReason::Capped,
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts() -> ToolOptions {
        ToolOptions {
            wordlist: Some("/lists/my words.txt".into()),
            output_file: Some("/tmp/out.json".into()),
            ..ToolOptions::default()
        }
    }

    #[test]
    fn command_writes_json_to_file() {
        let t = ToolTarget::parse("https://app.example/FUZZ?q=a b&x='1'").unwrap();
        let spec = Ffuf.command(&t, &opts()).unwrap();
        assert_eq!(
            spec.to_string(),
            "ffuf -u 'https://app.example/FUZZ?q=a b&x='\\''1'\\''' -w '/lists/my words.txt' \
             -noninteractive -of json -o /tmp/out.json"
        );
        assert_eq!(spec.output, OutputSource::File("/tmp/out.json".into()));
    }

    /// L8: ffuf's joined command line never keeps an inline secret, even
    /// one split over several words.
    #[test]
    fn joined_command_lines_are_masked() {
        let line = "ffuf -u https://user:pw0rd@www.example/FUZZ -w /l.txt \
                    -H Authorization: Bearer s3cr3t-token -H X-Trace: 1 -b session=deadbeef \
                    -mc 200,301 -ac -of json -o out.json";
        let out = redact_ffuf_command_line(line);
        for secret in ["pw0rd", "s3cr3t-token", "deadbeef"] {
            assert!(!out.contains(secret), "{out}");
        }
        assert!(out.contains("-H X-Trace: 1"), "{out}");
        assert!(
            out.contains("-mc 200,301 -ac -of json -o out.json"),
            "{out}"
        );
        assert!(out.starts_with("ffuf -u https://user:"), "{out}");
        let plain = "ffuf -u http://a/FUZZ -w /l.txt";
        assert_eq!(redact_ffuf_command_line(plain), plain);
        assert_eq!(redact_ffuf_command_line(""), "");
        assert_eq!(
            redact_ffuf_command_line("-b x"),
            "-b x",
            "no program, no flag"
        );
    }

    /// QA-350: secrets the first masking let through — credential headers
    /// outside the shared list, `-H`/`-b` values given inline (Go's
    /// `-H=…`), a token starting with `-`, quoted header names, `-d`
    /// bodies with `pass=`/`pwd`, and query keys such as `key=`.
    #[test]
    fn ffuf_command_lines_never_keep_a_secret() {
        let cases = [
            "ffuf -u http://a/FUZZ -H X-Session-Token: CANARY-1",
            "ffuf -u http://a/FUZZ -H Private-Token:CANARY-1",
            "ffuf -u http://a/FUZZ -H x-access-key : CANARY-1",
            "ffuf -u http://a/FUZZ -H Proxy-Authorization: Basic CANARY-1",
            "ffuf -u http://a/FUZZ -H X-Api-Key: CANARY-1",
            "ffuf -u http://a/FUZZ -H AUTHORIZATION:Bearer -CANARY-1",
            "ffuf -u http://a/FUZZ -H 'Cookie: sid=CANARY-1'",
            "ffuf -u http://a/FUZZ -H=Authorization: CANARY-1",
            "ffuf -u http://a/FUZZ --H Authorization: CANARY-1",
            "ffuf -u http://a/FUZZ -b=session=CANARY-1",
            "ffuf -u http://a/FUZZ -cookie a=1; b=CANARY-1",
            "ffuf -u http://a/FUZZ -d user=admin&pass=CANARY-1",
            "ffuf -u http://a/FUZZ -data user=admin&pwd=CANARY-1&x=1",
            "ffuf -u http://a/FUZZ -d {\"user\":\"a\",\"pass\":\"CANARY-1\"}",
            "ffuf -u http://a/FUZZ -d <creds><pw>CANARY-1</pw></creds>",
            "ffuf -u http://a/FUZZ?key=CANARY-1&q=FUZZ",
            "ffuf -u http://a/FUZZ?access_token=CANARY-1",
            "ffuf -u https://user:CANARY-1@a/FUZZ",
            "ffuf -u http://a/FUZZ -x http://u:CANARY-1@proxy:8080",
            "ffuf -u http://a/FUZZ -replay-proxy http://u:CANARY-1@proxy:8080",
            "ffuf -u http://a/FUZZ -d password=CANARY-1",
        ];
        for line in cases {
            let out = redact_ffuf_command_line(line);
            assert!(!out.contains("CANARY"), "{line} -> {out}");
            assert!(out.contains(crate::redact::REDACTED), "{line} -> {out}");
        }
        // What is not secret stays readable.
        let line = "ffuf -u http://a/FUZZ?q=1 -H Accept: */* -H X-Trace: 1 \
                    -d user=admin&next=/ -mc all -fs 0 -request req.txt -of json -o o.json";
        assert_eq!(redact_ffuf_command_line(line), line);
        // A header value is kept to its masked name; flags after it stay.
        assert_eq!(
            redact_ffuf_command_line("ffuf -H Authorization: Bearer -abc -mc 200"),
            "ffuf -H Authorization: «redacted» -mc 200"
        );
    }

    /// QA-353: a huge command line is cut before masking, at a word
    /// boundary, so a cut never leaves part of a secret without what
    /// marks it (`https://u:CANARY` cut before its `@`); multi-byte text
    /// at the cut never panics.
    #[test]
    fn huge_command_lines_are_cut_before_masking() {
        let pad = "-mc 200 ".repeat(MAX_COMMAND_LINE / 8);
        for shift in 0..12 {
            let line = format!(
                "ffuf {}{pad}-u https://u:CANARYCANARY@h/FUZZ -w l",
                "x".repeat(shift)
            );
            let out = redact_ffuf_command_line(&line);
            assert!(!out.contains("CANA"), "{}", &out[out.len() - 60..]);
            assert!(out.len() <= MAX_COMMAND_LINE + 64);
        }
        let wide = format!("ffuf -u http://a/{}", "é".repeat(MAX_COMMAND_LINE));
        assert_eq!(redact_ffuf_command_line(&wide), "ffuf -u");
        assert_eq!(
            redact_ffuf_command_line(&"x".repeat(MAX_COMMAND_LINE + 1)),
            ""
        );
    }

    /// QA-350: masking never panics and never grows a line unboundedly,
    /// whatever the words.
    #[test]
    fn hostile_ffuf_command_lines_never_panic() {
        use proptest::prelude::*;
        let word = prop_oneof![
            Just("-H".to_owned()),
            Just("-b".to_owned()),
            Just("-d".to_owned()),
            Just("-H=".to_owned()),
            Just("-u".to_owned()),
            Just("Authorization:".to_owned()),
            Just("«redacted»".to_owned()),
            "[a-zA-Z0-9:=&?@/'\"{}<>é-]{0,12}",
        ];
        proptest!(|(words in proptest::collection::vec(word, 0..24))| {
            let line = format!("ffuf {}", words.join(" "));
            let out = redact_ffuf_command_line(&line);
            prop_assert!(out.len() <= line.len() * 12 + 16);
        });
    }

    #[test]
    fn requires_fuzz_and_wordlist() {
        let t = ToolTarget::parse("https://app.example/admin").unwrap();
        assert!(matches!(
            Ffuf.command(&t, &opts()),
            Err(ToolError::MissingFuzzKeyword(_))
        ));
        let t = ToolTarget::parse("https://app.example/FUZZ").unwrap();
        assert!(matches!(
            Ffuf.command(&t, &ToolOptions::default()),
            Err(ToolError::MissingOption("wordlist"))
        ));
    }

    #[test]
    fn default_output_paths_are_unique_temp_files() {
        let t = ToolTarget::parse("https://app.example/FUZZ").unwrap();
        let o = ToolOptions {
            output_file: None,
            ..opts()
        };
        let a = Ffuf.command(&t, &o).unwrap().output;
        let b = Ffuf.command(&t, &o).unwrap().output;
        assert_ne!(a, b);
        assert!(matches!(a, OutputSource::File(p) if p.starts_with(std::env::temp_dir())));
    }

    #[test]
    fn lenient_parsing() {
        assert_eq!(parse_ffuf_json(b"  \n").unwrap(), FfufReport::default());
        assert!(matches!(
            parse_ffuf_json(b"{\"results\": [ "),
            Err(ToolError::Parse { .. })
        ));
        let r = parse_ffuf_json(
            br#"{"results":[{"url":"http://a/x","status":"bad"},{"url":"http://a/y","input":{"FUZZ":"y","N":3}},{"status":200}]}"#,
        )
        .unwrap();
        assert_eq!(r.results.len(), 1);
        assert_eq!(r.results[0].input["N"], "3");
        assert_eq!(r.rejected, 2);
    }

    #[test]
    fn strict_about_hostile_hits() {
        let r = parse_ffuf_json(
            br#"{"commandline":"ffuf -u x","results":[
                {"url":"HTTP://192.0.2.10:80/admin#x","status":200,"content-type":"text/html; charset=utf-8","redirectlocation":"/login"},
                {"url":"http://192.0.2.10/a b"},
                {"url":"http://192.0.2.10/\u001b]52;c;aGk=\u0007"},
                {"url":"http://user:pw@192.0.2.10/"},
                {"url":"javascript:alert(1)"},
                {"url":"http://192.0.2.10/x\r\nHost: evil"},
                {"url":"http://192.0.2.10/ok","content-type":"text/html\u001b[2J","redirectlocation":"http://evil/ x"}
            ]}"#,
        )
        .unwrap();
        assert_eq!(r.results.len(), 2, "{r:?}");
        assert_eq!(r.rejected, 5);
        let a = &r.results[0];
        assert_eq!(a.url, "http://192.0.2.10/admin");
        assert_eq!(a.content_type.as_deref(), Some("text/html; charset=utf-8"));
        assert_eq!(a.redirect.as_deref(), Some("/login"));
        let b = &r.results[1];
        assert_eq!((b.content_type.as_ref(), b.redirect.as_ref()), (None, None));
    }

    #[test]
    fn hits_are_capped() {
        let hit = r#"{"url":"http://192.0.2.10/x","status":200}"#;
        let doc = format!(
            "{{\"results\":[{}]}}",
            vec![hit; MAX_FFUF_HITS + 5].join(",")
        );
        let r = parse_ffuf_json(doc.as_bytes()).unwrap();
        assert_eq!(r.results.len(), MAX_FFUF_HITS);
        assert!(r.truncated);
    }

    /// Regression (S5 QA): entries past the cap and arrays/objects where a
    /// scalar belongs are skipped unbuilt, and a bad entry never fails the
    /// rest of the report.
    #[test]
    fn oversized_reports_are_streamed_not_built() {
        let junk = format!("[{}]", vec!["[0,{\"a\":[1,2]}]"; 2000].join(","));
        let hit = r#"{"url":"http://192.0.2.10/x","status":200}"#;
        let mut entries = vec![hit.to_owned(); MAX_FFUF_HITS];
        entries.push(junk.clone());
        entries.push(format!(
            "{{\"url\":\"http://192.0.2.10/late\",\"x\":{junk}}}"
        ));
        let doc = format!("{{\"config\":{junk},\"results\":[{}]}}", entries.join(","));
        let r = parse_ffuf_json(doc.as_bytes()).unwrap();
        assert_eq!(r.results.len(), MAX_FFUF_HITS);
        assert!(r.truncated);
        assert_eq!(r.rejected, 0);

        let inputs: Vec<String> = (0..100)
            .map(|i| format!("\"k{i}\":\"{}\"", "v".repeat(300)))
            .collect();
        let doc = format!(
            concat!(
                r#"{{"results":[{junk},"str",7,null,"#,
                r#"{{"url":"http://192.0.2.10/a","extra":{junk},"input":{{"deep":{junk},{inputs}}}}},"#,
                r#"{{"url":"http://192.0.2.10/b","input":[1]}},"#,
                r#"{{"url":"http://192.0.2.10/c","status":-1}},"#,
                r#"{{"url":"http://192.0.2.10/d","length":1.5}}]}}"#
            ),
            junk = junk,
            inputs = inputs.join(",")
        );
        let r = parse_ffuf_json(doc.as_bytes()).unwrap();
        assert_eq!(r.results.len(), 1, "{r:?}");
        assert_eq!(r.rejected, 7);
        let a = &r.results[0];
        assert_eq!(a.input.len(), MAX_INPUTS);
        assert!(!a.input.contains_key("deep"));
        assert!(a.input.values().all(|v| v.len() == MAX_INPUT_VALUE));
        // Deep nesting where a hit or a scalar belongs is skipped without
        // recursion (serde_json ignores values iteratively): no stack
        // overflow, just a rejected entry.
        let deep = format!(
            "{{\"results\":[{}{}]}}",
            "[".repeat(100_000),
            "]".repeat(100_000)
        );
        let r = parse_ffuf_json(deep.as_bytes()).unwrap();
        assert_eq!((r.results.len(), r.rejected), (0, 1));
        let deep = format!(
            "{{\"results\":[{{\"url\":{}1{}}}]}}",
            "{\"a\":".repeat(100_000),
            "}".repeat(100_000)
        );
        let r = parse_ffuf_json(deep.as_bytes()).unwrap();
        assert_eq!((r.results.len(), r.rejected), (0, 1));
    }

    fn odd_url() -> impl proptest::strategy::Strategy<Value = String> {
        use proptest::prelude::*;
        let tail = proptest::collection::vec(
            prop_oneof![
                any::<char>(),
                proptest::char::range(' ', '~'),
                Just('\u{202e}'),
                Just('\r'),
                Just('%'),
                Just('@'),
                Just(':'),
            ],
            0..40,
        )
        .prop_map(|v| v.into_iter().collect::<String>());
        let pre = prop_oneof![
            Just(""),
            Just("http://"),
            Just("HTTPS://"),
            Just("https://[2001:db8::1"),
            Just("http://a.example:"),
            Just("http://192.0.2.10/"),
        ];
        (pre, tail).prop_map(|(p, t)| format!("{p}{t}"))
    }

    proptest::proptest! {
        /// Whatever URL a report carries, a kept one is canonical, visible
        /// ASCII and parses again to itself; kept tool text is visible ASCII.
        #[test]
        fn kept_urls_are_canonical(raw in odd_url()) {
            let doc = serde_json::json!({"results": [
                {"url": raw, "redirectlocation": raw, "content-type": raw},
                {"url": raw, "status": raw},
            ]});
            let r = parse_ffuf_json(doc.to_string().as_bytes()).unwrap();
            proptest::prop_assert_eq!(r.results.len() + r.rejected, 2);
            for h in &r.results {
                proptest::prop_assert!(h.url.bytes().all(|b| b.is_ascii_graphic()), "{:?}", h.url);
                let again = crate::assets::validate::http_url(&h.url).unwrap();
                proptest::prop_assert_eq!(again.to_string(), h.url.clone());
                for t in [&h.redirect, &h.content_type].into_iter().flatten() {
                    proptest::prop_assert!(t.bytes().all(|b| b.is_ascii_graphic() || b == b' '));
                }
            }
        }
    }

    /// CRASHTOOLS-4: serde quotes the offending value in full, so a report
    /// with a long string where the list belongs is its own error message.
    #[test]
    fn a_parse_error_does_not_repeat_the_report() {
        let doc = format!("{{\"results\":\"{}\"}}", "a".repeat(1 << 20));
        let err = parse_ffuf_json(doc.as_bytes()).unwrap_err().to_string();
        assert!(err.len() < 1000, "{} bytes", err.len());
    }
}
