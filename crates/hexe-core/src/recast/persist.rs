//! Serde helpers for Recast persistence: message bytes as base64 strings,
//! and serialisable mirrors of the `net` types that carry no serde derives.
//!
//! Used through `#[serde(with = "…")]` so the engine types themselves stay
//! free of persistence concerns. Decoding never panics: bad base64 or an
//! unknown scheme is a serde error.

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::http::HttpMessage;
use crate::net::{Protocol, Scheme, Target};

fn encode(msg: &HttpMessage) -> String {
    STANDARD.encode(msg.as_bytes())
}

fn decode<E: serde::de::Error>(s: &str) -> Result<Vec<u8>, E> {
    STANDARD
        .decode(s.as_bytes())
        .map_err(|e| E::custom(format!("invalid base64 message bytes: {e}")))
}

/// A request as a file keeps it: base64 bytes, with where its variables are
/// when the user wrote any. Without them (every older file) a `{{name}}` is
/// text: HEXE cannot know who wrote it.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Stored {
    Bytes(String),
    WithVars {
        bytes: String,
        vars: Vec<[usize; 2]>,
    },
}

fn store(msg: &HttpMessage) -> Stored {
    let bytes = encode(msg);
    match msg.variable_spans() {
        vars if vars.is_empty() => Stored::Bytes(bytes),
        vars => Stored::WithVars { bytes, vars },
    }
}

fn restore<E: serde::de::Error>(stored: Stored) -> Result<HttpMessage, E> {
    Ok(match stored {
        Stored::Bytes(s) => HttpMessage::request(decode::<E>(&s)?),
        Stored::WithVars { bytes, vars } => {
            HttpMessage::request(decode::<E>(&bytes)?).with_variable_spans(&vars)
        }
    })
}

/// A request [`HttpMessage`] as a base64 string, or [`Stored::WithVars`].
pub(crate) mod request {
    use super::*;

    pub(crate) fn serialize<S: Serializer>(msg: &HttpMessage, s: S) -> Result<S::Ok, S::Error> {
        store(msg).serialize(s)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<HttpMessage, D::Error> {
        restore(Stored::deserialize(d)?)
    }
}

/// An optional request [`HttpMessage`], as [`request`] keeps it, or `null`.
pub(crate) mod request_opt {
    use super::*;

    pub(crate) fn serialize<S: Serializer>(
        msg: &Option<HttpMessage>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match msg {
            Some(m) => s.serialize_some(&store(m)),
            None => s.serialize_none(),
        }
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<HttpMessage>, D::Error> {
        Option::<Stored>::deserialize(d)?.map(restore).transpose()
    }
}

/// A response [`HttpMessage`] as a base64 string.
pub(crate) mod response {
    use super::*;

    pub(crate) fn serialize<S: Serializer>(msg: &HttpMessage, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&encode(msg))
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<HttpMessage, D::Error> {
        let s = String::deserialize(d)?;
        Ok(HttpMessage::response(decode::<D::Error>(&s)?))
    }
}

/// An optional response [`HttpMessage`] as a base64 string or `null`.
pub(crate) mod response_opt {
    use super::*;

    pub(crate) fn serialize<S: Serializer>(
        msg: &Option<HttpMessage>,
        s: S,
    ) -> Result<S::Ok, S::Error> {
        match msg {
            Some(m) => s.serialize_some(&encode(m)),
            None => s.serialize_none(),
        }
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<HttpMessage>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|s| decode::<D::Error>(&s).map(HttpMessage::response))
            .transpose()
    }
}

/// Serialisable mirror of [`Target`].
#[derive(Serialize, Deserialize)]
struct TargetRepr {
    scheme: String,
    host: String,
    port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sni: Option<String>,
}

impl From<&Target> for TargetRepr {
    fn from(t: &Target) -> Self {
        Self {
            scheme: t.scheme.as_str().to_owned(),
            host: t.host.clone(),
            port: t.port,
            sni: t.sni_override.clone(),
        }
    }
}

impl TargetRepr {
    fn into_target<E: serde::de::Error>(self) -> Result<Target, E> {
        let scheme = Scheme::from_bytes(self.scheme.as_bytes())
            .ok_or_else(|| E::custom(format!("unknown scheme {:?}", self.scheme)))?;
        let mut t = Target::new(scheme, self.host, self.port);
        t.sni_override = self.sni;
        Ok(t)
    }
}

/// A [`Target`] as `{scheme, host, port, sni?}`.
pub(crate) mod target {
    use super::*;

    pub(crate) fn serialize<S: Serializer>(t: &Target, s: S) -> Result<S::Ok, S::Error> {
        TargetRepr::from(t).serialize(s)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Target, D::Error> {
        TargetRepr::deserialize(d)?.into_target()
    }
}

/// An optional [`Target`].
pub(crate) mod target_opt {
    use super::*;

    pub(crate) fn serialize<S: Serializer>(t: &Option<Target>, s: S) -> Result<S::Ok, S::Error> {
        t.as_ref().map(TargetRepr::from).serialize(s)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Target>, D::Error> {
        Option::<TargetRepr>::deserialize(d)?
            .map(TargetRepr::into_target)
            .transpose()
    }
}

/// An optional [`Protocol`] as `"h1"`/`"h2"`.
pub(crate) mod protocol_opt {
    use super::*;

    pub(crate) fn serialize<S: Serializer>(p: &Option<Protocol>, s: S) -> Result<S::Ok, S::Error> {
        p.map(|p| match p {
            Protocol::Http1 => "h1",
            Protocol::Http2 => "h2",
        })
        .serialize(s)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<Protocol>, D::Error> {
        match Option::<String>::deserialize(d)?.as_deref() {
            None => Ok(None),
            Some("h1") => Ok(Some(Protocol::Http1)),
            Some("h2") => Ok(Some(Protocol::Http2)),
            Some(other) => Err(D::Error::custom(format!("unknown protocol {other:?}"))),
        }
    }
}

/// A budget on the entries (tabs, history items, redirect hops) one
/// decode may create, so a small but hostile file (millions of empty tabs
/// in 64 MiB) cannot allocate gigabytes. Unlimited unless the decode runs
/// inside [`with_entry_budget`](bounded::with_entry_budget).
pub(crate) mod bounded {
    use std::cell::Cell;
    use std::fmt;
    use std::marker::PhantomData;

    use serde::de::{Error as _, SeqAccess, Visitor};
    use serde::{Deserialize, Deserializer};

    thread_local! {
        static LEFT: Cell<Option<usize>> = const { Cell::new(None) };
    }

    /// Runs `f` (a synchronous decode) allowing at most `budget` sequence
    /// entries; past it the decode fails with a serde error.
    pub(crate) fn with_entry_budget<R>(budget: usize, f: impl FnOnce() -> R) -> R {
        struct Reset(Option<usize>);
        impl Drop for Reset {
            fn drop(&mut self) {
                LEFT.with(|l| l.set(self.0));
            }
        }
        let _reset = Reset(LEFT.with(|l| l.replace(Some(budget))));
        f()
    }

    fn take_one() -> bool {
        LEFT.with(|l| match l.get() {
            None => true,
            Some(0) => false,
            Some(n) => {
                l.set(Some(n - 1));
                true
            }
        })
    }

    struct Seq<T>(PhantomData<T>);

    impl<'de, T: Deserialize<'de>> Visitor<'de> for Seq<T> {
        type Value = Vec<T>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a list")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<T>, A::Error> {
            // The size hint is untrusted: never pre-allocate from it.
            let mut out = Vec::new();
            while let Some(item) = seq.next_element()? {
                if !take_one() {
                    return Err(A::Error::custom("too many entries"));
                }
                out.push(item);
            }
            Ok(out)
        }
    }

    /// `#[serde(deserialize_with)]` for a `Vec` counted against the budget.
    pub(crate) fn vec<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
        d: D,
    ) -> Result<Vec<T>, D::Error> {
        d.deserialize_seq(Seq(PhantomData))
    }
}
