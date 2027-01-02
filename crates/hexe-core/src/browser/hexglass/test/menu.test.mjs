// The HEXE menu's pure logic (docs/ux/hexglass.md §7).
import { test } from "node:test";
import assert from "node:assert/strict";
import * as m from "../ui/menu_model.js";

const row = (id) => m.ROWS.find((r) => r.id === id);
const up = { phase: "up", noProject: false, page: "web", capabilities: ["ping", "status", "hexe.go"] };

test("the letter is marked inside the name, else drawn as a key cell", () => {
  assert.deepEqual(m.nameParts("Traffic", "t"), { cell: null, before: "", mark: "T", after: "raffic" });
  assert.deepEqual(m.nameParts("Add to scope", "d"), { cell: null, before: "A", mark: "d", after: "d to scope" });
  assert.deepEqual(m.nameParts("Held", "z"), { cell: "z", before: "Held", mark: "", after: "" });
  assert.deepEqual(m.nameParts("Held", null), { cell: null, before: "Held", mark: "", after: "" });
  // Only one a-z/0-9 counts as a letter.
  assert.equal(m.letterOf(row("held"), { held: "H" }), null);
  assert.equal(m.letterOf(row("held"), { held: "<b>" }), null);
  assert.equal(m.letterOf(row("held"), { held: "7" }), "7");
  assert.equal(m.letterOf(row("held"), { __proto__: { held: "h" } }), null);
});

test("every reason, in priority order (§1.5)", () => {
  assert.equal(m.rowReason(row("held"), { ...up, phase: "down" }), "not connected");
  assert.equal(m.rowReason(row("recast"), { ...up, phase: "down", noProject: true }), "not connected");
  assert.equal(m.rowReason(row("held"), { ...up, phase: "connecting" }), null);
  assert.equal(m.rowReason(row("held"), { ...up, noProject: true }), "no project");
  assert.equal(m.rowReason(row("recast"), { ...up, page: "hexe" }), "HEXE's page");
  assert.equal(m.rowReason(row("recast"), { ...up, page: "other" }), "not a web page");
  // BX5 shipped Recast and Ritual: an older HEXE without the verb says so.
  assert.equal(m.rowReason(row("recast"), up), "not yet · later");
  assert.equal(m.rowReason(row("ritual"), up), "not yet · later");
  // Until HEXE answers the verb, the row says so (no phase: BX4 shipped them).
  assert.equal(m.rowReason(row("intercept"), up), "not yet · later");
  assert.equal(m.rowReason(row("scope"), up), "not yet · later");
  assert.equal(m.rowReason(row("capture"), up), "not yet · later");
  assert.equal(m.rowReason(row("watch"), up), "not yet · later");
  // A capability that ships enables its row.
  assert.equal(m.rowReason(row("intercept"), { ...up, capabilities: ["intercept.set"] }), null);
  // Lens rows and Settings are never disabled by the page.
  for (const id of ["traffic", "held", "map", "findings", "signals", "jobs", "apprentice", "settings"]) {
    assert.equal(m.rowReason(row(id), { ...up, page: "other" }), null, id);
    assert.equal(m.rowReason(row(id), { ...up, page: "hexe" }), null, id);
  }
});

test("a letter runs its row only with no ctrl/alt/meta held", () => {
  const letters = m.DEFAULT_LETTERS;
  assert.equal(m.rowForKey({ key: "t" }, letters).id, "traffic");
  assert.equal(m.rowForKey({ key: "T" }, letters).id, "traffic");
  assert.equal(m.rowForKey({ key: "t", altKey: true }, letters), null);
  assert.equal(m.rowForKey({ key: "t", ctrlKey: true }, letters), null);
  assert.equal(m.rowForKey({ key: "t", metaKey: true }, letters), null);
  assert.equal(m.rowForKey({ key: "Enter" }, letters), null);
  assert.equal(m.rowForKey({ key: "e" }, letters).id, "settings");
  // A rebound letter follows HEXE's letters.
  assert.equal(m.rowForKey({ key: "x" }, { ...letters, held: "x" }).id, "held");
});

test("Tab order is reading order and wraps; arrows move by column", () => {
  const ids = [];
  let at = 0;
  for (let i = 0; i < m.ROWS.length; i++) { ids.push(m.ROWS[at].id); at = m.moveFocus(at, "Tab"); }
  assert.deepEqual(ids, ["traffic", "held", "map", "findings", "signals", "jobs", "apprentice",
    "recast", "ritual", "replay", "login", "tag", "intercept", "scope", "capture", "watch", "settings"]);
  assert.equal(at, 0, "wraps");
  assert.equal(m.moveFocus(0, "Tab", true), m.ROWS.length - 1);
  const i = (id) => m.ROWS.findIndex((r) => r.id === id);
  assert.equal(m.moveFocus(i("held"), "ArrowUp"), i("traffic"));
  assert.equal(m.moveFocus(i("traffic"), "ArrowUp"), i("traffic"));
  assert.equal(m.moveFocus(i("apprentice"), "ArrowDown"), i("apprentice"));
  assert.equal(m.moveFocus(i("held"), "ArrowRight"), i("ritual"));
  assert.equal(m.moveFocus(i("ritual"), "ArrowLeft"), i("held"));
  assert.equal(m.moveFocus(i("map"), "End"), m.ROWS.length - 1);
  assert.equal(m.moveFocus(i("map"), "Home"), 0);
  assert.equal(m.moveFocus(0, "x"), null);
  // Focus on open: the first enabled row.
  assert.equal(m.firstEnabled(up), 0);
  assert.equal(m.firstEnabled({ ...up, phase: "down" }), 0);
});

test("theme tokens: only known names with exact #rrggbb pass", () => {
  assert.deepEqual(
    m.sanitizeTheme({ bg: "#16141c", text: "#FFFFFF", accent: "red", border: "#12345", ok: "#123456;", warn: "url(x)", selection: "#aabbcc", evil: "#000000" }),
    { bg: "#16141c", selection: "#aabbcc" },
  );
  assert.deepEqual(m.sanitizeTheme(null), {});
  assert.deepEqual(m.sanitizeTheme("x"), {});
  assert.equal(m.THEME_TOKENS.length, 10);
});

test("header, details, verbs and replies", () => {
  assert.deepEqual(m.headerParts({ project: "acme", intercept: { on: true, pending: 2 } }, "shop.example"),
    ["acme", "shop.example", "Intercept on (all of HEXE) · 2 held"]);
  assert.deepEqual(m.headerParts({ project: "acme", intercept: { on: false, pending: 0 } }, ""), ["acme", "Intercept off"]);
  const long = "a-very-long-subdomain.of-some-target.example.com";
  const cut = m.middleCut(long);
  assert.equal(Array.from(cut).length, 28);
  assert.ok(cut.startsWith("a-very") && cut.endsWith(".com") && cut.includes("…"));
  assert.deepEqual(m.rowDetail(row("held"), { held: 2 }, ""), { text: "2", zero: false });
  assert.deepEqual(m.rowDetail(row("held"), { held: 0 }, ""), { text: "0", zero: true });
  assert.deepEqual(m.rowDetail(row("held"), {}, ""), { text: "–", zero: false });
  assert.deepEqual(m.rowDetail(row("held"), { held: "9" }, ""), { text: "–", zero: false });
  assert.deepEqual(m.rowDetail(row("traffic"), {}, "shop.example"), { text: "this host", zero: false });
  assert.deepEqual(m.rowDetail(row("map"), {}, ""), { text: "", zero: false });
  assert.deepEqual(m.goBody(row("traffic"), "shop.example"), { to: "traffic", context: { host: "shop.example" } });
  assert.deepEqual(m.goBody(row("traffic"), ""), { to: "traffic" });
  assert.deepEqual(m.goBody(row("held"), "shop.example"), { to: "held" });
  assert.deepEqual(m.goBody(row("settings"), ""), { to: "settings" });
  assert.equal(m.goBody(row("recast"), "x"), null);
  assert.equal(m.errorText("busy"), "! HEXE is busy · close its dialog first");
  assert.equal(m.errorText("no_project"), "! open a project in HEXE first");
  assert.equal(m.errorText("timeout"), "! HEXE did not answer");
  assert.equal(m.errorText("denied"), "! excluded in HEXE · remove the rule there");
  assert.equal(m.errorText("internal"), "! HEXE said no · internal");
  assert.equal(m.okText("Map"), "Opened in HEXE · Map");
  assert.equal(m.okText(""), "Opened in HEXE");
});

test("pages and hosts", () => {
  assert.equal(m.pageKind("http://hexe/"), "hexe");
  assert.equal(m.pageKind("http://hexe/ca"), "hexe");
  assert.equal(m.pageKind("https://shop.example/a"), "web");
  assert.equal(m.pageKind("chrome://settings"), "other");
  assert.equal(m.pageKind("about:blank"), "other");
  assert.equal(m.pageKind("file:///etc/passwd"), "other");
  assert.equal(m.pageKind("chrome-extension://abc/ui/menu.html"), "other");
  assert.equal(m.pageKind(""), "other");
  assert.equal(m.hostOf("https://Shop.Example:8443/x"), "shop.example");
  assert.equal(m.hostOf("http://[::1]:8080/"), "[::1]");
  assert.equal(m.hostOf("http://hexe/"), "");
  assert.equal(m.hostOf("about:blank"), "");
});

test("the footer is Chrome's keys, with HEXE's wish only as a note", () => {
  const all = [
    { name: "_execute_action", shortcut: "Alt+G" },
    { name: "intercept", shortcut: "" },
    { name: "recast", shortcut: "Alt+R" },
    { name: "scope", shortcut: "Alt+S" },
  ];
  const keys = { menu: "Alt+G", intercept: "Alt+T", recast: "Alt+R", scope: "Alt+A" };
  assert.deepEqual(m.footerKeys(all, keys), [
    { text: "Alt+G menu", note: "" },
    { text: "intercept: no key", note: "keymap says Alt+T, on relaunch" },
    { text: "Alt+R Recast", note: "" },
    { text: "Alt+S scope", note: "keymap says Alt+A, on relaunch" },
  ]);
  assert.equal(m.footerKeys(null, null).length, 4);
  assert.equal(m.rowOfCommand("intercept"), "intercept");
  assert.equal(m.rowOfCommand("scope"), "scope");
  assert.equal(m.rowOfCommand("recast"), "recast");
  assert.equal(m.rowOfCommand("_execute_action"), null);
  assert.equal(m.rowOfCommand("held"), null);
});

test("context menu items follow the bridge and the page (§4)", () => {
  const byId = (items) => Object.fromEntries(items.map((i) => [i.id, i]));
  const web = byId(m.contextItems(true, "web"));
  assert.equal(web["show-traffic"].enabled, true);
  assert.equal(web["show-traffic"].title, "Show in Traffic");
  assert.equal(web["send-recast"].enabled, true);
  assert.equal(web["send-recast"].title, "Send to Recast");
  assert.equal(web["send-ritual"].enabled, true);
  assert.equal(web["send-ritual"].title, "Send to Ritual");
  assert.equal(web["add-scope"].title, "Add host to scope");
  assert.equal(web["add-scope"].enabled, true);
  assert.equal(web["hexe-page"].visible, false);
  const down = byId(m.contextItems(false, "web"));
  for (const id of ["show-traffic", "send-recast", "send-ritual", "add-scope"]) {
    assert.equal(down[id].enabled, false, id);
    assert.match(down[id].title, /not connected$/, id);
  }
  const hexe = byId(m.contextItems(true, "hexe"));
  assert.equal(hexe["hexe-page"].visible, true);
  assert.equal(hexe["show-traffic"].visible, false);
  const other = byId(m.contextItems(true, "other"));
  assert.equal(other["not-web"].visible, true);
  assert.equal(other["show-traffic"].visible, false);
});

const bx4 = { ...up, capabilities: ["ping", "status", "hexe.go", "scope.check", "scope.add_host", "intercept.set"] };

test("Intercept is HEXE-wide: any page, its detail is the switch (BX4, D14)", () => {
  assert.equal(m.rowReason(row("intercept"), bx4), null);
  assert.equal(m.rowReason(row("intercept"), { ...bx4, page: "hexe" }), null);
  assert.equal(m.rowReason(row("intercept"), { ...bx4, page: "other" }), null);
  assert.equal(m.rowReason(row("intercept"), { ...bx4, phase: "down" }), "not connected");
  assert.equal(m.interceptDetail({ on: false, pending: 0 }), "off");
  assert.equal(m.interceptDetail({ on: true, pending: 0 }), "on · all of HEXE");
  assert.equal(m.interceptDetail({ on: true, pending: 2 }), "on · off forwards 2");
  assert.equal(m.interceptDetail(null), "–");
  assert.deepEqual(m.rowDetail(row("intercept"), {}, "", { on: true, pending: 1 }), { text: "on · off forwards 1", zero: false });
  assert.deepEqual(m.interceptFlip({ on: true }), { on: false });
  assert.deepEqual(m.interceptFlip({ on: false }), { on: true });
  assert.equal(m.interceptFlip(null), null);
  assert.equal(m.interceptText({ on: true, forwarded: 0 }), "Intercept on · all of HEXE");
  assert.equal(m.interceptText({ on: false, forwarded: 1 }), "Intercept off · forwarded 1");
  assert.equal(m.interceptText({ on: false, forwarded: 0 }), "Intercept off");
});

test("the toolbar badge is the held count (D14)", () => {
  assert.deepEqual(m.badgeOf({ intercept: { on: false, pending: 0 } }), { text: "", title: "HEXE · Intercept off" });
  assert.deepEqual(m.badgeOf({ intercept: { on: true, pending: 0 } }), { text: "on", title: "HEXE · Intercept on" });
  assert.deepEqual(m.badgeOf({ intercept: { on: true, pending: 1 } }), { text: "1", title: "HEXE · Intercept on · 1 held" });
  assert.equal(m.badgeOf({ intercept: { on: true, pending: 1234 } }).text, "99+");
  assert.deepEqual(m.badgeOf(null), { text: "", title: "HEXE" });
  assert.equal(m.badgeOf({ intercept: { on: true, pending: "7" } }).text, "7");
  assert.equal(m.badgeOf({ intercept: { on: true, pending: -3 } }).text, "on");
});

test("Add to scope follows the page's scope (BX4)", () => {
  const at = (scope) => m.rowReason(row("scope"), { ...bx4, scope });
  assert.equal(at(null), null, "unknown: HEXE decides");
  assert.equal(at({ status: "out" }), null);
  assert.equal(at({ status: "refused", why: "out-of-scope" }), null);
  assert.equal(at({ status: "in" }), "already in scope");
  assert.equal(at({ status: "excluded" }), "excluded · remove the rule in HEXE");
  assert.equal(at({ status: "refused", why: "own-port" }), "refused · HEXE's own port");
  assert.equal(at({ status: "refused", why: "self-traffic" }), "refused · the browser's own traffic");
  assert.equal(at({ status: "refused", why: "??" }), "refused · not by scope");
  assert.equal(m.rowReason(row("scope"), { ...bx4, page: "hexe", scope: { status: "out" } }), "HEXE's page");
  assert.deepEqual(m.rowDetail(row("scope"), {}, "x", null, { status: "out" }), { text: "asks in HEXE", zero: false });
  assert.deepEqual(m.rowDetail(row("scope"), {}, "x", null, { status: "refused" }), { text: "refused · asks in HEXE", zero: false });
  assert.deepEqual(m.headerParts({ project: "acme" }, "shop.example", { status: "out" }), ["acme", "shop.example", "out of scope"]);
  assert.deepEqual(m.headerParts({ project: "acme" }, "shop.example", { status: "in" }), ["acme", "shop.example", "in scope"]);
  assert.deepEqual(m.headerParts({ project: "acme" }, "shop.example", null), ["acme", "shop.example"]);
  assert.deepEqual(m.headerParts({ project: "acme" }, "", { status: "in" }), ["acme"], "no host, no scope word");
  assert.equal(m.scopeWord({ status: "refused" }), "refused");
  assert.equal(m.scopeWord({ status: "excluded" }), "excluded");
});

test("D9: each parent down to two labels, exact and with subdomains, no suffix list", () => {
  const c = m.scopeChoices("a.shop.example.co.uk");
  assert.deepEqual(c.map((x) => [x.host, x.subdomains]), [
    ["a.shop.example.co.uk", false], ["a.shop.example.co.uk", true],
    ["shop.example.co.uk", false], ["shop.example.co.uk", true],
    ["example.co.uk", false], ["example.co.uk", true],
    ["co.uk", false], ["co.uk", true],
  ]);
  assert.equal(c[1].detail, "and its subdomains");
  assert.deepEqual(m.scopeChoices("Shop.Example").map((x) => [x.host, x.subdomains]), [["shop.example", false], ["shop.example", true]]);
  for (const h of ["localhost", "10.0.0.5", "[::1]", "web_app"]) {
    assert.deepEqual(m.scopeChoices(h).map((x) => [x.host, x.subdomains]), [[h, false]], h);
  }
  assert.deepEqual(m.scopeChoices(""), []);
  assert.equal(m.scopeAskText({ type: "pending_operator" }, "a"), "Asked in HEXE · answer there");
  assert.equal(m.scopeAskText({ type: "ok", body: { status: "in" } }, "shop.example"), "Already in scope · shop.example");
  assert.equal(m.decisionText({ host: "shop.example", accepted: true }), "In scope · shop.example");
  assert.equal(m.decisionText({ host: "shop.example", subdomains: true, accepted: false }), "Not added · shop.example and its subdomains");
});

const bx5 = { ...up, capabilities: ["ping", "status", "hexe.go", "scope.check", "history.find", "traffic.show", "recast.open", "ritual.open"] };

test("Recast and Ritual follow this page's history row (BX5)", () => {
  // Unknown yet: runnable (running it waits for the answer).
  assert.equal(m.rowReason(row("recast"), { ...bx5, find: null }), null);
  const found = { state: "found", id: 12, total: 1 };
  assert.equal(m.rowReason(row("recast"), { ...bx5, find: found }), null);
  assert.equal(m.rowReason(row("ritual"), { ...bx5, find: { state: "none", id: null, total: 0 } }), "not recorded · reload the page");
  assert.equal(m.rowReason(row("recast"), { ...bx5, find: { state: "refused", id: null, total: 0 } }), "refused · not recorded");
  assert.equal(m.rowReason(row("recast"), { ...bx5, find: { state: "out", id: null, total: 0 } }), "out of scope");
  // The listener refuses the page: nothing was recorded, whatever the lookup says.
  assert.equal(m.rowReason(row("recast"), { ...bx5, scope: { status: "refused", why: "out-of-scope" }, find: null }), "refused · not recorded");
  // Page rows still say why first.
  assert.equal(m.rowReason(row("recast"), { ...bx5, page: "hexe", find: found }), "HEXE's page");
  assert.equal(m.rowReason(row("recast"), { ...bx5, phase: "down", find: found }), "not connected");
  // Details: the page, or which of several identical requests.
  assert.deepEqual(m.rowDetail(row("recast"), {}, "shop.example", null, null, found), { text: "this page", zero: false });
  assert.deepEqual(m.rowDetail(row("ritual"), {}, "shop.example", null, null, { ...found, total: 3 }), { text: "1 of 3", zero: false });
  assert.deepEqual(m.rowDetail(row("recast"), {}, "shop.example", null, null, null), { text: "", zero: false });
  // Traffic names the page once its row is known, else the host.
  assert.deepEqual(m.rowDetail(row("traffic"), {}, "shop.example", null, null, found), { text: "this page", zero: false });
  assert.deepEqual(m.rowDetail(row("traffic"), {}, "shop.example", null, null, { state: "none" }), { text: "this host", zero: false });
  assert.equal(m.errorText("not_recorded"), "! refused · not recorded");
  assert.equal(m.errorText("out_of_scope"), "! out of scope · add the host first");
  assert.equal(m.errorText("not_found"), "! not recorded · reload the page");
  assert.equal(m.PHASE.recast, undefined);
  assert.equal(m.PHASE.ritual, undefined);
});

test("hidden stays hidden: the choice hides the columns (QA-3046)", async () => {
  const { readFileSync } = await import("node:fs");
  const css = readFileSync(new URL("../ui/menu.css", import.meta.url), "utf8");
  // `#cols { display: grid }` beats the user agent's `[hidden]`; this rule wins back.
  assert.match(css, /\[hidden\]\s*\{\s*display:\s*none\s*!important;\s*\}/);
});
