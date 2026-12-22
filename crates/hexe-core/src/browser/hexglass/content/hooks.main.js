// Watch canaries, the page's MAIN world (docs/ux/hexglass.md §10.2, §10.3; BX7).
// Registered by the worker only for the sites the user watches (never by default),
// at document_start in every frame, before the page's own scripts. It holds no
// secret: only the public `cnry_` prefix. A wrapped sink tests its string argument
// for the prefix with originals captured here, and on a match fires one DOM event
// `hexglass:sink` whose detail is a JSON string (≤ 16 KiB): the sink, up to 4
// distinct token-shaped candidates with up to 240 characters on each side, and the stack.
// The worker matches the candidates against the watchlist, which never comes here.
// A wrapper keeps the original's name and length, never changes an argument or a
// return value, and still calls the original when its own check throws.
// A classic script (content scripts are not modules); `node --test` runs it in a
// vm context over a fake DOM (test/hooks.test.mjs).

(function hexglassHooks(g) {
  "use strict";
  if (!g || g.__hexglassHooks) return;
  try {
    Object.defineProperty(g, "__hexglassHooks", { value: true });
  } catch {
    return;
  }

  const PREFIX = "cnry_";
  const EVENT = "hexglass:sink";
  const MAX_DETAIL = 16 * 1024;
  const MAX_CANDIDATES = 4;
  // Matches looked at per sink call (repeats of one token included).
  const MAX_SCANNED = 256;
  const SIDE = 240;
  const MAX_STACK = 4096;
  const ATTRS = ["src", "href", "srcdoc", "action", "formaction", "xlink:href"];

  // Originals, before any page script can replace them.
  const R = g.Reflect;
  const apply = R.apply;
  const construct = R.construct;
  const defineProperty = Object.defineProperty;
  const getOwnDescriptor = Object.getOwnPropertyDescriptor;
  const indexOf = String.prototype.indexOf;
  const arrayIndexOf = Array.prototype.indexOf;
  const slice = String.prototype.slice;
  const toLower = String.prototype.toLowerCase;
  const test = RegExp.prototype.test;
  const exec = RegExp.prototype.exec;
  const stringify = JSON.stringify;
  const join = Array.prototype.join;
  const ErrorCtor = g.Error;
  const CustomEventCtor = g.CustomEvent;
  const dispatch = g.EventTarget && g.EventTarget.prototype.dispatchEvent;
  const doc = g.document;
  const TrustedHTML = g.TrustedHTML;
  const TrustedScript = g.TrustedScript;
  const TrustedScriptURL = g.TrustedScriptURL;
  const isTrusted = (v) =>
    (TrustedHTML && v instanceof TrustedHTML) || (TrustedScript && v instanceof TrustedScript) ||
    (TrustedScriptURL && v instanceof TrustedScriptURL);
  const TOKEN = /cnry_[0-9A-Za-z]{4,40}/g;
  const ON = /^on/i;

  /** The string a sink takes from `v`, or "" for anything else (an object's own
   * `toString` is never called here: that could run page code twice). */
  function text(v) {
    if (typeof v === "string") return v;
    if (v !== null && typeof v === "object" && isTrusted(v)) return String(v);
    return "";
  }

  /** The stack without this file's frames (the first line is the message). */
  function stack() {
    let s = "";
    try {
      s = String(new ErrorCtor().stack || "");
    } catch {
      return "";
    }
    const lines = s.split("\n");
    const kept = [];
    for (let i = 1; i < lines.length; i += 1) {
      if (apply(indexOf, lines[i], ["hooks.main.js"]) >= 0) continue;
      kept.push(lines[i]);
    }
    const out = apply(join, kept, ["\n"]);
    return out.length > MAX_STACK ? apply(slice, out, [0, MAX_STACK]) : out;
  }

  /** Up to 4 distinct candidates in `s`: the token and up to 240 characters
   * each side. A token already taken is skipped (the first place it occurs
   * is kept), so one token repeated cannot crowd out the others. The scan
   * stops after a bounded number of matches. */
  function candidates(s) {
    const out = [];
    const taken = [];
    TOKEN.lastIndex = 0;
    let m;
    let scanned = 0;
    while (out.length < MAX_CANDIDATES && scanned < MAX_SCANNED && (m = apply(exec, TOKEN, [s])) !== null) {
      scanned += 1;
      const token = m[0];
      if (apply(arrayIndexOf, taken, [token]) >= 0) continue;
      taken[taken.length] = token;
      const at = m.index;
      const from = Math.max(0, at - SIDE);
      const to = Math.min(s.length, at + token.length + SIDE);
      out[out.length] = { token, text: apply(slice, s, [from, to]) };
    }
    TOKEN.lastIndex = 0;
    return out;
  }

  /** Reports `value` reaching `sink`, when it carries the prefix. Never throws. */
  function check(sink, value, lead = "") {
    try {
      const s = text(value);
      if (!s || apply(indexOf, s, [PREFIX]) < 0) return;
      const found = candidates(lead + s);
      if (found.length === 0) return;
      let detail = stringify({ v: 1, sink, candidates: found, stack: stack() });
      while (detail.length > MAX_DETAIL && found.length > 1) {
        found.pop();
        detail = stringify({ v: 1, sink, candidates: found, stack: "" });
      }
      if (detail.length > MAX_DETAIL || !doc || !dispatch || !CustomEventCtor) return;
      apply(dispatch, doc, [new CustomEventCtor(EVENT, { detail })]);
    } catch {
      // A hook never breaks the page.
    }
  }

  /** Copies `from`'s name and length onto `to`. */
  function same(to, from) {
    try {
      defineProperty(to, "name", { value: from.name, configurable: true });
      defineProperty(to, "length", { value: from.length, configurable: true });
    } catch {
      // Keep the wrapper's own.
    }
    return to;
  }

  /** Wraps the setter of `proto[prop]`. */
  function setter(proto, prop, sink) {
    if (!proto) return;
    const d = getOwnDescriptor(proto, prop);
    if (!d || typeof d.set !== "function" || !d.configurable) return;
    const set = d.set;
    const wrapped = same(
      {
        set(v) {
          check(sink, v);
          return apply(set, this, [v]);
        },
      }.set,
      set,
    );
    defineProperty(proto, prop, { get: d.get, set: wrapped, enumerable: d.enumerable, configurable: true });
  }

  /** Wraps the method `obj[name]`; `pick(args)` gives what to check. */
  function method(obj, name, sink, pick) {
    if (!obj) return;
    const orig = obj[name];
    if (typeof orig !== "function") return;
    const wrapped = same(
      {
        [name](...args) {
          try {
            const [value, lead] = pick(args);
            check(sink, value, lead);
          } catch {
            // The original still runs.
          }
          return apply(orig, this, args);
        },
      }[name],
      orig,
    );
    try {
      defineProperty(obj, name, { value: wrapped, writable: true, configurable: true, enumerable: false });
    } catch {
      // A frozen object stays as it is.
    }
  }

  /** setAttribute's names worth watching (§10.2). */
  function watchedAttr(name) {
    if (typeof name !== "string") return false;
    const n = apply(toLower, name, []);
    return apply(test, ON, [n]) || ATTRS.includes(n);
  }

  setter(g.Element && g.Element.prototype, "innerHTML", "innerHTML");
  setter(g.Element && g.Element.prototype, "outerHTML", "outerHTML");
  setter(g.ShadowRoot && g.ShadowRoot.prototype, "innerHTML", "innerHTML");
  setter(g.HTMLScriptElement && g.HTMLScriptElement.prototype, "src", "script.src");
  setter(g.HTMLIFrameElement && g.HTMLIFrameElement.prototype, "src", "iframe.src");
  setter(g.HTMLIFrameElement && g.HTMLIFrameElement.prototype, "srcdoc", "iframe.srcdoc");
  setter(g.HTMLAnchorElement && g.HTMLAnchorElement.prototype, "href", "a.href");

  method(g.Element && g.Element.prototype, "insertAdjacentHTML", "insertAdjacentHTML", (a) => [a[1]]);
  method(g.Range && g.Range.prototype, "createContextualFragment", "createContextualFragment", (a) => [a[0]]);
  const all = (a) => [apply(join, a.map(text), [""])];
  method(g.Document && g.Document.prototype, "write", "document.write", all);
  method(g.Document && g.Document.prototype, "writeln", "document.write", all);
  method(g, "setTimeout", "setTimeout", (a) => [typeof a[0] === "string" ? a[0] : ""]);
  method(g, "setInterval", "setInterval", (a) => [typeof a[0] === "string" ? a[0] : ""]);
  method(g.Element && g.Element.prototype, "setAttribute", "setAttribute", (a) =>
    watchedAttr(a[0]) ? [a[1], `${a[0]}="`] : [""]);
  method(g.Element && g.Element.prototype, "setAttributeNS", "setAttribute", (a) =>
    watchedAttr(a[1]) ? [a[2], `${a[1]}="`] : [""]);

  // The Function constructor, called or with `new`; every function's
  // `constructor` points to the wrapper, so `(function(){}).constructor` is it too.
  const F = g.Function;
  if (typeof F === "function") {
    const W = same(
      function Function(...args) {
        try {
          check("Function", apply(join, args.map(text), ["\n"]));
        } catch {
          // The original still runs.
        }
        return new.target ? construct(F, args, new.target) : apply(F, this, args);
      },
      F,
    );
    try {
      defineProperty(W, "prototype", { value: F.prototype, writable: false });
      defineProperty(F.prototype, "constructor", { value: W, writable: true, configurable: true, enumerable: false });
      defineProperty(g, "Function", { value: W, writable: true, configurable: true, enumerable: false });
    } catch {
      // Left unwrapped.
    }
  }
})(globalThis);
