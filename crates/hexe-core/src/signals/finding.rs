//! A finding draft from what came back (`docs/ux/signals.md` §7): the
//! request that planted the token is the evidence the engine pins first; the
//! callbacks follow as a note, for every kind of callback (a DNS lookup is
//! the usual proof of a blind SSRF).
//!
//! Everything a target or an Oracle client wrote goes into fenced code
//! blocks.

use crate::canary::pairing::{code, rfc3339};
use crate::findings::{Asset, FindingDraft, NewEvidence, NewEvidenceKind, Origin, OriginKind};
use crate::net::Target;
use crate::oast::InteractionKind;

use super::{Card, Plant, Via};

/// Longest finding title, in characters (the path in it is the target's).
const MAX_TITLE_CHARS: usize = 120;
/// Most callbacks the note lists.
const MAX_LISTED: usize = 50;

/// Why a card gives no finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// Nothing outside contacted the Oracle server.
    #[error("no Oracle callback yet")]
    NoCallback,
    /// Every callback was HEXE's own load.
    #[error("self-triggered · HEXE itself called it")]
    SelfTriggered,
}

impl Refusal {
    /// The words, for a caller that takes a `&'static str`.
    pub fn reason(self) -> &'static str {
        match self {
            Self::NoCallback => "no Oracle callback yet",
            Self::SelfTriggered => "self-triggered · HEXE itself called it",
        }
    }
}

/// Whether a finding on `card` may name `plant` as the request behind it: it
/// was sent before every callback that was not HEXE's own.
pub fn names(card: &Card, plant: &Plant) -> bool {
    (0..card.returns.len()).all(|i| {
        matches!(card.returns[i].via, Via::Callback { own: true, .. })
            || card.can_be_behind(i, plant)
    })
}

/// How firmly a request is tied to the callbacks of a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Link {
    /// The only one HEXE knows of, for every callback.
    Only,
    /// The likely one for some callback, certain for not all of them.
    Likely,
    /// The user stepped to it.
    Chosen,
}

fn link(card: &Card, plant: &Plant) -> Link {
    let is = |n: Option<usize>| n.and_then(|n| card.plants.get(n)) == Some(plant);
    let foreign = || {
        (0..card.returns.len())
            .filter(|i| !matches!(card.returns[*i].via, Via::Callback { own: true, .. }))
    };
    if foreign().all(|i| is(card.plant_of(i))) {
        Link::Only
    } else if foreign().any(|i| is(card.likely_of(i))) {
        Link::Likely
    } else {
        Link::Chosen
    }
}

/// The draft for the callbacks of `card` (severity Info, the user judges)
/// and the note with them. `plant` is the request that planted the token and
/// `target` where it went, when known; the caller passes one only when
/// [`names`] agrees that it can be behind every callback listed.
pub fn draft(
    card: &Card,
    plant: Option<&Plant>,
    target: Option<&Target>,
) -> Result<(FindingDraft, NewEvidence), Refusal> {
    let plant = plant.filter(|p| names(card, p));
    let target = target.filter(|_| plant.is_some());
    let calls: Vec<_> = card
        .returns
        .iter()
        .filter_map(|r| match &r.via {
            Via::Callback {
                kind,
                from,
                detail,
                own,
                seq,
            } => Some((r.at, *kind, *from, detail, *own, *seq)),
            _ => None,
        })
        .collect();
    if calls.is_empty() {
        return Err(Refusal::NoCallback);
    }
    let foreign: Vec<_> = calls.iter().filter(|c| !c.4).collect();
    if foreign.is_empty() {
        return Err(Refusal::SelfTriggered);
    }
    let mut kinds: Vec<&'static str> = Vec::new();
    for kind in [
        InteractionKind::Http,
        InteractionKind::Dns,
        InteractionKind::Smtp,
    ] {
        if foreign.iter().any(|c| c.1 == kind) {
            kinds.push(word(kind));
        }
    }
    let kinds = kinds.join(" and ");
    let link = plant.map(|p| link(card, p));
    let title = match plant {
        Some(p) => {
            let after = match link {
                Some(Link::Likely) => "callback, probably after",
                _ => "callback after",
            };
            format!("{kinds} {after} {} {}", p.method, p.path)
        }
        None => format!("{kinds} callback on {}", card.name),
    };
    let mut draft = FindingDraft::titled(title.chars().take(MAX_TITLE_CHARS).collect::<String>());
    if let Some(t) = target {
        draft.assets.push(Asset {
            host: t.host.to_ascii_lowercase(),
            port: Some(t.port),
            scheme: Some(t.scheme.as_str().to_owned()),
            ..Asset::default()
        });
    }
    draft.origin = Some(Origin {
        kind: OriginKind::Oracle,
        reference: format!("Oracle #{}", foreign[0].5 .0),
    });

    let mut text = String::from("An Oracle payload planted in a request was contacted.\n\n");
    text.push_str("**Payload**\n\n");
    text.push_str(&code(&card.text));
    match plant {
        Some(p) => {
            let when = p.at.map(rfc3339).unwrap_or_else(|| "unknown".to_owned());
            text.push_str(&format!(
                "\n\n**Planted** in history row #{}, sent by {} at {when}\n\n",
                p.entry.0, p.source
            ));
            text.push_str(&code(&format!("{} {}{}", p.method, p.host, p.path)));
            if p.refused {
                text.push_str(
                    "\n\nThe proxy or the target refused it (407): whether the target got it \
                     is not known.",
                );
            }
            text.push_str(match link {
                Some(Link::Only) => {
                    "\n\nThis is the only request with the payload that HEXE knows of before \
                     the callback. One sent outside HEXE would not be listed."
                }
                Some(Link::Likely) => {
                    "\n\nThis request is probably behind the callbacks, by its time alone. It is \
                     not certain: others with the same payload are possible."
                }
                _ => {
                    "\n\nIt is not certain that this request is behind the callbacks: others \
                     with the same payload are possible."
                }
            });
        }
        None if card.plants.is_empty() => {
            text.push_str("\n\n**Planted** in no request HEXE recorded.");
        }
        None => text.push_str(&format!(
            "\n\n**Planted**: not sure which request. HEXE recorded {} with this payload; \
             nothing says which one, or one sent outside HEXE, was called back.",
            card.plants.len()
        )),
    }
    text.push_str("\n\n**Callbacks**\n\n");
    let mut lines: Vec<String> = foreign
        .iter()
        .take(MAX_LISTED)
        .map(|(at, kind, from, detail, _, seq)| {
            let when = at.map(rfc3339).unwrap_or_else(|| "unknown".to_owned());
            format!("#{} {when} {} from {from}: {detail}", seq.0, word(*kind))
        })
        .collect();
    let left = foreign
        .len()
        .saturating_sub(MAX_LISTED)
        .saturating_add(card.cut);
    if left > 0 {
        lines.push(format!("and {left} more"));
    }
    text.push_str(&code(&lines.join("\n")));
    text.push_str("\n\nA DNS lookup often comes from a resolver, not from the target itself.");
    let own = calls.len() - foreign.len();
    if own > 0 {
        text.push_str(&format!(
            "\n\n{own} callback(s) left out: HEXE itself loaded the payload just before."
        ));
    }
    Ok((
        draft,
        NewEvidence {
            kind: NewEvidenceKind::Note { text },
            caption: Some("Oracle callbacks".to_owned()),
        },
    ))
}

/// The protocol as a word.
pub fn word(kind: InteractionKind) -> &'static str {
    match kind {
        InteractionKind::Dns => "DNS",
        InteractionKind::Http => "HTTP",
        InteractionKind::Smtp => "SMTP",
    }
}
