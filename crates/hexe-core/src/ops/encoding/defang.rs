//! `defang-ip`, `fang-ip`, `defang-url`, `fang-url`: make IP addresses and
//! URLs unclickable (`1[.]2[.]3[.]4`, `hxxps[://]example[.]com`) and back.
//!
//! All four work on bytes: text that is not UTF-8 passes through, and only
//! the ASCII patterns are touched.

use std::net::Ipv6Addr;
use std::str::FromStr;

use regex::bytes::{Regex, RegexBuilder};
use serde_json::Value;

use crate::ops::{ArgKind, ArgSpec, ArgsError, Choice, OpCx, OpError, OpGroup, OpSpec, Operation};

use super::common::{flag, impl_operation, typed, Out};

/// Compiled-size cap for the patterns here.
const REGEX_SIZE_LIMIT: usize = 1 << 20;

/// Four octets of 0–255 with dots between, and an optional `/prefix`.
const IPV4: &str = r"(?-u)(?:(?:25[0-5]|2[0-4][0-9]|[01]?[0-9][0-9]|[0-9])\.){3}(?:25[0-5]|2[0-4][0-9]|[01]?[0-9][0-9]|[0-9])(?:/[0-9]{1,2})?";

/// A full URL: scheme, `://`, a dotted host name, an optional port and an
/// optional path that stops at white space, quotes, brackets, non-ASCII
/// bytes and trailing punctuation.
const URL: &str = r#"(?i-u)[a-z]+://[-\w]+(?:\.\w[-\w]*)+(?::[0-9]+)?(?:/[^.!,?"<>\[\]{}\s\x7F-\xFF]*(?:[.!,?]+[^.!,?"<>\[\]{}\s\x7F-\xFF]+)*)?"#;

/// A domain name: dot-separated labels of letters, digits and inner
/// hyphens, ending in a top-level domain of 2–63 letters.
const DOMAIN: &str = r"(?i-u)\b(?:(?:xn--)?[a-z0-9]+(?:-[a-z0-9]+)*\.)+[a-z]{2,63}\b";

/// The longest text an IPv6 address can have (with an IPv4 tail), plus
/// two trailing punctuation characters.
const MAX_IPV6_RUN: usize = 47;

fn compile(pattern: &str) -> Result<Regex, ArgsError> {
    RegexBuilder::new(pattern)
        .size_limit(REGEX_SIZE_LIMIT)
        .build()
        .map_err(|e| ArgsError::Regex(e.to_string()))
}

/// Registry entry for `defang-ip`.
pub(super) const DEFANG_IP: OpSpec = OpSpec {
    id: "defang-ip",
    help: "Make IP addresses unclickable",
    description: "Writes the dots of every IPv4 address (with an optional /prefix) as [.] and the colons of every IPv6 address as [:]. Everything else, non-UTF-8 bytes included, passes through. An IPv6 address is a run of hex digits, colons and dots that stands on its own and parses as one.",
    title: "Defang IP addresses",
    group: OpGroup::Encoding,
    names: &["Defang IP Addresses"],
    keywords: &["ioc", "ipv4", "ipv6", "indicator", "threat intel"],
    args: &[],
    build: build_defang_ip,
    summary: None,
};

/// Registry entry for `fang-ip`.
pub(super) const FANG_IP: OpSpec = OpSpec {
    id: "fang-ip",
    help: "Restore defanged IP addresses",
    description: "Writes every [.] as a dot and every [:] as a colon, which undoes Defang IP addresses. Everything else, non-UTF-8 bytes included, passes through.",
    title: "Fang IP addresses",
    group: OpGroup::Encoding,
    names: &["Fang IP Addresses", "refang-ip"],
    keywords: &["ioc", "ipv4", "ipv6", "indicator", "refang"],
    args: &[],
    build: build_fang_ip,
    summary: None,
};

const DEFANG_URL_ARGS: &[ArgSpec] = &[
    flag("escape_dots", "Escape dots", "Write . as [.]", true),
    flag(
        "escape_http",
        "Escape http",
        "Write http as hxxp (any case)",
        true,
    ),
    flag("escape_slashes", "Escape ://", "Write :// as [://]", true),
    ArgSpec {
        key: "process",
        label: "Process",
        help: "What to defang: URLs and bare domain names, URLs only, or the whole input",
        secret: false,
        required: false,
        random_len: None,
        kind: ArgKind::Choice {
            choices: &[
                Choice {
                    value: "valid_domains_and_full_urls",
                    label: "Valid domains and full URLs",
                },
                Choice {
                    value: "only_full_urls",
                    label: "Only full URLs",
                },
                Choice {
                    value: "everything",
                    label: "Everything",
                },
            ],
            default: "valid_domains_and_full_urls",
        },
    },
];

/// Registry entry for `defang-url`.
pub(super) const DEFANG_URL: OpSpec = OpSpec {
    id: "defang-url",
    help: "Make URLs and domains unclickable",
    description: "Rewrites URLs (scheme://host…) and, by default, bare domain names so they cannot be followed by accident: . becomes [.], http becomes hxxp and :// becomes [://]. Each rewrite can be turned off, and it can be applied to the whole input instead. Everything else, non-UTF-8 bytes included, passes through.",
    title: "Defang URL",
    group: OpGroup::Encoding,
    names: &["Defang URL"],
    keywords: &["ioc", "hxxp", "indicator", "threat intel", "domain"],
    args: DEFANG_URL_ARGS,
    build: build_defang_url,
    summary: None,
};

const FANG_URL_ARGS: &[ArgSpec] = &[
    flag("restore_dots", "Restore [.]", "Write [.] as .", true),
    flag("restore_http", "Restore hxxp", "Write hxxp as http", true),
    flag("restore_slashes", "Restore ://", "Write [://] as ://", true),
];

/// Registry entry for `fang-url`.
pub(super) const FANG_URL: OpSpec = OpSpec {
    id: "fang-url",
    help: "Restore defanged URLs",
    description: "Writes [.] as a dot, hxxp as http and [://] as ://, anywhere in the input; each can be turned off. Everything else, non-UTF-8 bytes included, passes through.",
    title: "Fang URL",
    group: OpGroup::Encoding,
    names: &["Fang URL", "refang-url"],
    keywords: &["ioc", "hxxp", "indicator", "refang"],
    args: FANG_URL_ARGS,
    build: build_fang_url,
    summary: None,
};

/// Copies `input`, handing every match of `pattern` to `rewrite`.
fn rewrite_matches(
    input: &[u8],
    pattern: &Regex,
    out: &mut Out<'_, '_>,
    mut rewrite: impl FnMut(&[u8], &mut Out<'_, '_>) -> Result<(), OpError>,
) -> Result<(), OpError> {
    let mut last = 0;
    for m in pattern.find_iter(input) {
        out.push(input.get(last..m.start()).unwrap_or_default())?;
        rewrite(m.as_bytes(), out)?;
        last = m.end();
    }
    out.push(input.get(last..).unwrap_or_default())
}

/// `text` with every `from` byte written as `to`.
fn bracket(text: &[u8], from: u8, to: &[u8], out: &mut Out<'_, '_>) -> Result<(), OpError> {
    for &b in text {
        if b == from {
            out.push(to)?;
        } else {
            out.byte(b)?;
        }
    }
    Ok(())
}

/// `defang-ip`, built.
#[derive(Debug, Clone)]
struct DefangIp {
    ipv4: Regex,
}

/// The length of the IPv6 address `run` starts with, when `run` (hex
/// digits, colons and dots) is one, give or take two trailing punctuation
/// characters.
fn ipv6_len(run: &[u8]) -> Option<usize> {
    // A bare `::` parses as an address but is far more often punctuation.
    if run.len() > MAX_IPV6_RUN || !run.iter().any(u8::is_ascii_hexdigit) {
        return None;
    }
    let mut candidate = run;
    for _ in 0..3 {
        let text = std::str::from_utf8(candidate).ok()?;
        if candidate.iter().filter(|&&b| b == b':').count() >= 2 && Ipv6Addr::from_str(text).is_ok()
        {
            return Some(candidate.len());
        }
        match candidate.split_last() {
            Some((b'.' | b':', rest)) => candidate = rest,
            _ => return None,
        }
    }
    None
}

impl DefangIp {
    /// The IPv6 pass: colons (and the dots of an IPv4 tail) in brackets.
    fn ipv6(input: &[u8], out: &mut Out<'_, '_>) -> Result<(), OpError> {
        let in_run = |b: u8| b.is_ascii_hexdigit() || b == b':' || b == b'.';
        let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
        let mut i = 0;
        while let Some(&b) = input.get(i) {
            if !in_run(b) {
                out.byte(b)?;
                i += 1;
                continue;
            }
            let rest = input.get(i..).unwrap_or_default();
            let len = rest.iter().take_while(|&&b| in_run(b)).count();
            let run = rest.get(..len).unwrap_or_default();
            let alone = !i
                .checked_sub(1)
                .and_then(|p| input.get(p))
                .is_some_and(|&b| is_word(b))
                && !input.get(i + len).is_some_and(|&b| is_word(b));
            let address = if alone { ipv6_len(run) } else { None }.unwrap_or(0);
            for &b in run.get(..address).unwrap_or_default() {
                match b {
                    b':' => out.push(b"[:]")?,
                    b'.' => out.push(b"[.]")?,
                    other => out.byte(other)?,
                }
            }
            out.push(run.get(address..).unwrap_or_default())?;
            i += len;
        }
        Ok(())
    }

    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        // IPv6 first, so that the IPv4 tail of a mapped address is bracketed
        // as part of it; the IPv4 pass then sees no plain dots there.
        let mut pass = Out::new(cx, input.len());
        Self::ipv6(input, &mut pass)?;
        let pass = pass.finish();
        let mut out = Out::new(cx, pass.len());
        rewrite_matches(&pass, &self.ipv4, &mut out, |m, out| {
            bracket(m, b'.', b"[.]", out)
        })?;
        Ok(out.finish())
    }
}

impl_operation!(DefangIp, DEFANG_IP);

/// `fang-ip`, built.
#[derive(Debug, Clone, Copy)]
struct FangIp;

impl FangIp {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut out = Out::new(cx, input.len());
        let mut i = 0;
        while let Some(&b) = input.get(i) {
            match input.get(i..i + 3) {
                Some(b"[.]") => {
                    out.byte(b'.')?;
                    i += 3;
                }
                Some(b"[:]") => {
                    out.byte(b':')?;
                    i += 3;
                }
                _ => {
                    out.byte(b)?;
                    i += 1;
                }
            }
        }
        Ok(out.finish())
    }
}

impl_operation!(FangIp, FANG_IP);

/// Which rewrites a URL operation applies.
#[derive(Debug, Clone, Copy)]
struct Parts {
    dots: bool,
    http: bool,
    slashes: bool,
}

impl Parts {
    /// Defangs `text` in one pass (the three rewrites never overlap).
    fn defang(self, text: &[u8], out: &mut Out<'_, '_>) -> Result<(), OpError> {
        let mut i = 0;
        while let Some(&b) = text.get(i) {
            let rest = text.get(i..).unwrap_or_default();
            if self.dots && b == b'.' {
                out.push(b"[.]")?;
                i += 1;
            } else if self.http
                && rest
                    .get(..4)
                    .is_some_and(|w| w.eq_ignore_ascii_case(b"http"))
            {
                out.push(b"hxxp")?;
                i += 4;
            } else if self.slashes && rest.starts_with(b"://") {
                out.push(b"[://]")?;
                i += 3;
            } else {
                out.byte(b)?;
                i += 1;
            }
        }
        Ok(())
    }

    /// Fangs `text` in one pass.
    fn fang(self, text: &[u8], out: &mut Out<'_, '_>) -> Result<(), OpError> {
        let mut i = 0;
        while let Some(&b) = text.get(i) {
            let rest = text.get(i..).unwrap_or_default();
            if self.dots && rest.starts_with(b"[.]") {
                out.byte(b'.')?;
                i += 3;
            } else if self.http && rest.starts_with(b"hxxp") {
                out.push(b"http")?;
                i += 4;
            } else if self.slashes && rest.starts_with(b"[://]") {
                out.push(b"://")?;
                i += 5;
            } else {
                out.byte(b)?;
                i += 1;
            }
        }
        Ok(())
    }
}

/// What `defang-url` looks for.
#[derive(Debug, Clone)]
enum Process {
    DomainsAndUrls { url: Regex, domain: Regex },
    Urls { url: Regex },
    Everything,
}

/// `defang-url`, built.
#[derive(Debug, Clone)]
struct DefangUrl {
    parts: Parts,
    process: Process,
}

impl DefangUrl {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let parts = self.parts;
        let mut out = Out::new(cx, input.len());
        match &self.process {
            Process::Everything => parts.defang(input, &mut out)?,
            Process::Urls { url } => {
                rewrite_matches(input, url, &mut out, |m, out| parts.defang(m, out))?;
            }
            Process::DomainsAndUrls { url, domain } => {
                // URLs first, then domain names in what that left.
                let mut pass = Out::new(cx, input.len());
                rewrite_matches(input, url, &mut pass, |m, out| parts.defang(m, out))?;
                let pass = pass.finish();
                rewrite_matches(&pass, domain, &mut out, |m, out| parts.defang(m, out))?;
            }
        }
        Ok(out.finish())
    }
}

impl_operation!(DefangUrl, DEFANG_URL);

/// `fang-url`, built.
#[derive(Debug, Clone, Copy)]
struct FangUrl {
    parts: Parts,
}

impl FangUrl {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        let mut out = Out::new(cx, input.len());
        self.parts.fang(input, &mut out)?;
        Ok(out.finish())
    }
}

impl_operation!(FangUrl, FANG_URL);

fn build_defang_ip(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    typed(DEFANG_IP.args, args)?;
    Ok(Box::new(DefangIp {
        ipv4: compile(IPV4)?,
    }))
}

fn build_fang_ip(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    typed(FANG_IP.args, args)?;
    Ok(Box::new(FangIp))
}

fn build_defang_url(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(DEFANG_URL_ARGS, args)?;
    let process = match args.choice("process") {
        "only_full_urls" => Process::Urls { url: compile(URL)? },
        "everything" => Process::Everything,
        _ => Process::DomainsAndUrls {
            url: compile(URL)?,
            domain: compile(DOMAIN)?,
        },
    };
    Ok(Box::new(DefangUrl {
        parts: Parts {
            dots: args.flag("escape_dots"),
            http: args.flag("escape_http"),
            slashes: args.flag("escape_slashes"),
        },
        process,
    }))
}

fn build_fang_url(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(FANG_URL_ARGS, args)?;
    Ok(Box::new(FangUrl {
        parts: Parts {
            dots: args.flag("restore_dots"),
            http: args.flag("restore_http"),
            slashes: args.flag("restore_slashes"),
        },
    }))
}
