//! Image loading policy for the Chromium renderer (R6, design §4.7).
//!
//! The browser never reaches the network itself: a paused `Image` request
//! is answered by hexe from one of two sources, chosen by
//! [`ImagePolicy`](super::ImagePolicy):
//!
//! - **`history-only`** (default): the newest completed 2xx response for
//!   the image's exact absolute URL in the project history
//!   ([`HistoryStore::newest_response_for_url`]), decoded (R1) and confirmed
//!   to really be an image by its magic bytes
//!   ([`classify::is_image`](super::classify::is_image)). A miss fails the
//!   request. No network at all.
//! - **`history+live-in-scope`** (per-project, R10, OFF by default): on a
//!   history miss, a live fetch with hexe's **own** [`net::Client`](crate::net::Client)
//!   — never through the proxy listener, so it never lands in history or
//!   hits intercept/match-replace. GET only, no cookies / `Authorization` /
//!   custom headers, `Accept: image/*`, a timeout, a size cap and at most
//!   [`FetchLimits::max_redirects`] redirects, every hop re-checked against
//!   [`SharedScope`]; the body still has to pass the magic-byte image check.
//!
//! This module is always compiled (it has no browser dependency); the
//! Chromium host (behind the `render-chromium` feature) calls
//! [`ImageSource::from_history`] under `history-only` and, under the R10
//! per-project `history+live-in-scope` opt-in, falls through to
//! [`ImageSource::live_in_scope`] on a history miss. The engine only
//! attaches a live client to the source for a project that opted in; without
//! one `live_in_scope` is always `None`, so a project that did not opt in
//! never fetches.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use bytes::Bytes;

use super::classify::{image_mime, is_image};
use super::ImagePolicy;
use crate::history::HistoryStore;
use crate::http::decode::{decode_body, DecodeLimits};
use crate::http::HttpMessage;
use crate::net::{Client, Scheme, SendOptions, Target};
use crate::scope::{SharedScope, UrlParts};

/// Default live-fetch body cap, bytes (design §4.7).
pub const DEFAULT_MAX_BYTES: usize = 2 * 1024 * 1024;

/// Hard maximum live-fetch body cap, bytes (design §4.7).
pub const MAX_BYTES: usize = 8 * 1024 * 1024;

/// Default live-fetch timeout.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);

/// Default (and maximum) redirect hops followed, each re-checked in scope.
pub const MAX_REDIRECTS: u8 = 3;

/// Bounds on a live image fetch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FetchLimits {
    /// Largest decoded image served, bytes (clamped to [`MAX_BYTES`]).
    pub max_bytes: usize,
    /// Whole-fetch timeout (connect, send and read together).
    pub timeout: Duration,
    /// Redirect hops followed (clamped to [`MAX_REDIRECTS`]).
    pub max_redirects: u8,
}

impl Default for FetchLimits {
    fn default() -> Self {
        Self {
            max_bytes: DEFAULT_MAX_BYTES,
            timeout: DEFAULT_TIMEOUT,
            max_redirects: MAX_REDIRECTS,
        }
    }
}

impl FetchLimits {
    /// These limits with the hard maxima enforced.
    pub fn clamped(self) -> Self {
        Self {
            max_bytes: self.max_bytes.clamp(1, MAX_BYTES),
            timeout: self.timeout,
            max_redirects: self.max_redirects.min(MAX_REDIRECTS),
        }
    }
}

/// Where a served image came from (for the Render tab's footer counters).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageOrigin {
    /// The project history (`history-only`).
    History,
    /// A live scoped fetch (`history+live-in-scope`, R10).
    Live,
}

/// Decoded image bytes to answer a Chromium image request with.
#[derive(Clone, PartialEq, Eq)]
pub struct ResolvedImage {
    /// The decoded image bytes (magic-checked, within the cap).
    pub bytes: Bytes,
    /// The MIME type its magic bytes identify (not the response header).
    pub content_type: &'static str,
    /// Where it came from.
    pub origin: ImageOrigin,
}

impl fmt::Debug for ResolvedImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedImage")
            .field("bytes", &self.bytes.len())
            .field("content_type", &self.content_type)
            .field("origin", &self.origin)
            .finish()
    }
}

/// The future an [`ImageSource`] resolution returns.
pub type ImageFuture<'a> = Pin<Box<dyn Future<Output = Option<ResolvedImage>> + Send + 'a>>;

/// Resolves an absolute image URL to bytes the Chromium image policy can
/// fulfil a paused request with. The engine implements it over the project
/// history and a scoped live client ([`HistoryImageSource`]); tests use a
/// fake.
pub trait ImageSource: Send + Sync + fmt::Debug {
    /// The newest in-history image for this exact absolute `url`, decoded
    /// and magic-checked (`history-only`). `None` on a miss.
    // `from_history` reads as "resolve from history", not a constructor.
    #[allow(clippy::wrong_self_convention)]
    fn from_history<'a>(&'a self, url: &'a str) -> ImageFuture<'a>;

    /// A scoped live GET of `url` (`history+live-in-scope`, R10). `None`
    /// when live fetching is not configured, the URL is out of scope, or
    /// the response is not an image.
    fn live_in_scope<'a>(&'a self, url: &'a str) -> ImageFuture<'a>;
}

/// Resolves an image for the Chromium image policy: the project history
/// first ([`ImageSource::from_history`]), then — **only** under the
/// per-project live opt-in ([`ImagePolicy::allows_live`]) — a scoped live
/// fetch on a miss ([`ImageSource::live_in_scope`]). Under `history-only`
/// (and `none`) a history miss is a miss: the network is never touched.
///
/// This is the one place the policy chooses a source, kept out of the
/// feature-gated Chromium host so it is always compiled and tested.
pub async fn resolve(
    source: &dyn ImageSource,
    url: &str,
    policy: ImagePolicy,
) -> Option<ResolvedImage> {
    match source.from_history(url).await {
        Some(image) => Some(image),
        None if policy.allows_live() => source.live_in_scope(url).await,
        None => None,
    }
}

/// The engine's [`ImageSource`]: project history plus an optional scoped
/// live client.
#[derive(Clone)]
pub struct HistoryImageSource {
    history: Option<HistoryStore>,
    scope: SharedScope,
    client: Option<Client>,
    limits: FetchLimits,
}

impl fmt::Debug for HistoryImageSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HistoryImageSource")
            .field("history", &self.history.is_some())
            .field("client", &self.client.is_some())
            .field("limits", &self.limits)
            .finish()
    }
}

impl HistoryImageSource {
    /// A source over `history` (for `history-only`) and `scope`, with an
    /// optional `client` for live fetches (R10). Without a client,
    /// [`Self::live_in_scope`] always returns `None`.
    pub fn new(history: Option<HistoryStore>, scope: SharedScope, client: Option<Client>) -> Self {
        Self {
            history,
            scope,
            client,
            limits: FetchLimits::default(),
        }
    }

    /// Overrides the live-fetch limits (clamped to the hard maxima).
    pub fn with_limits(mut self, limits: FetchLimits) -> Self {
        self.limits = limits.clamped();
        self
    }

    async fn history_lookup(&self, url: &str) -> Option<ResolvedImage> {
        let store = self.history.as_ref()?;
        let (scheme, host, port, path) = split_url(url)?;
        let resp = store
            .newest_response_for_url(scheme, host, port, path)
            .await
            .ok()
            .flatten()?;
        resolve_body(&resp, self.limits.max_bytes, ImageOrigin::History)
    }

    async fn live_lookup(&self, url: &str) -> Option<ResolvedImage> {
        let client = self.client.as_ref()?;
        let mut current = url.to_owned();
        // One request plus `max_redirects` hops.
        for _ in 0..=self.limits.max_redirects {
            let (scheme, host, port, path) = split_url(&current)?;
            // Re-check scope on every hop (strict: an include rule is
            // required; a deliberate egress is never implied).
            if !self
                .scope
                .is_in_scope(&UrlParts::new(scheme, &host, port, &path))
            {
                return None;
            }
            let target = Target::new(scheme, host, port);
            let request = get_request(&target, &path);
            let opts = SendOptions {
                cancel: None,
                max_response_body: Some(self.limits.max_bytes),
            };
            let exchange = match tokio::time::timeout(
                self.limits.timeout,
                client.send(&target, &request, &opts),
            )
            .await
            {
                Ok(Ok(ex)) => ex,
                _ => return None,
            };
            let status = exchange.response.status_code()?;
            match status {
                300..=399 => {
                    let location = exchange.response.header_value("location")?;
                    let location = std::str::from_utf8(location).ok()?;
                    current = join_url(scheme, &target.host, port, &path, location.trim())?;
                }
                200..=299 => {
                    if exchange.response_truncated {
                        return None;
                    }
                    return resolve_body(
                        &exchange.response,
                        self.limits.max_bytes,
                        ImageOrigin::Live,
                    );
                }
                _ => return None,
            }
        }
        None
    }
}

impl ImageSource for HistoryImageSource {
    fn from_history<'a>(&'a self, url: &'a str) -> ImageFuture<'a> {
        Box::pin(self.history_lookup(url))
    }

    fn live_in_scope<'a>(&'a self, url: &'a str) -> ImageFuture<'a> {
        Box::pin(self.live_lookup(url))
    }
}

/// Decodes a response body (R1), caps it and confirms it is really an image.
fn resolve_body(
    resp: &HttpMessage,
    max_bytes: usize,
    origin: ImageOrigin,
) -> Option<ResolvedImage> {
    let limits = DecodeLimits {
        max_output: max_bytes as u64,
    };
    let decoded = decode_body(resp, &limits);
    // A prefix of a larger (or corrupt) body is not a usable image.
    if !decoded.is_complete() {
        return None;
    }
    let content_type = image_mime(&decoded.bytes)?;
    // `image_mime` already implies `is_image`, but keep the invariant
    // explicit: the bytes served are always magic-checked.
    debug_assert!(is_image(&decoded.bytes));
    Some(ResolvedImage {
        bytes: Bytes::from(decoded.bytes),
        content_type,
        origin,
    })
}

/// A credential-free `GET` for a path, `Accept: image/*`, `Connection: close`.
fn get_request(target: &Target, path: &str) -> HttpMessage {
    let path = if path.is_empty() { "/" } else { path };
    let raw = format!(
        "GET {path} HTTP/1.1\r\nHost: {}\r\nAccept: image/*\r\nUser-Agent: hexe-render\r\nConnection: close\r\n\r\n",
        target.authority()
    );
    HttpMessage::request(raw.into_bytes())
}

/// Splits an absolute `http(s)://` URL into scheme, host, port and the
/// request-target path+query (what the history `url` column stores). `None`
/// for other schemes or an ambiguous authority.
fn split_url(url: &str) -> Option<(Scheme, String, u16, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = Scheme::from_bytes(scheme.as_bytes())?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.contains('\\') || authority.contains(char::is_whitespace) {
        return None;
    }
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let (host, port) = split_host_port(authority, scheme)?;
    // Drop a `#fragment`; keep the query (part of the exact URL).
    let path = match tail.split_once('#') {
        Some((p, _)) => p,
        None => tail,
    };
    let path = if path.is_empty() { "/" } else { path };
    Some((scheme, host.to_owned(), port, path.to_owned()))
}

/// `host[:port]` / `[v6][:port]` → host (brackets stripped) and port.
fn split_host_port(authority: &str, scheme: Scheme) -> Option<(&str, u16)> {
    let port_of = |p: &str| -> Option<u16> {
        if p.len() > 5 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        p.parse().ok()
    };
    if let Some(rest) = authority.strip_prefix('[') {
        let close = rest.find(']')?;
        let host = rest.get(..close)?;
        let after = rest.get(close + 1..)?;
        let port = match after.strip_prefix(':') {
            Some(p) => port_of(p)?,
            None if after.is_empty() => scheme.default_port(),
            None => return None,
        };
        return Some((host, port));
    }
    match authority.rsplit_once(':') {
        // An unbracketed IPv6 is ambiguous.
        Some((h, _)) if h.contains(':') => None,
        Some((h, p)) if !p.is_empty() => Some((h, port_of(p)?)),
        Some((h, _)) => Some((h, scheme.default_port())),
        None => Some((authority, scheme.default_port())),
    }
}

/// Resolves a redirect `Location` against the current hop into an absolute
/// `http(s)://` URL. Absolute, scheme-relative (`//host/x`), absolute-path
/// (`/x`) and simple relative references are handled; anything else fails.
fn join_url(
    scheme: Scheme,
    host: &str,
    port: u16,
    base_path: &str,
    location: &str,
) -> Option<String> {
    if location.is_empty() {
        return None;
    }
    // Absolute URL.
    if location.contains("://") {
        return location
            .split("://")
            .next()
            .and_then(|s| Scheme::from_bytes(s.as_bytes()))
            .map(|_| location.to_owned());
    }
    let authority = authority_of(host, port, scheme);
    // Scheme-relative: `//host/path`.
    if let Some(rest) = location.strip_prefix("//") {
        return Some(format!("{}://{rest}", scheme.as_str()));
    }
    // Absolute path.
    if location.starts_with('/') {
        return Some(format!("{}://{authority}{location}", scheme.as_str()));
    }
    // Relative reference: replace the last path segment.
    let dir = base_path
        .split('?')
        .next()
        .unwrap_or("/")
        .rsplit_once('/')
        .map_or("/", |(d, _)| d);
    let dir = if dir.is_empty() { "" } else { dir };
    Some(format!("{}://{authority}{dir}/{location}", scheme.as_str()))
}

/// `host[:port]` with the default port omitted and IPv6 bracketed.
fn authority_of(host: &str, port: u16, scheme: Scheme) -> String {
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    if port == scheme.default_port() {
        host
    } else {
        format!("{host}:{port}")
    }
}

#[cfg(test)]
mod tests;
