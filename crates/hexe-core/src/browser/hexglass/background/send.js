// Send to HEXE (BX5, docs/ux/hexglass.md §6): the page's own request, a link, or a
// form, to Traffic, Recast or Ritual. Pure parts only (no extension API), so
// `node --test` covers them; main.js and menu.js wire them.
//
// - `PageLog` remembers each tab's and frame's document request as webRequest saw it
//   (method, URL, start time), so HEXE can find that request's history row
//   (`history.find`): HEXE then opens the row's exact wire bytes.
// - `readForm` is injected by `chrome.scripting.executeScript` into one frame, only
//   after the user picked a context-menu item (R3-1: no content script, no page
//   listener; a page cannot start it). It reads the form of the focused field (or
//   the page's only form) as the browser would submit it; HEXE builds the request.
//   It must stay self-contained: executeScript serialises the function's source.

/** How far either side of the page request's start HEXE looks (ms, ≤ 10000). */
export const FIND_WINDOW_MS = 5_000;
/** Most page records kept (one per tab and frame). */
export const MAX_PAGES = 256;
/** Caps the form reader keeps under HEXE's (fields, characters). */
export const FORM_CAPS = Object.freeze({ fields: 256, name: 256, value: 16_384, url: 2_048 });

/** The key of a tab's frame (`frameId` 0 is the top document). */
function keyOf(tabId, frameId) {
  return `${tabId}:${frameId ?? 0}`;
}

/** Each tab's and frame's last document request (webRequest `main_frame` /
 * `sub_frame`): `{method, url, started_ms}`. Oldest dropped past MAX_PAGES. */
export class PageLog {
  constructor() {
    this.pages = new Map();
  }

  /** Notes one webRequest `onBeforeRequest` detail; ignores anything else. */
  note(d) {
    if (!d || (d.type !== "main_frame" && d.type !== "sub_frame")) return;
    if (!Number.isSafeInteger(d.tabId) || d.tabId < 0) return;
    if (typeof d.url !== "string" || typeof d.method !== "string") return;
    const started = Number(d.timeStamp);
    if (!Number.isFinite(started) || started <= 0) return;
    const key = keyOf(d.tabId, d.type === "main_frame" ? 0 : d.frameId);
    this.pages.delete(key);
    this.pages.set(key, { method: d.method.toUpperCase(), url: d.url, started_ms: Math.floor(started) });
    while (this.pages.size > MAX_PAGES) this.pages.delete(this.pages.keys().next().value);
  }

  /** The record of a tab's frame, or null. */
  get(tabId, frameId = 0) {
    return this.pages.get(keyOf(tabId, frameId)) ?? null;
  }

  /** Forgets a closed tab. */
  forget(tabId) {
    for (const k of [...this.pages.keys()]) if (k.startsWith(`${tabId}:`)) this.pages.delete(k);
  }

  /** Plain data for `storage.session` (the worker may be stopped and woken). */
  toJSON() {
    return [...this.pages.entries()];
  }

  /** Restores what `toJSON` gave (bad entries are skipped). */
  restore(entries) {
    if (!Array.isArray(entries)) return;
    for (const e of entries) {
      if (!Array.isArray(e) || typeof e[0] !== "string") continue;
      const r = e[1];
      if (!r || typeof r.url !== "string" || typeof r.method !== "string" || !Number.isSafeInteger(r.started_ms)) continue;
      if (!this.pages.has(e[0])) this.pages.set(e[0], { method: r.method, url: r.url, started_ms: r.started_ms });
    }
  }
}

/** The URL without its fragment (HEXE's history has none). */
function withoutFragment(url) {
  const at = url.indexOf("#");
  return at < 0 ? url : url.slice(0, at);
}

/** The log's record for a tab's frame when it is for `url`, the document the
 * frame shows now (fragments aside), else null: a back/forward-cache restore
 * or a `history.pushState` makes no request, so the record would be another
 * page's (QA-2990). */
export function pageRecord(log, tabId, frameId, url) {
  const rec = Number.isSafeInteger(tabId) ? log.get(tabId, frameId) : null;
  if (!rec || typeof url !== "string" || withoutFragment(rec.url) !== withoutFragment(url)) return null;
  return rec;
}

/** `history.find`'s body for a page record. */
export function findBody(page) {
  return { method: page.method, url: withoutFragment(page.url), started_ms: page.started_ms, window_ms: FIND_WINDOW_MS };
}

/** What `history.find` said, for the menu: `{state, id, total}` where state is
 * `found` (id = the closest row), `none`, `refused` or `out`. `reply` is the
 * worker's `{ok, body}` / `{ok: false, code}`. */
export function findState(reply) {
  if (!reply) return { state: "none", id: null, total: 0 };
  if (!reply.ok) {
    if (reply.code === "not_recorded") return { state: "refused", id: null, total: 0 };
    if (reply.code === "out_of_scope") return { state: "out", id: null, total: 0 };
    return { state: "error", id: null, total: 0, code: reply.code };
  }
  const rows = reply.body && Array.isArray(reply.body.rows) ? reply.body.rows : [];
  const first = rows[0];
  const id = first && Number.isSafeInteger(first.history_id) && first.history_id > 0 ? first.history_id : null;
  const total = Number.isSafeInteger(reply.body.total) ? reply.body.total : rows.length;
  return id === null ? { state: "none", id: null, total: 0 } : { state: "found", id, total };
}

/** The `provenance` every send carries: the page the user was on. */
function provenance(pageUrl) {
  return typeof pageUrl === "string" && /^https?:\/\//i.test(pageUrl) ? { page_url: withoutFragment(pageUrl).slice(0, FORM_CAPS.url) } : {};
}

/** `recast.open` / `ritual.open` for a history row. */
export function rowBody(historyId, pageUrl) {
  return { history_id: historyId, provenance: provenance(pageUrl) };
}

/** `recast.open` / `ritual.open` for a link (null when it is not http(s)). */
export function linkBody(url, pageUrl) {
  if (typeof url !== "string" || !/^https?:\/\//i.test(url) || url.length > FORM_CAPS.url) return null;
  return { link: { url: withoutFragment(url) }, provenance: provenance(pageUrl) };
}

/** `recast.open` / `ritual.open` for what `readForm` returned (null when none). */
export function formBody(form, pageUrl) {
  if (!form || typeof form !== "object" || typeof form.action !== "string") return null;
  if (!/^https?:\/\//i.test(form.action)) return null;
  return { form, provenance: provenance(pageUrl) };
}

/**
 * Reads the form of the focused field, else the page's only form, as the browser
 * would submit it: `{action, method, enctype, fields: [{name, value} | {name, file:
 * {name, type}}]}` (a file's contents are never read), or null. Runs in the page's
 * isolated world through executeScript; `doc` and `FD` are for tests.
 */
export function readForm(doc, FD) {
  const d = doc || document;
  const Data = FD || FormData;
  const caps = { fields: 256, name: 256, value: 16384 };
  const el = d.activeElement;
  let form = el && el.form ? el.form : null;
  if (!form && d.forms && d.forms.length === 1) form = d.forms[0];
  if (!form) return null;
  const fields = [];
  for (const [name, v] of new Data(form)) {
    if (fields.length >= caps.fields) break;
    const n = String(name).slice(0, caps.name);
    if (typeof v === "string") fields.push({ name: n, value: v.slice(0, caps.value) });
    else fields.push({ name: n, file: { name: String((v && v.name) || "").slice(0, caps.name), type: String((v && v.type) || "").slice(0, 128) } });
  }
  // Through HTMLFormElement's own getters: a field named `action`, `method` or
  // `enctype` shadows the property on the form (DOM clobbering, BX5 review).
  const proto = typeof HTMLFormElement !== "undefined" ? HTMLFormElement.prototype : null;
  const attr = (k) => {
    const g = proto && Object.getOwnPropertyDescriptor(proto, k);
    return g && typeof g.get === "function" ? g.get.call(form) : form[k];
  };
  return {
    action: String(attr("action") || d.URL || ""),
    method: String(attr("method") || "get"),
    enctype: String(attr("enctype") || "application/x-www-form-urlencoded"),
    fields,
  };
}

/** Which send a context-menu click is: a link, a form (a click in a form field), or
 * the page's (frame's) own request. */
export function sendSource(info) {
  if (info && typeof info.linkUrl === "string" && info.linkUrl) return "link";
  if (info && info.editable) return "form";
  return "page";
}

/** The footer line after a send's `ok` (`Opened in HEXE · Recast · not sent`). */
export function sentText(place) {
  return typeof place === "string" && place ? `Opened in HEXE · ${place} · not sent` : "Opened in HEXE · not sent";
}
