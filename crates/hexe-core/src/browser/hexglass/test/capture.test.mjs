// Capture state (docs/ux/hexglass.md §9, BX6): the body builder, the token pick, the
// page reader, the texts, the Capture row and context items, and R3-1.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import * as c from "../background/capture.js";
import * as m from "../ui/menu_model.js";
import { CONTROL_TYPES, Gate, POPUP_VERBS } from "../background/origin.js";

const sha = (s) => createHash("sha256").update(s, "utf8").digest("hex");
const JWT = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2ln";

const cookies = [
  { name: "sid", value: "s3cr3t", httpOnly: true, secure: true },
  { name: "sid", value: "other-path", httpOnly: false },
  { name: "bad;name", value: "x" },
  { name: "theme", value: "dark" },
];
const page = {
  url: "https://shop.example/cart",
  local: [{ key: "token", value: JWT }, { key: "", value: "x" }, { key: "big", value: "a".repeat(20_000) }],
  session: [{ key: "step", value: "2" }],
  endpoints: [
    { url: "https://shop.example/api/orders", how: "fetch" },
    { url: "javascript:alert(1)", how: "link" },
    { url: "https://shop.example/x", how: "beacon" },
    { url: `https://shop.example/${"a".repeat(3000)}`, how: "link" },
  ],
};

test("keys and digests: no value leaves without the second choice (D4)", async () => {
  const b = await c.captureBody({ pageUrl: "https://shop.example/cart#top", values: false, cookies, page });
  assert.equal(b.origin, "https://shop.example");
  assert.equal(b.page_url, "https://shop.example/cart");
  assert.equal(b.values, false);
  assert.deepEqual(b.cookies.map((k) => k.name), ["sid", "theme"], "first of a name; bad names dropped");
  assert.deepEqual(b.cookies[0], { name: "sid", size: 6, sha256: sha("s3cr3t"), http_only: true, secure: true });
  assert.deepEqual(b.storage.local.map((k) => k.key), ["token", "big"]);
  assert.equal(b.storage.local[0].jwt, true);
  assert.equal(b.storage.local[0].sha256, sha(JWT));
  assert.equal(b.storage.local[1].size, 20_000);
  assert.equal(b.storage.session[0].jwt, false);
  assert.ok(!JSON.stringify(b).includes("s3cr3t") && !JSON.stringify(b).includes(JWT), "no value");
  assert.doesNotMatch(JSON.stringify(b), /"value(_omitted)?"/, "no value field at all");
  assert.deepEqual(b.endpoints, [{ url: "https://shop.example/api/orders", how: "fetch" }]);
});

test("also values: kept within their caps, a longer one omitted (§9.1)", async () => {
  const b = await c.captureBody({ pageUrl: "https://shop.example/", values: true, cookies, page });
  assert.equal(b.values, true);
  assert.equal(b.cookies[0].value, "s3cr3t");
  assert.equal(b.storage.local[0].value, JWT);
  assert.equal(b.storage.local[1].value, undefined);
  assert.equal(b.storage.local[1].value_omitted, true);
  // The total cap: past 256 KiB the rest is omitted, never sent.
  const many = { local: Array.from({ length: 20 }, (_, i) => ({ key: `k${i}`, value: "v".repeat(16_000) })) };
  const t = await c.captureBody({ pageUrl: "https://shop.example/", values: true, cookies: [], page: many });
  const kept = t.storage.local.filter((k) => typeof k.value === "string").reduce((n, k) => n + k.value.length, 0);
  assert.ok(kept <= c.CAPS.valuesTotal, String(kept));
  assert.ok(t.storage.local.some((k) => k.value_omitted));
});

test("caps and hostile input hold", async () => {
  const lots = Array.from({ length: 200 }, (_, i) => ({ name: `c${i}`, value: "v" }));
  const b = await c.captureBody({ pageUrl: "http://[::1]:8080/", values: false, cookies: lots, page: { local: "nope", endpoints: [null, 3, { url: 5 }] } });
  assert.equal(b.origin, "http://[::1]:8080");
  assert.equal(b.cookies.length, c.CAPS.cookies);
  assert.deepEqual(b.storage, { local: [], session: [] });
  assert.deepEqual(b.endpoints, []);
  assert.equal(await c.captureBody({ pageUrl: "chrome://settings", values: false, cookies: [], page: {} }), null);
});

test("JWT shape: three base64url segments starting eyJ, Bearer skipped", () => {
  assert.equal(c.jwtShaped(JWT), true);
  assert.equal(c.jwtShaped(`Bearer ${JWT}`), true);
  assert.equal(c.jwtShaped("eyJhbGciOiJub25lIn0.e30."), true);
  for (const v of ["", "abc", "eyJ.a", "a.b.c", "eyJa.b.c.d", `${JWT} `, null]) assert.equal(c.jwtShaped(v), false, String(v));
});

test("Save as credential picks one token (§9.5)", () => {
  assert.deepEqual(c.pickToken(cookies, page), { from: "local", name: "token", value: JWT });
  const jarJwt = [{ name: "a", value: "x" }, { name: "auth", value: JWT }];
  assert.deepEqual(c.pickToken(jarJwt, { local: [{ key: "x", value: "y" }] }), { from: "cookie", name: "auth", value: JWT });
  assert.deepEqual(c.pickToken([{ name: "SESSIONID", value: "0123456789" }], {}), { from: "cookie", name: "SESSIONID", value: "0123456789" });
  assert.equal(c.pickToken([{ name: "sid", value: "short" }], {}), null, "under 8 characters");
  assert.equal(c.pickToken([{ name: "theme", value: "dark-and-long" }], {}), null);
  assert.equal(c.pickToken([{ name: "token", value: "a\nlong-token" }], {}), null, "no control characters");
  assert.equal(c.pickToken([{ name: "token", value: "t".repeat(3000) }], {}), null, "longer than the form holds");
  assert.deepEqual(c.offerBody("https://shop.example/x#y", { from: "local", name: "token", value: JWT }),
    { origin: "https://shop.example", page_url: "https://shop.example/x", from: "local", name: "token", value: JWT });
  assert.equal(c.offerBody("about:blank", { from: "local", name: "t", value: "v" }), null);
  assert.equal(c.offerBody("https://shop.example/", null), null);
});

test("the footer texts (§9.6)", () => {
  assert.equal(c.capturedText({ cookies: 3, storage_keys: 4, endpoints: 12, dropped_out_of_scope: 2, values: false }),
    "Captured · 3 cookies · 4 keys · 12 endpoints · 2 out of scope");
  assert.equal(c.capturedText({ cookies: 1, storage_keys: 1, endpoints: 1, dropped_out_of_scope: 0, values: true }),
    "Captured with values · 1 cookie · 1 key · 1 endpoint");
  assert.equal(c.capturedText(null), "Captured · 0 cookies · 0 keys · 0 endpoints");
  assert.equal(m.errorText("no_token"), "! no token on this page");
  assert.equal(m.errorText("unreadable"), "! could not read this page");
  assert.equal(m.errorText("out_of_scope"), "! out of scope · add the host first");
  assert.deepEqual(c.CAPTURE_CHOICES.map((x) => x.mode), ["digests", "values", "credential"]);
  assert.equal(c.verbOf("credential"), "credential.offer");
  assert.equal(c.verbOf("values"), "capture.state");
});

test("the page reader runs on its own and reads only http(s) endpoints", () => {
  // A minimal DOM: the reader uses nothing outside itself (executeScript's rule).
  const store = (o) => ({ length: Object.keys(o).length, key: (i) => Object.keys(o)[i], getItem: (k) => o[k] });
  class HTMLFormElement {}
  Object.defineProperty(HTMLFormElement.prototype, "action", { get() { return this._action; } });
  const form = Object.assign(new HTMLFormElement(), { _action: "https://shop.example/login" });
  // A field named `action` would shadow form.action: the prototype getter is used.
  Object.defineProperty(form, "action", { value: { name: "action" } });
  const g = globalThis;
  const saved = { location: g.location, window: g.window, document: g.document, performance: g.performance, HTMLFormElement: g.HTMLFormElement, Document: g.Document };
  try {
    g.location = { href: "https://shop.example/cart#x" };
    g.window = { localStorage: store({ token: JWT }), get sessionStorage() { throw new Error("blocked"); } };
    g.Document = fakeDocument();
    g.document = Object.assign(new g.Document(), {
      _forms: [form],
      _links: [{ href: "https://shop.example/about" }, { href: "mailto:a@b" }, { href: "https://shop.example/about" }],
    });
    Object.defineProperty(g, "performance", { value: { getEntriesByType: () => [
      { initiatorType: "fetch", name: "https://shop.example/api/orders" },
      { initiatorType: "xmlhttprequest", name: "https://shop.example/api/cart" },
      { initiatorType: "img", name: "https://shop.example/a.png" },
    ] }, configurable: true, writable: true });
    g.HTMLFormElement = HTMLFormElement;
    const fn = new Function(`return (${c.readPage.toString()})`)();
    const out = fn(128, 512);
    assert.equal(out.url, "https://shop.example/cart#x");
    assert.deepEqual(out.local, [{ key: "token", value: JWT }]);
    assert.deepEqual(out.session, []);
    assert.deepEqual(out.endpoints, [
      { url: "https://shop.example/cart", how: "page" },
      { url: "https://shop.example/api/orders", how: "fetch" },
      { url: "https://shop.example/api/cart", how: "xhr" },
      { url: "https://shop.example/login", how: "form" },
      { url: "https://shop.example/about", how: "link" },
    ]);
    assert.equal(fn(128, 2).endpoints.length, 2, "capped");
  } finally {
    restore(saved);
  }
});

/** A Document class as the browser's: `forms` a prototype getter, `querySelectorAll` a
 * prototype method (what a named element can shadow on the instance, never here). */
function fakeDocument() {
  class Document {}
  Object.defineProperty(Document.prototype, "forms", { get() { return this._forms; }, configurable: true });
  Document.prototype.querySelectorAll = function querySelectorAll(sel) {
    assert.equal(sel, "a[href], area[href]");
    return this._links;
  };
  return Document;
}

function restore(saved) {
  for (const [k, v] of Object.entries(saved)) {
    Object.defineProperty(globalThis, k, { value: v, configurable: true, writable: true });
  }
}

test("a clobbered document cannot deny the read (BX6 review)", () => {
  // `<img name="querySelectorAll">` and `<img name="forms">`: the document's own
  // named properties shadow its methods; the reader calls Document.prototype's.
  class HTMLFormElement {}
  Object.defineProperty(HTMLFormElement.prototype, "action", { get() { return this._action; } });
  const form = Object.assign(new HTMLFormElement(), { _action: "/login" });
  const g = globalThis;
  const saved = { location: g.location, window: g.window, document: g.document, performance: g.performance, HTMLFormElement: g.HTMLFormElement, Document: g.Document };
  try {
    g.location = { href: "https://shop.example/" };
    g.window = { localStorage: { length: 1, key: () => "k", getItem: () => "v" }, sessionStorage: { length: 0 } };
    g.Document = fakeDocument();
    const img = { tagName: "IMG" };
    g.document = Object.assign(new g.Document(), { _forms: [form], _links: [{ href: "/a" }] });
    Object.defineProperty(g.document, "querySelectorAll", { value: img });
    Object.defineProperty(g.document, "forms", { value: img });
    Object.defineProperty(g, "performance", { value: { getEntriesByType: () => { throw new Error("clobbered"); } }, configurable: true, writable: true });
    g.HTMLFormElement = HTMLFormElement;
    const fn = new Function(`return (${c.readPage.toString()})`)();
    const out = fn(128, 512);
    assert.deepEqual(out.local, [{ key: "k", value: "v" }]);
    assert.deepEqual(out.endpoints.map((e) => [e.how, e.url]), [
      ["page", "https://shop.example/"],
      ["form", "https://shop.example/login"],
      ["link", "https://shop.example/a"],
    ]);
    // Even a throw the reader did not foresee is no throw out of it.
    g.Document = class {};
    const partial = fn(128, 512);
    assert.equal(partial.url, "https://shop.example/");
    assert.equal(partial.endpoints.length, 1);
  } finally {
    restore(saved);
  }
});

/** The browser's pieces for `runCapture`, recording what was asked. */
function browser({ frames, read, scope = { status: "in" }, reply = { type: "recorded", body: { cookies: 0 } } } = {}) {
  const log = { sent: [], scopeAsked: [], readTarget: null, cookiesFor: null };
  const deps = {
    frames: async () => frames ?? [{ frameId: 0, url: "https://shop.example/cart", documentId: "DOC0" }],
    tab: async () => ({ id: 7, url: "https://shop.example/cart" }),
    scopeOf: async (url) => { log.scopeAsked.push(url); return scope; },
    read: async (target) => { log.readTarget = target; return typeof read === "function" ? read() : (read ?? { url: "https://shop.example/cart", local: [{ key: "token", value: JWT }], session: [], endpoints: [] }); },
    cookies: async (url) => { log.cookiesFor = url; return [{ name: "sid", value: "s3cr3t" }]; },
    call: async (verb, body) => { log.sent.push({ verb, body }); return reply; },
  };
  return { deps, log };
}

test("a frame that navigated between the scope check and the read is refused (BX6 review, D4)", async () => {
  // An in-scope iframe that redirected to another host during the round trip.
  for (const mode of c.MODES) {
    const { deps, log } = browser({
      frames: [{ frameId: 3, url: "https://shop.example/embed", documentId: "DOC3" }],
      read: { url: "https://evil.example/", local: [{ key: "token", value: JWT }], session: [], endpoints: [] },
    });
    assert.deepEqual(await c.runCapture(deps, 7, 3, mode), { ok: false, code: "navigated" }, mode);
    assert.deepEqual(log.scopeAsked, ["https://shop.example/embed"]);
    assert.deepEqual(log.sent, [], "nothing recorded");
    assert.equal(log.cookiesFor, null, "no cookie read either");
    assert.deepEqual(log.readTarget, { tabId: 7, documentIds: ["DOC3"] }, "only the checked document");
  }
  // A read that returned nothing usable is refused the same way.
  for (const read of [null, {}, { url: 5 }, { url: "about:blank" }]) {
    const { deps, log } = browser({ read: () => read });
    assert.equal((await c.runCapture(deps, 7, 0, "values")).code, "navigated");
    assert.deepEqual(log.sent, []);
  }
  // Without a documentId (Firefox) the frame id is the target.
  const { deps, log } = browser({ frames: [{ frameId: 0, url: "https://shop.example/cart" }] });
  const r = await c.runCapture(deps, 7, 0, "digests");
  assert.equal(r.ok, true);
  assert.deepEqual(log.readTarget, { tabId: 7, frameIds: [0] });
});

test("the body carries the URL actually read; out of scope reads nothing", async () => {
  // Same origin, another path since the check: sent with the read URL (HEXE checks it).
  const { deps, log } = browser({ read: { url: "https://shop.example/admin#x", local: [], session: [], endpoints: [] } });
  const r = await c.runCapture(deps, 7, 0, "digests");
  assert.deepEqual(r, { ok: true, kind: "recorded", body: { cookies: 0 } });
  assert.equal(log.sent[0].verb, "capture.state");
  assert.equal(log.sent[0].body.page_url, "https://shop.example/admin");
  assert.equal(log.cookiesFor, "https://shop.example/admin#x");
  const offer = browser();
  await c.runCapture(offer.deps, 7, 0, "credential");
  assert.equal(offer.log.sent[0].verb, "credential.offer");
  assert.equal(offer.log.sent[0].body.page_url, "https://shop.example/cart");
  const out = browser({ scope: { status: "excluded" } });
  assert.deepEqual(await c.runCapture(out.deps, 7, 0, "values"), { ok: false, code: "out_of_scope" });
  assert.equal(out.log.readTarget, null, "nothing read");
  assert.deepEqual(out.log.sent, []);
  assert.equal((await c.runCapture(out.deps, 7, 0, "steal")).code, "unreadable");
});

test("lone surrogates are fixed or skipped and counted, never sent (BX6 review)", async () => {
  const lone = "a\ud800b";
  const lowFirst = "\udc00x";
  for (const native of [true, false]) {
    assert.equal(c.wellFormed(lone, native), false);
    assert.equal(c.wellFormed(lowFirst, native), false);
    assert.equal(c.wellFormed("ok \ud83d\ude00", native), true, "a real pair");
    assert.equal(c.toWellFormed(lone, native), "a\ufffdb");
    assert.equal(c.toWellFormed(lowFirst, native), "\ufffdx");
  }
  const report = {};
  const b = await c.captureBody({
    pageUrl: "https://shop.example/",
    values: true,
    cookies: [{ name: `sid${lone}`, value: "x" }, { name: "ok", value: lone }],
    page: { local: [{ key: lone, value: "v" }, { key: "k", value: lone }], session: [], endpoints: [{ url: `https://shop.example/${lone}`, how: "link" }] },
    report,
  });
  assert.deepEqual(b.cookies.map((x) => x.name), ["ok"]);
  assert.equal(b.cookies[0].value, "a\ufffdb");
  assert.equal(b.cookies[0].sha256, sha("a\ufffdb"), "the digest TextEncoder would give");
  assert.deepEqual(b.storage.local.map((x) => [x.key, x.value]), [["k", "a\ufffdb"]]);
  assert.deepEqual(b.endpoints, []);
  assert.equal(report.malformed, 5);
  assert.ok(JSON.stringify(b).isWellFormed(), "the frame is Unicode");
  assert.doesNotMatch(JSON.stringify(b), /\\ud[89a-f]/i);
  assert.equal(c.pickToken([{ name: "token", value: `${"t".repeat(10)}\ud800` }], {}), null);
  assert.match(c.capturedText({ cookies: 1, malformed: 5 }), / · 5 broken strings fixed or skipped$/);
});

test("the body stays under HEXE's frame cap: endpoints go first, and say so (BX6 review)", async () => {
  // 512 endpoints of ~2 KiB is about 1 MiB: over HEXE's cap without the budget.
  const endpoints = Array.from({ length: 512 }, (_, i) => ({ url: `https://shop.example/${i}/${"a".repeat(2000)}`, how: "link" }));
  const report = {};
  const b = await c.captureBody({ pageUrl: "https://shop.example/", values: false, cookies: [], page: { endpoints }, report });
  const size = c.bytes(JSON.stringify(b));
  assert.ok(size <= c.FRAME_BUDGET, String(size));
  assert.ok(report.endpoints_over_budget > 0);
  assert.equal(b.endpoints.length + report.endpoints_over_budget, 512);
  assert.equal(b.endpoints[0].url, endpoints[0].url, "the first named are kept");
  assert.equal(report.values_over_budget, 0);
  assert.match(c.capturedText({ endpoints: b.endpoints.length, endpoints_over_budget: report.endpoints_over_budget }),
    new RegExp(` · ${report.endpoints_over_budget} endpoints left out \\(size\\)$`));
  // Values that JSON escapes six-fold: after the endpoints, values go.
  const ctl = "\u0001".repeat(16_000);
  const many = { local: Array.from({ length: 16 }, (_, i) => ({ key: `k${i}`, value: ctl })), endpoints };
  const r2 = {};
  const v = await c.captureBody({ pageUrl: "https://shop.example/", values: true, cookies: [], page: many, report: r2 });
  assert.ok(c.bytes(JSON.stringify(v)) <= c.FRAME_BUDGET);
  assert.equal(r2.endpoints_over_budget, 512);
  assert.ok(r2.values_over_budget > 0);
  assert.ok(v.storage.local.some((x) => x.value_omitted && x.value === undefined));
  // The worker's reply carries the counts for the footer.
  const { deps } = browser({ read: { url: "https://shop.example/", local: [], session: [], endpoints } });
  const r = await c.runCapture(deps, 7, 0, "digests");
  assert.ok(r.body.endpoints_over_budget > 0);
});

const row = (id) => m.ROWS.find((r) => r.id === id);
const up = { phase: "up", noProject: false, page: "web", capabilities: ["capture.state", "scope.check"] };

test("the Capture row: in scope only, `keys and digests` (§1.1, §1.5)", () => {
  assert.equal(m.rowReason(row("capture"), { ...up, scope: { status: "in" } }), null);
  for (const status of ["out", "excluded", "refused", ""]) {
    assert.equal(m.rowReason(row("capture"), { ...up, scope: { status } }), "out of scope", status);
  }
  assert.equal(m.rowReason(row("capture"), { ...up, scope: null }), null, "unknown: running it waits");
  assert.equal(m.rowReason(row("capture"), { ...up, page: "hexe" }), "HEXE's page");
  assert.equal(m.rowDetail(row("capture"), {}, "shop.example").text, "keys and digests");
  assert.equal(m.PHASE.capture, undefined);
});

test("the capture context items follow the bridge and the page's scope (§4)", () => {
  const byId = (items) => Object.fromEntries(items.map((i) => [i.id, i]));
  const ids = ["capture-state", "capture-values", "save-credential"];
  const inScope = byId(m.contextItems(true, "web", { cap: true, scope: { status: "in" } }));
  assert.deepEqual(ids.map((i) => [inScope[i].title, inScope[i].enabled]),
    [["Capture state", true], ["Capture values", true], ["Save as credential", true]]);
  const out = byId(m.contextItems(true, "web", { cap: true, scope: { status: "out" } }));
  assert.equal(out["capture-state"].title, "Capture state · out of scope");
  for (const i of ids) assert.equal(out[i].enabled, false, i);
  assert.match(byId(m.contextItems(false, "web", null))["capture-values"].title, /not connected$/);
  assert.match(byId(m.contextItems(true, "web", { cap: false }))["capture-state"].title, /not in this HEXE$/);
  assert.equal(byId(m.contextItems(true, "other"))["capture-state"].visible, false);
  assert.deepEqual(ids.map(m.captureModeOf), ["digests", "values", "credential"]);
  assert.equal(m.captureModeOf("add-scope"), null);
});

test("a page cannot capture or offer a credential (R3-1)", () => {
  const ID = "abcdefghijklmnopabcdefghijklmnop";
  const popup = { id: ID, url: `chrome-extension://${ID}/ui/menu.html` };
  const pageSender = { id: ID, tab: { id: 7 }, frameId: 0, url: "https://shop.example/" };
  const gate = new Gate(ID);
  for (const t of ["capture.state", "credential.offer"]) {
    assert.ok(CONTROL_TYPES.includes(t), t);
    assert.equal(gate.admit(t, pageSender), false, t);
    assert.equal(gate.admit(t, popup), true, t);
    // Neither is a `call` verb: the popup sends a `capture` choice, the worker the verb.
    assert.equal(POPUP_VERBS.includes(t), false, t);
  }
  assert.equal(gate.dropped, 2);
  // The data type a content script may relay is data, never these verbs.
  assert.equal(gate.admit("capture.buffer", pageSender), true);
});
