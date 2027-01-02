//! Export / import tests: Markdown escaping against hostile findings,
//! redaction, the JSON round trip through the store, file safety.

use std::collections::BTreeSet;

use super::*;
use crate::findings::{
    Asset, Cvss4, FindingDraft, FindingsStore, NewEvidence, NewEvidenceKind, Selection,
    StoreOptions,
};
use crate::history::HistoryId;
use crate::net::{Scheme, Target};

async fn mem() -> FindingsStore {
    FindingsStore::open_in_memory(StoreOptions::default())
        .await
        .unwrap()
}

fn exchange(req: &[u8], resp: Option<&[u8]>, highlights: Vec<Highlight>) -> NewEvidence {
    NewEvidence {
        kind: NewEvidenceKind::Exchange {
            request: Bytes::copy_from_slice(req),
            response: resp.map(Bytes::copy_from_slice),
            target: Target::new(Scheme::Https, "app.example", 443),
            source_history: Some(HistoryId(7)),
            request_truncated: false,
            response_truncated: false,
            highlights,
        },
        caption: None,
    }
}

const HOSTILE: &[&str] = &[
    "<script>alert(1)</script>",
    "<img src=x onerror=alert(1)>",
    "[click](javascript:alert(1))",
    "\\[x\\](javascript:alert(1))",
    "![beacon](https://tracker.example/p.gif)",
    "<javascript:alert(1)>",
    "&#x3c;script&#x3e;alert(1)&#x3c;/script&#x3e;",
    "[ref]: javascript:alert(1)",
    "`<img src=x onerror=alert(1)>`",
    "`a\nb` <img src=x onerror=alert(2)> `c`",
    "# a`\nx <img src=x onerror=alert(3)> `y`",
    "```\nunclosed fence <b>still code</b>",
    "~~~~\n```\n<i>\n~~~~\n<u>after</u>",
    "    ```\n<s>indented</s>",
    "text ```` inline ```` and ``` <b>",
    "\u{202e}gnp.exe\u{200b} and \u{0}\u{1b}[31m",
    "| a | b |\n|---|---|\n| <x> | [y](z) |",
    "<details open><summary>x</summary>",
    "line\r\n<br>\r\n",
    // QA V5: structure, entities, lookalikes, extensions.
    "Fake finding\n===\n\nFake section\n---\n",
    "# F-99 · Critical · fake\n## Description\n### Evidence\n#### Evidence 9 · Exchange\n###### deep",
    "   ## indented heading\n#hashtag\n#\n",
    "&#60;script&#62;alert(1)&#60;/script&#62; &lt;img src=x&gt; &#x6a;avascript:",
    "\u{ff1c}script\u{ff1e} \u{2039}img\u{203a} \u{fe64}b\u{fe65} \u{2028}x\u{2029}y\u{85}z",
    "a | b\n--- | ---\n<x> | ![i](https://t.example/p.gif)",
    "x[^1]\n\n[^1]: <img src=x> [l](https://t.example/)",
    "```math\n\\href{javascript:alert(1)}{x}\n```",
    "```mermaid\nclick A href \"javascript:alert(1)\"\n```",
    "```{=html}\n<script>alert(1)</script>\n```",
    "- ```\n<b>in a list fence</b>\n```\n<i>after</i>",
    "<!-- c --> <?php x ?> <![CDATA[y]]> <!DOCTYPE html>",
    "[x]: https://t.example/p.gif\n\n![x] ![x][x] ![y][]\n\n[y]: https://t.example/q.gif",
    "\\![a](https://t.example/p.gif) *[b](javascript:1)* [[wiki]] <https://t.example/>",
    "$$\n\\href{https://t.example/}{x}\n$$ and $\\unicode{x}$",
    "www.t.example/p.gif javascript:alert(1) data:text/html,<b>",
    " ~~~\n```\n~~~\n~~~\n<u>x</u>",
    "````\n```\n````\n<b>after</b>\n```",
];

/// A description line far longer than any viewer expects.
fn long_line() -> String {
    format!("{}<img src=x>{}", "A".repeat(200_000), "`".repeat(5_000))
}

/// A finding whose every text field is `hostile`, with hostile evidence.
fn hostile_draft(hostile: &str) -> FindingDraft {
    let line: String = hostile
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let mut d = FindingDraft::titled(line.chars().take(200).collect::<String>());
    d.assets.push(Asset {
        host: "app.example".into(),
        port: Some(443),
        scheme: Some("https".into()),
        url: Some(format!("https://app.example/{}", line.replace(' ', ""))),
        parameter: Some(line.clone()),
        service_ref: None,
    });
    d.description = hostile.to_owned();
    d.risk = hostile.to_owned();
    d.remediation = format!("{hostile}\n\nSee [the docs](https://owasp.org/x).");
    d.note = format!("My note: {hostile}");
    d.references
        .push(Reference::Url("https://owasp.org/<x>".into()));
    d.references
        .push(Reference::Url("https://owasp.org/Top10/".into()));
    let mut tag = String::new();
    for c in line
        .chars()
        .filter(|c| !c.is_whitespace() && !crate::http::display::is_hidden_char(*c))
    {
        if tag.len() + c.len_utf8() > 60 {
            break;
        }
        tag.push(c);
    }
    d.tags.insert(tag);
    d.author = line.chars().take(100).collect();
    d
}

/// Every Markdown file the export writes for `bundle` checked against
/// [`assert_safe`].
fn assert_all_safe(bundle: &Bundle) {
    let one = markdown(bundle, None);
    assert_safe(&one, false);
    for (name, text) in markdown_files(bundle, Some(&default_redact_headers())) {
        assert!(
            name.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.')),
            "{name}"
        );
        assert_safe(&text, name == "index.md");
    }
}

/// The rendered Markdown can neither carry HTML nor links nor broken
/// fences: outside fenced code (fences we write: column 0), no raw `<`, no
/// unescaped `[` (except our own index links), every fence is closed, and
/// no line inside a fence could close it early.
fn assert_safe(md: &str, index: bool) {
    let mut fence: Option<usize> = None;
    for (n, line) in md.lines().enumerate() {
        let run = line.chars().take_while(|c| *c == '`').count();
        match fence {
            Some(len) => {
                if run >= len && line[run..].trim().is_empty() {
                    fence = None;
                } else {
                    assert!(run < len, "line {n} closes a fence early: {line:?}");
                }
            }
            None if run >= 3 => fence = Some(run),
            None => {
                // Our own autolinks (references): `- <https://…>`.
                let autolink = line.starts_with("- <http")
                    && line.ends_with('>')
                    && line.matches('<').count() == 1;
                assert!(
                    autolink || !line.contains('<'),
                    "raw `<` at line {n}: {line:?}\n{md}"
                );
                assert!(!line.contains('\u{202e}'), "bidi at line {n}");
                assert!(!line.chars().any(|c| c.is_control() && c != '\t'));
                let bytes = line.as_bytes();
                for (i, b) in bytes.iter().enumerate() {
                    if *b != b'[' {
                        continue;
                    }
                    // Escaped: an odd number of backslashes before it.
                    let slashes = bytes[..i].iter().rev().take_while(|c| **c == b'\\').count();
                    let ours = index && line.starts_with("- [F-") && i == 2;
                    assert!(
                        slashes % 2 == 1 || ours,
                        "unescaped `[` at line {n}: {line:?}"
                    );
                }
            }
        }
    }
    assert_eq!(fence, None, "a fence is left open\n{md}");
    // Nothing swallowed the structure: every finding keeps its sections,
    // checked on what a real parser makes of the file (a line-based count
    // is fooled by fenced evidence quoting `## F-…`).
    assert_renders_inert(md, index);
}

/// `md` rendered by a CommonMark + GFM parser (pulldown-cmark, every
/// extension on) and checked on the events and the HTML: no raw HTML, no
/// image, no link but our own (`<https://…>` references, index entries),
/// no footnote, and every heading down to the evidence level is ours, in
/// our order (a hijacked fence or a stored heading would break that).
fn assert_renders_inert(md: &str, index: bool) {
    use pulldown_cmark::{Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd};
    let parser = Parser::new_ext(md, Options::all());
    let events: Vec<Event<'_>> = parser.collect();
    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, events.iter().cloned());
    // Text (code included) comes out escaped (`&lt;img src=x&gt;`), so a
    // tag here is one the parser let through.
    for bad in [
        "<script", "<img", "<iframe", "<svg", "<b>", "<u>", "<details", "<!--", "<?",
    ] {
        assert!(!html.contains(bad), "{bad} in the HTML\n{html}");
    }
    for href in html.split("href=\"").skip(1) {
        let href = href.split('"').next().unwrap_or("");
        assert!(
            href.starts_with("https://owasp.org/") || (index && href.starts_with("F-")),
            "link to {href:?}"
        );
    }
    // The shallowest heading level stored text could reach.
    let ours_down_to = if md.starts_with("# Findings") && !index && md.contains("\n## F-") {
        4
    } else {
        3
    };
    let mut headings: Vec<(usize, String)> = Vec::new();
    let mut in_heading: Option<usize> = None;
    for e in &events {
        match e {
            Event::Html(h) | Event::InlineHtml(h) => panic!("raw HTML {h:?}"),
            Event::FootnoteReference(f) => panic!("footnote {f:?}"),
            Event::Start(Tag::Image { dest_url, .. }) => panic!("image {dest_url:?}"),
            Event::Start(Tag::FootnoteDefinition(f)) => panic!("footnote {f:?}"),
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                ..
            }) => {
                let ours = (*link_type == LinkType::Autolink
                    && dest_url.starts_with("https://owasp.org/"))
                    || (index && *link_type == LinkType::Inline && dest_url.starts_with("F-"));
                assert!(ours, "link {link_type:?} {dest_url:?}");
            }
            Event::Start(Tag::Heading { level, .. }) => {
                let n = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 => 4,
                    HeadingLevel::H5 => 5,
                    HeadingLevel::H6 => 6,
                };
                in_heading = Some(n);
                headings.push((n, String::new()));
            }
            Event::End(TagEnd::Heading(_)) => in_heading = None,
            Event::Text(t) | Event::Code(t) if in_heading.is_some() => {
                if let Some((_, text)) = headings.last_mut() {
                    text.push_str(t);
                }
            }
            _ => {}
        }
    }
    // Our skeleton: Findings / Contents, then per finding its heading, the
    // six sections in order (with an optional "Note" after Remediation) and
    // `Evidence n` headings under the last one.
    let sections = [
        "Assets",
        "Description",
        "Risk",
        "Remediation",
        "References",
        "Evidence",
    ];
    let top = ours_down_to - 2; // the finding heading's level
    let mut next_section = sections.len();
    let mut evidence_n = 0;
    for (level, text) in headings.iter().filter(|(l, _)| *l <= ours_down_to) {
        let (level, text) = (*level, text.as_str());
        if level == top && text.starts_with("F-") {
            assert_eq!(
                next_section,
                sections.len(),
                "sections missing before {text:?}"
            );
            next_section = 0;
            evidence_n = 0;
        } else if level == top + 1 && next_section < sections.len() {
            // "Note" is an optional section, emitted after Remediation only
            // when the finding has a note; it does not consume one of the
            // six required sections.
            if text == "Note" && next_section == 4 {
                // optional, skip without advancing
            } else {
                assert_eq!(text, sections[next_section], "section order\n{md}");
                next_section += 1;
            }
        } else if level == top + 2 && next_section == sections.len() {
            evidence_n += 1;
            assert!(
                text.starts_with(&format!("Evidence {evidence_n} · ")),
                "evidence heading {text:?}"
            );
        } else {
            let preamble = (level == 1 && text == "Findings") || (level == 2 && text == "Contents");
            assert!(preamble, "a heading not ours: H{level} {text:?}\n{md}");
        }
    }
    assert_eq!(
        next_section,
        sections.len(),
        "the last finding lost sections"
    );
}

#[tokio::test]
async fn hostile_findings_render_inert_markdown() {
    let store = mem().await;
    for h in HOSTILE {
        let req = format!(
            "POST /p?q={} HTTP/1.1\r\nHost: app.example\r\n\r\n{h}````\n```",
            h.replace(['\r', '\n'], "")
        );
        let mut resp =
            format!("HTTP/1.1 200 OK\r\n\r\n<html>{h}</html>⟦fake⟧\u{202e}").into_bytes();
        resp.extend_from_slice(b"\x00\xff");
        store
            .create(
                hostile_draft(h),
                vec![
                    exchange(
                        req.as_bytes(),
                        Some(&resp),
                        vec![Highlight {
                            side: Side::Response,
                            range: 19..25,
                            note: Some(h.replace(char::is_control, " ")),
                        }],
                    ),
                    NewEvidence::note(*h),
                    NewEvidence::attachment(
                        h.replace(char::is_control, " "),
                        &b"<svg onload=alert(1)>"[..],
                    ),
                ],
            )
            .await
            .unwrap();
    }
    let bundle = store
        .bundle(Selection::All, Vec::new(), true)
        .await
        .unwrap();
    assert_eq!(bundle.findings.len(), HOSTILE.len());
    assert_all_safe(&bundle);
    let md = markdown(&bundle, None);
    // Content survives, escaped: readable, never active.
    assert!(md.contains("&lt;script&gt;alert(1)&lt;/script&gt;"), "{md}");
    assert!(md.contains("\\[click\\](javascript:alert(1))"));
    assert!(md.contains("!\\[beacon\\]"), "no image");
    assert!(md.contains("&amp;#x3c;script"), "no entity smuggling");
    assert!(md.contains("\\u{202e}gnp.exe"), "bidi shown, not applied");
    assert!(
        md.contains("<https://owasp.org/Top10/>"),
        "a safe URL links"
    );
    assert!(!md.contains("<https://owasp.org/<x>>"));
    // Evidence: verbatim inside a fence, markers ours, bytes escaped.
    assert!(
        md.contains("⟦<html>⟧<script>alert(1)</script></html>"),
        "{md}"
    );
    assert!(
        md.contains("\\u{27e6}fake\\u{27e7}"),
        "a literal ⟦ is escaped"
    );
    assert!(md.contains("\\x00\\xff"));
    assert!(md.contains('⟦') && md.contains('⟧'));
    // Without evidence bytes, still inert and saying so.
    let (bare, _) = prepare(bundle, false, None);
    assert!(bare.blobs.is_empty());
    assert_all_safe(&bare);
    assert!(markdown(&bare, None).contains("bytes not included"));
}

#[test]
fn escaping_rules() {
    assert_eq!(
        escape_inline("a <b> & [c](d) `e` *f* _g_ #h |i| ~j~ $k$ \\l\nm"),
        "a &lt;b&gt; &amp; \\[c\\](d) \\`e\\` \\*f\\* \\_g\\_ \\#h \\|i\\| \\~j\\~ \\$k\\$ \\\\l m"
    );
    // Structure kept, HTML and links gone.
    let md = escape_markdown("# Summary\n\n- `<script>` runs\n- **bold** [x](y)\n");
    assert_eq!(
        md,
        "# Summary\n\n- `&lt;script&gt;` runs\n- **bold** \\[x\\](y)\n\n"
    );
    // An unclosed fence is closed; the info string is kept when plain.
    let md = escape_markdown("before\n```http\nGET / <x>\n");
    assert_eq!(md, "before\n\n```http\nGET / <x>\n```\n\n");
    // A fence that holds longer backtick runs gets a longer fence.
    let md = escape_markdown("~~~\n````\n~~~");
    assert_eq!(md, "`````\n````\n`````\n\n");
    // A hostile info string is dropped.
    let md = escape_markdown("```<script>\nx\n```");
    assert_eq!(md, "```\nx\n```\n\n");
}

#[test]
fn file_names_are_plain() {
    let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_790_000_000);
    let mut f = Finding {
        id: crate::findings::FindingId::generate_at(at).unwrap(),
        seq: 12,
        draft: FindingDraft::titled("../../etc/passwd <x> Stored XSS in /profile"),
        evidence: Vec::new(),
        created_at: at,
        updated_at: at,
        version: 1,
    };
    assert_eq!(file_name(&f), "F-12-etc-passwd-x-stored-xss-in-profile.md");
    f.draft.title = "../../..".into();
    assert_eq!(file_name(&f), "F-12.md");
    f.draft.title = "x".repeat(300);
    assert!(file_name(&f).len() <= "F-12-.md".len() + 48);
}

#[tokio::test]
async fn redaction_masks_credentials_and_moves_highlights() {
    let store = mem().await;
    let req = b"GET /a HTTP/1.1\r\nHost: app.example\r\nAuthorization: Bearer s3cr3t\r\n\
                Cookie: sid=topsecret\r\n\r\nq=needle";
    let resp = b"HTTP/1.1 200 OK\r\nSet-Cookie: sid=newsecret; HttpOnly\r\n\r\nneedle!";
    let at = |hay: &[u8], n: &[u8]| {
        u32::try_from(hay.windows(n.len()).position(|w| w == n).unwrap()).unwrap()
    };
    let q = at(req, b"needle");
    let s = at(resp, b"needle");
    let c = at(req, b"topsecret");
    let f = store
        .create(
            FindingDraft::titled("Session leak"),
            vec![exchange(
                req,
                Some(resp),
                vec![
                    Highlight::new(Side::Request, q..q + 6),
                    Highlight::new(Side::Request, c..c + 3),
                    Highlight::new(Side::Response, s..s + 6),
                ],
            )],
        )
        .await
        .unwrap();
    let bundle = store
        .bundle(Selection::Ids(vec![f.id]), Vec::new(), true)
        .await
        .unwrap();
    let headers = default_redact_headers();
    let (red, n) = prepare(bundle.clone(), true, Some(&headers));
    assert_eq!(n, 3);
    let EvidenceKind::Exchange(x) = &red.findings[0].evidence[0].kind else {
        panic!("exchange");
    };
    let rq = &red.blobs[&x.request.sha256];
    let rs = &red.blobs[&x.response.unwrap().sha256];
    for secret in ["s3cr3t", "topsecret", "newsecret"] {
        for b in [rq, rs] {
            assert!(!b.windows(secret.len()).any(|w| w == secret.as_bytes()));
        }
    }
    assert!(
        rq.starts_with(b"GET /a HTTP/1.1\r\nHost: app.example\r\nAuthorization: \xc2\xabredacted")
    );
    // The body highlights still cover `needle`; the one on the cookie is gone.
    assert_eq!(x.highlights.len(), 2);
    for h in &x.highlights {
        let b = if h.side == Side::Request { rq } else { rs };
        assert_eq!(&b[h.range.start as usize..h.range.end as usize], b"needle");
    }
    // The redacted bundle is a valid document, and nothing unredacted is
    // left in it (not even a blob only the original referenced).
    let json = json::to_json(&red).unwrap();
    assert!(!String::from_utf8_lossy(&json).contains("s3cr3t"));
    let back = json::from_json(&json).unwrap();
    assert_eq!(back.findings, red.findings);
    assert_eq!(back.blobs.len(), 2);
    // Markdown shows the masked values too.
    let md = markdown(&red, Some(&headers));
    assert!(md.contains("Authorization: «redacted»"));
    assert!(md.contains("credential headers redacted"));
    assert!(!md.contains("topsecret"));
    // Off by default: the bytes are untouched.
    let (plain, n) = prepare(bundle.clone(), true, None);
    assert_eq!((n, plain.blobs.clone()), (0, bundle.blobs.clone()));
}

/// Export → import into an empty project → equal (V5 acceptance).
#[tokio::test]
async fn json_round_trips_through_an_empty_project() {
    let dir = tempfile::tempdir().unwrap();
    let store = mem().await;
    let mut d = FindingDraft::titled("Stored XSS in /profile bio");
    d.cvss = Some(
        Cvss4::parse("CVSS:4.0/AV:N/AC:L/AT:N/PR:L/UI:P/VC:N/VI:N/VA:N/SC:L/SI:L/SA:N").unwrap(),
    );
    d.assets.push(Asset::host("app.example"));
    d.references.push(Reference::Cwe(79));
    d.tags.insert("xss".into());
    d.description = "# Summary\n\n`<script>` runs.".into();
    let req = b"POST /profile HTTP/1.1\r\nHost: app.example\r\n\r\nbio=<script>";
    let a = store
        .create(
            d,
            vec![
                exchange(
                    req,
                    Some(b"HTTP/1.1 200 OK\r\n\r\n<script>"),
                    vec![Highlight::new(Side::Request, 44..52)],
                ),
                NewEvidence::note("Also in /admin."),
                NewEvidence::attachment("shot.png", &b"\x89PNG\r\n\x1a\nxx"[..]),
            ],
        )
        .await
        .unwrap();
    let mut fp = FindingDraft::titled("Not a bug");
    fp.status = Status::FalsePositive;
    store.create(fp, vec![]).await.unwrap();
    let b = store
        .create(
            FindingDraft::titled("Second"),
            vec![exchange(req, None, vec![])],
        )
        .await
        .unwrap();
    // An edit bumps the version: kept as is.
    let b = store
        .update(b.id, b.version, b.draft.clone())
        .await
        .unwrap();

    let bundle = store
        .bundle(Selection::All, DEFAULT_STATUSES.to_vec(), true)
        .await
        .unwrap();
    let seqs: Vec<u32> = bundle.findings.iter().map(|b| b.finding.seq).collect();
    assert_eq!(seqs, vec![1, 3], "False positive left out by default");
    let path = dir.path().join("findings.json");
    let options = ExportOptions {
        format: ExportFormat::Json,
        ..ExportOptions::default()
    };
    let written = export(bundle.clone(), &options, &path).unwrap();
    assert_eq!((written.findings, written.files), (2, 1));

    let fresh = mem().await;
    let read = read_import(&path).unwrap();
    let out = fresh.import(read).await.unwrap();
    assert_eq!((out.imported, out.renumbered), (2, 0));
    let again = fresh
        .bundle(Selection::All, Vec::new(), true)
        .await
        .unwrap();
    assert_eq!(again.findings, bundle.findings, "equal model");
    assert_eq!(again.blobs, bundle.blobs, "equal bytes");
    assert_eq!(fresh.get(a.id).await.unwrap().unwrap().version, a.version);
    assert_eq!(fresh.get(b.id).await.unwrap().unwrap(), b);
    // The counter continues after the imported numbers.
    let next = fresh
        .create(FindingDraft::titled("New"), vec![])
        .await
        .unwrap();
    assert_eq!(next.seq, 4);

    // Importing the same file again: refused, nothing added.
    let before = fresh
        .count(crate::findings::FindingsQuery::default())
        .await
        .unwrap();
    let err = fresh.import(read_import(&path).unwrap()).await.unwrap_err();
    assert!(
        matches!(&err, FindingsError::ImportCollision { label, what: "finding id" } if label == "F-1"),
        "{err}"
    );
    assert_eq!(
        err.to_string(),
        "F-1 is already in this project · nothing changed"
    );
    assert_eq!(
        fresh
            .count(crate::findings::FindingsQuery::default())
            .await
            .unwrap(),
        before
    );

    // Into a project with its own F-1: renumbered, ids kept.
    let other = mem().await;
    other
        .create(FindingDraft::titled("Mine"), vec![])
        .await
        .unwrap();
    let out = other.import(read_import(&path).unwrap()).await.unwrap();
    assert_eq!((out.imported, out.renumbered), (2, 1));
    assert_eq!(other.get(a.id).await.unwrap().unwrap().seq, 2);
    assert_eq!(other.get(b.id).await.unwrap().unwrap().seq, 3);

    // Without evidence bytes the document reads but cannot be imported.
    let bare = ExportOptions {
        format: ExportFormat::Json,
        include_bytes: false,
        ..ExportOptions::default()
    };
    let bare_path = dir.path().join("bare.json");
    export(bundle, &bare, &bare_path).unwrap();
    let err = mem()
        .await
        .import(read_import(&bare_path).unwrap())
        .await
        .unwrap_err();
    assert!(
        matches!(err, FindingsError::ImportWithoutBytes { .. }),
        "{err}"
    );
    // UX §16 request 1: short enough for the dialog, says how to fix it.
    assert!(
        err.to_string()
            .ends_with("has no evidence bytes · re-export with Evidence on"),
        "{err}"
    );
}

/// UX §16 request 1: `(same evidence id)` only when it is evidence.
#[test]
fn import_collision_copy_names_evidence_only() {
    let finding = FindingsError::ImportCollision {
        label: "F-2".into(),
        what: "finding id",
    };
    assert_eq!(
        finding.to_string(),
        "F-2 is already in this project · nothing changed"
    );
    let evidence = FindingsError::ImportCollision {
        label: "F-2".into(),
        what: "evidence id",
    };
    assert_eq!(
        evidence.to_string(),
        "F-2 is already in this project (same evidence id) · nothing changed"
    );
}

#[test]
fn import_reads_regular_files_within_the_cap() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        read_import(&dir.path().join("missing.json")),
        Err(FindingsError::Io { .. })
    ));
    assert!(matches!(
        read_import(dir.path()),
        Err(FindingsError::Io { .. })
    ));
    let junk = dir.path().join("junk.json");
    std::fs::write(&junk, b"{\"schema\":\"other\"}").unwrap();
    assert!(matches!(
        read_import(&junk),
        Err(FindingsError::Json(JsonError::Schema))
    ));
    // The cap is far below the old 1 GiB.
    assert_eq!(MAX_DOCUMENT_BYTES, 256 << 20);
}

fn files(n: usize) -> Vec<ExportFile> {
    (0..n)
        .map(|i| ExportFile {
            name: Some(format!("F-{i}.md")),
            bytes: format!("file {i}").into_bytes(),
        })
        .collect()
}

#[cfg(unix)]
fn mode(p: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[cfg(unix)]
#[test]
fn files_are_private_atomic_and_never_clobbered() {
    let dir = tempfile::tempdir().unwrap();
    let one = vec![ExportFile {
        name: None,
        bytes: b"first".to_vec(),
    }];
    // New file, in a new folder: 0600 in 0700.
    let path = dir.path().join("out/report.md");
    write(&path, false, &one, false).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"first");
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(&dir.path().join("out")), 0o700);
    // Existing: refused without overwrite, untouched.
    let two = vec![ExportFile {
        name: None,
        bytes: b"second".to_vec(),
    }];
    assert!(matches!(
        write(&path, false, &two, false),
        Err(ExportError::Exists { .. })
    ));
    assert_eq!(std::fs::read(&path).unwrap(), b"first");
    // With overwrite: replaced, still 0600 even if it was looser.
    std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o644)).unwrap();
    write(&path, false, &two, true).unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), b"second");
    assert_eq!(mode(&path), 0o600);
    // No temp files left behind.
    let left: Vec<_> = std::fs::read_dir(dir.path().join("out"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left, vec![std::ffi::OsString::from("report.md")]);
    // A directory where the file goes.
    assert!(matches!(
        write(dir.path(), false, &one, true),
        Err(ExportError::WrongKind {
            want_dir: false,
            ..
        })
    ));
}

#[cfg(unix)]
#[test]
fn symlinks_are_never_written_through() {
    let dir = tempfile::tempdir().unwrap();
    let victim = dir.path().join("victim");
    std::fs::write(&victim, b"keep").unwrap();
    let link = dir.path().join("report.md");
    std::os::unix::fs::symlink(&victim, &link).unwrap();
    let one = vec![ExportFile {
        name: None,
        bytes: b"evil".to_vec(),
    }];
    for overwrite in [false, true] {
        assert!(matches!(
            write(&link, false, &one, overwrite),
            Err(ExportError::Symlink { .. })
        ));
    }
    assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
    assert!(std::fs::symlink_metadata(&link)
        .unwrap()
        .file_type()
        .is_symlink());
    // Dangling links too.
    let dangling = dir.path().join("dangling.md");
    std::os::unix::fs::symlink(dir.path().join("nowhere"), &dangling).unwrap();
    assert!(matches!(
        write(&dangling, false, &one, true),
        Err(ExportError::Symlink { .. })
    ));
    assert!(!dir.path().join("nowhere").exists());
    // A linked export folder, and a link inside a real one.
    let target = dir.path().join("elsewhere");
    std::fs::create_dir(&target).unwrap();
    let folder_link = dir.path().join("folder");
    std::os::unix::fs::symlink(&target, &folder_link).unwrap();
    assert!(matches!(
        write(&folder_link, true, &files(2), true),
        Err(ExportError::Symlink { .. })
    ));
    let real = dir.path().join("real");
    std::fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&victim, real.join("F-1.md")).unwrap();
    assert!(matches!(
        write(&real, true, &files(3), true),
        Err(ExportError::Symlink { .. })
    ));
    assert!(!real.join("F-0.md").exists(), "nothing written on refusal");
    assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
}

#[cfg(unix)]
#[test]
fn folders_check_every_file_first() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("report");
    write(&out, true, &files(3), false).unwrap();
    assert_eq!(mode(&out), 0o700);
    for i in 0..3 {
        assert_eq!(mode(&out.join(format!("F-{i}.md"))), 0o600);
    }
    // One more file than last time: refused as a whole (F-0..2 exist).
    std::fs::remove_file(out.join("F-0.md")).unwrap();
    assert!(matches!(
        write(&out, true, &files(4), false),
        Err(ExportError::Exists { path }) if path.ends_with("F-1.md")
    ));
    assert!(!out.join("F-0.md").exists() && !out.join("F-3.md").exists());
    write(&out, true, &files(4), true).unwrap();
    let names: BTreeSet<_> = std::fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(names.len(), 4);
    // A file where the folder goes.
    let file = dir.path().join("plain");
    std::fs::write(&file, b"x").unwrap();
    assert!(matches!(
        write(&file, true, &files(1), true),
        Err(ExportError::WrongKind { want_dir: true, .. })
    ));
}

#[tokio::test]
async fn markdown_layout_caps_big_messages() {
    let store = mem().await;
    let mut body = b"HTTP/1.1 200 OK\r\n\r\n".to_vec();
    body.resize(MARKDOWN_EVIDENCE_CAP + 5000, b'a');
    let mut d = FindingDraft::titled("Big response");
    d.references.push(Reference::Cwe(200));
    store
        .create(
            d,
            vec![exchange(b"GET / HTTP/1.1\r\n\r\n", Some(&body), vec![])],
        )
        .await
        .unwrap();
    store
        .create(FindingDraft::titled("Other"), vec![])
        .await
        .unwrap();
    let bundle = store
        .bundle(Selection::All, Vec::new(), true)
        .await
        .unwrap();
    let md = markdown(&bundle, None);
    assert!(md.starts_with("# Findings\n\nExported by hexe on "), "{md}");
    assert!(md.contains("## Contents\n\n- F-1 · Info · Big response\n- F-2 · Info · Other\n"));
    assert!(md.contains("## F-1 · Big response\n"));
    assert!(md.contains("### Evidence\n\n#### Evidence 1 · Exchange\n"));
    assert!(md.contains("- CWE-200\n"));
    assert!(
        md.contains("_5000 more bytes not shown"),
        "capped and noted"
    );
    assert!(md.len() < MARKDOWN_EVIDENCE_CAP + 4096);
    assert!(md.contains("### Description\n\n_Not written._"));
    let files = markdown_files(&bundle, None);
    assert_eq!(
        files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(),
        vec!["index.md", "F-1-big-response.md", "F-2-other.md"]
    );
    assert!(files[0]
        .1
        .contains("- [F-1 · Info · Big response](F-1-big-response.md)"));
    assert!(files[1].1.starts_with("# F-1 · Big response\n"));
    assert!(matches!(
        render(
            &Bundle {
                exported_at: bundle.exported_at,
                findings: Vec::new(),
                blobs: BTreeMap::new()
            },
            ExportFormat::Json,
            None
        ),
        Err(ExportError::Empty)
    ));
}

// ---- QA V5/V4 regressions ------------------------------------------------------

/// QA V5: stored headings (ATX and setext) are demoted below every
/// heading of ours, so a description cannot pose as a finding, a section
/// or an evidence item; rich fences (math, Mermaid, …) become plain code.
#[test]
fn stored_headings_are_demoted_and_rich_fences_plain() {
    let md = escape_markdown_under("# A\n## B\n   ### C\n####### seven\n#tag\n#\n", 5);
    assert_eq!(
        md,
        "##### A\n###### B\n###### C\n####### seven\n#tag\n#####\n\n"
    );
    // Setext underlines only escaped under a line of text.
    let md = escape_markdown_under("Title\n===\n\n---\ntext\n  ---  ", 4);
    assert_eq!(md, "Title\n\\===\n\n---\ntext\n\\---  \n");
    // After a fence or a heading, `---` is a rule and stays one.
    let md = escape_markdown_under("```\nx\n```\n---\n# h\n---", 4);
    assert_eq!(md, "```\nx\n```\n\n---\n#### h\n---\n");
    for info in [
        "math",
        "Mermaid",
        "geojson",
        "plantuml",
        "vega-lite",
        "kroki-dot",
    ] {
        let md = escape_markdown(&format!("```{info}\nx\n```"));
        assert_eq!(md, "```\nx\n```\n\n", "{info}");
    }
    assert_eq!(escape_markdown("```rust\nx\n```"), "```rust\nx\n```\n\n");
}

/// QA V5: an inline field (title, tags, assets, captions, notes…) cannot
/// make a table, emphasis, code, a list or a heading, whatever it holds.
#[test]
fn inline_fields_form_no_markup() {
    use pulldown_cmark::{Event, Options, Parser, Tag};
    for h in HOSTILE.iter().copied().chain([
        "| a | b |",
        "|---|---|",
        "a | b | c",
        "- [ ] task",
        "1. one",
        "> quote",
        "=== ---",
        "~~strike~~ ^sup^ ~sub~",
        "Term\n: definition",
        "{#id .class}",
    ]) {
        let line = escape_inline(h);
        // Every place the export puts a one-line field starts with
        // something of ours (never column 0, where `1.` or `-` would list).
        for prefix in ["- ", "## F-1 · ", "Target: ", "File: "] {
            let doc = format!("{prefix}{line}\n|---|---|\n");
            for e in Parser::new_ext(&doc, Options::all()) {
                let markup = matches!(
                    e,
                    Event::Html(_)
                        | Event::InlineHtml(_)
                        | Event::Code(_)
                        | Event::InlineMath(_)
                        | Event::DisplayMath(_)
                        | Event::FootnoteReference(_)
                        | Event::TaskListMarker(_)
                        | Event::Start(
                            Tag::Table(_)
                                | Tag::Emphasis
                                | Tag::Strong
                                | Tag::Strikethrough
                                | Tag::Superscript
                                | Tag::Subscript
                                | Tag::Link { .. }
                                | Tag::Image { .. }
                                | Tag::BlockQuote(_)
                                | Tag::CodeBlock(_)
                                | Tag::DefinitionList
                        )
                );
                assert!(!markup, "{h:?} with {prefix:?} → {e:?}");
            }
        }
    }
}

/// QA V5: a 200 000-character line with an HTML tag and a 5 000-backtick
/// run renders inert, inside text or a fence.
#[tokio::test]
async fn very_long_lines_render_inert() {
    let store = mem().await;
    let mut d = FindingDraft::titled("Long");
    d.description = long_line();
    d.risk = format!("```\n{}\n```", long_line());
    store
        .create(
            d,
            vec![exchange(
                format!("GET /{} HTTP/1.1\r\n\r\n", long_line()).as_bytes(),
                None,
                vec![],
            )],
        )
        .await
        .unwrap();
    let bundle = store
        .bundle(Selection::All, Vec::new(), true)
        .await
        .unwrap();
    assert_all_safe(&bundle);
}

/// QA V5: highlight markers come from a position map: a highlight running
/// past the 64 KiB cut is closed at the cut, and a thousand highlights on
/// a full-size message render quickly (a per-byte scan of every highlight
/// was 10^8 steps a side).
#[test]
fn highlight_markers_balance_and_scale() {
    let bytes = vec![b'a'; MARKDOWN_EVIDENCE_CAP + 100];
    let past = Highlight::new(Side::Response, 10..(MARKDOWN_EVIDENCE_CAP as u32 + 50));
    let beyond = Highlight::new(
        Side::Response,
        MARKDOWN_EVIDENCE_CAP as u32 + 1..MARKDOWN_EVIDENCE_CAP as u32 + 2,
    );
    let mut out = String::new();
    message_block(&mut out, &bytes, &[&past, &beyond]);
    assert_eq!(out.matches('⟦').count(), 1);
    assert_eq!(out.matches('⟧').count(), 1);
    let many: Vec<Highlight> = (0..crate::findings::MAX_HIGHLIGHTS as u32)
        .map(|i| Highlight::new(Side::Request, i * 60..i * 60 + 30))
        .collect();
    let refs: Vec<&Highlight> = many.iter().collect();
    let started = std::time::Instant::now();
    for _ in 0..20 {
        let mut out = String::new();
        message_block(&mut out, &bytes, &refs);
        assert_eq!(out.matches('⟦').count(), refs.len());
        assert_eq!(out.matches('⟧').count(), refs.len());
    }
    // Generous: about a millisecond each in a debug build.
    assert!(started.elapsed() < std::time::Duration::from_secs(20));
}

/// QA V5: an imported `F-4294967295` would leave the counter nothing for
/// the next finding; numbers above [`super::super::store::MAX_KEPT_SEQ`]
/// are renumbered.
#[tokio::test]
async fn import_renumbers_numbers_that_would_exhaust_the_counter() {
    let src = mem().await;
    src.create(FindingDraft::titled("Huge number"), vec![])
        .await
        .unwrap();
    let mut bundle = src.bundle(Selection::All, Vec::new(), true).await.unwrap();
    bundle.findings[0].finding.seq = u32::MAX;
    let bundle = json::from_json(&json::to_json(&bundle).unwrap()).unwrap();
    let dst = mem().await;
    let out = dst.import(bundle).await.unwrap();
    assert_eq!((out.imported, out.renumbered), (1, 1));
    let next = dst
        .create(FindingDraft::titled("Still creatable"), vec![])
        .await
        .unwrap();
    assert_eq!(next.seq, 2);
}

/// QA V5: a failed import leaves nothing behind: no finding, evidence,
/// blob, lookup row or counter bump (a collision on the last finding of
/// the file, after earlier ones were checked).
#[tokio::test]
async fn failed_import_leaves_nothing_behind() {
    let src = mem().await;
    for t in ["One", "Two"] {
        src.create(
            FindingDraft::titled(t),
            vec![exchange(
                b"GET / HTTP/1.1\r\n\r\n",
                Some(b"HTTP/1.1 200 OK\r\n\r\n"),
                vec![],
            )],
        )
        .await
        .unwrap();
    }
    let bundle = src.bundle(Selection::All, Vec::new(), true).await.unwrap();
    let dst = mem().await;
    // `dst` already holds the second finding's id (imported alone).
    let second = Bundle {
        findings: vec![bundle.findings[1].clone()],
        ..bundle.clone()
    };
    let second = Bundle {
        blobs: second
            .blobs
            .clone()
            .into_iter()
            .filter(|(h, _)| {
                second.findings[0]
                    .evidence
                    .iter()
                    .flat_map(|e| e.kind.blobs())
                    .any(|r| r.sha256 == *h)
            })
            .collect(),
        ..second
    };
    dst.import(second).await.unwrap();
    let before = table_counts(&dst).await;
    let err = dst.import(bundle).await.unwrap_err();
    assert!(
        matches!(err, FindingsError::ImportCollision { .. }),
        "{err}"
    );
    assert_eq!(table_counts(&dst).await, before);
}

/// Rows per table and the `F-n` counter.
async fn table_counts(s: &FindingsStore) -> ([i64; 7], i64) {
    s.with_conn(|c| {
        let rows = [
            "findings",
            "evidence",
            "findings_blobs",
            "evidence_blobs",
            "findings_fts",
            "counters",
            "duplicate_dismissals",
        ]
        .map(|t| {
            c.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap()
        });
        let counter = c
            .query_row("SELECT value FROM counters WHERE name = 'seq'", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap();
        (rows, counter)
    })
    .await
}

/// QA V5: the import reads the file streamed, under the cap, from the
/// descriptor it checked; a file over the cap is refused before parsing.
#[test]
fn streamed_import_matches_the_buffered_reader() {
    let bundle = {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        rt.block_on(async {
            let s = mem().await;
            s.create(
                FindingDraft::titled("Streamed"),
                vec![
                    exchange(b"GET / HTTP/1.1\r\n\r\n", None, vec![]),
                    NewEvidence::attachment("a.bin", &[0u8, 1, 2, 255][..]),
                ],
            )
            .await
            .unwrap();
            s.bundle(Selection::All, Vec::new(), true).await.unwrap()
        })
    };
    let bytes = json::to_json(&bundle).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f.json");
    std::fs::write(&path, &bytes).unwrap();
    let streamed = read_import(&path).unwrap();
    assert_eq!(streamed, json::from_json(&bytes).unwrap());
    // A reader yielding more than the limit: refused as too large.
    let limit = bytes.len() as u64 - 1;
    let err = json::from_reader(|| Ok(std::io::Cursor::new(bytes.clone())), limit).unwrap_err();
    assert!(matches!(err, JsonError::TooLarge(_)), "{err}");
    let ok = json::from_reader(
        || Ok(std::io::Cursor::new(bytes.clone())),
        bytes.len() as u64,
    );
    assert_eq!(ok.unwrap(), streamed);
    // Another schema is still told apart from a syntax error.
    let err =
        json::from_reader(|| Ok(&b"{\"schema\":\"x\",\"a\":[1,2]}"[..]), 1 << 20).unwrap_err();
    assert_eq!(err, JsonError::Schema);
    // Deeply nested input: an error, not a stack overflow.
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    assert!(json::from_reader(|| Ok(deep.as_bytes()), 1 << 20).is_err());
    assert!(json::from_json(deep.as_bytes()).is_err());
}

/// QA V5: an export folder is opened without following a link, and every
/// later step is relative to that descriptor; a linked parent of a single
/// file is the user's own path and is followed. Refusals leave no temp
/// files.
#[cfg(unix)]
#[test]
fn writes_go_through_one_directory_descriptor() {
    let dir = tempfile::tempdir().unwrap();
    let real = dir.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let linked = dir.path().join("linked");
    std::os::unix::fs::symlink(&real, &linked).unwrap();
    // The folder itself a link: refused by the descriptor open as well.
    assert!(matches!(
        at::open_dir(&linked, true),
        Err(ExportError::Symlink { .. })
    ));
    // A single file under a linked parent: written into the target.
    let one = vec![ExportFile {
        name: None,
        bytes: b"x".to_vec(),
    }];
    write(&linked.join("r.md"), false, &one, false).unwrap();
    assert_eq!(std::fs::read(real.join("r.md")).unwrap(), b"x");
    assert_eq!(mode(&real.join("r.md")), 0o600);
    // A link planted at the name after the pre-check: the descriptor
    // step refuses it, the victim is untouched, no temp file is left.
    let victim = dir.path().join("victim");
    std::fs::write(&victim, b"keep").unwrap();
    std::os::unix::fs::symlink(&victim, real.join("late.md")).unwrap();
    let fd = at::open_dir(&real, true).unwrap();
    for overwrite in [false, true] {
        assert!(matches!(
            at::write_one(&fd, &real.join("late.md"), b"evil", overwrite),
            Err(ExportError::Symlink { .. })
        ));
    }
    // An existing file without overwrite: refused at the descriptor too.
    assert!(matches!(
        at::write_one(&fd, &real.join("r.md"), b"y", false),
        Err(ExportError::Exists { .. })
    ));
    assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
    assert_eq!(std::fs::read(real.join("r.md")).unwrap(), b"x");
    let names: BTreeSet<String> = std::fs::read_dir(&real)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(
        names,
        ["late.md", "r.md"].map(str::to_owned).into(),
        "no temp files"
    );
}

/// The clipboard copy: the note is in it, credentials are not, and each
/// message is cut to the lines around its mark.
#[tokio::test]
async fn a_clipboard_copy_is_masked_and_cut_at_the_marks() {
    let mut body = String::from(
        "GET /p HTTP/1.1\r\nHost: app.example\r\nAuthorization: Bearer hunter2\r\n\r\n",
    );
    for i in 0..500 {
        body.push_str(&format!("line {i}\n"));
    }
    let at = u32::try_from(body.find("line 250").unwrap()).unwrap();
    let mut d = FindingDraft::titled("A | title `with` <b>marks</b>");
    d.note = "I saw ``` and | and <script>x</script> and \u{1b}[31m".into();
    let s = mem().await;
    let f = s
        .create(
            d,
            vec![exchange(
                body.as_bytes(),
                Some(b"HTTP/1.1 200 OK\r\n\r\n````\nend"),
                vec![Highlight::new(Side::Request, at..at + 8)],
            )],
        )
        .await
        .unwrap();
    let bundle = s
        .bundle(Selection::Ids(vec![f.id]), Vec::new(), true)
        .await
        .unwrap();
    let headers = default_redact_headers();
    let (bundle, redacted) = prepare(bundle, true, Some(&headers));
    assert_eq!(redacted, 1);
    let copy = clipboard_markdown(&bundle.findings[0], &bundle.blobs);
    let t = &copy.text;
    assert!(!t.contains("hunter2"), "{t}");
    assert!(t.contains("⟦line 250⟧"), "{t}");
    assert!(t.contains("line 247") && !t.contains("line 100"), "{t}");
    assert!(t.contains("GET /p HTTP/1.1"), "the start line stays: {t}");
    assert!(t.contains("## Note"), "{t}");
    assert!(!t.contains("<script>") && !t.contains('\u{1b}'), "{t}");
    // The response's own run of backticks cannot close its fence.
    assert!(t.contains("`````http"), "{t}");
    assert_eq!((copy.cut, copy.left_out), (1, 0));
}

/// Two hundred places do not fit a clipboard: what is left out is counted
/// and said, and the text stays under the budget.
#[tokio::test]
async fn a_long_clipboard_copy_says_what_it_left_out() {
    let s = mem().await;
    let body = format!("GET / HTTP/1.1\r\n\r\n{}", "A".repeat(3000));
    let f = s
        .create(
            FindingDraft::titled("Many"),
            (0..100)
                .map(|_| exchange(body.as_bytes(), None, vec![]))
                .collect(),
        )
        .await
        .unwrap();
    let bundle = s
        .bundle(Selection::Ids(vec![f.id]), Vec::new(), true)
        .await
        .unwrap();
    let copy = clipboard_markdown(&bundle.findings[0], &bundle.blobs);
    assert!(
        copy.text.len() < CLIPBOARD_BUDGET + 256,
        "{}",
        copy.text.len()
    );
    assert!(copy.left_out > 0 && copy.left_out < 100);
    assert!(copy
        .text
        .contains(&format!("{} more evidence items", copy.left_out)));
}

/// The note survives the JSON round trip, and a document without one (from
/// an earlier hexe) still reads.
#[tokio::test]
async fn the_note_travels_in_json_and_may_be_missing() {
    let s = mem().await;
    let mut d = FindingDraft::titled("Noted");
    d.note = "by hand".into();
    s.create(d, vec![]).await.unwrap();
    let bundle = s.bundle(Selection::All, Vec::new(), true).await.unwrap();
    let bytes = json::to_json(&bundle).unwrap();
    assert_eq!(json::from_json(&bytes).unwrap(), bundle);
    let text = String::from_utf8(bytes).unwrap();
    let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["findings"][0]["finding"]
        .as_object_mut()
        .unwrap()
        .remove("note")
        .unwrap();
    let old = json::from_json(v.to_string().as_bytes()).unwrap();
    assert_eq!(old.findings[0].finding.draft.note, "");
    let dst = mem().await;
    dst.import(bundle.clone()).await.unwrap();
    let hits = dst
        .count(crate::findings::FindingsQuery {
            text: Some("by hand".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(hits, 1, "an imported note is found");
}

/// BK 1.1: an export is made of the findings alone. The identities kept
/// beside them in the project are in none of its files.
#[tokio::test]
async fn no_export_holds_the_projects_identities() {
    const CANARY: &str = "canary-1d7e-session";
    let dir = tempfile::tempdir().unwrap();
    let project = crate::project::Project::open(
        &dir.path().join("acme"),
        crate::project::OpenMode::OpenOrCreate,
    )
    .unwrap();
    let file = project.dir().path().join("identities.toml");
    let text = format!(
        "[[identity]]\nname = \"admin\"\norigins = [\"https://app.example\"]\n[identity.cookies]\nsid = \"{CANARY}\"\n"
    );
    crate::replay::IdentityFile::from_toml(&text).unwrap();
    std::fs::write(&file, text).unwrap();
    let store = FindingsStore::open(project.dir().findings_db(), StoreOptions::default())
        .await
        .unwrap();
    let request = b"GET /admin HTTP/1.1\r\nHost: app.example\r\n\r\n";
    store
        .create(
            hostile_draft("x"),
            vec![exchange(request, None, Vec::new())],
        )
        .await
        .unwrap();
    let bundle = store
        .bundle(Selection::All, Vec::new(), true)
        .await
        .unwrap();
    for (format, name) in [
        (ExportFormat::Json, "out.json"),
        (ExportFormat::Markdown, "out.md"),
        (ExportFormat::MarkdownDir, "out"),
    ] {
        let path = dir.path().join(name);
        let options = ExportOptions {
            format,
            ..ExportOptions::default()
        };
        export(bundle.clone(), &options, &path).unwrap();
        let files = match std::fs::read_dir(&path) {
            Ok(list) => list.map(|f| f.unwrap().path()).collect(),
            Err(_) => vec![path],
        };
        assert!(!files.is_empty());
        for f in files {
            assert!(!f.ends_with("identities.toml"));
            let text = std::fs::read_to_string(&f).unwrap();
            assert!(!text.contains(CANARY), "{}", f.display());
        }
    }
}
