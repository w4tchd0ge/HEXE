//! A minimal cookie jar shared across the steps of a send plan.
//!
//! The jar carries session continuity between bound steps: a step's response
//! `Set-Cookie`s are absorbed, and the next step's `Cookie` header is topped up
//! with whatever the jar holds (the request's own cookies win, so an explicit
//! value a step sends is never clobbered). This is deliberately not a full RFC
//! 6265 store — no domain/path/expiry matching, no `Secure`/`HttpOnly`
//! semantics — because the tester, not a browser, decides what is in scope.
//! The send engine keeps one jar per target host (a mixed-target Recast
//! group never hands one host's cookies to another, QA-1841).
//!
//! [`Target`]: crate::net::Target

use std::collections::BTreeMap;

use crate::http::{HttpError, HttpMessage};

/// Cookies accumulated across the steps of a plan.
#[derive(Debug, Clone, Default)]
pub struct CookieJar {
    // BTreeMap keeps a stable, deterministic `Cookie` header order for tests.
    jar: BTreeMap<Vec<u8>, Vec<u8>>,
}

impl CookieJar {
    /// An empty jar.
    pub fn new() -> Self {
        Self::default()
    }

    /// True while the jar holds no cookies.
    pub fn is_empty(&self) -> bool {
        self.jar.is_empty()
    }

    /// The value stored for `name`, if any.
    pub fn get(&self, name: &[u8]) -> Option<&[u8]> {
        self.jar.get(name).map(Vec::as_slice)
    }

    /// Records a `name=value` cookie.
    pub fn set(&mut self, name: impl Into<Vec<u8>>, value: impl Into<Vec<u8>>) {
        self.jar.insert(name.into(), value.into());
    }

    /// Absorbs every `Set-Cookie` in `response` (name/value only).
    pub fn absorb(&mut self, response: &HttpMessage) {
        for sc in response.set_cookies() {
            let name = response.span_bytes(sc.pair.name);
            if name.is_empty() {
                continue;
            }
            let value = sc
                .pair
                .value
                .map_or(&b""[..], |v| response.span_bytes(v))
                .to_vec();
            self.jar.insert(name.to_vec(), value);
        }
    }

    /// Returns `request` with a `Cookie` header that merges its existing
    /// cookies (which win on a name clash) with the jar. Returns the request
    /// unchanged when the jar is empty.
    pub fn apply(&self, request: &HttpMessage) -> Result<HttpMessage, HttpError> {
        if self.jar.is_empty() {
            return Ok(request.clone());
        }
        // Start from the jar, then overlay the request's own cookies so an
        // explicit value a step sends is authoritative.
        let mut merged: BTreeMap<Vec<u8>, Vec<u8>> = self.jar.clone();
        for c in request.cookies() {
            let name = request.span_bytes(c.pair.name).to_vec();
            let value = c
                .pair
                .value
                .map_or(&b""[..], |v| request.span_bytes(v))
                .to_vec();
            merged.insert(name, value);
        }
        let mut header = Vec::new();
        for (i, (name, value)) in merged.iter().enumerate() {
            if i > 0 {
                header.extend_from_slice(b"; ");
            }
            header.extend_from_slice(name);
            header.push(b'=');
            header.extend_from_slice(value);
        }
        let mut out = request.clone();
        out.set_header("Cookie", &header)?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn absorbs_set_cookies() {
        let resp = HttpMessage::response(
            b"HTTP/1.1 200 OK\r\nSet-Cookie: sid=abc; Path=/\r\nSet-Cookie: t=9\r\n\r\n".to_vec(),
        );
        let mut jar = CookieJar::new();
        jar.absorb(&resp);
        assert_eq!(jar.get(b"sid"), Some(&b"abc"[..]));
        assert_eq!(jar.get(b"t"), Some(&b"9"[..]));
    }

    #[test]
    fn applies_jar_and_request_wins() {
        let mut jar = CookieJar::new();
        jar.set(b"sid".to_vec(), b"fromjar".to_vec());
        jar.set(b"extra".to_vec(), b"1".to_vec());
        let req =
            HttpMessage::request(b"GET / HTTP/1.1\r\nHost: h\r\nCookie: sid=own\r\n\r\n".to_vec());
        let out = jar.apply(&req).unwrap();
        // Request's own `sid` wins; the jar's `extra` is added.
        assert_eq!(out.header_value("Cookie"), Some(&b"extra=1; sid=own"[..]));
    }

    #[test]
    fn empty_jar_is_a_noop() {
        let jar = CookieJar::new();
        let req = HttpMessage::request(b"GET / HTTP/1.1\r\nHost: h\r\n\r\n".to_vec());
        assert_eq!(jar.apply(&req).unwrap(), req);
    }

    proptest! {
        /// `Set-Cookie` is the server's text; the next step's request is
        /// built from it.
        #[test]
        fn hostile_set_cookies_never_break_the_next_request(
            values in proptest::collection::vec(prop_oneof![
                "[a-c=; \",]{0,16}".prop_map(String::into_bytes),
                proptest::collection::vec(any::<u8>(), 0..32),
            ], 0..6),
        ) {
            let mut raw = b"HTTP/1.1 200 OK\r\n".to_vec();
            for v in values {
                raw.extend_from_slice(b"Set-Cookie: ");
                raw.extend(v.into_iter().filter(|b| !matches!(b, b'\r' | b'\n')));
                raw.extend_from_slice(b"\r\n");
            }
            raw.extend_from_slice(b"\r\n");
            let mut jar = CookieJar::new();
            jar.absorb(&HttpMessage::response(raw));
            let request = HttpMessage::request(b"GET / HTTP/1.1\r\nHost: h\r\n\r\nbody".to_vec());
            let out = jar.apply(&request).unwrap();
            prop_assert_eq!(out.header_value("Host"), Some(&b"h"[..]));
            prop_assert_eq!(out.headers().len(), 1 + usize::from(!jar.is_empty()));
            prop_assert_eq!(out.body(), b"body");
        }
    }
}
