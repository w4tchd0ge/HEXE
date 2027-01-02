// The HEXE menu's pure logic (docs/ux/hexglass.md §1): rows, their state and
// disabled reasons, letters, keyboard movement, theme tokens, the header and the
// footer. No DOM and no extension API here, so `node --test` covers all of it;
// menu.js draws what this returns.

/** The phase each page row's backend lands in (§1.5). A row leaves this table when
 * its capability ships; until then the row is drawn disabled with `not yet · BXn`. */
export const PHASE = Object.freeze({});

/** Every row, left column then right (reading order, also Tab order). `to` is the
 * `hexe.go` place; `cap` the capability a row needs in `status.capabilities`; `page`
 * rows act on the tab's page (Intercept is HEXE-wide, so it is not one). */
export const ROWS = Object.freeze([
  { id: "traffic", name: "Traffic", column: 0, to: "traffic", host: true, show: true },
  { id: "held", name: "Held", column: 0, to: "held", count: "held" },
  { id: "map", name: "Map", column: 0, to: "map", host: true },
  { id: "findings", name: "Findings", column: 0, to: "findings", count: "findings" },
  { id: "signals", name: "Signals", column: 0, to: "signals", count: "signals" },
  { id: "jobs", name: "Jobs", column: 0, to: "jobs", count: "jobs" },
  { id: "apprentice", name: "Apprentice", column: 0, to: "apprentice", count: "apprentice" },
  { id: "recast", name: "Recast", column: 1, page: true, cap: "recast.open", send: "recast.open" },
  { id: "ritual", name: "Ritual", column: 1, page: true, cap: "ritual.open", send: "ritual.open" },
  { id: "replay", name: "Replay as…", column: 1, page: true, cap: "replay.open", send: "replay.open", strict: true, pinned: true },
  { id: "login", name: "Save login as…", column: 1, page: true, cap: "identity.save", field: "login", strict: true },
  { id: "tag", name: "Tag…", column: 1, page: true, cap: "tag.add", field: "tag", row: true, strict: true },
  { id: "intercept", name: "Intercept", column: 1, cap: "intercept.set" },
  { id: "scope", name: "Add to scope", column: 1, page: true, cap: "scope.add_host" },
  { id: "capture", name: "Capture state…", column: 1, page: true, cap: "capture.state" },
  { id: "watch", name: "Watch canaries", column: 1, page: true, cap: "canary.sighting" },
  { id: "settings", name: "Settings", column: 1, to: "settings" },
].map(Object.freeze));

/** Built-in letters, used only until HEXE's `status.menu.letters` arrives. */
export const DEFAULT_LETTERS = Object.freeze({
  traffic: "t", held: "h", map: "m", findings: "f", signals: "s", jobs: "j", apprentice: "a",
  recast: "r", ritual: "i", replay: "y", login: "l", tag: "g", intercept: "n", scope: "d", capture: "p", watch: "w", settings: "e",
});

/** The ten colour tokens HEXE may send (§1.6). */
export const THEME_TOKENS = Object.freeze([
  "bg", "surface", "text", "text_muted", "text_disabled", "accent", "border", "ok", "warn", "selection",
]);

/** What kind of page `url` is: `hexe` (HEXE's own `http://hexe/`), `web` (http/https),
 * or `other` (chrome://, about:, file:, extension pages, nothing). */
export function pageKind(url) {
  let u;
  try { u = new URL(String(url)); } catch { return "other"; }
  if (u.protocol === "http:" && u.hostname === "hexe") return "hexe";
  if (u.protocol === "http:" || u.protocol === "https:") return "web";
  return "other";
}

/** The host of a web page's URL (`shop.example`, `[::1]`), or "" for anything else. */
export function hostOf(url) {
  if (pageKind(url) !== "web") return "";
  try { return new URL(String(url)).hostname.toLowerCase(); } catch { return ""; }
}

/** The scope words of the managed listener's refusals (`scope.check`'s `why`). */
const REFUSED_WORDS = Object.freeze({
  "self-traffic": "the browser's own traffic",
  "own-port": "HEXE's own port",
  "link-local": "link-local address",
  excluded: "excluded",
});

/**
 * Why `row` cannot run now, or null (§1.5, in priority order).
 * ctx: { phase: "connecting"|"down"|"up", noProject, page: pageKind, capabilities: [],
 *        scope: { status, why } | null (this page's `scope.check` answer),
 *        find: { state, id, total } | null (this page's `history.find`, BX5) }
 */
export function rowReason(row, ctx) {
  if (ctx.phase === "down") return "not connected";
  if (ctx.phase === "connecting") return null;
  // BX7: a watched site can always be switched off.
  if (row.id === "watch" && ctx.watch && ctx.watch.on) return null;
  if (ctx.noProject) return "no project";
  if (row.page) {
    if (ctx.page === "hexe") return "HEXE's page";
    if (ctx.page === "other") return "not a web page";
  }
  if (row.cap) {
    const caps = Array.isArray(ctx.capabilities) ? ctx.capabilities : [];
    if (!caps.includes(row.cap)) return `not yet · ${PHASE[row.id] ?? "later"}`;
  }
  if (row.id === "scope") return scopeReason(ctx.scope);
  if (row.id === "capture") return captureReason(ctx.scope);
  if (row.id === "watch") return watchReason(ctx.scope, ctx.canaries);
  if (row.send || row.row) {
    const why = sendReason(ctx.find, ctx.scope);
    if (why) return why;
  }
  // BX9: these read or act on the page, so only one a rule holds (as Capture).
  return row.strict ? captureReason(ctx.scope) : null;
}

/** Why Capture cannot read this page, or null (BX6, §9): only a page `scope.check`
 * says is in scope (an empty scope holds nothing). Unknown yet: null (running it
 * waits for the answer). */
export function captureReason(scope) {
  const s = scope && typeof scope === "object" ? scope : null;
  if (!s) return null;
  return s.status === "in" ? null : "out of scope";
}

/** Why Watch cannot be turned on for this page's site, or null (BX7, §10.1): only
 * in scope (strict, like Capture) and while HEXE has an active canary. */
export function watchReason(scope, canaries) {
  const s = scope && typeof scope === "object" ? scope : null;
  if (s && s.status !== "in") return "out of scope";
  if (Number.isSafeInteger(canaries) && canaries <= 0) return "no canaries";
  return null;
}

/** This page's site in the worker's watch summary: `{on, seen, throttled, unknown}`. */
export function watchOf(summary, url) {
  const w = summary && typeof summary === "object" ? summary : {};
  let origin = "";
  try {
    const u = new URL(String(url));
    if (u.protocol === "http:" || u.protocol === "https:") origin = u.origin;
  } catch {
    origin = "";
  }
  const on = origin !== "" && Array.isArray(w.origins) && w.origins.includes(origin);
  const n = on && w.seen && typeof w.seen === "object" ? Number(w.seen[origin]) : 0;
  const t = on && w.throttled && typeof w.throttled === "object" ? Number(w.throttled[origin]) : 0;
  const unknown = Number(w.unknown);
  return {
    on,
    seen: Number.isSafeInteger(n) && n > 0 ? n : 0,
    throttled: Number.isSafeInteger(t) && t > 0 ? t : 0,
    unknown: Number.isSafeInteger(unknown) && unknown > 0 ? unknown : 0,
  };
}

/** A count short enough for the detail column (`999+` past 999). */
function shortCount(n) {
  return n > 999 ? "999+" : String(n);
}

/** Watch's detail (§10.1), short enough for the popup's detail column (QA-3050):
 * `off`, `on · this site`, `on · 2 seen`, `2 seen · 41 dropped`. Throttled and
 * unknown ids are one `dropped` count here; `watchTitle` spells them out. */
export function watchDetail(w) {
  if (!w || !w.on) return "off";
  const dropped = (w.throttled > 0 ? w.throttled : 0) + (w.unknown > 0 ? w.unknown : 0);
  const seen = w.seen > 0 ? `${shortCount(w.seen)} seen` : "";
  if (dropped === 0) return seen ? `on · ${seen}` : "on · this site";
  return `${seen || "on"} · ${shortCount(dropped)} dropped`;
}

/** Watch's whole detail, for the row's tooltip: `on · 2 seen · 40 throttled · 1
 * unknown dropped` (§10.1). Empty when off. */
export function watchTitle(w) {
  if (!w || !w.on) return "";
  const parts = ["on", w.seen > 0 ? `${w.seen} seen` : "this site"];
  if (w.throttled > 0) parts.push(`${w.throttled} throttled`);
  if (w.unknown > 0) parts.push(`${w.unknown} unknown dropped`);
  return parts.join(" · ");
}

/** The footer after the Watch switch (§10.1). */
export function watchText(body, host) {
  const name = middleCut(host || (body && body.host) || "", 28);
  return body && body.on ? `Watching ${name} · reload the page to watch it from its start` : `Not watching ${name}`;
}

/** Why Recast and Ritual cannot take this page's request, or null (BX5): a page the
 * browser's listener refused has no history row; one HEXE did not find needs a
 * reload (a cached page made no request). Unknown yet: null (running it waits). */
export function sendReason(find, scope) {
  if ((scope && scope.status === "refused") || (find && find.state === "refused")) return "refused · not recorded";
  if (find && find.state === "out") return "out of scope";
  if (find && find.state === "none") return "not recorded · reload the page";
  return null;
}

/** Why Add to scope cannot help this page, or null (unknown scope: HEXE decides). */
export function scopeReason(scope) {
  const s = scope && typeof scope === "object" ? scope : null;
  if (!s) return null;
  if (s.status === "in") return "already in scope";
  if (s.status === "excluded") return "excluded · remove the rule in HEXE";
  if (s.status === "refused" && s.why !== "out-of-scope") {
    return `refused · ${REFUSED_WORDS[s.why] ?? "not by scope"}`;
  }
  return null;
}

/** The header's scope word for `scope.check`'s answer (§1.1), or "" while unknown. */
export function scopeWord(scope) {
  switch (scope && scope.status) {
    case "in": return "in scope";
    case "out": return "out of scope";
    case "excluded": return "excluded";
    case "refused": return "refused";
    default: return "";
  }
}

/** A row's letter from HEXE's letters: one of a-z or 0-9, else none. */
export function letterOf(row, letters) {
  const l = letters && Object.prototype.hasOwnProperty.call(letters, row.id) ? letters[row.id] : undefined;
  return typeof l === "string" && /^[a-z0-9]$/.test(l) ? l : null;
}

/**
 * The name split around its letter (§1.1): the first case-insensitive occurrence is
 * marked; a letter not in the name is a leading key cell instead.
 * Returns { cell, before, mark, after } (cell: the letter or null).
 */
export function nameParts(name, letter) {
  if (!letter) return { cell: null, before: name, mark: "", after: "" };
  const at = name.toLowerCase().indexOf(letter);
  if (at < 0) return { cell: letter, before: name, mark: "", after: "" };
  return { cell: null, before: name.slice(0, at), mark: name.slice(at, at + 1), after: name.slice(at + 1) };
}

/** Which row a key runs: a letter (case-insensitive) with no ctrl/alt/meta held. */
export function rowForKey(ev, letters) {
  if (!ev || ev.ctrlKey || ev.altKey || ev.metaKey) return null;
  const k = typeof ev.key === "string" && ev.key.length === 1 ? ev.key.toLowerCase() : "";
  if (!k) return null;
  return ROWS.find((r) => letterOf(r, letters) === k) ?? null;
}

/**
 * The focus after `key` from row index `at` (§1.3), or null when the key does not move.
 * Up/Down within a column, Left/Right jump columns (same row index, clamped),
 * Home/End first/last, Tab/Shift+Tab every row in reading order, wrapping.
 */
export function moveFocus(at, key, shift = false) {
  const n = ROWS.length;
  const cols = [ROWS.filter((r) => r.column === 0), ROWS.filter((r) => r.column === 1)];
  const row = ROWS[at] ?? ROWS[0];
  const col = cols[row.column];
  const inCol = col.indexOf(row);
  const idx = (r) => ROWS.indexOf(r);
  switch (key) {
    case "ArrowUp": return idx(col[Math.max(0, inCol - 1)]);
    case "ArrowDown": return idx(col[Math.min(col.length - 1, inCol + 1)]);
    case "ArrowLeft":
    case "ArrowRight": {
      const other = cols[key === "ArrowLeft" ? 0 : 1];
      return idx(other[Math.min(other.length - 1, inCol)]);
    }
    case "Home": return 0;
    case "End": return n - 1;
    case "Tab": return ((at + (shift ? -1 : 1)) % n + n) % n;
    default: return null;
  }
}

/** The first row with no reason (focus on open), else the first row. */
export function firstEnabled(ctx) {
  const i = ROWS.findIndex((r) => rowReason(r, ctx) === null);
  return i < 0 ? 0 : i;
}

/** HEXE's tokens, only those that are exactly `#rrggbb` (lower-case hex) and known. */
export function sanitizeTheme(theme) {
  const out = {};
  if (!theme || typeof theme !== "object") return out;
  for (const k of THEME_TOKENS) {
    const v = theme[k];
    if (typeof v === "string" && /^#[0-9a-f]{6}$/.test(v)) out[k] = v;
  }
  return out;
}

/** `text` cut in the middle with `…` past `max` characters (both ends identify it). */
export function middleCut(text, max = 28) {
  const s = Array.from(String(text ?? ""));
  if (s.length <= max) return s.join("");
  const head = Math.floor((max - 1) / 2);
  const tail = max - 1 - head;
  return `${s.slice(0, head).join("")}…${s.slice(s.length - tail).join("")}`;
}

/** The header's segments after `HEXE` (§1.1): project, host, scope, intercept, held. */
export function headerParts(status, host, scope = null) {
  const parts = [];
  if (status && typeof status.project === "string" && status.project) parts.push(middleCut(status.project));
  if (host) parts.push(middleCut(host));
  const word = host ? scopeWord(scope) : "";
  if (word) parts.push(word);
  const ic = status && status.intercept;
  if (ic && typeof ic === "object") {
    let s = ic.on ? "Intercept on (all of HEXE)" : "Intercept off";
    const n = Number(ic.pending);
    if (Number.isSafeInteger(n) && n > 0) s += ` · ${n} held`;
    parts.push(s);
  }
  return parts;
}

/** A row's muted detail: a count (`–` unknown), `this host` for Traffic and Map on a
 * web page, the switch for Intercept (`status.intercept`), what Add to scope does.
 * `zero` says to draw it as disabled text. */
export function rowDetail(row, counts, host, intercept = null, scope = null, find = null, watch = null) {
  const found = find && find.state === "found";
  if (row.show && found) return { text: "this page", zero: false };
  if (row.host) return { text: host ? "this host" : "", zero: false };
  if (row.id === "login") return { text: "an identity in HEXE", zero: false };
  if (row.send || row.row) {
    if (!found) return { text: "", zero: false };
    return { text: find.total > 1 ? `1 of ${find.total}` : "this page", zero: false };
  }
  if (row.id === "intercept") return { text: interceptDetail(intercept), zero: false };
  if (row.id === "scope") {
    const refused = scope && scope.status === "refused";
    return { text: refused ? "refused · asks in HEXE" : "asks in HEXE", zero: false };
  }
  if (row.id === "capture") return { text: "keys and digests", zero: false };
  if (row.id === "watch") return { text: watchDetail(watch), zero: !(watch && watch.on), title: watchTitle(watch) };
  if (!row.count) return { text: "", zero: false };
  const n = counts && typeof counts === "object" ? counts[row.count] : undefined;
  if (!Number.isSafeInteger(n) || n < 0) return { text: "–", zero: false };
  return { text: String(n), zero: n === 0 };
}

/** The `hexe.go` body for a row (only rows with a `to`). The host rides along for
 * Traffic and Map on a web page (Traffic with this page's row found uses
 * `traffic.show` instead, BX5). */
export function goBody(row, host) {
  if (!row.to) return null;
  const body = { to: row.to };
  if (row.host && host) body.context = { host };
  return body;
}

/** Intercept's detail (§1.1): `off`, `on · all of HEXE`, or what turning it off
 * does with held requests (`on · off forwards 2`). `–` while unknown. */
export function interceptDetail(intercept) {
  if (!intercept || typeof intercept !== "object") return "–";
  if (!intercept.on) return "off";
  const n = Number(intercept.pending);
  if (Number.isSafeInteger(n) && n > 0) return `on · off forwards ${n}`;
  return "on · all of HEXE";
}

/** The `intercept.set` body that flips HEXE's switch, or null while unknown. */
export function interceptFlip(intercept) {
  if (!intercept || typeof intercept !== "object") return null;
  return { on: !intercept.on };
}

/** The footer line after `intercept.set` answered `{on, forwarded}`. */
export function interceptText(body) {
  const b = body && typeof body === "object" ? body : {};
  if (b.on) return "Intercept on · all of HEXE";
  const n = Number(b.forwarded);
  return Number.isSafeInteger(n) && n > 0 ? `Intercept off · forwarded ${n}` : "Intercept off";
}

/** The toolbar badge for HEXE's intercept (§1.8): the held count (`99+` past 99),
 * `on` while on with nothing held, nothing while off; and the button's title. */
export function badgeOf(status) {
  const ic = status && typeof status === "object" ? status.intercept : null;
  if (!ic || typeof ic !== "object") return { text: "", title: "HEXE" };
  const n = Number(ic.pending);
  const held = Number.isSafeInteger(n) && n > 0 ? n : 0;
  if (!ic.on && held === 0) return { text: "", title: "HEXE · Intercept off" };
  const text = held > 99 ? "99+" : held > 0 ? String(held) : "on";
  const title = `HEXE · Intercept ${ic.on ? "on" : "off"}${held > 0 ? ` · ${held} held` : ""}`;
  return { text, title };
}

/** Whether `host` takes a wildcard (D9): a DNS name of two labels or more, not an
 * IP address. */
function takesSubdomains(host) {
  if (!host || host.startsWith("[")) return false;
  if (/^[0-9.]+$/.test(host)) return false;
  const labels = host.split(".");
  return labels.length >= 2 && labels.every((l) => l.length > 0);
}

/**
 * The Add-to-scope choices for `host` (D9, no public-suffix list): the host and each
 * parent down to two labels, each as `exact` and `with subdomains`, host first.
 * An IP or a one-label name has only itself. Each: { host, subdomains, label, detail }.
 */
export function scopeChoices(host) {
  const h = String(host ?? "").toLowerCase();
  if (!h) return [];
  if (!takesSubdomains(h)) return [{ host: h, subdomains: false, label: middleCut(h, 40), detail: "exact" }];
  const labels = h.split(".");
  const out = [];
  for (let i = 0; labels.length - i >= 2; i += 1) {
    const p = labels.slice(i).join(".");
    // A parent's exact rule does not cover this host; its wildcard does.
    out.push({ host: p, subdomains: false, label: middleCut(p, 40), detail: "exact" });
    out.push({ host: p, subdomains: true, label: middleCut(p, 40), detail: "and its subdomains" });
  }
  return out;
}

/** The footer line after `scope.add_host`'s first answer. */
export function scopeAskText(reply, host) {
  const name = middleCut(host, 28);
  if (reply && reply.type === "pending_operator") return `Asked in HEXE · answer there`;
  if (reply && reply.body && reply.body.status === "in") return `Already in scope · ${name}`;
  return "Asked in HEXE";
}

/** The footer line for `event.scope_decision`. */
export function decisionText(body) {
  const b = body && typeof body === "object" ? body : {};
  const name = middleCut(typeof b.host === "string" ? b.host : "", 28);
  const what = b.subdomains ? `${name} and its subdomains` : name;
  return b.accepted ? `In scope · ${what}` : `Not added · ${what}`;
}

/** The footer line after an error reply (§1.4). */
export function errorText(code) {
  switch (code) {
    case "busy": return "! HEXE is busy · close its dialog first";
    case "denied": return "! excluded in HEXE · remove the rule there";
    case "no_project": return "! open a project in HEXE first";
    case "timeout": return "! HEXE did not answer";
    case "not_connected": return "! not connected";
    case "not_recorded": return "! refused · not recorded";
    case "out_of_scope": return "! out of scope · add the host first";
    case "not_found": return "! not recorded · reload the page";
    case "no_login": return "! no login on this page";
    case "exists": return "! that name exists for this site";
    case "no_token": return "! no token on this page";
    case "unreadable": return "! could not read this page";
    case "navigated": return "! the page changed · open the menu again";
    case "too_large": return "! too much to capture · try Keys and digests";
    case "no_canaries": return "! no active canary in HEXE · make one in Signals";
    case "not_web": return "! not a web page";
    default: return `! HEXE said no · ${code || "error"}`;
  }
}

/** The footer line after `ok`: `Opened in HEXE` plus `· <place>` when HEXE names it. */
export function okText(place) {
  return typeof place === "string" && place ? `Opened in HEXE · ${place}` : "Opened in HEXE";
}

/** The Chrome command names to the `status.menu.keys` names (and footer words). */
const COMMAND_WORDS = Object.freeze([
  ["_execute_action", "menu", "menu"],
  ["intercept", "intercept", "intercept"],
  ["recast", "recast", "Recast"],
  ["scope", "scope", "scope"],
]);

/**
 * The footer's keys (§3.4): Chrome's live shortcuts (`commands.getAll()`), never
 * HEXE's wish. Each item is { text, note }: `Alt+G menu`, `intercept: no key`, and a
 * note `keymap says Alt+X, on relaunch` when HEXE's keymap differs.
 */
export function footerKeys(commands, keys) {
  const live = new Map();
  for (const c of Array.isArray(commands) ? commands : []) {
    if (c && typeof c.name === "string") live.set(c.name, typeof c.shortcut === "string" ? c.shortcut : "");
  }
  return COMMAND_WORDS.map(([name, key, word]) => {
    const have = live.get(name) ?? "";
    const want = keys && typeof keys[key] === "string" ? keys[key] : "";
    const text = have ? `${have} ${word}` : `${word}: no key`;
    const note = want && want !== have ? `keymap says ${want}, on relaunch` : "";
    return { text, note };
  });
}

/** The row a command focuses when it opens the popup (`recast` → Recast). */
export function rowOfCommand(name) {
  return ROWS.find((r) => r.id === name && r.column === 1) ? name : null;
}

/** The context menu's items for the bridge state and the page (§4): each
 * { id, title, enabled, visible }. All live since BX5: `show-traffic` (this page's
 * row, a link's host), `send-recast` / `send-ritual` (a link, the form of the
 * clicked field, or the page's own request) and `add-scope` (exact host). BX6 adds
 * the three capture choices, enabled only when HEXE offers `capture.state` and the
 * active tab's `scope.check` said `in` (`capture`: { cap, scope }). */
export function contextItems(connected, page, capture = null) {
  const down = !connected;
  const web = page === "web";
  const item = (id, title, live) => {
    const reason = down ? "not connected" : live ? "" : null;
    return {
      id,
      title: reason ? `${title} · ${reason}` : title,
      enabled: web && !down && live === true,
      visible: web,
    };
  };
  return [
    item("show-traffic", "Show in Traffic", true),
    item("send-recast", "Send to Recast", true),
    item("send-ritual", "Send to Ritual", true),
    item("add-scope", "Add host to scope", true),
    ...loginItems(connected, page, capture),
    ...captureItems(connected, page, capture),
    { id: "hexe-page", title: "HEXE's page", enabled: false, visible: page === "hexe" },
    { id: "not-web", title: "not a web page", enabled: false, visible: page === "other" },
  ];
}

/** BX9's three items (§11), with Capture's reasons. */
const LOGIN_ITEMS = Object.freeze([
  ["replay-as", "Replay as…", "replay.open"],
  ["save-login", "Save login as…", "identity.save"],
  ["add-tag", "Tag…", "tag.add"],
]);

function loginItems(connected, page, capture) {
  const c = capture && typeof capture === "object" ? capture : {};
  const caps = Array.isArray(c.caps) ? c.caps : [];
  return LOGIN_ITEMS.map(([id, title, cap]) => scopedItem(id, title, page, scopedReason(connected, caps.includes(cap), c.scope)));
}

/** Why an item that needs `cap` and an in-scope page is off, or "". */
function scopedReason(connected, cap, scope) {
  const s = scope && typeof scope === "object" ? scope : null;
  if (!connected) return "not connected";
  if (!cap) return "not in this HEXE";
  if (!s) return "checking scope…";
  return s.status === "in" ? "" : "out of scope";
}

function scopedItem(id, title, page, reason) {
  return { id, title: reason ? `${title} · ${reason}` : title, enabled: page === "web" && reason === "", visible: page === "web" };
}

/** The menu row a context-menu item opens the field of (`save-login` → `login`), or
 * null. */
export function fieldRowOf(itemId) {
  return itemId === "save-login" ? "login" : itemId === "add-tag" ? "tag" : null;
}

/** The three capture items (BX6, §4): disabled with the reason in the title, not
 * hidden. */
function captureItems(connected, page, capture) {
  const c = capture && typeof capture === "object" ? capture : {};
  const reason = scopedReason(connected, c.cap === true, c.scope);
  return [
    ["capture-state", "Capture state"],
    ["capture-values", "Capture values"],
    ["save-credential", "Save as credential"],
  ].map(([id, title]) => scopedItem(id, title, page, reason));
}

/** The capture choice of a context-menu item, or null. */
export function captureModeOf(itemId) {
  switch (itemId) {
    case "capture-state": return "digests";
    case "capture-values": return "values";
    case "save-credential": return "credential";
    default: return null;
  }
}
