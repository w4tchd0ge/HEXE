// Watch canaries, the content scripts over a fake DOM (docs/ux/hexglass.md §10.2,
// §10.3, BX7): hooks.main.js (MAIN world) and relay.js (isolated world).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import vm from "node:vm";

const HOOKS = readFileSync(new URL("../content/hooks.main.js", import.meta.url), "utf8");
const RELAY = readFileSync(new URL("../content/relay.js", import.meta.url), "utf8");
const ID = "cnry_7fQ2xZabcd";

/** A fake page: prototypes with the sinks, each recording its calls. */
function page() {
  const calls = [];
  const events = [];
  const ctx = vm.createContext({ console });
  vm.runInContext(`
    class EventTarget {
      constructor() { this.l = {}; }
      addEventListener(t, f) { (this.l[t] ||= []).push(f); }
      dispatchEvent(e) { for (const f of this.l[e.type] || []) f(e); return true; }
    }
    class CustomEvent { constructor(type, init) { this.type = type; this.detail = init && init.detail; } }
    class Element extends EventTarget {
      set innerHTML(v) { calls.push(["innerHTML", this, v]); }
      get innerHTML() { return "inner"; }
      set outerHTML(v) { calls.push(["outerHTML", this, v]); }
      insertAdjacentHTML(pos, v) { calls.push(["insertAdjacentHTML", this, pos, v]); return "iah"; }
      setAttribute(n, v) { calls.push(["setAttribute", this, n, v]); }
      setAttributeNS(ns, n, v) { calls.push(["setAttributeNS", this, ns, n, v]); }
    }
    class ShadowRoot { set innerHTML(v) { calls.push(["shadow", this, v]); } }
    class HTMLScriptElement extends Element { set src(v) { calls.push(["script.src", this, v]); } }
    class HTMLIFrameElement extends Element {
      set src(v) { calls.push(["iframe.src", this, v]); }
      set srcdoc(v) { calls.push(["iframe.srcdoc", this, v]); }
    }
    class HTMLAnchorElement extends Element { set href(v) { calls.push(["a.href", this, v]); } }
    class Range { createContextualFragment(v) { calls.push(["ccf", this, v]); return "frag"; } }
    class Document extends EventTarget {
      write(...a) { calls.push(["write", this, ...a]); }
      writeln(...a) { calls.push(["writeln", this, ...a]); }
    }
    // Class declarations are not global properties: the hooks read them from globalThis.
    Object.assign(globalThis, { EventTarget, CustomEvent, Element, ShadowRoot, HTMLScriptElement,
      HTMLIFrameElement, HTMLAnchorElement, Range, Document });
    var document = new Document();
    function setTimeout(f, ms) { calls.push(["setTimeout", this, f, ms]); return 7; }
    function setInterval(f, ms) { calls.push(["setInterval", this, f, ms]); return 8; }
  `, ctx);
  ctx.calls = calls;
  vm.runInContext("var calls = globalThis.calls;", ctx);
  // The page listens like the relay would.
  vm.runInContext(`document.addEventListener("hexglass:sink", (e) => globalThis.events.push(e.detail));`, Object.assign(ctx, { events }));
  vm.runInContext(HOOKS, ctx, { filename: "hooks.main.js" });
  return { ctx, calls, events, run: (code) => vm.runInContext(code, ctx) };
}

const reported = (events) => events.map((d) => { assert.equal(typeof d, "string"); return JSON.parse(d); });

test("each sink reports a cnry_ string and calls the original once, same this and arguments", () => {
  const p = page();
  const cases = [
    ["var e = new Element(); e.innerHTML = 'x " + ID + "'; e", "innerHTML"],
    ["var e = new Element(); e.outerHTML = '" + ID + "'; e", "outerHTML"],
    ["var e = new Element(); e.insertAdjacentHTML('beforeend', '" + ID + "'); e", "insertAdjacentHTML"],
    ["var e = new Range(); e.createContextualFragment('" + ID + "'); e", "createContextualFragment"],
    ["document.write('a', '" + ID + "'); document", "document.write"],
    ["document.writeln('" + ID + "'); document", "document.write"],
    ["setTimeout('go(\"" + ID + "\")', 1); globalThis", "setTimeout"],
    ["setInterval('go(\"" + ID + "\")', 1); globalThis", "setInterval"],
    ["var e = new Element(); e.setAttribute('onclick', '" + ID + "'); e", "setAttribute"],
    ["var e = new Element(); e.setAttributeNS(null, 'xlink:href', '" + ID + "'); e", "setAttribute"],
    ["var e = new HTMLScriptElement(); e.src = '/x?" + ID + "'; e", "script.src"],
    ["var e = new HTMLIFrameElement(); e.src = '/x?" + ID + "'; e", "iframe.src"],
    ["var e = new HTMLIFrameElement(); e.srcdoc = '" + ID + "'; e", "iframe.srcdoc"],
    ["var e = new HTMLAnchorElement(); e.href = '/x?" + ID + "'; e", "a.href"],
    ["var e = new ShadowRoot(); e.innerHTML = '" + ID + "'; e", "innerHTML"],
  ];
  for (const [code, sink] of cases) {
    p.calls.length = 0;
    p.events.length = 0;
    const self = p.run(code);
    assert.equal(p.calls.length, 1, code);
    assert.equal(p.calls[0][1], self, `${code}: same this`);
    assert.ok(p.calls[0].some((a) => typeof a === "string" && a.includes(ID)), `${code}: same argument`);
    const [d] = reported(p.events);
    assert.equal(d.sink, sink, code);
    assert.equal(d.candidates[0].token, ID);
    assert.ok(d.candidates[0].text.includes(ID));
  }
});

test("return values are the original's; no report without the prefix", () => {
  const p = page();
  assert.equal(p.run("new Element().insertAdjacentHTML('x', '<b>hi</b>')"), "iah");
  assert.equal(p.run("new Range().createContextualFragment('hi')"), "frag");
  assert.equal(p.run("setTimeout('x', 1)"), 7);
  assert.equal(p.run("var e = new Element(); e.innerHTML = 'cnr_y nope'; e.innerHTML"), "inner");
  assert.equal(p.events.length, 0);
  assert.equal(p.calls.length, 4);
});

test("names and lengths are kept", () => {
  const p = page();
  assert.equal(p.run("Element.prototype.insertAdjacentHTML.name"), "insertAdjacentHTML");
  assert.equal(p.run("Element.prototype.insertAdjacentHTML.length"), 2);
  assert.equal(p.run("Object.getOwnPropertyDescriptor(Element.prototype, 'innerHTML').set.name"), "set innerHTML");
  assert.equal(p.run("Function.name"), "Function");
  assert.equal(p.run("Function.length"), 1);
});

test("Function with and without new, and through a function's constructor", () => {
  const p = page();
  assert.equal(p.run(`new Function('a', 'return a + "${ID}"')(1)`), `1${ID}`);
  assert.equal(p.run(`Function('return 2')()`), 2);
  assert.equal(p.run(`(function(){}).constructor('return "${ID}"')()`), ID);
  assert.equal(p.run("(function(){}) instanceof Function"), true);
  const sinks = reported(p.events).map((d) => d.sink);
  assert.deepEqual(sinks, ["Function", "Function"]);
});

test("a function given to setTimeout is not a sink; setAttribute only for the listed names", () => {
  const p = page();
  p.run(`setTimeout(function(){ "${ID}" }, 1)`);
  p.run(`new Element().setAttribute('title', '${ID}')`);
  p.run(`new Element().setAttribute('data-x', '${ID}')`);
  assert.equal(p.events.length, 0);
  for (const n of ["onload", "ONERROR", "src", "href", "srcdoc", "action", "formaction", "xlink:href"]) {
    p.run(`new Element().setAttribute('${n}', '${ID}')`);
  }
  const ds = reported(p.events);
  assert.equal(ds.length, 8);
  assert.ok(ds[0].candidates[0].text.startsWith('onload="'));
});

test("a hook that throws still calls the original", () => {
  const p = page();
  // A page breaks JSON.stringify: the report fails, the sink still runs.
  p.run("JSON.stringify = () => { throw new Error('x'); }");
  p.run(`var e = new Element(); e.innerHTML = '${ID}'`);
  assert.equal(p.calls.length, 1);
  // A value whose coercion throws is never coerced by the hook.
  p.run(`new Element().insertAdjacentHTML('x', { toString() { throw new Error('y'); } })`);
  assert.equal(p.calls.length, 2);
});

test("the detail is one JSON string of at most 16 KiB, up to 4 candidates, 240 each side", () => {
  const p = page();
  const many = Array.from({ length: 6 }, (_, i) => `cnry_tok${i}abcd`).join(" ");
  p.run(`new Element().innerHTML = ${JSON.stringify(`${"x".repeat(1000)}${many}${"y".repeat(1000)}`)}`);
  const [d] = reported(p.events);
  assert.equal(d.candidates.length, 4);
  for (const c of d.candidates) assert.ok(c.text.length <= 240 * 2 + 40);
  p.events.length = 0;
  const huge = Array.from({ length: 4 }, (_, i) => `cnry_big${i}abcd${"z".repeat(5000)}`).join("");
  p.run(`new Element().innerHTML = ${JSON.stringify(huge)}`);
  assert.ok(p.events[0].length <= 16 * 1024);
});

test("a token repeated in one string is one candidate; the other canaries still reach the worker", () => {
  const p = page();
  const a = "cnry_AAAAbbbb11";
  const b = "cnry_CCCCdddd22";
  const repeated = Array.from({ length: 8 }, () => `<a title=${a}>${a}</a>`).join("");
  p.run(`new Element().innerHTML = ${JSON.stringify(`${repeated}<i>${b}</i>`)}`);
  const [d] = reported(p.events);
  assert.deepEqual(d.candidates.map((c) => c.token), [a, b], "each token once, in first-seen order");
});

test("installed once: a second run wraps nothing twice", () => {
  const p = page();
  vm.runInContext(HOOKS, p.ctx);
  p.run(`new Element().innerHTML = '${ID}'`);
  assert.equal(p.events.length, 1);
  assert.equal(p.calls.length, 1);
});

/** The relay over a fake isolated world. */
function relay(clock = { now: 0 }) {
  const sent = [];
  const listeners = [];
  const ctx = vm.createContext({
    chrome: { runtime: { sendMessage: (m) => { sent.push(m); return Promise.resolve(); } } },
    document: { addEventListener: (t, f) => listeners.push([t, f]) },
    Date: { now: () => clock.now },
  });
  vm.runInContext(RELAY, ctx);
  const fire = (detail) => { for (const [t, f] of listeners) if (t === "hexglass:sink") f({ detail }); };
  return { sent, fire, clock };
}

test("the relay: strings of at most 16 KiB, 20 a second, only canary.sighting", () => {
  const r = relay();
  r.fire({ not: "a string" });
  r.fire("");
  r.fire("x".repeat(16 * 1024 + 1));
  r.fire(7);
  assert.equal(r.sent.length, 0);
  for (let i = 0; i < 25; i += 1) r.fire(`{"n":${i}}`);
  assert.equal(r.sent.length, 20);
  assert.ok(r.sent.every((m) => m.type === "canary.sighting" && typeof m.raw === "string" && Object.keys(m).length === 2));
  r.clock.now = 1000;
  r.fire("{}");
  assert.equal(r.sent.length, 21);
});
