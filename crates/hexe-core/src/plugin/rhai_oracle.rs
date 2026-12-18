//! Oracle providers written in Rhai (PC7, design §6.9): the script's five
//! functions behind core's [`ScriptedBackend`] adapter.
//!
//! ```text
//! fn oracle_providers()                          -> [ #{ name, title } ]
//! fn oracle_register(name, cfg, session)         -> request map | ()
//! fn oracle_payload(name, cfg, session, id)      -> "<id>.<domain>"
//! fn oracle_poll(name, cfg, session)             -> request map
//! fn oracle_parse(name, cfg, session, response)  -> [ #{ id, protocol, remote, at, raw } ]
//! ```
//!
//! - `cfg` is the plugin's settings (no secret: `setting_secret(key)`
//!   reads one, with the `secrets` grant); `session` is `#{ public_id }`.
//! - A request map is `#{ method, url, headers: #{ name: value }, body }`;
//!   HEXE sends it to a granted host (`fetch`), never the script.
//! - `response` is `#{ status, headers, body, truncated }`; `body` is text
//!   (lossy UTF-8), cut on a character boundary to the script's string
//!   budget (`truncated` says so, and the user is told: interactions past
//!   the cut may be missing).
//! - Every call runs under the plugin's budget; an error, an overrun or an
//!   answer of the wrong shape stops Oracle with the reason.

use std::sync::Arc;

use rhai::{Array, Dynamic, Map};

use super::fetch::{FetchRequest, FetchResponse};
use super::oracle::{OracleCx, OracleProvider, OracleProviderMeta};
use super::registry::Registrar;
use super::rhai_bridge::{get_string, Script};
use super::settings::SettingsHandle;
use super::PluginError;
use crate::oast::scripted::{ParsedPoll, ScriptInteraction, ScriptSession, ScriptedProvider};
use crate::oast::{OastBackend, OastError, ScriptedBackend, MAX_INTERACTIONS_PER_POLL};

/// The functions a provider script defines, with their arities.
pub(super) const FUNCTIONS: &[(&str, usize)] = &[
    ("oracle_providers", 0),
    ("oracle_register", 3),
    ("oracle_payload", 4),
    ("oracle_poll", 3),
    ("oracle_parse", 4),
];

/// Registers every provider `oracle_providers()` names. An answer that
/// cannot be read fails the load, as a broken `commands()` does.
pub(super) fn register(registrar: &Registrar<'_>, script: &Script) -> Result<(), PluginError> {
    let fail = |reason: String| PluginError::Script {
        id: registrar.plugin_id().to_owned(),
        reason,
    };
    let value = script.call("oracle_providers", (), false).map_err(fail)?;
    let arr = value
        .try_cast::<Array>()
        .ok_or_else(|| fail("oracle_providers() must return an array".to_owned()))?;
    for entry in arr
        .into_iter()
        .take(super::oracle::MAX_PROVIDERS_PER_PLUGIN + 1)
    {
        let Some(map) = entry.try_cast::<Map>() else {
            return Err(fail(
                "oracle_providers() entries are #{ name, title }".to_owned(),
            ));
        };
        let name = get_string(&map, "name").unwrap_or_default();
        let title = get_string(&map, "title").unwrap_or_else(|| name.clone());
        registrar.oracle_provider(Arc::new(RhaiProvider {
            script: script.clone(),
            meta: OracleProviderMeta { name, title },
        }))?;
    }
    Ok(())
}

struct RhaiProvider {
    script: Script,
    meta: OracleProviderMeta,
}

impl OracleProvider for RhaiProvider {
    fn meta(&self) -> OracleProviderMeta {
        self.meta.clone()
    }

    fn backend(&self, cx: &OracleCx) -> Result<Arc<dyn OastBackend>, OastError> {
        let scripted = Arc::new(RhaiScripted {
            script: self.script.clone(),
            name: self.meta.name.clone(),
            settings: cx.settings.clone(),
        });
        Ok(Arc::new(
            ScriptedBackend::new(
                cx.fetcher.plugin_id(),
                self.meta.name.clone(),
                scripted,
                cx.fetcher.clone(),
                Arc::clone(&cx.live),
            )
            .with_notice(cx.notice.clone()),
        ))
    }
}

struct RhaiScripted {
    script: Script,
    name: String,
    settings: Option<SettingsHandle>,
}

impl RhaiScripted {
    fn cfg(&self) -> Map {
        let mut map = Map::new();
        if let Some(h) = &self.settings {
            for (k, v) in h.all() {
                map.insert(k.into(), super::rhai_fields::field_dynamic(&v));
            }
        }
        map
    }

    fn session(session: &ScriptSession) -> Map {
        let mut map = Map::new();
        map.insert("public_id".into(), session.public_id.clone().into());
        map
    }

    fn call(&self, f: &str, args: impl rhai::FuncArgs) -> Result<Dynamic, String> {
        self.script
            .call(f, args, true)
            .map_err(|e| format!("{f}: {e}"))
    }
}

impl ScriptedProvider for RhaiScripted {
    fn register(&self, session: &ScriptSession) -> Result<Option<FetchRequest>, String> {
        let v = self.call(
            "oracle_register",
            (self.name.clone(), self.cfg(), Self::session(session)),
        )?;
        if v.is_unit() {
            return Ok(None);
        }
        request(v, "oracle_register").map(Some)
    }

    fn payload(&self, session: &ScriptSession, id: &str) -> Result<String, String> {
        let v = self.call(
            "oracle_payload",
            (
                self.name.clone(),
                self.cfg(),
                Self::session(session),
                id.to_owned(),
            ),
        )?;
        v.into_immutable_string()
            .map(|s| s.to_string())
            .map_err(|_| "oracle_payload must return text".to_owned())
    }

    fn poll(&self, session: &ScriptSession) -> Result<FetchRequest, String> {
        let v = self.call(
            "oracle_poll",
            (self.name.clone(), self.cfg(), Self::session(session)),
        )?;
        request(v, "oracle_poll")
    }

    fn parse(
        &self,
        session: &ScriptSession,
        response: &FetchResponse,
    ) -> Result<ParsedPoll, String> {
        let max = self.script.budget.max_string_size;
        let (map, truncated) = response_map(response, max);
        let v = self.call(
            "oracle_parse",
            (self.name.clone(), self.cfg(), Self::session(session), map),
        )?;
        let arr = v
            .try_cast::<Array>()
            .ok_or_else(|| "oracle_parse must return an array".to_owned())?;
        Ok(ParsedPoll {
            cut_at: truncated.then_some(max),
            ..parsed(arr)
        })
    }
}

/// The text or bytes of `v`: a string, a blob, or nothing (missing or
/// `()` is empty); `None` for anything else.
fn bytes_of(v: Option<&Dynamic>) -> Option<Vec<u8>> {
    let Some(v) = v else {
        return Some(Vec::new());
    };
    if v.is_unit() {
        return Some(Vec::new());
    }
    if let Ok(s) = v.clone().into_immutable_string() {
        return Some(s.as_bytes().to_vec());
    }
    v.clone().try_cast::<rhai::Blob>()
}

/// Reads a request map.
fn request(v: Dynamic, f: &str) -> Result<FetchRequest, String> {
    let map = v
        .try_cast::<Map>()
        .ok_or_else(|| format!("{f} must return a request map or ()"))?;
    let url = get_string(&map, "url").ok_or_else(|| format!("{f}: the request has no url"))?;
    let method = get_string(&map, "method").unwrap_or_default();
    let mut headers = Vec::new();
    if let Some(h) = map.get("headers") {
        let h = h
            .clone()
            .try_cast::<Map>()
            .ok_or_else(|| format!("{f}: headers is a map"))?;
        for (name, value) in h {
            let value = value
                .into_immutable_string()
                .map_err(|_| format!("{f}: header {name} is not text"))?;
            headers.push((name.to_string(), value.to_string()));
        }
    }
    let body = bytes_of(map.get("body")).ok_or_else(|| format!("{f}: body is text or a blob"))?;
    FetchRequest::from_parts(&method, &url, headers, body).map_err(|e| format!("{f}: {e}"))
}

/// The body as text of at most `max` bytes: lossy UTF-8 (a replacement
/// character is three bytes for one), cut on a character boundary, so the
/// string never exceeds the script's string budget. `true` when cut.
fn body_text(body: &[u8], max: usize) -> (String, bool) {
    let head = body.get(..body.len().min(max)).unwrap_or_default();
    let mut text = String::from_utf8_lossy(head).into_owned();
    let mut cut = head.len() < body.len();
    if text.len() > max {
        let mut end = max;
        while !text.is_char_boundary(end) {
            end = end.saturating_sub(1);
        }
        text.truncate(end);
        cut = true;
    }
    (text, cut)
}

/// The response map a script reads, and whether its body was cut.
fn response_map(r: &FetchResponse, max: usize) -> (Map, bool) {
    let mut map = Map::new();
    map.insert("status".into(), Dynamic::from(i64::from(r.status)));
    let mut headers = Map::new();
    for (k, v) in r.headers.iter().take(64) {
        headers
            .entry(k.as_str().into())
            .or_insert_with(|| v.clone().into());
    }
    map.insert("headers".into(), headers.into());
    let (body, cut) = body_text(&r.body, max);
    map.insert("body".into(), body.into());
    map.insert("truncated".into(), Dynamic::from(cut));
    (map, cut)
}

/// Reads `oracle_parse`'s entries (at most the per-poll cap; the total is
/// counted). An entry that is not a map reads as an empty one, which the
/// adapter counts as dropped.
fn parsed(arr: Array) -> ParsedPoll {
    let total = arr.len();
    let entries = arr
        .into_iter()
        .take(MAX_INTERACTIONS_PER_POLL)
        .map(|e| {
            let Some(map) = e.try_cast::<Map>() else {
                return ScriptInteraction::default();
            };
            let at = map
                .get("at")
                .and_then(|v| {
                    v.as_int()
                        .ok()
                        .or_else(|| v.as_float().ok().map(|f| f as i64))
                })
                .unwrap_or(0);
            ScriptInteraction {
                id: get_string(&map, "id").unwrap_or_default(),
                protocol: get_string(&map, "protocol").unwrap_or_default(),
                remote: get_string(&map, "remote").unwrap_or_default(),
                at,
                raw: bytes_of(map.get("raw")).unwrap_or_default(),
            }
        })
        .collect();
    ParsedPoll {
        entries,
        total,
        cut_at: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_never_exceeds_the_string_budget_as_text() {
        // Invalid UTF-8 at the cap: each byte would be three in text.
        let (text, cut) = body_text(&[0xff; 64], 64);
        assert!(text.len() <= 64 && cut, "{}", text.len());
        assert_eq!(text.chars().count(), 21);
        // Fits: not cut.
        assert_eq!(body_text(b"abc", 3), ("abc".to_owned(), false));
        // Longer: cut on a character boundary, never inside one.
        let (text, cut) = body_text("aé".as_bytes(), 2);
        assert_eq!((text.as_str(), cut), ("a", true));
        let (text, cut) = body_text(b"abcdef", 4);
        assert_eq!((text.as_str(), cut), ("abcd", true));
    }

    proptest::proptest! {
        #[test]
        fn any_body_fits_the_budget(
            body in proptest::collection::vec(proptest::num::u8::ANY, 0..512),
            max in 0usize..300,
        ) {
            let (text, cut) = body_text(&body, max);
            proptest::prop_assert!(text.len() <= max);
            proptest::prop_assert!(cut || body.len() <= max);
        }
    }
}
