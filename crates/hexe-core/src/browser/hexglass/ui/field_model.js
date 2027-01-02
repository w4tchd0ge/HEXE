// The menu's one-line field (BX9, docs/ux/hexglass.md §11): the name for Save login
// as… and the tag for Tag…. No DOM and no extension API here; menu.js draws it.
// The suggestions and the completion are HEXE's own tag field's
// (crates/hexe-core/src/tag.rs `suggest`, crates/hexe-tui/src/tags.rs `Suggest`).

import { middleCut } from "./menu_model.js";

/** Suggestions shown at most. */
export const MAX_SUGGESTIONS = 5;

/** What each field says: its title (the host follows), its hint, its footer, and the
 * most characters it takes. */
export const FIELDS = Object.freeze({
  login: Object.freeze({ title: "Save login as", hint: "A name for who you are logged in as", keys: "Enter saves · Esc back", max: 32 }),
  tag: Object.freeze({ title: "Tag", hint: "free text · a comma between two", keys: "Enter tags · Esc back", max: 512 }),
});

/** Under Save login as… when the document stands in another site's page. */
export const CROSS_SITE_NOTE = "In another site's page · may save a cookie not sent here";

/** The note under the field for `at` (`{ cross }`), or "". */
export function fieldNote(kind, at) {
  return kind === "login" && at && at.cross === true ? CROSS_SITE_NOTE : "";
}

/** The field's title: `Save login as · shop.example`. */
export function fieldTitle(kind, host) {
  const t = FIELDS[kind] ? FIELDS[kind].title : "";
  return host ? `${t} · ${middleCut(host)}` : t;
}

/** The tag being typed: what stands after the last comma. */
export function lastPart(text) {
  return text.slice(text.lastIndexOf(",") + 1);
}

/** The tag names `tag.known` gave: strings only, at most 256. */
export function knownTags(body) {
  const tags = body && Array.isArray(body.tags) ? body.tags : [];
  return tags.filter((t) => typeof t === "string" && t !== "").slice(0, 256);
}

/** The names to offer for what is typed, best first: those that start with it, those
 * with a word that does, those that hold it; the most recently used first in each. A
 * name already in the text is not offered again. */
export function suggest(names, text) {
  const fold = (s) => s.trim().replace(/^#+/, "").toLowerCase().split(/\s+/).filter(Boolean).join(" ");
  const parts = text.split(",").map(fold);
  const want = parts.pop();
  const rank = (n) => {
    if (n.startsWith(want)) return 0;
    if (n.split(/[ \-_.:/]/).some((w) => w.startsWith(want))) return 1;
    return n.includes(want) ? 2 : -1;
  };
  return names
    .filter((n) => n !== want && !parts.includes(n))
    .map((n) => ({ n, r: rank(n) }))
    .filter((x) => x.r >= 0)
    .sort((a, b) => a.r - b.r)
    .slice(0, MAX_SUGGESTIONS)
    .map((x) => x.n);
}

/** The text with `name` in place of the tag being typed. */
export function complete(text, name) {
  const at = text.lastIndexOf(",");
  return at < 0 ? name : `${text.slice(0, at + 1)} ${name}`;
}

/** The pick after ArrowDown / ArrowUp over `n` suggestions; -1 is the text itself. */
export function movePick(pick, key, n) {
  if (key === "ArrowDown") return Math.min(n - 1, pick + 1);
  if (key === "ArrowUp") return Math.max(-1, pick - 1);
  return pick;
}

/** Why the text is nothing to send yet, or null. HEXE decides on the rest. */
export function fieldReason(kind, text) {
  if (kind === "login") return text.trim() ? null : "Type a name first";
  return text.split(",").some((p) => p.trim() !== "") ? null : "Type a tag first";
}
