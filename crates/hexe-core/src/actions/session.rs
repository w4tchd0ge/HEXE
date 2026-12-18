//! ffuf with your session (L11): `Use session from history` in ffuf's run
//! confirm.
//!
//! The L7 template builder ([`crate::recast::template`]) picks the
//! newest same-origin, in-scope Proxy/Recast request that carries a
//! `Cookie` or `Authorization` for the service's `{origin}`
//! ([`session_origin`]; the engine looks it up and hands its
//! [`SessionSource`] to [`super::prepare_with`] in
//! [`super::PrepareEnv::session`]). When the user ticks the option
//! ([`super::RunOptions::session`]) the action's `-u {origin}/…FUZZ` pair
//! becomes `-request {request_file}` and `-request-proto http|https` is
//! appended ([`rewrite`]); nothing else in the command changes. The
//! request itself (`GET /…FUZZ HTTP/1.1`, `Host` the origin's authority,
//! the history request's headers as L7 carries them) is built by the
//! engine at submit, never sent to the UI, and handed to the job manager
//! as a [`crate::jobs::JobSession`]: a 0600 file in the job's private
//! directory, wiped when the job ends (and on quit or panic), shown and
//! stored as `«session template #N»`.
//!
//! # Where ffuf connects
//!
//! ffuf builds its URL from `-request-proto` and the file's `Host`, which
//! is exactly `{origin}`'s authority: the run goes where `-u {origin}/…`
//! went, and the scope verdict (the address and the name) is the same.
//! `-request` and `-request-proto` added here are not the user's
//! retargeting ([`crate::jobs::JobRequest::user_args`]); a user edit that
//! adds `-request` is still refused (`edit_rules`).
//!
//! # Secrets
//!
//! The values of credential headers ([`crate::redact::secret_header_name`]),
//! each cookie's value and an `Authorization` credential are added to the
//! job's redactions with their encodings ([`session_redactions`]), so
//! ffuf's JSON report (whose `config.headers` echoes them), output lines
//! and results are scrubbed before anything is stored. A session run is
//! never kept for re-runs, always shows its command first and never
//! offers "don't ask again"; batch runs (L10) treat it as a secret
//! ([`super::PreparedAction::uses_session`]).

use std::net::IpAddr;

use crate::assets::{Host, Service};
use crate::history::HistoryId;
use crate::jobs::{Redaction, REQUEST_FILE};

/// Longest path (with query) taken from `-u` for a request file.
pub const MAX_PATH: usize = 2048;

/// Shortest cookie value or auth credential also scrubbed on its own
/// (whole header values always are): shorter ones (`theme=dark`) are not
/// session secrets, and scrubbing every `dark` would garble the results.
const PART_SCRUB: usize = 8;

/// Where a session template comes from: a history request (no secret in
/// here; the engine reads the request again at submit).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SessionSource {
    /// Its history row.
    pub id: HistoryId,
    /// Its method (as stored, lossy).
    pub method: String,
    /// Its path and query (as stored, lossy).
    pub path: String,
    /// Notable headers it carries (`Cookie`, `Authorization`, `X-*`).
    pub carried: Vec<String>,
}

impl SessionSource {
    /// `#1234 GET /account · Cookie, Authorization carried` (untrusted
    /// history text: escape it before drawing).
    pub fn summary(&self) -> String {
        let mut s = format!("{} {} {}", self.id, self.method, self.path);
        if !self.carried.is_empty() {
            s.push_str(" · ");
            s.push_str(&self.carried.join(", "));
            s.push_str(" carried");
        }
        s
    }

    /// What the command shows instead of the request file's path:
    /// `«session template #1234»`.
    pub fn shown(&self) -> String {
        format!("«session template {}»", self.id)
    }
}

/// How a prepared run uses its session template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionUse {
    /// The template.
    pub source: SessionSource,
    /// `scheme://authority/`: the origin the template is for.
    pub origin: String,
    /// The scanned address a name is pinned to (history recorded under it
    /// counts as the origin's, L7).
    pub pin: Option<IpAddr>,
    /// The request target (path and query, with `FUZZ`).
    pub path: String,
    /// The argument holding [`REQUEST_FILE`].
    pub file_arg: usize,
    /// Arguments hexe added (`-request`, the file, `-request-proto`, the
    /// scheme).
    pub generated: Vec<usize>,
}

/// The origin URL (`scheme://host[:port]/`) an ffuf action's `{origin}`
/// renders for `service` on `host`: the history the session template is
/// looked up in. `None` when the host has neither a usable name nor an
/// address (the action is blocked anyway).
pub fn session_origin(host: &Host, service: &Service) -> Option<String> {
    let scheme = if super::service_is_tls(service) {
        "https"
    } else {
        "http"
    };
    let name = match super::target_name(host) {
        Some(n) => n,
        None => match host.addresses.first()? {
            IpAddr::V6(v6) => format!("[{v6}]"),
            ip => ip.to_string(),
        },
    };
    let default = matches!((scheme, service.port), ("http", 80) | ("https", 443));
    Some(if default {
        format!("{scheme}://{name}/")
    } else {
        format!("{scheme}://{name}:{}/", service.port)
    })
}

/// The session template history has for `service`'s `{origin}` on
/// `host`: the L7 builder's best same-origin, in-scope Proxy/Recast
/// request carrying a `Cookie` or `Authorization`
/// ([`crate::recast::template::session_candidate`]). A history error is
/// logged and reads as none (the confirm then hides the option).
pub async fn find_session(
    history: &crate::history::HistoryStore,
    host: &Host,
    service: &Service,
    policy: &dyn crate::tools::TargetPolicy,
) -> Option<SessionSource> {
    use crate::recast::template::{
        load_rows, session_candidate, template_request, TemplateMode, TemplatePick, UrlSpot,
    };
    let origin = session_origin(host, service)?;
    let spot = UrlSpot::for_url(&origin, Some(host)).ok()?;
    let rows = match load_rows(history, &spot, TemplatePick::Auto(TemplateMode::Session)).await {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(error = %e, "no session template for an ffuf run");
            return None;
        }
    };
    let (s, raw) = session_candidate(&spot, &rows, policy)?;
    let (_, carried) = template_request(&spot.path, &spot.authority(), raw)?;
    Some(SessionSource {
        id: s.id,
        method: s.method.clone(),
        path: shown_path(&s.url),
        carried,
    })
}

/// A history row's path as the confirm names it (QA-461): the query is
/// cut to `?…`, since a query often carries a token (`?access_token=…`)
/// and the confirm shows no secret beyond the template's label. The
/// request file never uses this path (its target is the action's).
fn shown_path(url: &str) -> String {
    match url.split_once('?') {
        Some((path, _)) => format!("{path}?…"),
        None => url.to_owned(),
    }
}

/// The request file's bytes for a confirmed session run: history row
/// `s.source.id` read again and checked as an explicit pick (same origin,
/// Proxy or Recast, in scope **now**, `Host` agreeing), with `s.path` as
/// the request target and `Host` the origin's authority
/// ([`crate::recast::template::session_request`]).
pub async fn session_request(
    history: &crate::history::HistoryStore,
    s: &SessionUse,
    policy: &dyn crate::tools::TargetPolicy,
) -> Result<Vec<u8>, String> {
    use crate::recast::template::{load_rows, TemplatePick, UrlSpot};
    let spot = UrlSpot::for_url_at(&s.origin, s.pin).map_err(|e| e.to_string())?;
    let pick = TemplatePick::History(s.source.id);
    let rows = load_rows(history, &spot, pick)
        .await
        .map_err(|e| format!("session template: {e}"))?;
    crate::recast::template::session_request(&spot, s.source.id, &s.path, &rows, policy)
        .map(|(bytes, _)| bytes)
        .map_err(|e| format!("session template: {e}"))
}

/// Whether `a` is ffuf's `-u` flag (`-u`, `--u`).
fn is_u(a: &str) -> bool {
    a == "-u" || a == "--u"
}

/// Whether `a` sets ffuf's `-u` in any spelling (`-u=…` too).
fn sets_u(a: &str) -> bool {
    is_u(a) || a.starts_with("-u=") || a.starts_with("--u=")
}

/// Whether `a` is one of ffuf's `-request*` flags.
fn sets_request(a: &str) -> bool {
    let body = a.strip_prefix("--").or_else(|| a.strip_prefix('-'));
    body.is_some_and(|b| b.starts_with("request"))
}

/// Where a session goes in an ffuf template (`args`, one string per
/// element): the index of the one `-u` whose value is `{origin}/…` with
/// no other placeholder or brace after it, and that path. `None` when
/// the command has no such pair, has two `-u`s, or already reads a
/// request file. `{origin}{path}…` (playtest F3) reads as the default
/// path, `/`: [`slot_at`] with the run's.
pub fn slot(args: &[String]) -> Option<(usize, String)> {
    slot_at(args, "/")
}

/// [`slot`] of a run whose `{path}` is `path` (F3).
pub fn slot_at(args: &[String], path: &str) -> Option<(usize, String)> {
    if args.iter().any(|a| sets_request(a)) || args.iter().filter(|a| sets_u(a)).count() != 1 {
        return None;
    }
    let i = args.iter().position(|a| is_u(a))?;
    let rest = args.get(i + 1)?.strip_prefix("{origin}")?;
    let rest = match rest.strip_prefix("{path}") {
        Some(after) => format!("{path}{after}"),
        None => rest.to_owned(),
    };
    if rest.contains(['{', '}']) || !valid_path(&rest) {
        return None;
    }
    Some((i, rest))
}

/// A request target hexe writes into a request file: starts with `/`,
/// visible ASCII only (no space, CR, LF or NUL), at most [`MAX_PATH`].
fn valid_path(p: &str) -> bool {
    p.starts_with('/') && p.len() <= MAX_PATH && p.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

/// Rewrites rendered `args` for a session at `slot` (from [`slot`]):
/// `-u <url>` becomes `-request {request_file}` and `-request-proto
/// <scheme>` is appended. Returns the file's index and the generated
/// indices.
pub(super) fn rewrite(args: &mut Vec<String>, at: usize, scheme: &str) -> (usize, Vec<usize>) {
    let file = at + 1;
    if let Some(a) = args.get_mut(at) {
        "-request".clone_into(a);
    }
    if let Some(a) = args.get_mut(file) {
        REQUEST_FILE.clone_into(a);
    }
    let proto = args.len();
    args.push("-request-proto".to_owned());
    args.push(scheme.to_owned());
    (file, vec![at, file, proto, proto + 1])
}

/// What the job must scrub from everything it stores for session request
/// `request` (L11): each credential header's value
/// ([`crate::redact::secret_header_name`]), each cookie's value and the
/// credential after an auth scheme (`Bearer <token>`), each with its
/// encodings ([`crate::creds::scrub_list`]), replaced by `«redacted»`.
pub fn session_redactions(request: &[u8]) -> Vec<Redaction> {
    let msg = crate::http::HttpMessage::request(bytes::Bytes::copy_from_slice(request));
    let mut values: Vec<zeroize::Zeroizing<String>> = Vec::new();
    for h in msg.headers().iter().filter(|h| h.separator.is_some()) {
        let name = String::from_utf8_lossy(msg.span_bytes(h.name)).into_owned();
        if !crate::redact::secret_header_name(&name) {
            continue;
        }
        let value =
            zeroize::Zeroizing::new(String::from_utf8_lossy(msg.span_bytes(h.value)).into_owned());
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        if name.eq_ignore_ascii_case("cookie") {
            for pair in value.split(';') {
                if let Some((_, v)) = pair.split_once('=') {
                    let v = v.trim().trim_matches('"');
                    if v.len() >= PART_SCRUB {
                        values.push(zeroize::Zeroizing::new(v.to_owned()));
                    }
                }
            }
        } else if let Some((_, cred)) = value.split_once([' ', '\t']) {
            let cred = cred.trim();
            if cred.len() >= PART_SCRUB {
                values.push(zeroize::Zeroizing::new(cred.to_owned()));
            }
        }
        values.push(zeroize::Zeroizing::new(value.to_owned()));
    }
    let mut out: Vec<Redaction> = Vec::new();
    for v in values {
        for r in crate::creds::scrub_list(&crate::creds::Secret::new(v.as_str()), "", "", "") {
            if !out.iter().any(|x| x.secret == r.secret) {
                out.push(r);
            }
        }
    }
    out.sort_by_key(|r| std::cmp::Reverse(r.secret.len()));
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    fn v(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn slot_takes_one_origin_url() {
        let base = v(&[
            "-u",
            "{origin}/FUZZ",
            "-w",
            "{wordlist}",
            "-o",
            "{output_file}",
        ]);
        assert_eq!(slot(&base), Some((0, "/FUZZ".to_owned())));
        assert_eq!(
            slot(&v(&["-ac", "--u", "{origin}/api/FUZZ?x=1"])),
            Some((1, "/api/FUZZ?x=1".to_owned()))
        );
        for bad in [
            v(&["-u", "{scheme}://{ip}:{port}/FUZZ"]),
            v(&["-u", "{origin}/FUZZ", "-u", "{origin}/x"]),
            v(&["-u", "{origin}/FUZZ", "-u=https://evil/"]),
            v(&["-u", "{origin}/FUZZ", "-request", "x"]),
            v(&["-u", "{origin}/FUZZ", "-request-proto", "http"]),
            v(&["-u", "{origin}/{host}"]),
            v(&["-u", "{origin}/a b"]),
            v(&["-u", "{origin}"]),
            v(&["-u", "{origin}@evil/FUZZ"]),
            v(&["-u"]),
        ] {
            assert_eq!(slot(&bad), None, "{bad:?}");
        }
    }

    #[test]
    fn rewrite_swaps_u_and_appends_the_proto() {
        let mut a = v(&["-u", "https://a.test/FUZZ", "-w", "/w"]);
        let (file, generated) = rewrite(&mut a, 0, "https");
        assert_eq!(
            a,
            v(&[
                "-request",
                REQUEST_FILE,
                "-w",
                "/w",
                "-request-proto",
                "https"
            ])
        );
        assert_eq!(file, 1);
        assert_eq!(generated, [0, 1, 4, 5]);
    }

    #[test]
    fn redactions_cover_cookies_and_credentials() {
        let req = b"GET /FUZZ HTTP/1.1\r\nHost: a.test\r\nCookie: sid=CANARYsid123; theme=dark\r\nAuthorization: Bearer CANARYtok456\r\nX-Api-Key: CANARYkey789\r\nUser-Agent: x\r\n\r\n";
        let r = session_redactions(req);
        let has = |s: &str| r.iter().any(|x| x.secret == s);
        assert!(has("CANARYsid123"));
        assert!(has("sid=CANARYsid123; theme=dark"));
        assert!(has("CANARYtok456"));
        assert!(has("Bearer CANARYtok456"));
        assert!(has("CANARYkey789"));
        assert!(!has("dark"), "a short cookie value is not scrubbed alone");
        assert!(!has("x"));
        assert!(r.iter().all(|x| x.label.is_empty()));
        // Longest first, so a whole header goes before its parts.
        assert!(r.windows(2).all(|w| w[0].secret.len() >= w[1].secret.len()));
    }

    #[test]
    fn the_shown_path_never_carries_the_query() {
        // QA-461 regression: `?access_token=…` stayed in the confirm.
        assert_eq!(shown_path("/account?access_token=s3cr3t"), "/account?…");
        assert_eq!(shown_path("/account"), "/account");
        assert_eq!(shown_path("/?"), "/?…");
    }

    #[test]
    fn summary_and_shown() {
        let s = SessionSource {
            id: HistoryId(1234),
            method: "GET".into(),
            path: "/account".into(),
            carried: vec!["Cookie".into(), "Authorization".into()],
        };
        assert_eq!(
            s.summary(),
            "#1234 GET /account · Cookie, Authorization carried"
        );
        assert_eq!(s.shown(), "«session template #1234»");
    }
}
