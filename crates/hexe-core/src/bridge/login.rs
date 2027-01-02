//! `identity.save` (BX9, `docs/ux/hexglass.md` §11.2): the parser of the
//! session HEXE's browser reads when the user saves a login.
//!
//! Untrusted like every body: every list and string is capped, the page has
//! to stand on the origin. The values are credentials: they go into
//! [`Secret`]s here, so no log and no error can hold one.

use serde_json::{Map, Value};

use super::capture::{
    bad, cookie_name, flag, list, origin_of, page_of, CaptureError, MAX_COOKIES, MAX_COOKIE_VALUE,
    MAX_VALUES_TOTAL,
};
use crate::assets::validate::HttpUrl;
use crate::creds::Secret;
use crate::replay::cookie_path;

/// Most storage tokens one login takes.
pub const MAX_TOKENS: usize = 16;
/// Longest token (bytes).
pub const MAX_TOKEN: usize = 4096;
/// Longest name taken off the wire (bytes); the identity's own rule is
/// stricter.
const MAX_NAME_BYTES: usize = 256;

/// A parsed `identity.save` body.
#[derive(Debug, Clone)]
pub struct Login {
    /// The page's origin: what the identity is bound to.
    pub origin: HttpUrl,
    /// The document that was read (on `origin`; the scope is checked on it).
    pub page: HttpUrl,
    /// The name the user typed.
    pub name: String,
    /// The user agreed to replace the identity of that name.
    pub replace: bool,
    /// Every cookie the browser sends to the page.
    pub cookies: Vec<(String, Secret)>,
    /// The path of each cookie that has one other than `/`, by its name.
    pub cookie_paths: Vec<(String, String)>,
    /// What the page keeps in its storage that may be a token.
    pub tokens: Vec<Secret>,
}

fn secret(
    v: Option<&Value>,
    max: usize,
    total: &mut usize,
) -> Result<Option<Secret>, CaptureError> {
    let Some(s) = v.and_then(Value::as_str).filter(|s| s.len() <= max) else {
        return Ok(None);
    };
    *total = total.saturating_add(s.len());
    if *total > MAX_VALUES_TOTAL {
        return Err(CaptureError::TooLarge);
    }
    Ok(Some(Secret::new(s)))
}

/// Parses an `identity.save` body (untrusted).
pub fn parse_login(body: &Map<String, Value>) -> Result<Login, CaptureError> {
    let origin = origin_of(body)?;
    let page = page_of(body, &origin)?;
    let name = body
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| !n.trim().is_empty() && n.len() <= MAX_NAME_BYTES)
        .ok_or_else(|| bad("name", "a name is 1 to 32 visible characters"))?;
    let replace = flag(body, "replace", "replace")?;
    let mut total = 0usize;
    let mut cookies: Vec<(String, Secret)> = Vec::new();
    let mut cookie_paths = Vec::new();
    for c in list(body.get("cookies"), MAX_COOKIES, "cookies")? {
        let name = c
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| cookie_name(n))
            .ok_or_else(|| bad("cookies", "a cookie needs a name"))?;
        let value = secret(c.get("value"), MAX_COOKIE_VALUE, &mut total)?
            .ok_or_else(|| bad("cookies", "a cookie's value is a string within its cap"))?;
        let path = match c.get("path") {
            None | Some(Value::Null) => "/",
            Some(Value::String(p)) if cookie_path(p) => p,
            Some(_) => return Err(bad("cookies", "a cookie's path is /…")),
        };
        // Of one name the first: the one a browser sends first.
        if !cookies.iter().any(|(n, _)| n == name) {
            cookies.push((name.to_owned(), value));
            if path != "/" {
                cookie_paths.push((name.to_owned(), path.to_owned()));
            }
        }
    }
    let mut tokens: Vec<Secret> = Vec::new();
    for t in list(body.get("tokens"), MAX_TOKENS, "tokens")? {
        let token = secret(Some(t), MAX_TOKEN, &mut total)?
            .filter(|t| !t.is_empty())
            .ok_or_else(|| bad("tokens", "a token is a string within its cap"))?;
        let known = |s: &Secret| s.expose() == token.expose();
        if !tokens.iter().any(known) && !cookies.iter().any(|(_, v)| known(v)) {
            tokens.push(token);
        }
    }
    Ok(Login {
        origin,
        page,
        name: name.to_owned(),
        replace,
        cookies,
        cookie_paths,
        tokens,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)] // tests fail loudly
    use super::*;
    use proptest::prelude::*;
    use serde_json::json;

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().cloned().unwrap()
    }

    fn full() -> Value {
        json!({
            "origin": "https://shop.example",
            "page_url": "https://shop.example/cart",
            "name": "admin",
            "cookies": [
                {"name": "sid", "value": "s3cr3t", "path": "/shop"},
                {"name": "sid", "value": "later", "path": "/"},
                {"name": "theme", "value": "dark", "path": "/"},
            ],
            "tokens": ["tok-123", "tok-123", "s3cr3t"],
        })
    }

    #[test]
    fn a_login_parses_and_never_prints_a_value() {
        let l = parse_login(&obj(full())).unwrap();
        assert_eq!((l.name.as_str(), l.replace), ("admin", false));
        assert_eq!(l.cookies.len(), 2, "the first of a name");
        assert_eq!(l.cookie_paths, [("sid".to_owned(), "/shop".to_owned())]);
        assert_eq!(l.cookies[0].1.expose(), "s3cr3t");
        assert_eq!(l.tokens.len(), 1, "once, and not what a cookie has");
        let shown = format!("{l:?}");
        assert!(
            !shown.contains("s3cr3t") && !shown.contains("tok-123"),
            "{shown}"
        );
    }

    #[test]
    fn every_field_is_checked() {
        let many = |n: usize| -> Vec<Value> {
            let one = |i| json!({"name": format!("c{i}"), "value": "v"});
            (0..n).map(one).collect()
        };
        for (field, value) in [
            ("origin", json!("https://shop.example/x")),
            ("page_url", json!("https://other.example/")),
            ("page_url", Value::Null),
            ("name", json!("  ")),
            ("name", json!(7)),
            ("name", json!("n".repeat(257))),
            ("replace", json!("yes")),
            ("cookies", json!({})),
            ("cookies", json!(["sid"])),
            ("cookies", json!([{"name": "a;b", "value": "v"}])),
            ("cookies", json!([{"name": "sid"}])),
            (
                "cookies",
                json!([{"name": "sid", "value": "v", "path": "shop"}]),
            ),
            ("cookies", json!([{"name": "sid", "value": "v", "path": 7}])),
            (
                "cookies",
                json!([{"name": "sid", "value": "v".repeat(4097)}]),
            ),
            ("cookies", json!(many(65))),
            ("tokens", json!([""])),
            ("tokens", json!([1])),
            ("tokens", json!(vec!["t"; 17])),
        ] {
            let mut b = full();
            b[field] = value;
            match parse_login(&obj(b)) {
                Err(CaptureError::Bad { field: f, message }) => {
                    assert_eq!(f, field);
                    assert!(!message.contains("s3cr3t"));
                }
                other => panic!("{field}: {other:?}"),
            }
        }
        let mut b = full();
        let big = |i| json!({"name": format!("c{i}"), "value": "v".repeat(4096)});
        b["cookies"] = (0..64).map(big).collect();
        b["tokens"] = json!(["t"]);
        assert!(matches!(parse_login(&obj(b)), Err(CaptureError::TooLarge)));
    }

    proptest! {
        #[test]
        fn hostile_bodies_never_panic(k in "[a-z_]{0,10}", v in ".{0,64}", n in any::<i64>()) {
            for field in ["origin", "page_url", "name", "replace", "cookies", "tokens"] {
                for value in [json!(v), json!(n), json!([v]), json!([{k.clone(): v, "name": v, "value": v}])] {
                    let mut b = full();
                    b[field] = value;
                    if let Ok(l) = parse_login(&obj(b)) {
                        prop_assert!(l.cookies.len() <= MAX_COOKIES && l.tokens.len() <= MAX_TOKENS);
                    }
                }
            }
        }
    }
}
