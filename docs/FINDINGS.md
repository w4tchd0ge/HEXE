# Findings export and import

Findings (the Findings tab, `docs/ux/findings.md`) can be exported as
**Markdown** (one file, or a folder with one file per finding) or as a
**JSON** document in the `hexe.findings/v1` schema, and a JSON export can
be imported into another project. Design: `docs/design/findings.md` §4.

## Copy as Markdown

The button on a finding's page copies that one finding: title, facts,
description, your note, and each place with its request and response. The
rules below for hostile content and masked credentials apply. Very long
messages are cut in the copy; the toast says so.

## Exporting

**Export findings…** (palette, the Findings list's right-click menu, the
Detail menu) opens a dialog:

| Row | Choices | Default |
|---|---|---|
| Format | `Markdown` (one file), `Markdown folder` (`index.md` + one file per finding), `JSON` | Markdown |
| Findings | `All n`, `Filtered n` (what the list's filters show now), `Selected F-n` (the open finding) | Filtered while a filter is set, else All |
| Status | one chip per status; only findings with a chosen status are exported | every status but **Not real** (false positive) |
| Evidence | include the evidence bytes (requests, responses, attachments) | on |
| Redact | mask credential header values in the evidence (below) | **on** for Markdown and Markdown folder, **off** for JSON (follows the format until you toggle it) |
| Path | a file (a folder for Markdown folder); `~` is your home, a relative path starts in the directory hexe was launched from (the help names it), `~name/` is refused | `~/hexe-findings.md` (`.json`, or no extension for a folder, follows the format until you type a path) |

Keyboard: `↑`/`↓` or `Tab` move between rows, `←`/`→` change a choice
(on Status they move between chips), `Space` toggles, `Enter` exports,
`Esc` cancels. Mouse: every chip, box and field is clickable, as are
`[ Export ]` and `[ Cancel ]`. The work runs in the engine, off the UI
thread; the dialog says `Exporting…` and a toast reports the count and the
resolved path (`Exported 3 findings · ~/hexe-findings.md`: the typed path
is made absolute before it is sent, and shown with `~` under your home,
in the toast, the errors and the Replace confirm; `Exported 3 of 5
findings` when the Findings or Status choice left some out, and
` · redacted` when values were masked). Errors (a symbolic link,
permission denied) are shown in the dialog, which stays open; they wrap
over the help and key lines, with a long path cut from the left so the
reason stays. An existing file asks `Replace hexe-findings.md?` (its path
cut from the left, so the file name stays); for a
folder export `Replace files in hexe-findings/?` (other files already in
the folder, such as `F-n-*.md` from earlier exports, stay).

### Files

- Every file is written to a fresh temporary file in the same folder
  (mode **0600**, random name, exclusive create), synced, then renamed
  into place: a crash leaves the old file or the new one, never half.
- An **existing file is never replaced without asking**: the dialog
  `Replace <name>?` (Cancel is the default; `Y` replaces). Without that
  confirm the file is linked into place only if the name is still free,
  so a file that appears meanwhile is not clobbered either.
- A **symbolic link** at the path (or at a file name inside the export
  folder, or as the export folder itself) is refused, whether or not it
  dangles: hexe never writes through a link and never replaces one.
- Folders created on the way are **0700**. A folder export checks every
  file name first and writes nothing if one is taken (unless confirmed).
- On Linux and other unix systems the folder is opened once (an export
  folder without following a link) and the temporary file, the last
  checks and the rename all go through that open folder (`openat`,
  `renameat`): a path component swapped for a link after the checks
  cannot redirect the write. A file's own parent folder may be a link
  (your `~/reports` pointing elsewhere is followed).

### Redaction

With **Redact** on, the values of these headers are replaced by
`«redacted»` in a copy of each request and response head:
`Authorization`, `Proxy-Authorization`, `Cookie`, `Set-Cookie`,
`X-Api-Key`, `Api-Key`, `X-Auth-Token` (case-insensitive; folded
continuation lines included). Header names, other headers and bodies are
kept byte for byte, so `Content-Length` stays right. The pinned evidence
in the project is never changed. Highlights move with the bytes; a
highlight that touches a redacted value is left out of the export. In
JSON the redacted bytes get their own SHA-256 references, so nothing in
the file names the unredacted message. (The shared engine is
`hexe_core::redact`; Coven sends will add per-project rules.)

Redact is on by default for both Markdown formats, which are the reports
that leave the machine, and off for JSON, the backup and hand-over format
that Import reads back (masked values stay masked in the receiving
project). It follows the format until you toggle it.

## Markdown layout

One file (`Markdown`):

````text
# Findings

Exported by hexe on 2026-11-04T10:00:00Z · 2 findings · not redacted

## Contents

- F-1 · High · Stored XSS in /profile bio
- F-3 · Info · Second

---

## F-1 · Stored XSS in /profile bio

- **Severity:** High
- **CVSS 4.0:** 5.1 (`CVSS:4.0/AV:N/…`)
- **Status:** Confirmed
- **Tags:** stored, xss
- **Author:** tester
- **Created:** … · **Updated:** … · version 3
- **Origin:** Proxy history #12

### Assets
### Description
### Risk
### Remediation
### References
### Evidence

#### Evidence 1 · Exchange · <caption>

Target: https://app.example:443

Request · 52 bytes:

```http
POST /profile HTTP/1.1
…⟦<script>⟧
```

Response · 30 bytes · recorded cut short (a prefix of the message):
…

Highlights (marked ⟦…⟧ above):

1. request, bytes 44–52 · reflected

#### Evidence 2 · Note
#### Evidence 3 · Attachment
````

`Markdown folder` writes the same per finding into `F-<n>-<slug>.md`
(heading level one; the slug is up to 48 ASCII letters and digits of the
title) and an `index.md` with the preamble and a link to each file.

- Empty text sections read `_Not written._`, empty lists `_None._`.
- Each request and response shows its first **64 KiB**; the rest is noted
  (`_5000 more bytes not shown …_`). The JSON export has every byte.
- Without evidence bytes an exchange shows its size and SHA-256 only.
- Attachments are listed (name, sniffed media type, size, SHA-256); their
  bytes are only in the JSON export.

### Escaping (findings are hostile text)

A finding's text is attacker-influenced: a title prefilled from a request
path, a pasted payload in a description. The Markdown must stay inert in
any renderer (GitHub, GitLab, IDE previews, pandoc), so hexe does not rely
on any one parser's reading of it:

- **One-line fields** (title, assets, tags, references, captions,
  highlight notes, author, origin): `&` `<` `>` become `&amp;` `&lt;`
  `&gt;`; `` \ ` * _ [ ] | ~ # $ ^ `` are backslash-escaped; line breaks
  become spaces, a leading blank `&#32;`. They never form markup (no
  table, emphasis, code, list or heading).
- **Stored Markdown** (description, risk, remediation, notes) keeps its
  headings, lists, emphasis and tables, but `&` `<` `>` become entities
  (no raw HTML, no `<javascript:…>` autolinks, no entity smuggling) and
  `\` `[` `]` are backslash-escaped, so **no link, image or reference
  definition can form**: `[x](javascript:…)` is shown as text and
  `![](https://tracker/…)` loads nothing. Bare `http(s)` URLs may still be
  linked by GitHub-style renderers.
- **Stored headings are demoted** below the export's own, down to the
  evidence headings (`# Steps` in a description becomes `#####` in the
  single file, `####` in a per-finding file; six is the floor), and a
  setext underline (`===` or `---` under a line of text) is escaped, so a
  description can never pose as a finding, a section or an evidence item.
- **Fenced code blocks** in stored Markdown are kept verbatim inside, but
  re-emitted with hexe's own fence at column 0, longer than any backtick
  run inside, and always closed: a stored fence can neither swallow the
  rest of the file nor be closed early. A fence whose language viewers
  render as something richer than code (`math`, `mermaid`, `geojson`,
  `plantuml`, `dot`, `vega`, `kroki…`, …) loses the language and shows
  as plain code: diagrams can link, load or script.
- **Evidence** is shown in such fences, as the editor shows bytes:
  invalid UTF-8 and control bytes as `\xNN`, invisible or bidi characters
  as `\u{…}`, CRLF as a line break. A literal `⟦` or `⟧` in the bytes is
  escaped, so every highlight marker is hexe's; a highlight running past
  the 64 KiB cut is closed at the cut.
- Invisible and bidi formatting characters (`U+202E`, `U+200B`, …) are
  written as `\u{…}` everywhere.
- Reference URLs become autolinks only when they are plain `http(s)` URLs
  without `<`, `>`, quotes, backslashes or backticks.

The tests render every export of hostile findings with a CommonMark +
GFM parser (pulldown-cmark, every extension on) and check the result: no
raw HTML, image, footnote or link other than hexe's own, and every
heading down to the evidence level is hexe's, in order.

The price: inside inline code spans the escapes show literally (a stored
`` `<script>` `` renders as `` `&lt;script&gt;` ``). Put payloads in fenced
blocks to keep them readable.

## JSON: `hexe.findings/v1`

One UTF-8 JSON object (pretty-printed; unknown fields are ignored when
read, so later minor versions stay readable):

```json
{
  "schema": "hexe.findings/v1",
  "exported_at": "2026-11-04T10:00:00Z",
  "findings": [
    {
      "finding": {
        "id": "0192f3c4-…",
        "seq": 1,
        "title": "Stored XSS in /profile bio",
        "status": "confirmed",
        "severity": "high",
        "cvss": { "vector": "CVSS:4.0/AV:N/…", "score": 5.1, "nomenclature": "CVSS-B" },
        "assets": [ { "host": "app.example", "port": 443, "scheme": "https",
                      "url": "https://app.example/profile", "parameter": "bio" } ],
        "description": "# Summary …",
        "note": "",
        "risk": "",
        "remediation": "",
        "references": [ { "kind": "cwe", "id": 79 }, { "kind": "owasp", "id": "A03:2021" },
                        { "kind": "cve", "id": "CVE-2024-12345" }, { "kind": "url", "id": "https://…" } ],
        "tags": [ "stored", "xss" ],
        "author": "tester",
        "origin": { "kind": "history", "ref": "#12" },
        "evidence": [ "0192f3c4-…" ],
        "created_at": "2026-11-01T12:00:00.123456Z",
        "updated_at": "2026-11-02T08:30:00Z",
        "version": 3
      },
      "evidence": [
        { "id": "0192f3c4-…", "finding": "0192f3c4-…", "type": "exchange",
          "request":  { "sha256": "<64 hex>", "len": 52 },
          "response": { "sha256": "<64 hex>", "len": 30 },
          "target": { "scheme": "https", "host": "app.example", "port": 443 },
          "source_history": 12,
          "response_truncated": true,
          "highlights": [ { "side": "response", "range": { "start": 19, "end": 27 }, "note": "reflected" } ],
          "caption": "the request",
          "created_at": "…" },
        { "id": "…", "finding": "…", "type": "note", "text": "Markdown", "created_at": "…" },
        { "id": "…", "finding": "…", "type": "attachment", "name": "shot.png",
          "media_type": "image/png", "blob": { "sha256": "…", "len": 12 }, "created_at": "…" },
        { "id": "…", "finding": "…", "type": "job_run", "job_id": "…", "created_at": "…" }
      ]
    }
  ],
  "blobs": { "<sha256 hex>": "<standard base64 of the bytes>" }
}
```

| Field | Meaning |
|---|---|
| `schema` | `hexe.findings/v1`. Any other value is refused. |
| `finding.id`, evidence `id` | UUIDv7, stable across projects (Coven relies on them). |
| `seq` | The per-project number (`F-1`). |
| `status` | `draft`, `confirmed`, `false_positive`, `fixed`, `retest`. |
| `severity` | `none`, `info`, `low`, `medium`, `high`, `critical`; with a CVSS vector it must be the vector's severity. |
| `cvss` | Only `vector` is read; `score` and `nomenclature` are written for readers and always recomputed. |
| `references[].kind` | `cwe` (number), `cve`, `owasp`, `url` (http(s) only). |
| `evidence` (in `finding`) | The evidence ids in display order; must match the `evidence` array. |
| `type` | `exchange`, `note`, `attachment`, `job_run`. |
| `request` / `response` / `blob` | Content references: SHA-256 (hex) and length of the bytes. |
| `*_truncated` | The pinned bytes are a prefix (recorded cut short). |
| `highlights[].range` | Byte range into the raw message, non-empty, in bounds, non-overlapping per side. |
| `blobs` | The bytes by SHA-256, base64. Absent in an export without evidence bytes. Every blob must be referenced and match its hash and length. |
| times | RFC 3339, UTC, microseconds. |

Reading treats the document as hostile: at most **256 MiB**, streamed
from the open file (never held whole in memory: the peak is about the
file's size plus one blob), at most 100 000 findings, every
field validated as a store write would be (caps, CVSS re-parsed,
highlights in bounds), ids unique, each blob at most **32 MiB** (its
base64 refused from its length, before decoding) and checked against its
hash; nothing is written unless the whole document is valid. A bad blob
is named by its first 12 hex digits, then the reason:
`Not imported · blob 937395ef0c1a… does not match its hash`
(`… is not used by any evidence`, `… is over 32 MiB`).

## Importing

**Import findings…** (palette, the list menu) asks for the path of a JSON
export and adds its findings to the open project, in one transaction:

- Ids, timestamps, versions and evidence are kept as in the file, so an
  export imported into an empty project reads back **equal**.
- **An id this project already has refuses the whole import**
  (`Not imported · F-1 is already in this project · nothing changed`;
  `(same evidence id)` is added when it is an evidence id). Importing the same file twice therefore never makes
  copies, and an id keeps naming one finding everywhere. New ids per
  finding were rejected: a re-import would silently double every finding,
  and Coven sync matches findings by id.
- An `F-n` number already taken here, or above 1 000 000 000 (which
  would leave the counter no room for new findings), gives the imported
  finding the next free number (`Imported 3 findings · 1 renumbered`); later new findings
  continue after the highest number.
- An export **without evidence bytes** reads, but cannot be imported
  (`Not imported · F-1 has no evidence bytes · re-export with Evidence
  on`). The export dialog warns before you write such a file: with JSON
  chosen and Evidence off it reads `Without bytes this JSON cannot be
  imported back`.
