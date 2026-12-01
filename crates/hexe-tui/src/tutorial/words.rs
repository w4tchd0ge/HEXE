//! The tutorial's words (`tour.md` §6.3, §5.7): `{action.id}` placeholders
//! resolved from the live keymap — the first chord the terminal can deliver
//! in the current chain (so a rebound key, or a chord that needs kitty on a
//! terminal without it, shows the right one) — `{action.id@context}` for a
//! quick menu's letter, `{n}` for the session's request count, and
//! `{title:action.id}` for an action's name as the palette and menus show it
//! (QA-2305: written out by hand, a name drifted from the UI). An action
//! with no deliverable binding reads as its palette route, never a blank.

use crate::action::Action;
use crate::keymap::label::Labeler;
use crate::keymap::Context;

/// Values the words may name besides actions.
#[derive(Debug, Clone, Copy, Default)]
pub struct Values {
    /// `{n}`: the requests in the list.
    pub n: Option<u64>,
}

/// A placeholder that did not resolve (the lint lists them).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unresolved(pub String);

/// The live label of `id` (`app.help`, `lens.map@go_menu`) under `chain`.
/// `Err` when the id names no action.
pub fn key(id: &str, chain: &[Context], labels: &Labeler) -> Result<String, Unresolved> {
    let (id, ctx) = match id.split_once('@') {
        Some((id, c)) => (id, Some(c)),
        None => (id, None),
    };
    let action = Action::from_id(id).ok_or_else(|| Unresolved(id.to_owned()))?;
    let own;
    let chain = match ctx {
        Some(c) => {
            own = vec![Context::from_name(c).ok_or_else(|| Unresolved(format!("{id}@{c}")))?];
            own.as_slice()
        }
        None => chain,
    };
    let chord = labels
        .chords(&action, chain)
        .into_iter()
        .find(|c| labels.deliverable(c));
    Ok(match chord {
        Some(c) => labels.full(&c),
        None => format!("{PALETTE_ROUTE}{}", action.title()),
    })
}

/// `text` with every placeholder filled; the unresolved ones are kept as
/// written (`{no.such}`) and listed.
pub fn fill(
    text: &str,
    chain: &[Context],
    labels: &Labeler,
    values: Values,
) -> (String, Vec<Unresolved>) {
    fill_with(text, values, |id| key(id, chain, labels))
}

/// [`fill`] where each placeholder takes the first of `chains` that binds
/// it deliverably (the palette route only when none does). A chapter's
/// closing line names each key where it was taught (QA-2084: one long
/// chain of every context let a later context shadow `?` and `Esc`).
pub fn fill_first(
    text: &str,
    chains: &[Vec<Context>],
    labels: &Labeler,
    values: Values,
) -> (String, Vec<Unresolved>) {
    fill_with(text, values, |id| {
        let mut first = None;
        for chain in chains {
            let k = key(id, chain, labels)?;
            if !k.starts_with(PALETTE_ROUTE) {
                return Ok(k);
            }
            first.get_or_insert(k);
        }
        match first {
            Some(k) => Ok(k),
            None => key(id, &[], labels),
        }
    })
}

/// How an action without a deliverable binding reads.
pub const PALETTE_ROUTE: &str = "palette › ";

/// The prefix of a placeholder naming an action's title.
pub const TITLE: &str = "title:";

fn fill_with(
    text: &str,
    values: Values,
    resolve: impl Fn(&str) -> Result<String, Unresolved>,
) -> (String, Vec<Unresolved>) {
    let mut out = String::with_capacity(text.len());
    let mut bad = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(rest.get(..open).unwrap_or_default());
        let after = rest.get(open + 1..).unwrap_or_default();
        let Some(close) = after.find('}') else {
            out.push_str(rest.get(open..).unwrap_or_default());
            rest = "";
            break;
        };
        let id = after.get(..close).unwrap_or_default();
        if let Some(name) = id.strip_prefix(TITLE) {
            match crate::action::Action::from_id(name) {
                Some(a) => out.push_str(a.title()),
                None => {
                    out.push('{');
                    out.push_str(id);
                    out.push('}');
                    bad.push(Unresolved(id.to_owned()));
                }
            }
            rest = after.get(close + 1..).unwrap_or_default();
            rest = one_stop(&out, rest);
            continue;
        }
        match id {
            "n" => match values.n {
                Some(n) => out.push_str(&n.to_string()),
                // Unknown: the number is left out and its space with it, so
                // `the {n} requests` reads `the requests` (QA-1866: it read
                // `the the requests`).
                None => {
                    let after = rest.get(open + 1 + close + 1..).unwrap_or_default();
                    if after.starts_with(' ') && (out.is_empty() || out.ends_with(' ')) {
                        rest = after.get(1..).unwrap_or_default();
                        continue;
                    }
                }
            },
            _ => match resolve(id) {
                Ok(k) => out.push_str(&k),
                Err(u) => {
                    out.push('{');
                    out.push_str(id);
                    out.push('}');
                    bad.push(u);
                }
            },
        }
        rest = after.get(close + 1..).unwrap_or_default();
        rest = one_stop(&out, rest);
    }
    out.push_str(rest);
    (out, bad)
}

/// `rest` without its leading full stop when what was just filled in ends
/// with `…` (QA-EG5b-6: `palette › Add a tag…` then `.` read `….`).
fn one_stop<'a>(out: &str, rest: &'a str) -> &'a str {
    match rest.strip_prefix('.') {
        Some(after) if out.ends_with('…') => after,
        _ => rest,
    }
}

/// The placeholder ids in `text`.
#[cfg_attr(not(test), allow(dead_code))] // the tutorial test's lint
pub fn placeholders(text: &str) -> Vec<String> {
    let mut v = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after = rest.get(open + 1..).unwrap_or_default();
        let Some(close) = after.find('}') else { break };
        if let Some(id) = after.get(..close).filter(|id| *id != "n") {
            v.push(id.to_owned());
        }
        rest = after.get(close + 1..).unwrap_or_default();
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::label::KeyLabels;
    use crate::keymap::Keymap;

    fn keymap(extra: &str) -> Keymap {
        let mut k = Keymap::defaults().unwrap_or_else(|e| panic!("{e}"));
        let file = crate::keymap::KeymapFile::parse(extra).unwrap_or_else(|e| panic!("{e}"));
        k.merge(&file).unwrap_or_else(|e| panic!("{e}"));
        k
    }

    /// QA-EG5b-6: a palette route ends with `…`; the sentence's own full
    /// stop after it is dropped, never doubled.
    #[test]
    fn a_route_ending_in_an_ellipsis_takes_no_second_stop() {
        let k = Keymap::defaults().unwrap_or_else(|e| panic!("{e}"));
        let l = Labeler::new(&k, true, KeyLabels::default());
        let (s, bad) = fill("Tag it: {graph.tag_add}.", &[], &l, Values::default());
        assert!(bad.is_empty());
        assert!(s.ends_with("Add a tag…"), "{s}");
        let (s, _) = fill(
            "Name: {title:graph.tag_add}. Next",
            &[],
            &l,
            Values::default(),
        );
        assert_eq!(s, "Name: Add a tag… Next");
        let (s, _) = fill("{app.help}. Then", &[], &l, Values::default());
        assert_eq!(s, "?. Then");
    }

    #[test]
    fn placeholders_follow_the_live_keymap() {
        let k = Keymap::defaults().unwrap_or_else(|e| panic!("{e}"));
        let l = Labeler::new(&k, true, KeyLabels::default());
        let (s, bad) = fill("{app.help} lists every key", &[], &l, Values::default());
        assert!(bad.is_empty());
        assert_eq!(s, "? lists every key");
        let (s, _) = fill("{lens.map@go_menu}", &[], &l, Values::default());
        assert_eq!(s, "m");
        // QA-2305: an action's name, as the palette shows it.
        let (s, bad) = fill(
            "choose {title:findings.create_from}",
            &[],
            &l,
            Values::default(),
        );
        assert!(bad.is_empty());
        assert_eq!(s, "choose Create finding from this");
        let (_, bad) = fill("{title:no.such}", &[], &l, Values::default());
        assert_eq!(bad, vec![Unresolved("title:no.such".into())]);
        let (s, bad) = fill("{no.such} and {n} rows", &[], &l, Values { n: Some(20) });
        assert_eq!(s, "{no.such} and 20 rows");
        assert_eq!(bad, vec![Unresolved("no.such".into())]);
        assert_eq!(
            placeholders("{a.b} {n} {c.d@go_menu}"),
            vec!["a.b", "c.d@go_menu"]
        );
    }

    #[test]
    fn an_unknown_count_is_left_out_with_its_space() {
        // QA-1866: it read `These are the the requests`.
        let k = Keymap::defaults().unwrap_or_else(|e| panic!("{e}"));
        let l = Labeler::new(&k, true, KeyLabels::default());
        let unknown = Values::default();
        let (s, _) = fill("These are the {n} requests HEXE saw.", &[], &l, unknown);
        assert_eq!(s, "These are the requests HEXE saw.");
        let (s, _) = fill("{n} requests", &[], &l, unknown);
        assert_eq!(s, "requests");
        let (s, _) = fill("the {n} requests", &[], &l, Values { n: Some(0) });
        assert_eq!(s, "the 0 requests");
    }

    #[test]
    fn a_kitty_only_chord_gives_way_to_a_deliverable_one() {
        let k = Keymap::defaults().unwrap_or_else(|e| panic!("{e}"));
        let kitty = Labeler::new(&k, true, KeyLabels::default());
        let legacy = Labeler::new(&k, false, KeyLabels::default());
        let (with, _) = fill("{shell.go_menu}", &[], &kitty, Values::default());
        let (without, _) = fill("{shell.go_menu}", &[], &legacy, Values::default());
        assert!(with == "Ctrl+Shift+G" || with == "Ctrl+G", "{with}");
        assert_eq!(without, "Ctrl+G");
        // A chord only kitty delivers, alone: the palette route instead.
        let k = keymap("[global]\n\"shell.go_menu\" = \"ctrl+shift+g\"\n");
        let legacy = Labeler::new(&k, false, KeyLabels::default());
        let (s, _) = fill("{shell.go_menu}", &[], &legacy, Values::default());
        assert!(s.starts_with("palette › "), "{s}");
    }

    #[test]
    fn a_rebound_key_shows_and_an_unbound_action_names_the_palette() {
        let k = keymap("[global]\n\"app.help\" = \"f2\"\n");
        let l = Labeler::new(&k, true, KeyLabels::default());
        let (s, _) = fill("{app.help}", &[], &l, Values::default());
        assert_eq!(s, "F2");
        let k = keymap("[global]\n\"app.help\" = []\n");
        let l = Labeler::new(&k, true, KeyLabels::default());
        let (s, _) = fill("{app.help}", &[], &l, Values::default());
        assert_eq!(s, "palette › Show keyboard shortcuts");
    }
}
