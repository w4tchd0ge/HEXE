//! `http-no-https-redirect` (plan §5, §17.4; low · firm): a plain-HTTP
//! request to a host that was also seen over HTTPS is answered without a
//! redirect to `https://` on the same host. Any 3xx to `https://` on that
//! host is fine; a redirect that stays on `http://` or leaves for another
//! host is reported (an HSTS-preloaded host too: the first visit of a
//! browser without the preload list still goes over HTTP).

use std::collections::HashSet;
use std::sync::{Mutex, PoisonError};

use crate::findings::Severity;
use crate::net::Scheme;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::Native;

/// The most hosts remembered as seen over HTTPS.
const MAX_HOSTS: usize = 4096;

/// The check (remembers the hosts it saw over HTTPS).
pub(super) fn check() -> Native {
    let seen: Mutex<HashSet<String>> = Mutex::new(HashSet::new());
    Native::new(
        "http-no-https-redirect",
        "HTTP not redirected to HTTPS",
        move |input| judge(input, &seen),
    )
}

fn judge(input: &PassiveInput<'_>, seen: &Mutex<HashSet<String>>) -> Vec<PassiveHit> {
    let host = input.target.host.to_ascii_lowercase();
    let mut https = seen.lock().unwrap_or_else(PoisonError::into_inner);
    if input.target.scheme == Scheme::Https {
        if https.len() < MAX_HOSTS {
            https.insert(host);
        }
        return Vec::new();
    }
    if !https.contains(&host) {
        return Vec::new();
    }
    drop(https);
    let Some(resp) = input.response else {
        return Vec::new();
    };
    let status = resp.status_code().unwrap_or(0);
    if (300..400).contains(&status) {
        let upgraded = util::first(resp, "location").is_some_and(|l| {
            let v = String::from_utf8_lossy(l.value);
            v.trim().to_ascii_lowercase().starts_with("https://")
                && util::url_host(&v).is_some_and(|h| h == host)
        });
        if upgraded {
            return Vec::new();
        }
    }
    let Some(line) = input.request.request_line() else {
        return Vec::new();
    };
    let start = line.method.start;
    let end = line.version.map_or(line.method.end, |v| v.end);
    let mut hit = PassiveHit::new(
        "HTTP not redirected to HTTPS",
        Severity::Low,
        0.75,
    )
    .detail(format!(
        "The host answers plain HTTP (status {status}) without redirecting to HTTPS, although it is served over HTTPS too."
    ))
    .span(FindingSide::Request, crate::http::Span::new(start, end));
    if let Some(s) = resp.status_line() {
        let end = s.reason.or(s.status_code).map_or(s.version.end, |r| r.end);
        hit = hit.span(
            FindingSide::Response,
            crate::http::Span::new(s.version.start, end),
        );
    }
    vec![hit]
}
