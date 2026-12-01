//! ffuf's JSON report as read off the wire, one `results[]` entry at a
//! time: at most [`MAX_FFUF_HITS`] entries are built, everything else
//! (further entries, unknown fields, arrays and objects where a scalar
//! belongs, `input` entries past [`MAX_INPUTS`]) is skipped with
//! [`IgnoredAny`] and never becomes a tree in memory. A malformed entry
//! is rejected on its own; only a document that is not JSON fails.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::{Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;

use super::{cut, MAX_FFUF_HITS, MAX_INPUTS, MAX_INPUT_VALUE};

/// The top level (other fields, such as ffuf's `config`, are skipped).
#[derive(Debug, Deserialize)]
pub(super) struct RawReport {
    /// A string; any other type is ignored (L8: a report from outside
    /// hexe with a wrong-typed command line still imports).
    #[serde(default, deserialize_with = "lenient_text")]
    pub commandline: Option<String>,
    #[serde(default)]
    pub results: Results,
}

/// One entry's known fields.
#[derive(Debug, Default)]
pub(super) struct RawHit {
    pub url: String,
    pub input: BTreeMap<String, String>,
    pub status: Option<u16>,
    pub length: Option<u64>,
    pub words: Option<u64>,
    pub lines: Option<u64>,
    pub content_type: Option<String>,
    pub redirectlocation: Option<String>,
    pub host: Option<String>,
}

/// `results[]`: `None` for a rejected entry; `truncated` when entries
/// past [`MAX_FFUF_HITS`] were skipped.
#[derive(Debug, Default)]
pub(super) struct Results {
    pub hits: Vec<Option<RawHit>>,
    pub truncated: bool,
    /// How many entries past the cap were skipped.
    pub over: usize,
}

impl<'de> Deserialize<'de> for Results {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Results;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array of results")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Results, A::Error> {
                let mut out = Results::default();
                while out.hits.len() < MAX_FFUF_HITS {
                    match seq.next_element::<Entry>()? {
                        Some(e) => out.hits.push(e.0),
                        None => return Ok(out),
                    }
                }
                while seq.next_element::<IgnoredAny>()?.is_some() {
                    out.truncated = true;
                    out.over = out.over.saturating_add(1);
                }
                Ok(out)
            }
        }
        d.deserialize_seq(V)
    }
}

/// A JSON scalar; `Other` for an array or object (skipped unbuilt).
#[derive(Debug)]
enum Scalar {
    Str(String),
    Uint(u64),
    Text(String),
    Null,
    Other,
}

impl<'de> Deserialize<'de> for Scalar {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Scalar;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any JSON value")
            }
            fn visit_str<E>(self, v: &str) -> Result<Scalar, E> {
                Ok(Scalar::Str(v.to_owned()))
            }
            fn visit_string<E>(self, v: String) -> Result<Scalar, E> {
                Ok(Scalar::Str(v))
            }
            fn visit_u64<E>(self, v: u64) -> Result<Scalar, E> {
                Ok(Scalar::Uint(v))
            }
            fn visit_i64<E>(self, v: i64) -> Result<Scalar, E> {
                Ok(Scalar::Text(v.to_string()))
            }
            fn visit_f64<E>(self, v: f64) -> Result<Scalar, E> {
                Ok(Scalar::Text(v.to_string()))
            }
            fn visit_bool<E>(self, v: bool) -> Result<Scalar, E> {
                Ok(Scalar::Text(v.to_string()))
            }
            fn visit_unit<E>(self) -> Result<Scalar, E> {
                Ok(Scalar::Null)
            }
            fn visit_none<E>(self) -> Result<Scalar, E> {
                Ok(Scalar::Null)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Scalar, A::Error> {
                while a.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Scalar::Other)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Scalar, A::Error> {
                while a.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Scalar::Other)
            }
        }
        d.deserialize_any(V)
    }
}

/// A string, or `None` for anything else (skipped unbuilt).
fn lenient_text<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match Scalar::deserialize(d)? {
        Scalar::Str(s) => Some(s),
        _ => None,
    })
}

/// A string field: `None` for null; a wrong type clears `ok`.
fn text(v: Scalar, ok: &mut bool) -> Option<String> {
    match v {
        Scalar::Str(s) => Some(s),
        Scalar::Null => None,
        _ => {
            *ok = false;
            None
        }
    }
}

/// An unsigned field: `None` for null; a wrong type or overflow clears
/// `ok`.
fn num<T: TryFrom<u64>>(v: Scalar, ok: &mut bool) -> Option<T> {
    match v {
        Scalar::Uint(n) => {
            let n = T::try_from(n).ok();
            *ok &= n.is_some();
            n
        }
        Scalar::Null => None,
        _ => {
            *ok = false;
            None
        }
    }
}

/// One `results[]` entry: `None` when it is not an object or a known
/// field has the wrong type.
struct Entry(Option<RawHit>);

impl<'de> Deserialize<'de> for Entry {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self(match Probe::deserialize(d)? {
            Probe::Hit(h) => h,
            Probe::NotAnObject => None,
        }))
    }
}

/// [`Entry`]'s and [`Inputs`]' shared shape test: an object read by
/// `F`, or anything else skipped.
enum Probe<T> {
    Hit(T),
    NotAnObject,
}

/// Reads an object's fields into `Self::Value`.
trait ObjectReader<'de>: Sized {
    fn read<A: MapAccess<'de>>(a: A) -> Result<Self, A::Error>;
}

impl<'de> ObjectReader<'de> for Option<RawHit> {
    fn read<A: MapAccess<'de>>(mut a: A) -> Result<Self, A::Error> {
        let mut hit = RawHit::default();
        let mut ok = true;
        while let Some(key) = a.next_key::<String>()? {
            match key.as_str() {
                "url" => hit.url = text(a.next_value()?, &mut ok).unwrap_or_default(),
                "status" => hit.status = num(a.next_value()?, &mut ok),
                "length" => hit.length = num(a.next_value()?, &mut ok),
                "words" => hit.words = num(a.next_value()?, &mut ok),
                "lines" => hit.lines = num(a.next_value()?, &mut ok),
                "content-type" => hit.content_type = text(a.next_value()?, &mut ok),
                "redirectlocation" => hit.redirectlocation = text(a.next_value()?, &mut ok),
                "host" => hit.host = text(a.next_value()?, &mut ok),
                "input" => match a.next_value::<Inputs>()?.0 {
                    Some(m) => hit.input = m,
                    None => ok = false,
                },
                _ => {
                    a.next_value::<IgnoredAny>()?;
                }
            }
        }
        Ok(ok.then_some(hit))
    }
}

impl<'de> ObjectReader<'de> for BTreeMap<String, String> {
    fn read<A: MapAccess<'de>>(mut a: A) -> Result<Self, A::Error> {
        let mut out = BTreeMap::new();
        while let Some(key) = a.next_key::<String>()? {
            let v = a.next_value::<Scalar>()?;
            if out.len() >= MAX_INPUTS {
                continue;
            }
            let v = match v {
                Scalar::Str(s) | Scalar::Text(s) => s,
                Scalar::Uint(n) => n.to_string(),
                Scalar::Null => "null".to_owned(),
                Scalar::Other => continue,
            };
            out.insert(cut(key, MAX_INPUT_VALUE), cut(v, MAX_INPUT_VALUE));
        }
        Ok(out)
    }
}

impl<'de, T: ObjectReader<'de>> Deserialize<'de> for Probe<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V<T>(std::marker::PhantomData<T>);
        impl<'de, T: ObjectReader<'de>> Visitor<'de> for V<T> {
            type Value = Probe<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, a: A) -> Result<Probe<T>, A::Error> {
                T::read(a).map(Probe::Hit)
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Probe<T>, A::Error> {
                while a.next_element::<IgnoredAny>()?.is_some() {}
                Ok(Probe::NotAnObject)
            }
            fn visit_str<E>(self, _: &str) -> Result<Probe<T>, E> {
                Ok(Probe::NotAnObject)
            }
            fn visit_u64<E>(self, _: u64) -> Result<Probe<T>, E> {
                Ok(Probe::NotAnObject)
            }
            fn visit_i64<E>(self, _: i64) -> Result<Probe<T>, E> {
                Ok(Probe::NotAnObject)
            }
            fn visit_f64<E>(self, _: f64) -> Result<Probe<T>, E> {
                Ok(Probe::NotAnObject)
            }
            fn visit_bool<E>(self, _: bool) -> Result<Probe<T>, E> {
                Ok(Probe::NotAnObject)
            }
            fn visit_unit<E>(self) -> Result<Probe<T>, E> {
                Ok(Probe::NotAnObject)
            }
        }
        d.deserialize_any(V(std::marker::PhantomData))
    }
}

/// `input`: `None` if it is not an object.
struct Inputs(Option<BTreeMap<String, String>>);

impl<'de> Deserialize<'de> for Inputs {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Self(
            match Probe::<BTreeMap<String, String>>::deserialize(d)? {
                Probe::Hit(m) => Some(m),
                Probe::NotAnObject => None,
            },
        ))
    }
}
