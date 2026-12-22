// Watch canaries, the worker's part (docs/ux/hexglass.md §10; BX7, design G5).
// Whether in-scope sites are watched without asking is one switch, WATCH_BY_DEFAULT
// (applied in `Watch.noticeVisit`). On (the user's decision, 2026-12-19): every
// in-scope site a tab navigates to while HEXE has an active canary is watched unless
// the user turned it off from the menu's Watch row. Off: a site is watched only after
// the user turned the row on for one of its pages. Either way only for this browser session. For the watched sites that are still in scope, while HEXE has
// an active canary, the worker registers two content scripts (hooks.main.js in the
// page's MAIN world, relay.js in the isolated one); they report sink candidates, and
// this file matches them against the watchlist, which only the worker holds (from
// `canary.watchlist`, refreshed when `status.canary_generation` moves). Unknown ids
// are dropped and counted; `url` and `frame_url` come from Chrome's `sender`; the
// snippet and the stack are cut on character boundaries with lone surrogates
// repaired; repeats fold for 30 s; at most 5 sightings a second leave per site (so a
// flooding page never uses up another site's budget) and 50 in all. No extension
// API here: `node --test` drives it with fakes (test/watch.test.mjs).

import { toWellFormed } from "./capture.js";

/** The caps (§10.3, §10.4); HEXE checks them again. */
export const WATCH = Object.freeze({
  raw: 16 * 1024,
  candidates: 4,
  snippet: 512,
  stack: 2048,
  url: 2048,
  foldMs: 30_000,
  /** Sightings a second per frame origin (§10.3: one site cannot starve another). */
  perSecond: 5,
  /** Sightings a second from every site together (a backstop for HEXE). */
  perSecondAll: 50,
  watchlist: 512,
  recent: 512,
});

/**
 * Whether Watch canaries is on by default for in-scope pages while HEXE has an
 * active canary (design §13.1 / §6 "Canary watch"; `docs/design/decisions.md` BX7:
 * the user confirmed on by default, 2026-12-19). False: opt-in per site. True: a
 * tab's navigation to an in-scope site turns watching on for it (`noticeVisit`),
 * and the menu's switch turns it off for that site. The one place it is applied is
 * `Watch.noticeVisit`.
 */
export const WATCH_BY_DEFAULT = true;

/** The content scripts' registration ids. */
export const SCRIPT_IDS = Object.freeze({ hooks: "hexglass-watch-hooks", relay: "hexglass-watch-relay" });

/** Every `where` HEXE takes (§10.2; mirrors `Sink` in canary/sightings.rs). */
export const SINKS = Object.freeze([
  "innerHTML", "outerHTML", "insertAdjacentHTML", "createContextualFragment", "document.write",
  "Function", "setTimeout", "setInterval", "setAttribute", "script.src", "iframe.src",
  "iframe.srcdoc", "a.href",
]);

const TOKEN = /^cnry_[0-9A-Za-z]{4,40}$/;

/** `scheme://host[:port]` of an http(s) URL, or "" for anything else. */
export function originOf(url) {
  let u;
  try { u = new URL(String(url)); } catch { return ""; }
  return u.protocol === "http:" || u.protocol === "https:" ? u.origin : "";
}

/** The match pattern of a watched origin (a pattern has no port: every port of the
 * host matches, and the worker drops a frame whose origin is not watched). */
export function matchPattern(origin) {
  let u;
  try { u = new URL(origin); } catch { return ""; }
  if (u.protocol !== "http:" && u.protocol !== "https:") return "";
  return `${u.protocol}//${u.hostname}/*`;
}

/** The two registrations for `origins`, or none (§10.3): document_start, every
 * frame, gone with the browser session. */
export function registrations(origins) {
  const matches = [...new Set(origins.map(matchPattern).filter(Boolean))].sort();
  if (matches.length === 0) return [];
  const base = { matches, runAt: "document_start", allFrames: true, persistAcrossSessions: false };
  return [
    { id: SCRIPT_IDS.hooks, js: ["content/hooks.main.js"], world: "MAIN", ...base },
    { id: SCRIPT_IDS.relay, js: ["content/relay.js"], world: "ISOLATED", ...base },
  ];
}

/** `s`'s first `max` characters (code points), lone surrogates repaired. */
export function cutChars(s, max) {
  const chars = Array.from(toWellFormed(String(s ?? "")));
  return chars.length <= max ? chars.join("") : chars.slice(0, max).join("");
}

/** At most `max` characters of `text` around its first `token`, the token whole
 * (on character boundaries, lone surrogates repaired); "" without the token. */
export function cutAround(text, token, max = WATCH.snippet) {
  const chars = Array.from(toWellFormed(String(text ?? "")));
  const s = chars.join("");
  const at = s.indexOf(token);
  if (at < 0 || token.length > max) return "";
  if (chars.length <= max) return s;
  const start = Array.from(s.slice(0, at)).length;
  const len = token.length;
  const room = max - len;
  let from = Math.max(0, start - Math.floor(room / 2));
  const to = Math.min(chars.length, from + max);
  from = Math.max(0, to - max);
  return chars.slice(from, to).join("");
}

/** The MAIN world's detail, checked: `{sink, candidates: [{token, text}], stack}`,
 * or null (not a string, too long, not JSON, a sink HEXE does not know). */
export function parseRaw(raw) {
  if (typeof raw !== "string" || raw.length === 0 || raw.length > WATCH.raw) return null;
  let v;
  try { v = JSON.parse(raw); } catch { return null; }
  if (!v || typeof v !== "object" || !SINKS.includes(v.sink) || !Array.isArray(v.candidates)) return null;
  const candidates = [];
  for (const c of v.candidates.slice(0, WATCH.candidates)) {
    if (!c || typeof c.token !== "string" || typeof c.text !== "string" || !TOKEN.test(c.token)) continue;
    candidates.push({ token: c.token, text: c.text });
  }
  if (candidates.length === 0) return null;
  return { sink: v.sink, candidates, stack: typeof v.stack === "string" ? v.stack : "" };
}

/** The watchlist id `token` names, or "": the token itself, else the longest id it
 * starts with (the MAIN world's token pattern is greedy, so `cnry_<id>Profile` is one
 * candidate; the traffic matcher finds the id inside it, and so does this). */
export function matchId(token, ids) {
  if (ids.has(token)) return token;
  let best = "";
  for (const id of ids) {
    if (id.length > best.length && token.length > id.length && token.startsWith(id)) best = id;
  }
  return best;
}

/** The `canary.sighting` body for one matched candidate (§10.4); the URLs are
 * Chrome's (`sender`), never the page's words. Null when they are unusable. */
export function sightingBody(c, sink, stack, sender, now) {
  const url = sender && sender.tab && typeof sender.tab.url === "string" ? sender.tab.url : "";
  const frame = sender && typeof sender.url === "string" ? sender.url : "";
  if (!originOf(url) || !originOf(frame) || url.length > WATCH.url || frame.length > WATCH.url) return null;
  const snippet = cutAround(c.text, c.token);
  if (!snippet) return null;
  return { id: c.token, url, frame_url: frame, where: sink, snippet, stack: cutChars(stack, WATCH.stack), when_ms: Math.max(0, Math.floor(now)) };
}

/**
 * The watch state and its flow. `deps`: `call(verb, body)` (the bridge),
 * `register(scripts)` / `unregister(ids)` (chrome.scripting), `scopeOf(url)` (`{status}`
 * or null), `save(json)` (storage.session), `now()`.
 */
export class Watch {
  constructor(deps) {
    this.deps = { now: () => Date.now(), save: () => {}, byDefault: WATCH_BY_DEFAULT, ...deps };
    /** origin → in scope at the last check. */
    this.sites = new Map();
    /** Origins the user switched off (only consulted when watching by default). */
    this.off = new Set();
    this.generation = null;
    this.ids = new Set();
    this.seen = new Map();
    this.unknown = 0;
    this.dropped = 0;
    this.throttled = 0;
    /** origin → sightings throttled (its own budget was spent). */
    this.throttledBy = new Map();
    this.recent = new Map();
    /** origin → send times in the last second; "" holds every origin's. */
    this.sent = new Map();
    this.registered = "";
    this.scopeGeneration = null;
    this.busy = null;
  }

  /** Whether `url`'s origin is watched. */
  watching(url) {
    const o = originOf(url);
    return o !== "" && this.sites.has(o);
  }

  /** The popup's view: per watched origin its sightings and how many were
   * throttled; the unknown count. */
  summary() {
    const seen = {};
    const throttled = {};
    for (const o of this.sites.keys()) {
      seen[o] = this.seen.get(o) ?? 0;
      throttled[o] = this.throttledBy.get(o) ?? 0;
    }
    return { origins: [...this.sites.keys()], seen, throttled, unknown: this.unknown };
  }

  toJSON() {
    return { sites: [...this.sites.keys()], off: [...this.off] };
  }

  /** Watched sites from this session's storage (a restarted worker). */
  restore(v) {
    const sites = v && Array.isArray(v.sites) ? v.sites : [];
    for (const o of sites) if (typeof o === "string" && originOf(o) === o) this.sites.set(o, true);
    const off = v && Array.isArray(v.off) ? v.off : [];
    for (const o of off) if (typeof o === "string" && originOf(o) === o) this.off.add(o);
  }

  /** A tab navigated to `url` (its top frame). With watching on by default
   * (WATCH_BY_DEFAULT), an in-scope site the user did not switch off is watched from
   * now on; otherwise nothing happens. Never throws. */
  async noticeVisit(url) {
    if (!this.deps.byDefault) return false;
    const origin = originOf(url);
    if (!origin || this.off.has(origin) || this.sites.has(origin) || this.ids.size === 0) return false;
    try {
      const s = await this.deps.scopeOf(`${origin}/`);
      if (!(s && s.status === "in")) return false;
      this.sites.set(origin, true);
      this.deps.save(this.toJSON());
      await this.reconcile();
      return true;
    } catch {
      return false;
    }
  }

  /** Turns watching on or off for `origin` (the caller checked scope and canaries
   * before on); off always works. */
  async set(origin, on) {
    if (!originOf(origin)) return false;
    if (on) {
      this.sites.set(origin, true);
      this.off.delete(origin);
    } else {
      this.sites.delete(origin);
      if (this.deps.byDefault) this.off.add(origin);
    }
    this.deps.save(this.toJSON());
    await this.reconcile();
    return true;
  }

  /** HEXE's status moved: refetch the watchlist when its generation did, re-check
   * the watched sites' scope when the scope's did. Null status: not connected. */
  async onStatus(status) {
    if (!status) return;
    const caps = Array.isArray(status.capabilities) ? status.capabilities : [];
    if (!caps.includes("canary.watchlist")) return;
    const jobs = [];
    if (status.canary_generation !== this.generation) jobs.push(this.refreshList(status.canary_generation));
    if (status.scope_generation !== this.scopeGeneration) {
      this.scopeGeneration = status.scope_generation;
      jobs.push(this.recheckScope());
    }
    if (jobs.length === 0) return;
    await Promise.all(jobs);
    await this.reconcile();
  }

  async refreshList(generation) {
    try {
      const reply = await this.deps.call("canary.watchlist", {});
      const b = reply && reply.body;
      const ids = b && Array.isArray(b.ids) ? b.ids.filter((i) => typeof i === "string" && TOKEN.test(i)) : [];
      this.ids = new Set(ids.slice(0, WATCH.watchlist));
      this.generation = b && Number.isSafeInteger(b.generation) ? b.generation : generation;
    } catch {
      this.ids = new Set();
      this.generation = null;
    }
  }

  async recheckScope() {
    for (const o of [...this.sites.keys()]) {
      const s = await this.deps.scopeOf(`${o}/`);
      this.sites.set(o, !!(s && s.status === "in"));
    }
  }

  /** The registrations for the watched sites in scope, while a canary is active. */
  async reconcile() {
    const origins = this.ids.size > 0 ? [...this.sites].filter(([, inScope]) => inScope).map(([o]) => o) : [];
    const want = registrations(origins);
    const key = JSON.stringify(want);
    if (key === this.registered) return;
    try {
      await this.deps.unregister([SCRIPT_IDS.hooks, SCRIPT_IDS.relay]);
    } catch {
      // None were registered.
    }
    if (want.length > 0) await this.deps.register(want);
    this.registered = key;
  }

  /** A `canary.sighting` from a content script (the Gate admitted it): what became
   * of each candidate. Never throws. */
  async report(m, sender) {
    const out = [];
    const frame = originOf(sender && sender.url);
    if (!frame || !this.sites.get(frame) || !(sender && sender.tab)) {
      this.dropped += 1;
      return ["dropped"];
    }
    const parsed = parseRaw(m && m.raw);
    if (!parsed) {
      this.dropped += 1;
      return ["dropped"];
    }
    const now = this.deps.now();
    for (const found of parsed.candidates) {
      const id = matchId(found.token, this.ids);
      if (!id) {
        this.unknown += 1;
        out.push("unknown");
        continue;
      }
      const c = { token: id, text: found.text };
      const body = sightingBody(c, parsed.sink, parsed.stack, sender, now);
      if (!body) { this.dropped += 1; out.push("dropped"); continue; }
      const key = `${body.id}\n${body.where}\n${body.frame_url}\n${body.snippet}`;
      const last = this.recent.get(key);
      if (last !== undefined && now - last < WATCH.foldMs) { out.push("folded"); continue; }
      if (!this.admit(frame, now)) {
        this.throttled += 1;
        this.throttledBy.set(frame, (this.throttledBy.get(frame) ?? 0) + 1);
        out.push("throttled");
        continue;
      }
      this.remember(key, now);
      out.push(await this.send(body, frame));
    }
    return out;
  }

  /** Spends one of `origin`'s sends this second (and one of everyone's); false
   * when its own budget, or the backstop, is spent. One origin's flood only
   * spends its own budget. */
  admit(origin, now) {
    const recent = (o) => (this.sent.get(o) ?? []).filter((t) => now - t < 1000);
    const mine = recent(origin);
    const all = recent("");
    for (const [o, times] of this.sent) {
      if (o !== origin && o !== "" && times.every((t) => now - t >= 1000)) this.sent.delete(o);
    }
    this.sent.set(origin, mine);
    this.sent.set("", all);
    if (mine.length >= WATCH.perSecond || all.length >= WATCH.perSecondAll) return false;
    mine.push(now);
    all.push(now);
    return true;
  }

  remember(key, now) {
    this.recent.set(key, now);
    if (this.recent.size <= WATCH.recent) return;
    for (const [k, t] of this.recent) {
      if (now - t >= WATCH.foldMs || this.recent.size > WATCH.recent) this.recent.delete(k);
      if (this.recent.size <= WATCH.recent / 2) break;
    }
  }

  async send(body, origin) {
    try {
      const reply = await this.deps.call("canary.sighting", body);
      if (reply && reply.type === "unknown_id") {
        this.unknown += 1;
        return "unknown";
      }
      if (reply && reply.body && reply.body.new === true) this.seen.set(origin, (this.seen.get(origin) ?? 0) + 1);
      return "sent";
    } catch {
      this.dropped += 1;
      return "refused";
    }
  }
}
