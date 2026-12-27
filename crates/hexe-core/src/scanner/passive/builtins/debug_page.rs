//! `debug-page` (SR8 record `docs/design/scanner/checks/debug-page.md`;
//! medium · certain, high when an interactive console is on; key host +
//! framework): a page only a framework's debug mode produces: source,
//! settings, environment. `error-text-in-traffic` reports a stack trace on
//! any page; this check reports that debug mode itself is on.
//!
//! Each framework needs **every** marker of its set, and the sets hold
//! literal markup of the page (tags, ids, titles). An error page must also
//! answer with an error status, which an article or a forum post that shows
//! one, even with its markup intact, does not. `phpinfo()` output is a page
//! of its own and is reported as that, not as debug mode.

use std::sync::OnceLock;

use aho_corasick::AhoCorasick;

use crate::findings::Severity;
use crate::http::Span;
use crate::plugin::{FindingSide, PassiveHit, PassiveInput};

use super::super::util;
use super::Native;

/// One page and what gives it away.
struct Page {
    label: &'static str,
    /// Every one of these must occur (ASCII case-insensitive).
    markers: &'static [&'static str],
    /// The page answers a failed request: the status must be 400 or above.
    error: bool,
}

const WERKZEUG: &str = "Werkzeug debugger";
const PHPINFO: &str = "phpinfo() output";

const PAGES: &[Page] = &[
    Page {
        label: "Django debug page",
        markers: &[
            "<code>DEBUG = True</code>",
            "Django settings file",
            "id=\"summary\"",
            "id=\"explanation\"",
        ],
        error: true,
    },
    Page {
        label: WERKZEUG,
        markers: &["Werkzeug Debugger</title>", "EVALEX = "],
        error: true,
    },
    Page {
        label: "Rails debug page",
        markers: &[
            "<title>Action Controller: Exception caught</title>",
            "Rails.root: ",
        ],
        error: true,
    },
    Page {
        label: "ASP.NET Core developer exception page",
        markers: &[
            "An unhandled exception occurred while processing the request.",
            "id=\"stackpage\"",
        ],
        error: true,
    },
    Page {
        label: "ASP.NET detailed error page",
        markers: &["<h1>Server Error in '", "<b>Stack Trace:</b>"],
        error: true,
    },
    Page {
        label: "Whoops error page",
        markers: &[
            "<title>Whoops! There was an error.</title>",
            "class=\"Whoops container",
        ],
        error: true,
    },
    Page {
        label: PHPINFO,
        markers: &["phpinfo()</title>", "<h1 class=\"p\">PHP Version "],
        error: false,
    },
];

/// The check.
pub(super) fn check() -> Native {
    Native::new("debug-page", "Framework debug page", judge)
}

/// One automaton over every marker, in [`PAGES`] order.
fn automaton() -> Option<&'static AhoCorasick> {
    static AC: OnceLock<Option<AhoCorasick>> = OnceLock::new();
    AC.get_or_init(|| {
        AhoCorasick::builder()
            .ascii_case_insensitive(true)
            .build(PAGES.iter().flat_map(|p| p.markers))
            .ok()
    })
    .as_ref()
}

fn judge(input: &PassiveInput<'_>) -> Vec<PassiveHit> {
    let Some(resp) = input.response else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // Symfony names the profiler's page for this response in a header.
    if let Some(h) = util::first(resp, "x-debug-token-link") {
        if !h.value.trim_ascii().is_empty() {
            out.push(hit("Symfony profiler", Severity::Medium).span(FindingSide::Response, h.line));
        }
    }
    if !util::is_html(resp) {
        return out;
    }
    let (body, base) = util::body(resp);
    let Some(ac) = automaton() else {
        return out;
    };
    let mut seen: Vec<Option<(usize, usize)>> = vec![None; ac.patterns_len()];
    for m in ac.find_iter(body) {
        if let Some(slot) = seen.get_mut(m.pattern().as_usize()) {
            slot.get_or_insert((m.start(), m.end()));
        }
    }
    let failed = resp.status_code().is_some_and(|s| s >= 400);
    let mut rest = seen.as_slice();
    for page in PAGES {
        let (mine, tail) = rest.split_at(page.markers.len());
        rest = tail;
        if page.error && !failed {
            continue;
        }
        let Some(found) = mine.iter().copied().collect::<Option<Vec<_>>>() else {
            continue;
        };
        // The debugger's page says whether its console runs code.
        let console = page.label == WERKZEUG
            && found
                .last()
                .is_some_and(|(_, end)| body[*end..].starts_with(b"true"));
        let mut h = hit(
            page.label,
            if console {
                Severity::High
            } else {
                Severity::Medium
            },
        );
        if console {
            h.detail
                .push_str(" It offers an interactive console that runs code on the server. The console usually asks for a PIN first; whether it does here was not checked.");
        }
        for (s, e) in found {
            h = h.span(FindingSide::Response, Span::new(base + s, base + e));
        }
        out.push(h);
    }
    out
}

fn hit(label: &str, severity: Severity) -> PassiveHit {
    let (title, detail) = if label == PHPINFO {
        (
            "phpinfo() output exposed".to_owned(),
            "The response is the output of phpinfo(): PHP version and settings, paths, loaded modules and environment variables. Remove the page or keep it from the public.".to_owned(),
        )
    } else {
        (
            format!("Debug mode seems to be on: {label}"),
            format!(
                "The response carries the marks of a {label}. Such pages show internals like source, settings or environment to whoever reaches them; turn debug mode off outside development."
            ),
        )
    };
    PassiveHit::new(title, severity, 0.9)
        .detail(detail)
        .item(label.to_owned())
}
