// Watch canaries, the worker and the menu row (docs/ux/hexglass.md §10, BX7).
import { test } from "node:test";
import assert from "node:assert/strict";
import * as w from "../background/watch.js";
import * as m from "../ui/menu_model.js";
import { CONTROL_TYPES, Gate } from "../background/origin.js";

const ID = "cnry_7fQ2xZabcd";
const OTHER = "cnry_unknown99";
const EXT = "abcdefghijklmnopabcdefghijklmnop";
const sender = (url = "https://shop.example/profile", tab = "https://shop.example/profile") => ({ id: EXT, tab: { id: 3, url: tab }, url, frameId: 0 });
const raw = (sink, candidates, stack = "at render (https://shop.example/app.js:1:1)") => JSON.stringify({ v: 1, sink, candidates, stack });

function rig({ ids = [ID], inScope = true, byDefault } = {}) {
  const calls = [];
  const regs = [];
  let clock = 1_000_000;
  const watch = new w.Watch({
    call: async (verb, body) => {
      calls.push({ verb, body });
      if (verb === "canary.watchlist") return { type: "ok", body: { generation: 4, ids } };
      if (verb === "canary.sighting") {
        if (!ids.includes(body.id)) return { type: "unknown_id", body: { dropped: 1 } };
        return { type: "recorded", body: { sighting: 1, new: true, page: null } };
      }
      throw Object.assign(new Error("no"), { code: "unknown_type" });
    },
    register: async (s) => { regs.push(["register", s]); },
    unregister: async (s) => { regs.push(["unregister", s]); },
    scopeOf: async (url) => ({ status: (typeof inScope === "function" ? inScope(url) : inScope) ? "in" : "out" }),
    now: () => clock,
    ...(byDefault === undefined ? {} : { byDefault }),
  });
  return { watch, calls, regs, tick: (ms) => { clock += ms; } };
}

const status = (over = {}) => ({ capabilities: ["canary.watchlist", "canary.sighting"], canary_generation: 4, scope_generation: 1, canaries: 1, ...over });

test("the Gate admits only canary.sighting from a content script; control verbs are dropped and counted", () => {
  const gate = new Gate(EXT);
  assert.equal(gate.admit("canary.sighting", sender()), true);
  for (const verb of CONTROL_TYPES) assert.equal(gate.admit(verb, sender()), false, verb);
  assert.equal(gate.admit("canary.watchlist", sender()), false);
  assert.equal(gate.dropped, CONTROL_TYPES.length + 1);
});

test("registration patterns: per host, no port, both worlds, not persisted", () => {
  assert.equal(w.matchPattern("https://shop.example:8443"), "https://shop.example/*");
  assert.equal(w.matchPattern("http://[::1]:8080"), "http://[::1]/*");
  assert.equal(w.matchPattern("file:///x"), "");
  assert.deepEqual(w.registrations([]), []);
  const r = w.registrations(["https://b.example", "https://a.example:1", "https://a.example"]);
  assert.equal(r.length, 2);
  assert.deepEqual(r[0].matches, ["https://a.example/*", "https://b.example/*"]);
  assert.equal(r[0].world, "MAIN");
  assert.deepEqual(r[0].js, ["content/hooks.main.js"]);
  assert.equal(r[1].world, "ISOLATED");
  assert.deepEqual(r[1].js, ["content/relay.js"]);
  for (const s of r) {
    assert.equal(s.runAt, "document_start");
    assert.equal(s.allFrames, true);
    assert.equal(s.persistAcrossSessions, false);
  }
});

test("nothing is registered by default; on, off, the scope and the watchlist reconcile", async () => {
  const { watch, regs } = rig();
  await watch.reconcile();
  assert.ok(regs.every(([k]) => k !== "register"), "no default registration");
  await watch.onStatus(status());
  assert.ok(regs.every(([k]) => k !== "register"), "a watchlist alone registers nothing");
  await watch.set("https://shop.example", true);
  const last = regs.at(-1);
  assert.equal(last[0], "register");
  assert.deepEqual(last[1][0].matches, ["https://shop.example/*"]);
  assert.equal(watch.watching("https://shop.example/a"), true);
  assert.equal(watch.watching("https://shop.example:444/a"), false);
  // Off: unregistered, nothing registered again.
  regs.length = 0;
  await watch.set("https://shop.example", false);
  assert.deepEqual(regs, [["unregister", [w.SCRIPT_IDS.hooks, w.SCRIPT_IDS.relay]]]);
});

test("the site leaving the scope or no active canary removes the scripts", async () => {
  const r = rig();
  await r.watch.onStatus(status());
  await r.watch.set("https://shop.example", true);
  // The scope moved and the site is out now.
  const out = rig({ inScope: false });
  out.watch.ids = r.watch.ids;
  out.watch.generation = 4;
  await out.watch.set("https://shop.example", true);
  out.regs.length = 0;
  await out.watch.onStatus(status({ scope_generation: 2 }));
  assert.deepEqual(out.regs.at(-1)[0], "unregister");
  assert.ok(out.regs.every(([k]) => k !== "register"));
  // No canary left.
  const none = rig({ ids: [] });
  await none.watch.set("https://shop.example", true);
  await none.watch.onStatus(status({ canary_generation: 9 }));
  assert.ok(none.regs.every(([k]) => k !== "register"));
});

test("a sighting: matched against the watchlist, URLs from Chrome, sent once", async () => {
  const { watch, calls } = rig();
  await watch.onStatus(status());
  await watch.set("https://shop.example", true);
  const got = await watch.report({ type: "canary.sighting", raw: raw("innerHTML", [{ token: ID, text: `<b>${ID}</b>` }]) }, sender("https://shop.example/frame", "https://shop.example/top"));
  assert.deepEqual(got, ["sent"]);
  const sent = calls.filter((c) => c.verb === "canary.sighting");
  assert.equal(sent.length, 1);
  assert.equal(sent[0].body.id, ID);
  assert.equal(sent[0].body.url, "https://shop.example/top");
  assert.equal(sent[0].body.frame_url, "https://shop.example/frame");
  assert.equal(sent[0].body.where, "innerHTML");
  assert.equal(sent[0].body.snippet, `<b>${ID}</b>`);
  assert.equal(sent[0].body.when_ms, 1_000_000);
  assert.deepEqual(watch.summary().seen, { "https://shop.example": 1 });
});

test("unknown ids are dropped and counted, never sent; HEXE's unknown_id is counted too", async () => {
  const { watch, calls } = rig();
  await watch.onStatus(status());
  await watch.set("https://shop.example", true);
  const got = await watch.report({ raw: raw("innerHTML", [{ token: OTHER, text: OTHER }]) }, sender());
  assert.deepEqual(got, ["unknown"]);
  assert.equal(calls.filter((c) => c.verb === "canary.sighting").length, 0);
  assert.equal(watch.unknown, 1);
  // The watchlist moved under the worker: HEXE answers unknown_id.
  watch.ids.add(OTHER);
  assert.deepEqual(await watch.report({ raw: raw("innerHTML", [{ token: OTHER, text: OTHER }]) }, sender()), ["unknown"]);
  assert.equal(watch.unknown, 2);
});

test("frames off a watched in-scope site and malformed details are dropped and counted", async () => {
  const { watch, calls } = rig();
  await watch.onStatus(status());
  await watch.set("https://shop.example", true);
  const body = { raw: raw("innerHTML", [{ token: ID, text: ID }]) };
  assert.deepEqual(await watch.report(body, sender("https://evil.example/")), ["dropped"]);
  assert.deepEqual(await watch.report(body, sender("https://shop.example:8443/")), ["dropped"]);
  assert.deepEqual(await watch.report(body, { id: EXT, url: "https://shop.example/" }), ["dropped"]);
  for (const bad of [{}, { raw: 7 }, { raw: "{" }, { raw: "x".repeat(16 * 1024 + 1) },
    { raw: raw("eval", [{ token: ID, text: ID }]) }, { raw: raw("innerHTML", [{ token: "cnry_", text: "cnry_" }]) },
    { raw: raw("innerHTML", "nope") }]) {
    assert.deepEqual(await watch.report(bad, sender()), ["dropped"], JSON.stringify(bad).slice(0, 60));
  }
  assert.equal(calls.filter((c) => c.verb === "canary.sighting").length, 0);
  assert.equal(watch.dropped, 10);
  // The page's own URL never wins: a frame of the watched site in a tab whose URL
  // is not http(s) is dropped.
  assert.deepEqual(await watch.report(body, sender("https://shop.example/", "chrome://newtab/")), ["dropped"]);
});

test("caps on character boundaries, the token kept, lone surrogates repaired", () => {
  const astral = "😀";
  const text = `${astral.repeat(400)}${ID}${astral.repeat(400)}`;
  const s = w.cutAround(text, ID);
  assert.equal(Array.from(s).length, 512);
  assert.ok(s.includes(ID));
  assert.ok(s.isWellFormed());
  // A lone surrogate the page wrote becomes U+FFFD.
  const lone = w.cutAround(`\ud800${ID}`, ID);
  assert.equal(lone, `\ufffd${ID}`);
  // The token at the very end and at the very start.
  assert.ok(w.cutAround(`${"a".repeat(2000)}${ID}`, ID).endsWith(ID));
  assert.ok(w.cutAround(`${ID}${"a".repeat(2000)}`, ID).startsWith(ID));
  assert.equal(w.cutAround("no token", ID), "");
  const stack = w.cutChars(`${astral.repeat(3000)}\udc00`, 2048);
  assert.equal(Array.from(stack).length, 2048);
  assert.ok(stack.isWellFormed());
  assert.ok(w.cutChars(`ab\udc00`, 2048).isWellFormed());
});

test("repeats fold for 30 s; at most 5 a second leave", async () => {
  const { watch, calls, tick } = rig();
  await watch.onStatus(status());
  await watch.set("https://shop.example", true);
  const one = { raw: raw("innerHTML", [{ token: ID, text: `a ${ID}` }]) };
  assert.deepEqual(await watch.report(one, sender()), ["sent"]);
  assert.deepEqual(await watch.report(one, sender()), ["folded"]);
  tick(30_000);
  assert.deepEqual(await watch.report(one, sender()), ["sent"]);
  const sent = () => calls.filter((c) => c.verb === "canary.sighting").length;
  assert.equal(sent(), 2);
  tick(2_000);
  const results = [];
  for (let i = 0; i < 8; i += 1) {
    results.push(...(await watch.report({ raw: raw("innerHTML", [{ token: ID, text: `${i} ${ID}` }]) }, sender())));
  }
  assert.equal(results.filter((r) => r === "sent").length, 5);
  assert.equal(results.filter((r) => r === "throttled").length, 3);
  assert.equal(watch.throttled, 3);
  tick(1_000);
  assert.deepEqual(await watch.report({ raw: raw("innerHTML", [{ token: ID, text: `late ${ID}` }]) }, sender()), ["sent"]);
});

test("a flooding site spends only its own budget: another site's sightings still leave", async () => {
  const { watch, calls } = rig();
  await watch.onStatus(status());
  await watch.set("https://evil.example", true);
  await watch.set("https://shop.example", true);
  const evil = sender("https://evil.example/", "https://evil.example/");
  const results = [];
  for (let i = 0; i < 200; i += 1) {
    results.push(...(await watch.report({ raw: raw("innerHTML", [{ token: ID, text: `${ID}${i}` }]) }, evil)));
  }
  assert.equal(results.filter((r) => r === "sent").length, w.WATCH.perSecond);
  // Same instant: the other site still has its whole budget.
  for (let i = 0; i < w.WATCH.perSecond; i += 1) {
    assert.deepEqual(await watch.report({ raw: raw("innerHTML", [{ token: ID, text: `real ${i} ${ID}` }]) }, sender()), ["sent"]);
  }
  const sent = calls.filter((c) => c.verb === "canary.sighting");
  assert.equal(sent.filter((c) => c.body.url.startsWith("https://shop.example")).length, w.WATCH.perSecond);
  const sum = watch.summary();
  assert.equal(sum.throttled["https://evil.example"], 200 - w.WATCH.perSecond, "counted per origin");
  assert.equal(sum.throttled["https://shop.example"], 0);
});

test("a greedy candidate is matched to the watchlist id it starts with; the list stays in the worker", async () => {
  const { watch, calls } = rig();
  await watch.onStatus(status());
  await watch.set("https://shop.example", true);
  const greedy = `${ID}Profile`;
  assert.equal(w.matchId(greedy, new Set([ID])), ID);
  assert.equal(w.matchId(ID, new Set([ID])), ID);
  assert.equal(w.matchId("cnry_7fQ2", new Set([ID])), "", "a shorter token is no id");
  assert.equal(w.matchId("cnry_7fQ2xZabcdXYZ", new Set(["cnry_7fQ2", ID])), ID, "the longest id wins");
  const out = await watch.report({ raw: raw("innerHTML", [{ token: greedy, text: `<b>${greedy}</b>` }]) }, sender());
  assert.deepEqual(out, ["sent"]);
  const body = calls.filter((c) => c.verb === "canary.sighting").at(-1).body;
  assert.equal(body.id, ID);
  assert.ok(body.snippet.includes(ID));
  assert.deepEqual(await watch.report({ raw: raw("innerHTML", [{ token: "cnry_zzzzzzzzzzProfile", text: "cnry_zzzzzzzzzzProfile" }]) }, sender()), ["unknown"]);
});

test("watching by default is one switch: off, a visit watches nothing; on, in-scope visits are watched until switched off", async () => {
  assert.equal(w.WATCH_BY_DEFAULT, true, "on by default in scope (user, 2026-12-19; decisions.md BX7)");
  const off = rig({ byDefault: false });
  await off.watch.onStatus(status());
  assert.equal(await off.watch.noticeVisit("https://shop.example/a"), false);
  assert.ok(off.regs.every(([k]) => k !== "register"), "nothing registered by default");

  const on = rig({ byDefault: true, inScope: (url) => url.startsWith("https://shop.example") });
  assert.equal(await on.watch.noticeVisit("https://shop.example/a"), false, "no active canary: nothing");
  await on.watch.onStatus(status());
  assert.equal(await on.watch.noticeVisit("https://other.example/"), false, "out of scope");
  assert.equal(await on.watch.noticeVisit("https://shop.example/a"), true);
  assert.deepEqual(on.regs.at(-1)[1][0].matches, ["https://shop.example/*"]);
  await on.watch.set("https://shop.example", false);
  assert.equal(await on.watch.noticeVisit("https://shop.example/b"), false, "the user's off sticks");
  assert.equal(on.watch.watching("https://shop.example/b"), false);
  // The off list survives a worker restart.
  const again = rig({ byDefault: true });
  again.watch.restore(on.watch.toJSON());
  await again.watch.onStatus(status());
  assert.equal(await again.watch.noticeVisit("https://shop.example/c"), false);
});

test("a sighting body stays far under the 1 MiB frame", async () => {
  const { watch, calls } = rig();
  await watch.onStatus(status());
  await watch.set("https://shop.example", true);
  const big = `${"<".repeat(7_000)}${ID}`;
  await watch.report({ raw: raw("innerHTML", [{ token: ID, text: big }], "s".repeat(8_000)) }, sender());
  const body = calls.find((c) => c.verb === "canary.sighting").body;
  assert.ok(new TextEncoder().encode(JSON.stringify(body)).length < 20 * 1024);
});

test("watched sites survive a worker restart, never a browser restart", () => {
  const { watch } = rig();
  watch.restore({ sites: ["https://shop.example", "javascript:alert(1)", 7, "https://a.example/path"], off: ["https://b.example", "x"] });
  assert.deepEqual(watch.toJSON(), { sites: ["https://shop.example"], off: ["https://b.example"] });
});

test("the Watch row: detail, reasons, footer (§10.1)", () => {
  const row = m.ROWS.find((r) => r.id === "watch");
  assert.equal(row.cap, "canary.sighting");
  assert.equal(m.PHASE.watch, undefined);
  const up = { phase: "up", noProject: false, page: "web", capabilities: ["canary.sighting"], scope: { status: "in" }, canaries: 1 };
  assert.equal(m.rowReason(row, up), null);
  assert.equal(m.rowReason(row, { ...up, scope: { status: "out" } }), "out of scope");
  assert.equal(m.rowReason(row, { ...up, canaries: 0 }), "no canaries");
  assert.equal(m.rowReason(row, { ...up, capabilities: [] }), "not yet · later");
  // A watched site can always be switched off.
  assert.equal(m.rowReason(row, { ...up, scope: { status: "out" }, canaries: 0, watch: { on: true } }), null);
  assert.equal(m.rowReason(row, { ...up, phase: "down", watch: { on: true } }), "not connected");
  const sum = { origins: ["https://shop.example"], seen: { "https://shop.example": 2 }, unknown: 1 };
  assert.deepEqual(m.watchOf(sum, "https://shop.example/x"), { on: true, seen: 2, throttled: 0, unknown: 1 });
  assert.deepEqual(m.watchOf(sum, "https://other.example/"), { on: false, seen: 0, throttled: 0, unknown: 1 });
  assert.deepEqual(m.watchOf(null, "chrome://x"), { on: false, seen: 0, throttled: 0, unknown: 0 });
  assert.equal(m.watchDetail({ on: false }), "off");
  assert.equal(m.watchDetail({ on: true, seen: 0, unknown: 0 }), "on · this site");
  assert.equal(m.watchDetail({ on: true, seen: 2, unknown: 0 }), "on · 2 seen");
  // QA-3050: the detail fits the popup's column; the tooltip has the breakdown.
  assert.equal(m.watchDetail({ on: true, seen: 2, unknown: 1 }), "2 seen · 1 dropped");
  assert.equal(m.watchDetail({ on: true, seen: 2, throttled: 40, unknown: 1 }), "2 seen · 41 dropped");
  assert.equal(m.watchDetail({ on: true, seen: 0, unknown: 3 }), "on · 3 dropped");
  assert.equal(m.watchDetail({ on: true, seen: 123456, throttled: 99999, unknown: 1 }), "999+ seen · 999+ dropped");
  for (const w of [{ on: true, seen: 123456, throttled: 99999, unknown: 1 }, { on: true, seen: 0 }, { on: false }]) {
    assert.ok(m.watchDetail(w).length <= 24, m.watchDetail(w));
  }
  assert.equal(m.watchTitle({ on: true, seen: 2, throttled: 40, unknown: 1 }), "on · 2 seen · 40 throttled · 1 unknown dropped");
  assert.equal(m.watchTitle({ on: false }), "");
  assert.equal(m.rowDetail(row, {}, "h", null, null, null, { on: true, seen: 2, throttled: 0, unknown: 1 }).title, "on · 2 seen · 1 unknown dropped");
  assert.deepEqual(m.watchOf({ origins: ["https://shop.example"], seen: {}, throttled: { "https://shop.example": 40 } }, "https://shop.example/").throttled, 40);
  assert.deepEqual(m.rowDetail(row, {}, "shop.example", null, null, null, { on: false }), { text: "off", zero: true, title: "" });
  assert.equal(m.watchText({ on: true }, "shop.example"), "Watching shop.example · reload the page to watch it from its start");
  assert.equal(m.watchText({ on: false }, "shop.example"), "Not watching shop.example");
  assert.match(m.errorText("no_canaries"), /no active canary/);
});
