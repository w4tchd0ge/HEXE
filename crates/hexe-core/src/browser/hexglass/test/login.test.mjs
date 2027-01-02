// Logins, Replay as and tags (docs/ux/hexglass.md §11, BX9): the login body, the read
// through runCapture, the field's suggestions and texts, the rows and context items,
// and R3-1 for the new verbs.
import { test } from "node:test";
import assert from "node:assert/strict";
import * as c from "../background/capture.js";
import * as f from "../ui/field_model.js";
import * as m from "../ui/menu_model.js";
import { sentText } from "../background/send.js";
import { bridgeError } from "../background/bridge.js";
import { CONTROL_TYPES, Gate, PINNED_VERBS, POPUP_VERBS } from "../background/origin.js";

const JWT = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2ln";
const URL_ = "https://shop.example/admin?x=1#top";
const jar = [
  { name: "session", value: "s3cr3t", httpOnly: true, path: "/admin" },
  { name: "session", value: "other-path", path: "/" },
  { name: "theme", value: "dark" },
];

test("a login is every cookie and only what looks like a token", () => {
  const report = {};
  const page = {
    local: [
      { key: "token", value: JSON.stringify(JWT) },
      { key: "lang", value: "a-long-value-that-is-no-token" },
      { key: "auth", value: JSON.stringify({ user: { name: "a-very-long-user-name" }, access_token: "opaque-0123456789abcdef" }) },
      { key: "sid", value: "short" },
    ],
    session: [{ key: "jwt", value: `Bearer ${JWT}` }],
  };
  const b = c.loginBody({ pageUrl: URL_, name: " admin ", replace: undefined, cookies: jar, page, report });
  assert.deepEqual(b, {
    origin: "https://shop.example",
    page_url: "https://shop.example/admin?x=1",
    name: "admin",
    replace: false,
    cookies: [{ name: "session", value: "s3cr3t", path: "/admin" }, { name: "theme", value: "dark" }],
    tokens: [JWT, "opaque-0123456789abcdef"],
  });
  assert.equal(report.left_out, 1, "the second `session` is said");
});

test("a cookie keeps its path, and one HEXE cannot match is left out and said", () => {
  const report = {};
  const cookies = ["/admin", "/", undefined, "admin", "/a;b", "/a b", `/${"x".repeat(1024)}`].map((path, i) => ({ name: `c${i}`, value: "v", path }));
  const b = c.loginBody({ pageUrl: URL_, name: "admin", cookies, page: {}, report });
  assert.deepEqual(b.cookies, [{ name: "c0", value: "v", path: "/admin" }, { name: "c1", value: "v" }, { name: "c2", value: "v" }]);
  assert.equal(report.left_out, 4);
});

test("caps are kept and what is left out is counted", () => {
  const report = {};
  const cookies = Array.from({ length: 70 }, (_, i) => ({ name: `c${i}`, value: "v" }));
  cookies.unshift({ name: "big", value: "v".repeat(5000) }, { name: "a;b", value: "v" });
  const local = Array.from({ length: 30 }, (_, i) => ({ key: `token${i}`, value: `opaque-token-value-${i}` }));
  const b = c.loginBody({ pageUrl: URL_, name: "admin", cookies, page: { local }, report });
  assert.equal(b.cookies.length, 64);
  assert.equal(report.left_out, 8);
  assert.equal(b.tokens.length, 16);
  for (const [name, cookiesIn, pageUrl] of [["", jar, URL_], ["admin", [], URL_], ["admin", jar, "about:blank"]]) {
    assert.equal(c.loginBody({ pageUrl, name, cookies: cookiesIn, page: {} }), null);
  }
  for (const page of [null, 7, { local: "x" }, { local: [null, { key: 1, value: 2 }, { key: "token", value: "[[[[[[[[" }] }]) {
    assert.deepEqual(c.loginBody({ pageUrl: URL_, name: "a", cookies: jar, page }).tokens, []);
  }
});

const deps = (over = {}) => {
  const sent = [];
  return {
    sent,
    frames: async () => [{ frameId: 0, url: URL_, documentId: "D1" }],
    tab: async () => ({ url: URL_ }),
    scopeOf: async () => ({ status: "in" }),
    read: async () => ({ url: URL_, local: [], session: [], endpoints: [] }),
    cookies: async () => { throw new Error("a login asks for its partition too"); },
    pageCookies: async () => ({ cookies: jar, unsaved: 2 }),
    call: async (verb, body) => { sent.push([verb, body]); return { type: "ok", body: { name: body.name, cookies: 2 } }; },
    ...over,
  };
};
const FRAMES = [{ frameId: 0, url: URL_, documentId: "D1" }];
const PIN = c.pinOf(FRAMES, 1, 0);
const login = { name: "admin", pin: PIN, asked: null };

test("the login goes to HEXE only for the page that was checked", async () => {
  const d = deps();
  const r = await c.runCapture(d, 1, 0, "login", login);
  assert.deepEqual([r.ok, d.sent.length, d.sent[0][0]], [true, 1, "identity.save"]);
  assert.ok(!JSON.stringify(r).includes("s3cr3t"), "the popup gets no value");
  assert.deepEqual([r.body.host, r.body.left_out], ["shop.example", 3], "the host, and every cookie not saved");
  for (const [over, code] of [
    [{ scopeOf: async () => ({ status: "out" }) }, "out_of_scope"],
    [{ scopeOf: async () => null }, "out_of_scope"],
    [{ read: async () => ({ url: "https://evil.example/" }) }, "navigated"],
    [{ read: async () => { throw new Error("no"); } }, "unreadable"],
    [{ pageCookies: async () => { throw new Error("no"); } }, "unreadable"],
    [{ pageCookies: async () => ({ cookies: [], unsaved: 0 }) }, "no_login"],
  ]) {
    const x = deps(over);
    assert.deepEqual(await c.runCapture(x, 1, 0, "login", login), { ok: false, code });
    assert.equal(x.sent.length, 0, code);
  }
  // The capture message cannot ask for it: it has no name.
  assert.equal((await c.runCapture(deps(), 1, 0, "login")).ok, false);
  assert.ok(!c.MODES.includes("login"));
});

test("a pin names one document: tab, frame, document, origin and Host", () => {
  assert.deepEqual(PIN, { tabId: 1, frameId: 0, documentId: "D1", origin: "https://shop.example", host: "shop.example" });
  assert.equal(c.pinOf([{ frameId: 0, url: "http://Shop.example:8080/" }], 1, 0).host, "shop.example:8080");
  assert.ok(c.pinOf(FRAMES, 1, 0, "https://shop.example/admin?x=1#other"), "a fragment is no other page");
  for (const args of [[FRAMES, 1, 0, "https://shop.example/"], [FRAMES, 1, 3], [FRAMES, null, 0], [null, 1, 0], [[{ frameId: 0, url: "about:blank" }], 1, 0]]) {
    assert.equal(c.pinOf(...args), null);
  }
  assert.equal(c.samePin(PIN, { ...PIN }), true);
  for (const change of [{ tabId: 2 }, { frameId: 1 }, { documentId: "D2" }, { origin: "http://shop.example" }, { host: "x" }]) {
    assert.equal(c.samePin(PIN, { ...PIN, ...change }), false);
  }
  assert.equal(c.samePin(null, null), false);
});

// The review's case: `exists` for admin on a.example, the page moves to b.example (in
// scope too), and the next Enter replaced b's admin unasked.
test("a page that moved while the field was open keeps, tags and opens nothing", async () => {
  const asked = { origin: PIN.origin, name: "admin" };
  for (const now of [
    { frameId: 0, url: "https://b.example/", documentId: "D2" },
    { frameId: 0, url: URL_, documentId: "D2" },
    { frameId: 0, url: "https://b.example/", documentId: "D1" },
  ]) {
    let read = 0;
    const d = deps({ frames: async () => [now], tab: async () => ({ url: now.url }), read: async () => { read += 1; return { url: now.url }; } });
    assert.deepEqual(await c.runCapture(d, 1, 0, "login", { name: "admin", pin: PIN, asked }), { ok: false, code: "navigated" });
    for (const verb of PINNED_VERBS) assert.deepEqual(await c.runPinned(d, verb, PIN, { history_id: 7 }), { ok: false, code: "navigated" });
    assert.deepEqual([d.sent.length, read], [0, 0]);
  }
  // Gone between the check and the read: the same words.
  let n = 0;
  const d = deps({ frames: async () => (n++ ? [{ frameId: 0, url: "https://b.example/", documentId: "D2" }] : FRAMES), read: async () => { throw new Error("no document"); } });
  assert.equal((await c.runCapture(d, 1, 0, "login", login)).code, "navigated");
  for (const pin of [null, {}, "x", { ...PIN, frameId: 9 }]) assert.equal((await c.runPinned(deps(), "tag.add", pin, {})).ok, false);
});

test("a yes to replace counts only for the identity that was asked about", async () => {
  for (const [asked, want] of [
    [{ origin: PIN.origin, name: "admin" }, true],
    [{ origin: PIN.origin, name: "user" }, false],
    [{ origin: "https://b.example", name: "admin" }, false],
    [true, false],
    [null, false],
  ]) {
    const d = deps();
    await c.runCapture(d, 1, 0, "login", { ...login, asked });
    assert.equal(d.sent[0][1].replace, want, JSON.stringify(asked));
  }
});

test("a pinned row goes to HEXE with the origin it was opened on", async () => {
  const d = deps();
  const r = await c.runPinned(d, "tag.add", PIN, { history_id: 7, tag: "idor", origin: "https://b.example" });
  assert.equal(r.ok, true);
  assert.deepEqual(d.sent, [["tag.add", { history_id: 7, tag: "idor", origin: PIN.origin }]]);
  assert.equal(sentText("Replay as", "shop.example"), "Opened in HEXE · Replay as · shop.example · not sent");
  for (const v of PINNED_VERBS) assert.ok(!POPUP_VERBS.includes(v) && CONTROL_TYPES.includes(v), v);
});

/** chrome.cookies with `list`; `key` is the document's partition, null: not told. */
const jarApi = (list, key) => ({
  getPartitionKey: async () => { if (!key) throw new Error("no such API"); return { partitionKey: key }; },
  getAll: async ({ partitionKey: k }) => list.filter((x) => !x.partitionKey || (k && (!k.topLevelSite
    || (k.topLevelSite === x.partitionKey.topLevelSite && !!k.hasCrossSiteAncestor === !!x.partitionKey.hasCrossSiteAncestor)))),
});

test("partitioned cookies of the page are saved, or said", async () => {
  const top = "https://shop.example";
  const key = { topLevelSite: top, hasCrossSiteAncestor: false };
  const list = [
    { name: "plain", value: "1", path: "/" },
    { name: "chips", value: "2", path: "/admin", partitionKey: key },
    { name: "chips", value: "3", path: "/admin", partitionKey: { topLevelSite: "https://news.example", hasCrossSiteAncestor: true } },
  ];
  const at = { pin: PIN, url: URL_, topUrl: "https://www.shop.example/" };
  const own = await c.pageCookies(jarApi(list, key), at);
  assert.deepEqual([own.cookies.map((x) => x.value), own.unsaved], [["2", "1"], 0], "the longest path first, no other partition");
  const old = await c.pageCookies(jarApi(list, null), at);
  assert.deepEqual([old.cookies.map((x) => x.value), old.unsaved], [["1"], 1]);
  await assert.rejects(c.pageCookies({ getAll: async () => null }, at));
});

test("a cross-site frame gives only the cookies it sends itself", async () => {
  const key = { topLevelSite: "https://news.example", hasCrossSiteAncestor: true };
  const list = [
    { name: "lax", value: "1", path: "/", sameSite: "lax" },
    { name: "none", value: "2", path: "/", sameSite: "no_restriction" },
    { name: "unset", value: "3", path: "/", sameSite: "unspecified" },
    { name: "chips", value: "4", path: "/", sameSite: "no_restriction", partitionKey: key },
  ];
  const r = await c.pageCookies(jarApi(list, key), { pin: PIN, url: URL_, topUrl: "https://news.example/" });
  assert.deepEqual([r.cookies.map((x) => x.value), r.unsaved], [["2", "4"], 2]);
});

test("the field says when the page stands in another site's", async () => {
  const frame = { ...PIN, frameId: 4 };
  const asks = (key, pin) => c.inCrossSiteFrame(jarApi([], key), pin);
  const cross = { topLevelSite: "https://news.example", hasCrossSiteAncestor: true };
  assert.equal(await asks(cross, frame), true);
  assert.equal(await asks({ ...cross, hasCrossSiteAncestor: false }, frame), false, "a frame of the same site");
  assert.equal(await asks(cross, { ...frame, frameId: 0 }), false, "the tab's own page");
  assert.equal(await asks(null, frame), false, "not told");
  assert.equal(await asks(cross, null), false);
  assert.match(f.fieldNote("login", { cross: true }), /not sent here$/);
  for (const [kind, at] of [["login", { cross: false }], ["login", {}], ["login", null], ["tag", { cross: true }]]) assert.equal(f.fieldNote(kind, at), "");
});

test("HEXE's refusals reach the field as its words", async () => {
  const no = (code, field, message) => bridgeError({ code, message, detail: { field } });
  assert.deepEqual(c.refused(no("exists", undefined, "x")), { ok: false, code: "exists" });
  assert.deepEqual(c.refused(no("bad_body", "cookies", "x")), { ok: false, code: "no_login" });
  assert.deepEqual(c.refused(no("bad_body", "tag", "A tag is 1 to 64 characters")), { ok: false, code: "bad_body", message: "A tag is 1 to 64 characters" });
  const d = deps({ call: async () => { throw no("exists"); } });
  assert.deepEqual(await c.runCapture(d, 1, 0, "login", login), { ok: false, code: "exists" });
});

test("what was saved is said by name and count", () => {
  assert.equal(c.savedText({ name: "admin", cookies: 3, headers: 1 }), "Saved admin · 3 cookies · 1 header");
  assert.equal(c.savedText({ name: "admin", host: "shop.example:8080", cookies: 1, left_out: 1 }), "Saved admin for shop.example:8080 · 1 cookie · 1 cookie not saved");
  assert.equal(
    c.savedText({ name: "admin", cookies: 1, headers: 0, replaced: true, unused_tokens: 1, skipped: 1, left_out: 1 }),
    "Replaced admin · 1 cookie · 1 token no request carried · 2 cookies not saved",
  );
});

test("the tag field suggests and completes as HEXE's own", () => {
  const names = ["pdf generator", "idor", "admin pdf", "export", "old-pdf", "xpdfx"];
  assert.deepEqual(f.suggest(names, ""), names.slice(0, 5));
  assert.deepEqual(f.suggest(names, "#PDF"), ["pdf generator", "admin pdf", "old-pdf", "xpdfx"]);
  assert.deepEqual(f.suggest(names, "idor, ido"), [], "one that is there is not offered again");
  assert.deepEqual(f.suggest(names, "idor"), []);
  assert.equal(f.complete("idor, p", "pdf generator"), "idor, pdf generator");
  assert.equal(f.complete("p", "pdf generator"), "pdf generator");
  assert.deepEqual([f.movePick(-1, "ArrowDown", 2), f.movePick(1, "ArrowDown", 2), f.movePick(0, "ArrowUp", 2), f.movePick(-1, "ArrowDown", 0)], [0, 1, -1, -1]);
  assert.deepEqual(f.knownTags({ tags: ["a", 7, "", null] }), ["a"]);
  assert.deepEqual(f.knownTags(null), []);
  assert.equal(f.fieldReason("tag", " , "), "Type a tag first");
  assert.equal(f.fieldReason("login", " "), "Type a name first");
  assert.equal(f.fieldReason("login", "admin"), null);
});

const ctx = (over) => ({
  phase: "up", noProject: false, page: "web", capabilities: ["replay.open", "identity.save", "tag.add", "recast.open"],
  scope: { status: "in" }, find: { state: "found", id: 7, total: 1 }, ...over,
});
const row = (id) => m.ROWS.find((r) => r.id === id);

test("the three rows need an in-scope page, two of them its request", () => {
  for (const id of ["replay", "login", "tag"]) {
    assert.equal(m.rowReason(row(id), ctx()), null, id);
    assert.equal(m.rowReason(row(id), ctx({ scope: { status: "out" } })), "out of scope", id);
    assert.match(m.rowReason(row(id), ctx({ capabilities: [] })), /^not yet/, id);
    assert.equal(m.rowReason(row(id), ctx({ page: "other" })), "not a web page", id);
  }
  const none = ctx({ find: { state: "none", id: null, total: 0 } });
  assert.equal(m.rowReason(row("replay"), none), "not recorded · reload the page");
  assert.equal(m.rowReason(row("tag"), none), "not recorded · reload the page");
  assert.equal(m.rowReason(row("login"), none), null);
  // Recast keeps its wider scope: an empty one holds everything.
  assert.equal(m.rowReason(row("recast"), ctx({ scope: { status: "out" } })), null);
});

test("the context items follow the scope and HEXE's verbs", () => {
  const of = (capture, up = true) => Object.fromEntries(m.contextItems(up, "web", capture).map((i) => [i.id, i]));
  const caps = ["replay.open", "identity.save", "tag.add"];
  for (const id of ["replay-as", "save-login", "add-tag"]) {
    assert.equal(of({ caps, scope: { status: "in" } })[id].enabled, true, id);
    assert.match(of({ caps, scope: { status: "out" } })[id].title, /out of scope$/);
    assert.match(of({ caps: [], scope: { status: "in" } })[id].title, /not in this HEXE$/);
    assert.equal(of(null, false)[id].enabled, false);
  }
  assert.deepEqual(["save-login", "add-tag", "replay-as"].map(m.fieldRowOf), ["login", "tag", null]);
});

test("a page can ask for none of it (R3-1)", () => {
  const gate = new Gate("ext");
  const page = { id: "ext", tab: { id: 1 }, url: "https://shop.example/" };
  for (const v of ["replay.open", "identity.save", "tag.known", "tag.add"]) {
    assert.equal(gate.admit(v, page), false, v);
    assert.equal(gate.admit(v, { id: "other" }), false, v);
    assert.equal(gate.admit(v, { id: "ext" }), true, v);
  }
  assert.equal(gate.dropped, 8);
  assert.ok(["replay.open", "identity.save", "tag.add"].every((v) => CONTROL_TYPES.includes(v)));
  assert.ok(!POPUP_VERBS.includes("identity.save"), "only the worker sends a login");
});
