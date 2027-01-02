// Capture state (BX6, docs/ux/hexglass.md §9; design D4, G4): the page reader the
// worker injects after the user's choice, and the pure steps that turn what it read
// (and chrome.cookies) into a `capture.state` or `credential.offer` body. No extension
// API here, so `node --test` covers all of it; main.js runs it.
//
// Rule: keys, sizes, SHA-256 digests and a JWT flag by default; values only when the
// user picked "Also values" (or "Save as credential", which sends one token to HEXE's
// credential form and nothing else). Whatever the page put in the DOM changes the data
// only: the worker builds the body itself, so a page cannot pick the verb.

/** Caps, the same as HEXE's (crates/hexe-core/src/bridge/capture.rs). */
export const CAPS = Object.freeze({
  cookies: 64,
  keys: 128,
  endpoints: 512,
  name: 256,
  cookieValue: 4096,
  storageValue: 16 * 1024,
  valuesTotal: 256 * 1024,
  url: 2048,
  offer: 2048,
});

/** Caps of a login (BX9, §11.2), the same as HEXE's (bridge/login.rs). */
export const LOGIN_CAPS = Object.freeze({ tokens: 16, token: 4096, minToken: 16 });

/** The three choices of the `p` row and the context menu (§9.2). */
export const MODES = Object.freeze(["digests", "values", "credential"]);

/** The verb each choice sends. */
export function verbOf(mode) {
  if (mode === "login") return "identity.save";
  return mode === "credential" ? "credential.offer" : "capture.state";
}

/**
 * Reads the page's storage and the endpoints it names. Injected with
 * `scripting.executeScript` (isolated world) after the user's choice, so it must not
 * use anything outside itself. Returns plain data only: `{ url, local, session,
 * endpoints }`; storage values are returned whole (the worker hashes them and
 * decides what to keep). Only http(s) URLs leave it.
 */
export function readPage(maxKeys, maxEndpoints) {
  const out = { url: "", local: [], session: [], endpoints: [] };
  // The whole read is in the try: whatever the page did to its DOM, the worker gets
  // plain data back (at worst less of it), never a throw it did not ask for.
  try {
    out.url = String(location.href);
    const areas = [["local", () => window.localStorage], ["session", () => window.sessionStorage]];
    for (const [name, get] of areas) {
      try {
        const st = get();
        const n = Math.min(st.length, maxKeys);
        for (let i = 0; i < n; i += 1) {
          const k = st.key(i);
          if (typeof k !== "string") continue;
          const v = st.getItem(k);
          out[name].push({ key: k, value: typeof v === "string" ? v : "" });
        }
      } catch {
        // Storage refused (a sandboxed frame, storage blocked): none read.
      }
    }
    const seen = new Set();
    const add = (url, how) => {
      if (out.endpoints.length >= maxEndpoints || typeof url !== "string" || url === "") return;
      let u;
      try { u = new URL(url, out.url); } catch { return; }
      if (u.protocol !== "http:" && u.protocol !== "https:") return;
      u.hash = "";
      if (seen.has(u.href)) return;
      seen.add(u.href);
      out.endpoints.push({ url: u.href, how });
    };
    add(out.url, "page");
    try {
      for (const e of performance.getEntriesByType("resource")) {
        if (e.initiatorType === "fetch" || e.initiatorType === "beacon") add(e.name, "fetch");
        else if (e.initiatorType === "xmlhttprequest") add(e.name, "xhr");
      }
    } catch {
      // No resource timing: none from it.
    }
    // Document's own members, called on the document: `<img name="forms">` or
    // `<form name="querySelectorAll">` clobbers `document.forms` and
    // `document.querySelectorAll`, never Document.prototype's (DOM clobbering).
    const D = Document.prototype;
    const formsOf = Object.getOwnPropertyDescriptor(D, "forms");
    const forms = formsOf && formsOf.get ? formsOf.get.call(document) : [];
    // HTMLFormElement's own getter: a field named `action` cannot clobber it.
    const actionOf = Object.getOwnPropertyDescriptor(HTMLFormElement.prototype, "action");
    for (const f of Array.from(forms)) {
      try { add(actionOf && actionOf.get ? actionOf.get.call(f) : "", "form"); } catch { /* skip */ }
    }
    for (const a of Array.from(D.querySelectorAll.call(document, "a[href], area[href]"))) {
      if (out.endpoints.length >= maxEndpoints) break;
      try { add(a.href, "link"); } catch { /* skip */ }
    }
  } catch {
    // What was read so far stands; the worker checks the URL.
  }
  return out;
}

const enc = new TextEncoder();

/** UTF-8 byte length. */
export function bytes(s) {
  return enc.encode(String(s)).length;
}

/** Lowercase hex SHA-256 of `text` (UTF-8), through WebCrypto. */
export async function sha256Hex(text) {
  const d = await crypto.subtle.digest("SHA-256", enc.encode(String(text)));
  return Array.from(new Uint8Array(d), (b) => b.toString(16).padStart(2, "0")).join("");
}

/** Whether `v` looks like a JWT: three base64url segments, the first `eyJ…` (a
 * `Bearer ` prefix skipped). It says "looks like", nothing more. */
export function jwtShaped(v) {
  const s = String(v ?? "").replace(/^bearer\s+/i, "");
  return /^eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]*$/.test(s);
}

/** `scheme://host[:port]` of an http(s) URL, or "" for anything else. */
export function originOf(url) {
  try {
    const u = new URL(String(url));
    return u.protocol === "http:" || u.protocol === "https:" ? u.origin : "";
  } catch {
    return "";
  }
}

/** A lone UTF-16 surrogate (a string any page can make; JSON.stringify writes it as
 * `\udXXX`, which is not Unicode, so HEXE's parser would refuse the whole frame). */
const LONE = /[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/;
const LONE_ALL = new RegExp(LONE.source, "g");

/** Whether `s` has no lone surrogate: `String.prototype.isWellFormed`, or the same by
 * hand where it is missing (`native` false). */
export function wellFormed(s, native = typeof String.prototype.isWellFormed === "function") {
  return native ? s.isWellFormed() : !LONE.test(s);
}

/** `s` with every lone surrogate made U+FFFD (what TextEncoder does, so the size and
 * digest are the same either way): `toWellFormed`, or the same by hand. */
export function toWellFormed(s, native = typeof String.prototype.toWellFormed === "function") {
  return native ? s.toWellFormed() : s.replace(LONE_ALL, "\ufffd");
}

/** A cookie name HEXE takes: 1–256 bytes, no control character, `;` or `=`. */
function cookieName(s) {
  return typeof s === "string" && s !== "" && wellFormed(s) && bytes(s) <= CAPS.name && !/[\u0000-\u001f\u007f-\u009f;=]/.test(s);
}

/** A storage key HEXE takes: 1–256 bytes. */
function storageKey(s) {
  return typeof s === "string" && s !== "" && wellFormed(s) && bytes(s) <= CAPS.name;
}

/** The most a body may serialize to (bytes): HEXE takes frames of 1 MiB, and the
 * envelope (`{"v":1,"id":…,"type":"capture.state","body":…}`) needs a little more. */
export const FRAME_BUDGET = 896 * 1024;

/** The URL HEXE checks the scope on: the read document's, without its fragment; its
 * query left out when the whole is over the URL cap. "" when even that is over. */
export function pageUrlOf(url) {
  if (!originOf(url)) return "";
  const u = new URL(String(url));
  u.hash = "";
  if (bytes(u.href) <= CAPS.url) return u.href;
  u.search = "";
  return bytes(u.href) <= CAPS.url ? u.href : "";
}

/**
 * The `capture.state` body (§9.3) from the read document's URL, chrome.cookies'
 * cookies (HttpOnly included) and what `readPage` returned. `values` is the second,
 * explicit choice. Everything is capped and reduced to the known fields here; nothing
 * the page wrote is passed through unchecked. `digest` is injectable for tests.
 *
 * `report` (optional) is filled with what was left out and why: `malformed` (names
 * skipped and values repaired for a lone surrogate), `endpoints_over_budget` and
 * `values_over_budget` (dropped so the frame stays under HEXE's cap, endpoints first),
 * `too_large` (even then over: no body).
 */
export async function captureBody({ pageUrl, values, cookies, page, digest = sha256Hex, report = {} }) {
  const origin = originOf(pageUrl);
  const page_url = pageUrlOf(pageUrl);
  if (!origin || !page_url) return null;
  report.malformed = 0;
  report.endpoints_over_budget = 0;
  report.values_over_budget = 0;
  let total = 0;
  /** The value to send, or null when it is over its cap or the total's. */
  const keep = (v, max) => {
    if (!values) return null;
    const n = bytes(v);
    if (n > max || total + n > CAPS.valuesTotal) return null;
    total += n;
    return v;
  };
  /** A string value as sent: a lone surrogate made U+FFFD, and counted. */
  const clean = (v) => {
    if (typeof v !== "string") return "";
    if (wellFormed(v)) return v;
    report.malformed += 1;
    return toWellFormed(v);
  };
  const outCookies = [];
  const names = new Set();
  for (const c of Array.isArray(cookies) ? cookies : []) {
    if (outCookies.length >= CAPS.cookies) break;
    if (!c) continue;
    if (typeof c.name === "string" && !wellFormed(c.name)) { report.malformed += 1; continue; }
    if (!cookieName(c.name) || names.has(c.name)) continue;
    names.add(c.name);
    const v = clean(c.value);
    const item = { name: c.name, size: bytes(v), sha256: await digest(v), http_only: c.httpOnly === true, secure: c.secure === true };
    const kept = keep(v, CAPS.cookieValue);
    if (kept !== null) item.value = kept;
    outCookies.push(item);
  }
  const area = async (list) => {
    const out = [];
    const keys = new Set();
    for (const e of Array.isArray(list) ? list : []) {
      if (out.length >= CAPS.keys) break;
      if (!e) continue;
      if (typeof e.key === "string" && !wellFormed(e.key)) { report.malformed += 1; continue; }
      if (!storageKey(e.key) || keys.has(e.key)) continue;
      keys.add(e.key);
      const v = clean(e.value);
      const item = { key: e.key, size: bytes(v), sha256: await digest(v), jwt: jwtShaped(v) };
      if (values) {
        const kept = keep(v, CAPS.storageValue);
        if (kept !== null) item.value = kept;
        else item.value_omitted = true;
      }
      out.push(item);
    }
    return out;
  };
  const p = page && typeof page === "object" ? page : {};
  const local = await area(p.local);
  const session = await area(p.session);
  const endpoints = [];
  for (const e of Array.isArray(p.endpoints) ? p.endpoints : []) {
    if (endpoints.length >= CAPS.endpoints) break;
    if (!e || typeof e.url !== "string" || e.url.length > CAPS.url || !originOf(e.url)) continue;
    if (!wellFormed(e.url)) { report.malformed += 1; continue; }
    if (!["fetch", "xhr", "form", "link", "page"].includes(e.how)) continue;
    endpoints.push({ url: e.url, how: e.how });
  }
  const body = { origin, page_url, values: values === true, cookies: outCookies, storage: { local, session }, endpoints };
  return fitFrame(body, report);
}

/** `body` cut to [`FRAME_BUDGET`]: endpoints dropped from the end first, then values
 * (a storage value marked `value_omitted`); null with `report.too_large` when it is
 * still over (it cannot be with the caps, but a frame HEXE refuses is never sent). */
function fitFrame(body, report) {
  const size = () => bytes(JSON.stringify(body));
  if (size() <= FRAME_BUDGET) return body;
  // Remove in steps (a size per step would be quadratic): halve the overshoot's
  // worth of entries each round, then check.
  const cut = (list, drop) => {
    while (list.length > 0) {
      const over = size() - FRAME_BUDGET;
      if (over <= 0) return;
      let n = 0;
      let freed = 0;
      for (let i = list.length - 1; i >= 0 && freed < over; i -= 1) {
        freed += bytes(JSON.stringify(list[i])) + 1;
        n += 1;
      }
      drop(n);
    }
  };
  cut(body.endpoints, (n) => { body.endpoints.splice(body.endpoints.length - n, n); report.endpoints_over_budget += n; });
  if (size() > FRAME_BUDGET) {
    const holders = [...body.cookies, ...body.storage.local, ...body.storage.session].filter((x) => typeof x.value === "string");
    cut(holders, (n) => {
      for (const x of holders.splice(holders.length - n, n)) {
        delete x.value;
        if ("jwt" in x) x.value_omitted = true;
        report.values_over_budget += 1;
      }
    });
  }
  if (size() > FRAME_BUDGET) { report.too_large = true; return null; }
  return body;
}

/** Names that say "this is a token" (§9.5). */
const TOKEN_NAME = /token|auth|session|sid|jwt|bearer|apikey|access/i;

/** A value `credential.offer` can carry: 1–2048 characters, no control character. */
function offerable(v) {
  return typeof v === "string" && v !== "" && wellFormed(v) && Array.from(v).length <= CAPS.offer && !/[\u0000-\u001f\u007f-\u009f]/.test(v);
}

/**
 * The one token Save as credential offers (§9.5), or null: the first JWT-shaped
 * storage value (local, then session), else a JWT-shaped cookie, else a cookie or key
 * whose name says token-ish with a value of 8 characters or more. `{ from, name,
 * value }`.
 */
export function pickToken(cookies, page) {
  const p = page && typeof page === "object" ? page : {};
  const stored = [
    ...(Array.isArray(p.local) ? p.local : []).map((e) => ({ from: "local", name: e && e.key, value: e && e.value })),
    ...(Array.isArray(p.session) ? p.session : []).map((e) => ({ from: "session", name: e && e.key, value: e && e.value })),
  ].filter((e) => storageKey(e.name) && offerable(e.value));
  const jar = (Array.isArray(cookies) ? cookies : [])
    .map((c) => ({ from: "cookie", name: c && c.name, value: c && c.value }))
    .filter((e) => cookieName(e.name) && offerable(e.value));
  return stored.find((e) => jwtShaped(e.value))
    ?? jar.find((e) => jwtShaped(e.value))
    ?? [...jar, ...stored].find((e) => TOKEN_NAME.test(e.name) && e.value.length >= 8)
    ?? null;
}

/** `credential.offer`'s body for a picked token on the read document `pageUrl` (HEXE
 * checks the scope on `page_url`). */
export function offerBody(pageUrl, token) {
  const origin = originOf(pageUrl);
  const page_url = pageUrlOf(pageUrl);
  if (!origin || !page_url || !token) return null;
  return { origin, page_url, from: token.from, name: token.name, value: token.value };
}

/** The strings in a storage value that may be a token: the value itself, the string it
 * encodes as JSON, or the strings inside a JSON object, each with the name it has. */
function leaves(name, value) {
  const out = [];
  const walk = (n, v, depth) => {
    if (out.length >= CAPS.keys) return;
    if (typeof v === "string") out.push({ name: n, value: v.replace(/^bearer\s+/i, "") });
    else if (v && typeof v === "object" && depth < 4) for (const [k, x] of Object.entries(v)) walk(Array.isArray(v) ? n : k, x, depth + 1);
  };
  let parsed;
  try { parsed = JSON.parse(value); } catch { parsed = value; }
  walk(name, parsed !== null && ["string", "object"].includes(typeof parsed) ? parsed : value, 0);
  return out;
}

/** A cookie path HEXE keeps: what Chrome matched a URL against. */
const COOKIE_PATH = /^\/[\x21-\x3a\x3c-\x7e]{0,1023}$/;

/**
 * The document a field or a row is about (BX9, §11.4): `{ tabId, frameId, documentId,
 * origin, host }`, or null when that frame shows no web page, or not `url` (fragments
 * aside) when it is given. `frames` is webNavigation.getAllFrames' answer. Taken when
 * the menu learns its page or when a context item is clicked, and checked again
 * ([`samePin`]) before anything is kept.
 */
export function pinOf(frames, tabId, frameId, url = null) {
  const f = Array.isArray(frames) ? frames.find((x) => x && x.frameId === frameId) : null;
  const origin = originOf(f && f.url);
  if (!origin || !Number.isSafeInteger(tabId)) return null;
  const bare = (u) => String(u).split("#", 1)[0];
  if (url !== null && bare(f.url) !== bare(url)) return null;
  return { tabId, frameId, documentId: typeof f.documentId === "string" ? f.documentId : "", origin, host: new URL(origin).host };
}

/** Whether both name one document: tab, frame, document, origin and Host. */
export function samePin(a, b) {
  return !!a && !!b && ["tabId", "frameId", "documentId", "origin", "host"].every((k) => a[k] === b[k]);
}

/**
 * `replay.open` / `tag.add` for the row of the pinned document (BX9): refused with
 * `navigated` when its frame shows another one now. HEXE checks `origin` against the
 * row. `deps` has `frames(tabId)` and `call(verb, body)`.
 */
export async function runPinned(deps, verb, pin, body) {
  try {
    const p = pin && typeof pin === "object" ? pin : {};
    const frames = await deps.frames(p.tabId);
    if (!samePin(pinOf(frames, p.tabId, p.frameId), p)) return { ok: false, code: "navigated" };
    const reply = await deps.call(verb, { ...body, origin: p.origin });
    return { ok: true, kind: reply && reply.type, body: (reply && reply.body) ?? {} };
  } catch (e) {
    return refused(e);
  }
}

/** The cookie partition of a pin's document; throws where the browser does not tell. */
async function partitionOf(api, pin) {
  const at = pin.documentId ? { documentId: pin.documentId } : { tabId: pin.tabId, frameId: pin.frameId };
  return (await api.getPartitionKey(at)).partitionKey;
}

/** Whether a pin's document stands in a page of another site, so that a cookie saved
 * from it may be one the browser would not send there (§11.2). False where the browser
 * does not tell. */
export async function inCrossSiteFrame(api, pin) {
  if (!pin || pin.frameId === 0) return false;
  return partitionOf(api, pin).then((k) => k.hasCrossSiteAncestor === true).catch(() => false);
}

/**
 * The cookies the document of a pin itself sends to `url`, longest path first, and how
 * many others belong to it that cannot be told or are not sent: `{ cookies, unsaved }`.
 * `cookies.getAll({url})` leaves out partitioned ones (CHIPS), so they are asked for
 * with the document's own partition; other partitions are other pages' and not
 * counted. In a cross-site frame only `SameSite=None` cookies go out. `api` is
 * chrome.cookies, `topUrl` the tab's page.
 */
export async function pageCookies(api, { pin, url, topUrl }) {
  const plain = await api.getAll({ url });
  if (!Array.isArray(plain)) throw new Error("no cookies");
  let own = [];
  let unsaved = 0;
  let cross = false;
  try {
    const partitionKey = await partitionOf(api, pin);
    own = (await api.getAll({ url, partitionKey })).filter((c) => c && c.partitionKey);
    cross = partitionKey.hasCrossSiteAncestor === true;
  } catch {
    // The partition is unknown: what the tab's site partitions is said, not kept.
    const site = (c) => { try { return new URL(c.partitionKey.topLevelSite).hostname; } catch { return ""; } };
    let top = "";
    try { top = new URL(topUrl).hostname; } catch { top = ""; }
    const every = await Promise.resolve().then(() => api.getAll({ url, partitionKey: {} })).catch(() => []);
    unsaved = every.filter((c) => c && c.partitionKey && site(c) !== "" && (top === site(c) || top.endsWith(`.${site(c)}`))).length;
  }
  const all = [...plain.filter((c) => c && !c.partitionKey), ...own];
  const sent = all.filter((c) => !cross || c.sameSite === "no_restriction");
  const depth = (c) => String(c.path ?? "/").length;
  return { cookies: sent.sort((a, b) => depth(b) - depth(a)), unsaved: unsaved + all.length - sent.length };
}

/**
 * `identity.save`'s body (BX9, §11.2), or null when the page holds no login: the name
 * the user typed, every cookie the browser sends to the page (HttpOnly too), and what
 * its storage holds that looks like a token (a JWT, or named like one). HEXE keeps a
 * token only in the header a request carried it in, and sends a cookie with a `path`
 * only under it. `report.left_out` counts the cookies that are not in the body (over a
 * cap, or a second one of a name): they are said, not dropped in silence.
 */
export function loginBody({ pageUrl, name, replace, cookies, page, report = {} }) {
  const origin = originOf(pageUrl);
  const page_url = pageUrlOf(pageUrl);
  report.left_out = 0;
  if (!origin || !page_url || typeof name !== "string" || name.trim() === "") return null;
  let total = 0;
  const jar = [];
  for (const c of Array.isArray(cookies) ? cookies : []) {
    // Of one name the first: Chrome lists the longest path first, as it sends them.
    if (!c) continue;
    const path = c.path ?? "/";
    const n = typeof c.value === "string" ? bytes(c.value) : Infinity;
    const twice = jar.some((k) => k.name === c.name);
    if (twice || !COOKIE_PATH.test(path) || !cookieName(c.name) || !wellFormed(String(c.value)) || n > CAPS.cookieValue || total + n > CAPS.valuesTotal || jar.length >= CAPS.cookies) {
      report.left_out += 1;
      continue;
    }
    total += n;
    jar.push({ name: c.name, value: c.value, ...(path === "/" ? {} : { path }) });
  }
  const p = page && typeof page === "object" ? page : {};
  const tokens = [];
  for (const e of [...(Array.isArray(p.local) ? p.local : []), ...(Array.isArray(p.session) ? p.session : [])]) {
    if (!e || typeof e.key !== "string" || typeof e.value !== "string" || e.value.length > CAPS.storageValue) continue;
    for (const { name: n, value: v } of leaves(e.key, e.value)) {
      const size = bytes(v);
      const fits = size >= LOGIN_CAPS.minToken && size <= LOGIN_CAPS.token && total + size <= CAPS.valuesTotal;
      if (tokens.length >= LOGIN_CAPS.tokens || !fits || !/^[\x21-\x7e]+$/.test(v)) continue;
      if (!(jwtShaped(v) || TOKEN_NAME.test(n)) || tokens.includes(v) || jar.some((c) => c.value === v)) continue;
      total += size;
      tokens.push(v);
    }
  }
  if (jar.length === 0 && tokens.length === 0) return null;
  return { origin, page_url, name: name.trim(), replace: replace === true, cookies: jar, tokens };
}

/** The footer line after a login was kept (§11.2): the name, the host and counts, no
 * value. */
export function savedText(body) {
  const b = body && typeof body === "object" ? body : {};
  const n = (k) => (Number.isSafeInteger(b[k]) && b[k] > 0 ? b[k] : 0);
  const name = typeof b.name === "string" ? b.name : "login";
  const parts = [`${b.replaced ? "Replaced" : "Saved"} ${name}${b.host ? ` for ${b.host}` : ""}`];
  if (n("cookies")) parts.push(count(n("cookies"), "cookie", "cookies"));
  if (n("headers")) parts.push(count(n("headers"), "header", "headers"));
  if (n("unused_tokens")) parts.push(`${count(n("unused_tokens"), "token", "tokens")} no request carried`);
  const out = n("skipped") + n("left_out");
  if (out) parts.push(`${count(out, "cookie", "cookies")} not saved`);
  return parts.join(" · ");
}

const count = (n, one, many) => `${n} ${n === 1 ? one : many}`;

/** The footer line after `recorded` (§9.6). */
export function capturedText(body) {
  const b = body && typeof body === "object" ? body : {};
  const n = (k) => (Number.isSafeInteger(b[k]) && b[k] >= 0 ? b[k] : 0);
  let s = `${b.values ? "Captured with values" : "Captured"} · ${count(n("cookies"), "cookie", "cookies")} · ${count(n("storage_keys"), "key", "keys")} · ${count(n("endpoints"), "endpoint", "endpoints")}`;
  if (n("dropped_out_of_scope") > 0) s += ` · ${n("dropped_out_of_scope")} out of scope`;
  if (n("endpoints_over_budget") > 0) s += ` · ${count(n("endpoints_over_budget"), "endpoint", "endpoints")} left out (size)`;
  if (n("values_over_budget") > 0) s += ` · ${count(n("values_over_budget"), "value", "values")} left out (size)`;
  if (n("malformed") > 0) s += ` · ${count(n("malformed"), "broken string", "broken strings")} fixed or skipped`;
  return s;
}

/** The footer line after `credential.offer`'s `pending_operator`. */
export const OFFER_TEXT = "Asked in HEXE · save it there";

/** The capture choice (§9.2): `{ mode, label, detail }`, Keys and digests first. */
export const CAPTURE_CHOICES = Object.freeze([
  { mode: "digests", label: "Keys and digests", detail: "cookies, storage keys, endpoints · no values" },
  { mode: "values", label: "Also values", detail: "cookie and storage values too · kept in HEXE" },
  { mode: "credential", label: "Save as credential…", detail: "a token of this page · asks in HEXE" },
].map(Object.freeze));

/**
 * Capture state (BX6, §9) of frame `frameId` in tab `tabId` after the user's choice
 * `mode` (or, with mode `login`, Save login as…, BX9: `login` is `{ name, pin, asked }`,
 * where `pin` is the document the field was opened on and `asked` the `{ origin, name }`
 * HEXE said exists, if the user's Enter answers that question), with the browser's pieces in `deps` (so `node --test` drives it):
 * `frames(tabId)` (webNavigation.getAllFrames), `tab(tabId)`, `scopeOf(url)`
 * (`scope.check`'s `{status}` or null), `read(target)` (executeScript of `readPage`,
 * its result), `cookies(url)`, for a login `pageCookies({pin, url, topUrl})`, and
 * `call(verb, body)`.
 *
 * HEXE is asked first whether the frame's page is in scope; then only that document is
 * read (its `documentId` where the browser has one), and **what was read must be on the
 * origin that was checked**: a frame that navigated (or redirected) in between is
 * refused and nothing is sent (`navigated`). The body carries the URL actually read
 * (`page_url`), which HEXE checks again. Returns the popup's reply shape:
 * `{ ok: true, kind, body }` or `{ ok: false, code }`.
 */
export async function runCapture(deps, tabId, frameId, mode, login = null) {
  if (!Number.isSafeInteger(tabId) || !(MODES.includes(mode) || (mode === "login" && login))) return { ok: false, code: "unreadable" };
  try {
    const frames = await Promise.resolve().then(() => deps.frames(tabId)).catch(() => null);
    const frame = Array.isArray(frames) ? frames.find((f) => f && f.frameId === frameId) : null;
    const tab = await deps.tab(tabId);
    const pin = mode === "login" ? pinOf(frames, tabId, frameId) : null;
    if (mode === "login" && !samePin(pin, login.pin)) return { ok: false, code: "navigated" };
    const url = String((frame && frame.url) || (frameId === 0 && tab ? tab.url : "") || "");
    if (!originOf(url)) return { ok: false, code: "unreadable" };
    const scope = await deps.scopeOf(url);
    if (!scope || scope.status !== "in") return { ok: false, code: "out_of_scope" };
    const target = frame && typeof frame.documentId === "string" && frame.documentId !== ""
      ? { tabId, documentIds: [frame.documentId] }
      : { tabId, frameIds: [frameId] };
    let page;
    try {
      page = await deps.read(target);
    } catch {
      // A document that is gone cannot be read: say that it changed.
      const now = pin ? await Promise.resolve().then(() => deps.frames(tabId)).catch(() => null) : null;
      if (pin && !samePin(pinOf(now, tabId, frameId), pin)) return { ok: false, code: "navigated" };
      return { ok: false, code: "unreadable" };
    }
    // TOCTOU: the document read must be on the origin HEXE said is in scope.
    const read = page && typeof page === "object" && typeof page.url === "string" ? page.url : "";
    if (!originOf(read) || originOf(read) !== originOf(url)) return { ok: false, code: "navigated" };
    const top = Array.isArray(frames) ? frames.find((f) => f && f.frameId === 0) : null;
    const jar = pin ? await Promise.resolve().then(() => deps.pageCookies({ pin, url: read, topUrl: top ? top.url : "" })).catch(() => null) : null;
    const cookies = pin ? jar && jar.cookies : await Promise.resolve().then(() => deps.cookies(read)).catch(() => null);
    // A login without its cookies would be someone else's: none is saved.
    if (mode === "login" && !Array.isArray(cookies)) return { ok: false, code: "unreadable" };
    const report = {};
    let body;
    if (mode === "credential") {
      body = offerBody(read, pickToken(cookies, page));
      if (!body) return { ok: false, code: "no_token" };
    } else if (mode === "login") {
      // A yes counts for the identity that was asked about, on this origin.
      const { name, asked } = login;
      const replace = !!asked && asked.origin === pin.origin && asked.name === name.trim();
      body = loginBody({ pageUrl: read, name, replace, cookies, page, report });
      report.left_out += jar.unsaved;
      if (!body) return { ok: false, code: "no_login" };
    } else {
      body = await captureBody({ pageUrl: read, values: mode === "values", cookies, page, report });
      if (!body) return { ok: false, code: report.too_large ? "too_large" : "unreadable" };
    }
    const reply = await deps.call(verbOf(mode), body);
    const said = reply && reply.body && typeof reply.body === "object" ? reply.body : {};
    const notes = pin ? { host: pin.host } : {};
    for (const k of ["endpoints_over_budget", "values_over_budget", "malformed", "left_out"]) if (report[k] > 0) notes[k] = report[k];
    return { ok: true, kind: reply && reply.type, body: { ...said, ...notes } };
  } catch (e) {
    return refused(e);
  }
}

/** HEXE's refusal for the popup: its code, and for a wrong field its text (HEXE's own
 * words, no value of the page). */
export function refused(e) {
  const code = (e && e.code) || "error";
  if (code !== "bad_body") return { ok: false, code };
  if (e.field === "cookies") return { ok: false, code: "no_login" };
  return { ok: false, code, message: String(e.message ?? "") };
}
