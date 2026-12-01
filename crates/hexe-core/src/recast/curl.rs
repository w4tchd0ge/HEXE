//! curl command lines ⇄ requests: parsing pasted "Copy as cURL" output
//! (Chrome, Firefox, hand-written) and generating it ([`to_curl`]).
//!
//! The parser models what curl would put on the wire, with one deliberate
//! difference: curl's implicit `User-Agent: curl/x` and `Accept: */*` are
//! **not** added, so the pasted request carries exactly the headers the
//! command names (plus `Host`, and the framing/`Content-Type` that `-d`/`-F`
//! imply). `-H 'Name:'` removes a header (including the implied ones) and
//! `-H 'Name;'` sends it empty, as in curl. Options that read files
//! (`-d @f`, `-F f=@path`, `-T`, `-K`) cannot be honoured from a paste and
//! produce warnings; unknown options are ignored with a warning.

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;

use super::paste::{PasteError, PasteFormat, PasteHints, Pasted};
use super::shell;
use crate::http::{HttpMessage, HttpVersion, Span};
use crate::net::{parse_authority, Scheme, Target};

/// `Accept-Encoding` sent for `--compressed` (curl's list).
const COMPRESSED: &[u8] = b"deflate, gzip, br, zstd";

/// What an option does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opt {
    Request,
    Header,
    Data(DataKind),
    Json,
    Cookie,
    User,
    UserAgent,
    Referer,
    Range,
    Bearer,
    Url,
    Form {
        literal: bool,
    },
    MaxRedirs,
    Get,
    Head,
    Insecure,
    Compressed,
    Version(HttpVersion),
    Location,
    /// Takes a value that does not affect the request.
    IgnoreValue,
    /// Takes a value we cannot honour (warned).
    UnsupportedValue,
    /// A flag that does not affect the request.
    IgnoreFlag,
    /// A flag we cannot honour (warned).
    UnsupportedFlag,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DataKind {
    /// `-d`, `--data`, `--data-ascii`: `@file` reads a file.
    Ascii,
    /// `--data-raw`: literal.
    Raw,
    /// `--data-binary`: `@file` reads a file.
    Binary,
    /// `--data-urlencode`.
    UrlEncode,
}

impl Opt {
    fn takes_value(self) -> bool {
        !matches!(
            self,
            Self::Get
                | Self::Head
                | Self::Insecure
                | Self::Compressed
                | Self::Version(_)
                | Self::Location
                | Self::IgnoreFlag
                | Self::UnsupportedFlag
        )
    }
}

fn short_opt(c: u8) -> Option<Opt> {
    Some(match c {
        b'X' => Opt::Request,
        b'H' => Opt::Header,
        b'd' => Opt::Data(DataKind::Ascii),
        b'b' => Opt::Cookie,
        b'u' => Opt::User,
        b'A' => Opt::UserAgent,
        b'e' => Opt::Referer,
        b'r' => Opt::Range,
        b'F' => Opt::Form { literal: false },
        b'G' => Opt::Get,
        b'I' => Opt::Head,
        b'k' => Opt::Insecure,
        b'L' => Opt::Location,
        b'0' => Opt::Version(HttpVersion::Http10),
        b'o' | b'x' | b'U' | b'm' | b'w' | b'E' | b'c' | b'D' | b'y' | b'Y' | b'z' | b'C'
        | b'P' | b'Q' | b't' => Opt::IgnoreValue,
        b'T' | b'K' => Opt::UnsupportedValue,
        b's' | b'S' | b'v' | b'i' | b'f' | b'g' | b'N' | b'#' | b'O' | b'J' | b'R' | b'q'
        | b'Z' | b'4' | b'6' | b'l' | b'j' | b'p' | b'B' => Opt::IgnoreFlag,
        b'n' => Opt::UnsupportedFlag,
        _ => return None,
    })
}

fn long_opt(name: &[u8]) -> Option<Opt> {
    let name = std::str::from_utf8(name).ok()?;
    Some(match name {
        "request" => Opt::Request,
        "header" => Opt::Header,
        "data" | "data-ascii" => Opt::Data(DataKind::Ascii),
        "data-raw" => Opt::Data(DataKind::Raw),
        "data-binary" => Opt::Data(DataKind::Binary),
        "data-urlencode" => Opt::Data(DataKind::UrlEncode),
        "json" => Opt::Json,
        "cookie" => Opt::Cookie,
        "user" => Opt::User,
        "user-agent" => Opt::UserAgent,
        "referer" => Opt::Referer,
        "range" => Opt::Range,
        "oauth2-bearer" => Opt::Bearer,
        "url" => Opt::Url,
        "form" => Opt::Form { literal: false },
        "form-string" => Opt::Form { literal: true },
        "max-redirs" => Opt::MaxRedirs,
        "get" => Opt::Get,
        "head" => Opt::Head,
        "insecure" => Opt::Insecure,
        "compressed" => Opt::Compressed,
        "http2" | "http2-prior-knowledge" => Opt::Version(HttpVersion::Http2),
        "http1.1" => Opt::Version(HttpVersion::Http11),
        "http1.0" => Opt::Version(HttpVersion::Http10),
        "location" | "location-trusted" => Opt::Location,
        "output"
        | "proxy"
        | "proxy-user"
        | "max-time"
        | "connect-timeout"
        | "write-out"
        | "resolve"
        | "connect-to"
        | "cacert"
        | "capath"
        | "cert"
        | "key"
        | "cert-type"
        | "key-type"
        | "pass"
        | "retry"
        | "retry-delay"
        | "retry-max-time"
        | "cookie-jar"
        | "interface"
        | "limit-rate"
        | "speed-limit"
        | "speed-time"
        | "time-cond"
        | "proto"
        | "proto-redir"
        | "dns-servers"
        | "expect100-timeout"
        | "keepalive-time"
        | "dump-header"
        | "trace"
        | "trace-ascii"
        | "stderr"
        | "ciphers"
        | "tls-max"
        | "pinnedpubkey"
        | "noproxy"
        | "proxy-header"
        | "happy-eyeballs-timeout-ms"
        | "quote"
        | "output-dir"
        | "create-file-mode"
        | "max-filesize"
        | "local-port"
        | "doh-url"
        | "netrc-file"
        | "ech"
        | "curves"
        | "proxy-cacert"
        | "proxy-insecure"
        | "socks5"
        | "socks5-hostname"
        | "preproxy"
        | "parallel-max"
        | "rate"
        | "etag-save"
        | "etag-compare"
        | "hsts"
        | "alt-svc"
        | "variable"
        | "sasl-authzid"
        | "service-name"
        | "login-options" => Opt::IgnoreValue,
        "upload-file"
        | "config"
        | "unix-socket"
        | "abstract-unix-socket"
        | "aws-sigv4"
        | "expand-url"
        | "expand-data"
        | "expand-header" => Opt::UnsupportedValue,
        "digest" | "ntlm" | "negotiate" | "anyauth" | "netrc" | "netrc-optional" | "http3"
        | "http3-only" | "proxy-digest" | "proxy-ntlm" => Opt::UnsupportedFlag,
        _ if name.starts_with("no-") => Opt::IgnoreFlag,
        "silent"
        | "show-error"
        | "verbose"
        | "include"
        | "fail"
        | "fail-with-body"
        | "fail-early"
        | "globoff"
        | "path-as-is"
        | "progress-bar"
        | "remote-name"
        | "remote-name-all"
        | "remote-header-name"
        | "remote-time"
        | "tr-encoding"
        | "raw"
        | "parallel"
        | "ssl-no-revoke"
        | "ssl-reqd"
        | "ssl"
        | "tlsv1"
        | "tlsv1.0"
        | "tlsv1.1"
        | "tlsv1.2"
        | "tlsv1.3"
        | "ipv4"
        | "ipv6"
        | "tcp-nodelay"
        | "tcp-fastopen"
        | "basic"
        | "create-dirs"
        | "styled-output"
        | "suppress-connect-headers"
        | "xattr"
        | "disable"
        | "disable-eprt"
        | "disable-epsv"
        | "ignore-content-length"
        | "sslv2"
        | "sslv3"
        | "false-start"
        | "cert-status"
        | "doh-insecure"
        | "http0.9"
        | "list-only"
        | "append"
        | "manual"
        | "help"
        | "version"
        | "trace-time"
        | "junk-session-cookies"
        | "post301"
        | "post302"
        | "post303"
        | "proxytunnel"
        | "compressed-ssh"
        | "retry-connrefused"
        | "retry-all-errors"
        | "sessionid"
        | "alpn"
        | "npn"
        | "keepalive"
        | "fail-unknown"
        | "skip-existing"
        | "location-trusted-yes" => Opt::IgnoreFlag,
        _ => return None,
    })
}

/// One `-F` part.
#[derive(Debug, Clone)]
struct FormPart {
    name: Vec<u8>,
    filename: Option<Vec<u8>>,
    content_type: Option<Vec<u8>>,
    content: Vec<u8>,
}

/// A header entry; `implied` ones yield to explicit `-H` of the same name.
#[derive(Debug, Clone)]
struct HeaderEntry {
    name: Vec<u8>,
    value: Vec<u8>,
    implied: bool,
}

/// Everything the options say, before the request is assembled.
#[derive(Debug, Default)]
struct CurlArgs {
    method: Option<Vec<u8>>,
    url: Option<Vec<u8>>,
    headers: Vec<HeaderEntry>,
    /// Lower-cased names removed with `-H 'Name:'`.
    removed: Vec<Vec<u8>>,
    data: Vec<Vec<u8>>,
    json: bool,
    form: Vec<FormPart>,
    cookies: Vec<Vec<u8>>,
    cookie_at: Option<usize>,
    user: Option<Vec<u8>>,
    get: bool,
    head: bool,
    compressed: bool,
    version: Option<HttpVersion>,
    hints: PasteHints,
}

fn lossy(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Parses a curl command line (the input is known to start with `curl`).
pub(crate) fn parse(input: &[u8]) -> Result<Pasted, PasteError> {
    let words = shell::split(input).map_err(PasteError::Shell)?;
    let mut warnings = Vec::new();
    let mut words = words.into_iter();
    // The command name itself.
    words.next();
    let mut args = CurlArgs::default();
    let mut options_done = false;
    while let Some(word) = words.next() {
        if options_done || word.len() < 2 || !word.starts_with(b"-") {
            set_url(&mut args, word, &mut warnings);
            continue;
        }
        if word == b"--" {
            options_done = true;
            continue;
        }
        if let Some(name) = word.strip_prefix(b"--") {
            let Some(opt) = long_opt(name) else {
                warnings.push(format!("ignored unknown option --{}", lossy(name)));
                continue;
            };
            let value = if opt.takes_value() {
                match words.next() {
                    Some(v) => Some(v),
                    None => {
                        warnings.push(format!("option --{} has no value", lossy(name)));
                        break;
                    }
                }
            } else {
                None
            };
            apply(&mut args, opt, &lossy(&word), value, &mut warnings);
            continue;
        }
        // A cluster of short options, e.g. `-sSL` or `-XPOST`.
        let cluster = word.get(1..).unwrap_or_default();
        let mut i = 0;
        while let Some(&c) = cluster.get(i) {
            i += 1;
            let Some(opt) = short_opt(c) else {
                warnings.push(format!("ignored unknown option -{}", c as char));
                continue;
            };
            let flag = format!("-{}", c as char);
            if opt.takes_value() {
                let rest = cluster.get(i..).unwrap_or_default();
                let value = if rest.is_empty() {
                    words.next()
                } else {
                    Some(rest.to_vec())
                };
                if value.is_none() {
                    warnings.push(format!("option {flag} has no value"));
                }
                apply(&mut args, opt, &flag, value, &mut warnings);
                break;
            }
            apply(&mut args, opt, &flag, None, &mut warnings);
        }
    }
    build(args, warnings)
}

fn set_url(args: &mut CurlArgs, url: Vec<u8>, warnings: &mut Vec<String>) {
    if args.url.is_some() {
        warnings.push(format!("ignored extra URL {}", lossy(&url)));
    } else {
        args.url = Some(url);
    }
}

fn apply(
    args: &mut CurlArgs,
    opt: Opt,
    flag: &str,
    value: Option<Vec<u8>>,
    warnings: &mut Vec<String>,
) {
    let Some(v) = value else {
        match opt {
            Opt::Get => args.get = true,
            Opt::Head => args.head = true,
            Opt::Insecure => args.hints.insecure = true,
            Opt::Compressed => args.compressed = true,
            Opt::Version(v) => args.version = Some(v),
            Opt::Location => args.hints.follow_redirects = true,
            Opt::UnsupportedFlag => warnings.push(format!("ignored unsupported option {flag}")),
            _ => {}
        }
        return;
    };
    match opt {
        Opt::Request => args.method = Some(v),
        Opt::Header => header(args, &v, warnings),
        Opt::Data(kind) => data(args, kind, v, flag, warnings),
        Opt::Json => {
            args.json = true;
            data(args, DataKind::Binary, v, flag, warnings);
        }
        Opt::Cookie => {
            if v.contains(&b'=') {
                args.cookie_at.get_or_insert(args.headers.len());
                args.cookies.push(v);
            } else {
                warnings.push(format!(
                    "ignored {flag} {}: reading a cookie file is not supported",
                    lossy(&v)
                ));
            }
        }
        Opt::User => {
            if !v.contains(&b':') {
                warnings.push(format!("{flag} has no password; using an empty one"));
            }
            args.user = Some(v);
        }
        Opt::UserAgent => implied(args, b"User-Agent", v),
        Opt::Referer => {
            // `;auto` asks curl to set Referer on redirects; it is not part
            // of the value.
            let v = v.strip_suffix(b";auto").map(<[u8]>::to_vec).unwrap_or(v);
            if !v.is_empty() {
                implied(args, b"Referer", v);
            }
        }
        Opt::Range => {
            let mut r = b"bytes=".to_vec();
            r.extend_from_slice(&v);
            implied(args, b"Range", r);
        }
        Opt::Bearer => {
            let mut a = b"Bearer ".to_vec();
            a.extend_from_slice(&v);
            implied(args, b"Authorization", a);
        }
        Opt::Url => set_url(args, v, warnings),
        Opt::Form { literal } => form(args, &v, literal, warnings),
        Opt::MaxRedirs => {
            args.hints.max_redirects = std::str::from_utf8(&v).ok().and_then(|s| s.parse().ok());
        }
        Opt::UnsupportedValue => {
            warnings.push(format!("ignored unsupported option {flag} {}", lossy(&v)))
        }
        _ => {}
    }
}

fn implied(args: &mut CurlArgs, name: &[u8], value: Vec<u8>) {
    args.headers.push(HeaderEntry {
        name: name.to_vec(),
        value,
        implied: true,
    });
}

/// `-H`: `Name: value`, `Name;` (empty) or `Name:` (remove).
fn header(args: &mut CurlArgs, h: &[u8], warnings: &mut Vec<String>) {
    if h.starts_with(b"@") {
        warnings.push(format!(
            "ignored -H {}: reading headers from a file is not supported",
            lossy(h)
        ));
        return;
    }
    if let Some(colon) = h.iter().position(|&b| b == b':') {
        let name = h.get(..colon).unwrap_or_default().trim_ascii().to_vec();
        let value = h.get(colon + 1..).unwrap_or_default().trim_ascii_start();
        if name.is_empty() {
            warnings.push(format!("ignored malformed header {}", lossy(h)));
        } else if value.trim_ascii().is_empty() {
            let lower = name.to_ascii_lowercase();
            args.headers
                .retain(|e| !e.name.eq_ignore_ascii_case(&lower));
            args.removed.push(lower);
        } else {
            args.headers.push(HeaderEntry {
                name,
                value: value.to_vec(),
                implied: false,
            });
        }
    } else if let Some(name) = h.trim_ascii().strip_suffix(b";") {
        args.headers.push(HeaderEntry {
            name: name.trim_ascii().to_vec(),
            value: Vec::new(),
            implied: false,
        });
    } else {
        warnings.push(format!("ignored malformed header {}", lossy(h)));
    }
}

fn data(args: &mut CurlArgs, kind: DataKind, v: Vec<u8>, flag: &str, warnings: &mut Vec<String>) {
    let reads_file = |v: &[u8]| v.starts_with(b"@");
    let piece = match kind {
        DataKind::Raw => v,
        DataKind::Ascii | DataKind::Binary => {
            if reads_file(&v) {
                warnings.push(format!(
                    "{flag} {}: reading a file is not supported; used literally",
                    lossy(&v)
                ));
            }
            v
        }
        DataKind::UrlEncode => {
            // `content`, `=content`, `name=content`, `@file`, `name@file`.
            let eq = v.iter().position(|&b| b == b'=');
            let at = v.iter().position(|&b| b == b'@');
            match (eq, at) {
                (Some(e), _) if at.is_none_or(|a| e < a) => {
                    let (name, content) = v.split_at(e);
                    let mut out = name.to_vec();
                    if !name.is_empty() {
                        out.push(b'=');
                    }
                    out.extend(urlencode(content.get(1..).unwrap_or_default()).bytes());
                    out
                }
                (_, Some(_)) => {
                    warnings.push(format!(
                        "{flag} {}: reading a file is not supported; used literally",
                        lossy(&v)
                    ));
                    v
                }
                _ => urlencode(&v).into_bytes(),
            }
        }
    };
    args.data.push(piece);
}

/// `-F name=value[;type=…][;filename=…]`, `name=@file`, `name=<file`.
fn form(args: &mut CurlArgs, v: &[u8], literal: bool, warnings: &mut Vec<String>) {
    let Some(eq) = v.iter().position(|&b| b == b'=') else {
        warnings.push(format!("ignored malformed form field {}", lossy(v)));
        return;
    };
    let name = v.get(..eq).unwrap_or_default().to_vec();
    let rest = v.get(eq + 1..).unwrap_or_default();
    let mut part = FormPart {
        name,
        filename: None,
        content_type: None,
        content: Vec::new(),
    };
    if literal {
        part.content = rest.to_vec();
        args.form.push(part);
        return;
    }
    let (value, params) = if let Some(q) = rest.strip_prefix(b"\"") {
        // A quoted value: everything up to the closing quote, `\"` escapes.
        let mut out = Vec::new();
        let mut i = 0;
        while let Some(&c) = q.get(i) {
            match c {
                b'\\' if matches!(q.get(i + 1), Some(b'"' | b'\\')) => {
                    out.extend(q.get(i + 1).copied());
                    i += 2;
                }
                b'"' => {
                    i += 1;
                    break;
                }
                c => {
                    out.push(c);
                    i += 1;
                }
            }
        }
        (out, q.get(i..).unwrap_or_default())
    } else {
        let cut = param_start(rest).unwrap_or(rest.len());
        (
            rest.get(..cut).unwrap_or_default().to_vec(),
            rest.get(cut..).unwrap_or_default(),
        )
    };
    for p in params.split(|&b| b == b';').filter(|p| !p.is_empty()) {
        let p = p.trim_ascii();
        if let Some(t) = strip_prefix_ci(p, b"type=") {
            part.content_type = Some(t.to_vec());
        } else if let Some(f) = strip_prefix_ci(p, b"filename=") {
            let f = f.strip_prefix(b"\"").unwrap_or(f);
            let f = f.strip_suffix(b"\"").unwrap_or(f);
            part.filename = Some(f.to_vec());
        } else if !p.is_empty() {
            warnings.push(format!("ignored form parameter {}", lossy(p)));
        }
    }
    if let Some(path) = value
        .strip_prefix(b"@")
        .or_else(|| value.strip_prefix(b"<"))
    {
        warnings.push(format!(
            "-F {}: reading a file is not supported; the part is empty",
            lossy(v)
        ));
        if value.starts_with(b"@") && part.filename.is_none() {
            let base = path
                .rsplit(|&b| b == b'/' || b == b'\\')
                .next()
                .unwrap_or(path);
            part.filename = Some(base.to_vec());
        }
    } else {
        part.content = value;
    }
    args.form.push(part);
}

/// Where `;type=`/`;filename=` parameters start in an unquoted `-F` value.
fn param_start(v: &[u8]) -> Option<usize> {
    v.iter().enumerate().find_map(|(i, &b)| {
        let rest = v.get(i + 1..)?;
        (b == b';'
            && (strip_prefix_ci(rest, b"type=").is_some()
                || strip_prefix_ci(rest, b"filename=").is_some()
                || strip_prefix_ci(rest, b"headers=").is_some()))
        .then_some(i)
    })
}

fn strip_prefix_ci<'a>(s: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| s.get(prefix.len()..).unwrap_or_default())
}

/// curl's URL encoding: everything but `A-Za-z0-9-._~` as `%XX`.
fn urlencode(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len() * 3);
    for &c in b {
        if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'_' | b'~') {
            out.push(c as char);
        } else {
            out.push_str(&format!("%{c:02X}"));
        }
    }
    out
}

fn percent_decode(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while let Some(&c) = b.get(i) {
        let hex = |j: usize| b.get(j).and_then(|&h| (h as char).to_digit(16));
        match (c, hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push(u8::try_from(h * 16 + l).unwrap_or(b'?'));
                i += 3;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// A parsed URL: target, origin-form path+query, and userinfo.
struct Url {
    target: Target,
    path: Vec<u8>,
    userinfo: Option<Vec<u8>>,
}

fn parse_url(url: &[u8]) -> Result<Url, PasteError> {
    let bad = || PasteError::BadUrl(lossy(url));
    let url = url.trim_ascii();
    // Only a leading `scheme://` counts: a `://` further on (e.g. in the
    // query of a scheme-less URL) does not.
    let scheme_end = url.windows(3).position(|w| w == b"://").filter(|&i| {
        url.get(..i).is_some_and(|s| {
            s.first().is_some_and(u8::is_ascii_alphabetic)
                && s.iter()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        })
    });
    let (scheme, rest) = match scheme_end {
        Some(i) => (
            Scheme::from_bytes(url.get(..i).unwrap_or_default()).ok_or_else(bad)?,
            url.get(i + 3..).unwrap_or_default(),
        ),
        None => (Scheme::Http, url),
    };
    let end = rest
        .iter()
        .position(|&b| matches!(b, b'/' | b'?' | b'#'))
        .unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    let (userinfo, hostport) = match authority.iter().rposition(|&b| b == b'@') {
        Some(i) => (
            Some(authority.get(..i).unwrap_or_default().to_vec()),
            authority.get(i + 1..).unwrap_or_default(),
        ),
        None => (None, authority),
    };
    let (host, port) = parse_authority(hostport, scheme.default_port()).ok_or_else(bad)?;
    let tail = tail
        .iter()
        .position(|&b| b == b'#')
        .map_or(tail, |i| tail.get(..i).unwrap_or_default());
    let path = if tail.starts_with(b"/") {
        tail.to_vec()
    } else {
        let mut p = b"/".to_vec();
        p.extend_from_slice(tail);
        p
    };
    Ok(Url {
        target: Target::new(scheme, host, port),
        path,
        userinfo,
    })
}

/// Lays out the multipart body for `parts`, with a boundary that occurs in
/// none of them.
fn multipart(parts: &[FormPart]) -> (Vec<u8>, Vec<u8>) {
    // FNV-1a over the content, so the boundary is deterministic.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for p in parts {
        for &b in p.name.iter().chain(&p.content) {
            hash = (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    let boundary = loop {
        let candidate = format!("------------------------{hash:016x}").into_bytes();
        let clash = parts.iter().any(|p| {
            p.content
                .windows(candidate.len())
                .any(|w| w == candidate.as_slice())
        });
        if !clash {
            break candidate;
        }
        hash = hash.wrapping_add(1).wrapping_mul(0x0100_0000_01b3);
    };
    let mut body = Vec::new();
    for p in parts {
        body.extend_from_slice(b"--");
        body.extend_from_slice(&boundary);
        body.extend_from_slice(b"\r\nContent-Disposition: form-data; name=\"");
        body.extend_from_slice(&p.name);
        body.push(b'"');
        if let Some(f) = &p.filename {
            body.extend_from_slice(b"; filename=\"");
            body.extend_from_slice(f);
            body.push(b'"');
        }
        body.extend_from_slice(b"\r\n");
        if let Some(t) = &p.content_type {
            body.extend_from_slice(b"Content-Type: ");
            body.extend_from_slice(t);
            body.extend_from_slice(b"\r\n");
        } else if p.filename.is_some() {
            body.extend_from_slice(b"Content-Type: application/octet-stream\r\n");
        }
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(&p.content);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(b"--");
    body.extend_from_slice(&boundary);
    body.extend_from_slice(b"--\r\n");
    (boundary, body)
}

fn build(mut args: CurlArgs, mut warnings: Vec<String>) -> Result<Pasted, PasteError> {
    let url = args.url.take().ok_or(PasteError::NoUrl)?;
    let url = parse_url(&url)?;
    let mut path = url.path;

    // Body and method.
    let mut body: Option<Vec<u8>> = None;
    let mut content_type: Option<Vec<u8>> = None;
    if !args.form.is_empty() {
        if !args.data.is_empty() {
            warnings.push("-d and -F cannot be combined; the -d data was dropped".into());
        }
        let (boundary, b) = multipart(&args.form);
        let mut ct = b"multipart/form-data; boundary=".to_vec();
        ct.extend_from_slice(&boundary);
        content_type = Some(ct);
        body = Some(b);
    } else if !args.data.is_empty() {
        let joined = args.data.join(&b'&');
        if args.get {
            path.push(if path.contains(&b'?') { b'&' } else { b'?' });
            path.extend_from_slice(&joined);
        } else {
            content_type = Some(if args.json {
                b"application/json".to_vec()
            } else {
                b"application/x-www-form-urlencoded".to_vec()
            });
            body = Some(joined);
        }
    }
    let method = match args.method.take() {
        Some(m) => m,
        None if args.head => b"HEAD".to_vec(),
        None if body.is_some() => b"POST".to_vec(),
        None => b"GET".to_vec(),
    };

    // Implied headers, in command-line order where they came from options.
    if let Some(user) = args
        .user
        .take()
        .or_else(|| url.userinfo.map(|u| percent_decode(&u)))
    {
        let mut user = user;
        if !user.contains(&b':') {
            user.push(b':');
        }
        let mut v = b"Basic ".to_vec();
        v.extend(STANDARD.encode(&user).bytes());
        implied(&mut args, b"Authorization", v);
    }
    if !args.cookies.is_empty() {
        let at = args
            .cookie_at
            .unwrap_or(args.headers.len())
            .min(args.headers.len());
        args.headers.insert(
            at,
            HeaderEntry {
                name: b"Cookie".to_vec(),
                value: args.cookies.join(&b"; "[..]),
                implied: true,
            },
        );
    }
    if args.json {
        implied(&mut args, b"Accept", b"application/json".to_vec());
    }
    if args.compressed {
        implied(&mut args, b"Accept-Encoding", COMPRESSED.to_vec());
    }
    if let Some(ct) = content_type {
        implied(&mut args, b"Content-Type", ct);
    }
    let has_framing = args.headers.iter().any(|h| {
        !h.implied
            && (h.name.eq_ignore_ascii_case(b"content-length")
                || h.name.eq_ignore_ascii_case(b"transfer-encoding"))
    });
    if let Some(b) = &body {
        if !has_framing {
            implied(
                &mut args,
                b"Content-Length",
                b.len().to_string().into_bytes(),
            );
        }
    }

    let removed = |name: &[u8]| args.removed.iter().any(|r| r.eq_ignore_ascii_case(name));
    let explicit = |name: &[u8]| {
        args.headers
            .iter()
            .any(|h| !h.implied && h.name.eq_ignore_ascii_case(name))
    };

    // Assemble: request line, Host (explicit value first if given), the rest.
    let version = match args.version {
        Some(HttpVersion::Http2) => &b"HTTP/2"[..],
        Some(HttpVersion::Http10) => b"HTTP/1.0",
        _ => b"HTTP/1.1",
    };
    let mut out = Vec::new();
    out.extend_from_slice(&method);
    out.push(b' ');
    out.extend_from_slice(&path);
    out.push(b' ');
    out.extend_from_slice(version);
    out.extend_from_slice(b"\r\n");
    let push = |out: &mut Vec<u8>, name: &[u8], value: &[u8]| {
        out.extend_from_slice(name);
        out.extend_from_slice(b": ");
        out.extend_from_slice(value);
        out.extend_from_slice(b"\r\n");
    };
    let explicit_hosts: Vec<&HeaderEntry> = args
        .headers
        .iter()
        .filter(|h| h.name.eq_ignore_ascii_case(b"host"))
        .collect();
    if explicit_hosts.is_empty() {
        if !removed(b"host") {
            push(&mut out, b"Host", url.target.authority().as_bytes());
        }
    } else {
        for h in explicit_hosts {
            push(&mut out, &h.name, &h.value);
        }
    }
    for h in &args.headers {
        if h.name.eq_ignore_ascii_case(b"host") {
            continue;
        }
        if h.implied && (explicit(&h.name) || removed(&h.name)) {
            continue;
        }
        push(&mut out, &h.name, &h.value);
    }
    out.extend_from_slice(b"\r\n");
    if let Some(b) = body {
        out.extend_from_slice(&b);
    }
    Ok(Pasted {
        request: HttpMessage::request(out),
        target: Some(url.target),
        format: PasteFormat::Curl,
        hints: args.hints,
        warnings,
    })
}

/// Renders `request` (sent to `target`) as a bash curl command, one option
/// per line. Every value is quoted (`'…'`, or `$'…'` for control and
/// non-UTF-8 bytes), so [`parse_pasted`](super::parse_pasted) of the result
/// rebuilds the same method, request-target, version, headers and body
/// (`Content-Length` is left to curl).
///
/// Limitations: an absolute-form or authority-form request-target becomes
/// an origin-form URL; a NUL byte cannot be passed through a real shell;
/// `Transfer-Encoding: chunked` bodies are re-chunked by real curl; an SNI
/// override is not expressed.
pub fn to_curl(request: &HttpMessage, target: &Target) -> String {
    let mut args: Vec<String> = vec!["curl".into()];
    match request.version() {
        Some(HttpVersion::Http2) => args.push("--http2".into()),
        Some(HttpVersion::Http10) => args.push("--http1.0".into()),
        _ => {}
    }
    let body = request.body();
    let method = request.method().unwrap_or(b"GET");
    let implied_method: &[u8] = if body.is_empty() { b"GET" } else { b"POST" };
    if method == b"HEAD" && body.is_empty() {
        args.push("-I".into());
    } else if method != implied_method {
        args.push(format!("-X {}", shell::quote(method)));
    }
    // Origin-form as is; absolute-form reduced to its path and query.
    let path: &[u8] = match request.request_line() {
        Some(l) => match l.target {
            Some(t) if l.authority.is_some() => request.span_bytes(Span::new(l.path.start, t.end)),
            Some(t) => request.span_bytes(t),
            None => b"/",
        },
        None => b"/",
    };
    let mut url = format!("{target}").into_bytes();
    if !path.starts_with(b"/") {
        url.push(b'/');
    }
    url.extend_from_slice(path);
    if url.iter().any(|b| matches!(b, b'[' | b']' | b'{' | b'}')) {
        args.push("--globoff".into());
    }
    if path.split(|&b| b == b'?').next().is_some_and(|p| {
        p.split(|&b| b == b'/')
            .any(|seg| seg == b"." || seg == b"..")
    }) {
        args.push("--path-as-is".into());
    }
    args.push(shell::quote(&url));

    let mut has_host = false;
    let mut has_content_type = false;
    for h in request.headers() {
        if h.separator.is_none() {
            continue;
        }
        let name = request.span_bytes(h.name);
        let value = request.span_bytes(h.value);
        if name.eq_ignore_ascii_case(b"content-length") {
            continue;
        }
        if name.eq_ignore_ascii_case(b"content-type") {
            has_content_type = true;
        }
        if name.eq_ignore_ascii_case(b"host") {
            has_host = true;
            // curl generates exactly `Host: <authority>`; anything else
            // (other value, other name case) is passed explicitly.
            if name == b"Host" && value == target.authority().as_bytes() {
                continue;
            }
        }
        let mut arg = name.to_vec();
        if value.is_empty() {
            arg.push(b';');
        } else {
            arg.extend_from_slice(b": ");
            arg.extend_from_slice(value);
        }
        args.push(format!("-H {}", shell::quote(&arg)));
    }
    if !has_host {
        args.push("-H 'Host:'".into());
    }
    if !body.is_empty() {
        if !has_content_type {
            args.push("-H 'Content-Type:'".into());
        }
        args.push(format!("--data-raw {}", shell::quote(body)));
    }
    args.join(" \\\n  ")
}
