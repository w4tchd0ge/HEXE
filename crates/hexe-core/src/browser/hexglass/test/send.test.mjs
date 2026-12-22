// Send to HEXE (docs/ux/hexglass.md §6, BX5): the page log, the bodies, the form reader.
import { test } from "node:test";
import assert from "node:assert/strict";
import * as s from "../background/send.js";

test("the page log keeps each tab's and frame's document request", () => {
  const log = new s.PageLog();
  log.note({ type: "main_frame", tabId: 3, frameId: 0, method: "get", url: "https://shop.example/a#x", timeStamp: 1700000000123.7 });
  log.note({ type: "sub_frame", tabId: 3, frameId: 9, method: "POST", url: "https://shop.example/f", timeStamp: 1700000000200 });
  // Not a document, a bad tab, no time: ignored.
  log.note({ type: "xmlhttprequest", tabId: 3, frameId: 0, method: "GET", url: "https://shop.example/api", timeStamp: 1 });
  log.note({ type: "main_frame", tabId: -1, method: "GET", url: "https://x/", timeStamp: 1 });
  log.note({ type: "main_frame", tabId: 4, method: "GET", url: "https://x/", timeStamp: NaN });
  log.note(null);
  assert.deepEqual(log.get(3), { method: "GET", url: "https://shop.example/a#x", started_ms: 1700000000123 });
  assert.equal(log.get(3, 9).method, "POST");
  assert.equal(log.get(4), null);
  // A redirect's next request replaces the record.
  log.note({ type: "main_frame", tabId: 3, frameId: 0, method: "GET", url: "https://shop.example/b", timeStamp: 1700000000300 });
  assert.equal(log.get(3).url, "https://shop.example/b");
  const copy = new s.PageLog();
  copy.restore(log.toJSON());
  copy.restore([["x", null], 7, ["3:0", { url: 1 }]]);
  assert.deepEqual(copy.get(3), log.get(3));
  log.forget(3);
  assert.equal(log.get(3), null);
  assert.equal(log.get(3, 9), null);
  // Bounded.
  for (let i = 0; i < s.MAX_PAGES + 10; i++) log.note({ type: "main_frame", tabId: i, method: "GET", url: "https://a/", timeStamp: 5 });
  assert.equal(log.pages.size, s.MAX_PAGES);
  assert.equal(log.get(0), null, "oldest dropped");
});

test("a record only counts for the URL the frame shows now (QA-2990)", () => {
  const log = new s.PageLog();
  log.note({ type: "main_frame", tabId: 3, frameId: 0, method: "GET", url: "http://169.254.169.254/latest/", timeStamp: 2000 });
  // Back to a page from the back/forward cache: no request, the record is stale.
  assert.equal(s.pageRecord(log, 3, 0, "http://127.0.0.1:8000/"), null);
  assert.equal(s.pageRecord(log, 3, 0, undefined), null);
  assert.equal(s.pageRecord(log, 7, 0, "http://169.254.169.254/latest/"), null);
  assert.equal(s.pageRecord(log, 3, 0, "http://169.254.169.254/latest/#top").url, "http://169.254.169.254/latest/");
});

test("history.find's body and what its answer means", () => {
  assert.deepEqual(s.findBody({ method: "GET", url: "https://a.example/p?q=1#frag", started_ms: 5 }),
    { method: "GET", url: "https://a.example/p?q=1", started_ms: 5, window_ms: 5000 });
  assert.ok(s.FIND_WINDOW_MS <= 10_000);
  assert.deepEqual(s.findState({ ok: true, body: { rows: [{ history_id: 12, status: 200, started_ms: 5 }, { history_id: 9 }], total: 2 } }),
    { state: "found", id: 12, total: 2 });
  assert.deepEqual(s.findState({ ok: true, body: { rows: [], total: 0 } }), { state: "none", id: null, total: 0 });
  assert.deepEqual(s.findState({ ok: true, body: { rows: [{ history_id: "12" }] } }), { state: "none", id: null, total: 0 });
  assert.equal(s.findState({ ok: false, code: "not_recorded" }).state, "refused");
  assert.equal(s.findState({ ok: false, code: "out_of_scope" }).state, "out");
  assert.equal(s.findState({ ok: false, code: "busy" }).state, "error");
  assert.equal(s.findState(null).state, "none");
});

test("send bodies carry one source and the page as provenance", () => {
  assert.deepEqual(s.rowBody(12, "https://shop.example/a#x"), { history_id: 12, provenance: { page_url: "https://shop.example/a" } });
  assert.deepEqual(s.rowBody(12, "chrome://newtab/"), { history_id: 12, provenance: {} });
  assert.deepEqual(s.linkBody("https://shop.example/l#f", "https://shop.example/"),
    { link: { url: "https://shop.example/l" }, provenance: { page_url: "https://shop.example/" } });
  assert.equal(s.linkBody("javascript:alert(1)", "https://a/"), null);
  assert.equal(s.linkBody("mailto:a@b", "https://a/"), null);
  assert.equal(s.linkBody(`https://a/${"x".repeat(3000)}`, "https://a/"), null);
  const form = { action: "https://shop.example/login", method: "post", enctype: "multipart/form-data", fields: [] };
  assert.deepEqual(s.formBody(form, "https://shop.example/"), { form, provenance: { page_url: "https://shop.example/" } });
  assert.equal(s.formBody(null, "https://a/"), null);
  assert.equal(s.formBody({ ...form, action: "javascript:x" }, "https://a/"), null);
  assert.equal(s.sendSource({ linkUrl: "https://a/", editable: true }), "link");
  assert.equal(s.sendSource({ editable: true }), "form");
  assert.equal(s.sendSource({ pageUrl: "https://a/" }), "page");
  assert.equal(s.sentText("Recast"), "Opened in HEXE · Recast · not sent");
});

/** A fake document and form controls, shaped like the DOM's. */
function fakeDoc(forms, focused) {
  return { activeElement: focused, forms, URL: "https://shop.example/page" };
}
const input = (name, value, type = "text", more = {}) => ({ tagName: "INPUT", type, name, value, ...more });
/** A form whose controls are text inputs, or File-likes as file inputs. */
function fakeForm(action, method, enctype, entries) {
  const elements = entries.map(([n, v]) => (typeof v === "string" ? input(n, v) : input(n, "", "file", { files: [v] })));
  return { action, method, enctype, elements };
}

test("readForm reads the focused field's form, else the only one, files without contents", () => {
  const login = fakeForm("https://shop.example/login", "post", "multipart/form-data",
    [["user", "ann"], ["avatar", { name: "me.png", type: "image/png", size: 9 }]]);
  const search = fakeForm("https://shop.example/s", "get", "application/x-www-form-urlencoded", [["q", "x"]]);
  assert.deepEqual(s.readForm(fakeDoc([search, login], { form: login })), {
    action: "https://shop.example/login", method: "post", enctype: "multipart/form-data",
    fields: [{ name: "user", value: "ann" }, { name: "avatar", file: { name: "me.png", type: "image/png" } }],
  });
  // No focused form: the page's only form, else none.
  assert.equal(s.readForm(fakeDoc([search], null)).action, "https://shop.example/s");
  assert.equal(s.readForm(fakeDoc([search, login], { form: null })), null);
  assert.equal(s.readForm(fakeDoc([], null)), null);
  // Caps: fields, names and values.
  const entries = [];
  for (let i = 0; i < 300; i++) entries.push([`n${i}`.padEnd(400, "x"), "v".repeat(20_000)]);
  const r = s.readForm(fakeDoc([fakeForm("https://a/", "post", "", entries)], null));
  assert.equal(r.fields.length, s.FORM_CAPS.fields);
  assert.equal(r.fields[0].name.length, s.FORM_CAPS.name);
  assert.equal(r.fields[0].value.length, s.FORM_CAPS.value);
  assert.equal(r.enctype, "application/x-www-form-urlencoded");
  // Self-contained: executeScript serialises it, so it names no module binding.
  const src = s.readForm.toString();
  for (const name of ["FORM_CAPS", "PageLog", "withoutFragment", "keyOf"]) assert.ok(!src.includes(name), name);
});

test("readForm never builds a FormData, so the page's formdata listener sees nothing (QA-2992)", () => {
  const saved = globalThis.FormData;
  let built = 0;
  globalThis.FormData = class { constructor() { built += 1; } };
  try {
    const form = fakeForm("https://shop.example/a", "post", "", [["q", "x"]]);
    assert.deepEqual(s.readForm(fakeDoc([form], null)).fields, [{ name: "q", value: "x" }]);
    assert.equal(built, 0);
    assert.ok(!s.readForm.toString().includes("FormData("), "no FormData in the injected source");
  } finally {
    globalThis.FormData = saved;
  }
});

test("readForm keeps what a submission without a submitter keeps (QA-2992)", () => {
  const off = { matches: (q) => q === ":disabled" };
  const elements = [
    input("user", "ann"),
    input("gone", "x", "text", off), // disabled, also by a disabled fieldset
    input("", "nameless"),
    input("go", "Send", "submit"),
    input("pic", "", "image"),
    input("again", "", "reset"),
    input("b", "", "button"),
    { tagName: "BUTTON", type: "submit", name: "btn", value: "1" },
    { tagName: "FIELDSET", name: "fs" },
    input("tos", "yes", "checkbox", { checked: true }),
    input("news", "yes", "checkbox", { checked: false }),
    input("plain", "", "checkbox", { checked: true, hasAttribute: () => false }),
    input("size", "s", "radio", { checked: false }),
    input("size", "m", "radio", { checked: true }),
    { tagName: "SELECT", name: "tags", options: [{ selected: true, value: "a" }, { selected: false, value: "b" }, { selected: true, value: "c" }, { selected: true, value: "d", disabled: true }] },
    { tagName: "TEXTAREA", name: "note", value: "hi\nthere" },
    input("cv", "", "file", { files: [] }),
    input("_charset_", "", "hidden"),
  ];
  const r = s.readForm(fakeDoc([{ action: "https://shop.example/a", method: "post", enctype: "", elements }], null));
  assert.deepEqual(r.fields, [
    { name: "user", value: "ann" },
    { name: "tos", value: "yes" },
    { name: "plain", value: "on" },
    { name: "size", value: "m" },
    { name: "tags", value: "a" },
    { name: "tags", value: "c" },
    { name: "note", value: "hi\nthere" },
    { name: "cv", file: { name: "", type: "application/octet-stream" } },
    { name: "_charset_", value: "UTF-8" },
  ]);
});

test("readForm reads action, method and enctype past a clobbering field (BX5 review)", () => {
  // A form whose fields named `action` and `enctype` shadow the properties, as the
  // DOM does; the real values come from HTMLFormElement.prototype's getters.
  class FakeFormElement {}
  for (const k of ["action", "method", "enctype"]) {
    Object.defineProperty(FakeFormElement.prototype, k, { get() { return this.attrs[k]; } });
  }
  const form = Object.create(FakeFormElement.prototype);
  form.attrs = { action: "https://shop.example/up", method: "post", enctype: "multipart/form-data" };
  Object.defineProperty(form, "action", { value: { tagName: "INPUT" } });
  Object.defineProperty(form, "enctype", { value: { tagName: "INPUT" } });
  Object.defineProperty(FakeFormElement.prototype, "elements", { get() { return this.attrs.elements; } });
  form.attrs.elements = [input("enctype", "x")];
  Object.defineProperty(form, "elements", { value: { tagName: "INPUT" } });
  const saved = globalThis.HTMLFormElement;
  globalThis.HTMLFormElement = FakeFormElement;
  try {
    const r = s.readForm(fakeDoc([form], null));
    assert.deepEqual(r.fields, [{ name: "enctype", value: "x" }], "controls come through the elements getter");
    assert.equal(r.action, "https://shop.example/up");
    assert.equal(r.enctype, "multipart/form-data");
    assert.equal(r.method, "post");
  } finally {
    globalThis.HTMLFormElement = saved;
  }
});
