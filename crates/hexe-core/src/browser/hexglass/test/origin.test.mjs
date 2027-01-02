import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { CONTROL_TYPES, Gate, POPUP_VERBS, mayHandle } from "../background/origin.js";

const ID = "abcdefghijklmnopabcdefghijklmnop";
const popup = { id: ID, url: `chrome-extension://${ID}/ui/menu.html` };
const page = { id: ID, tab: { id: 7 }, frameId: 0, url: "https://shop.example/" };

test("control types equal RequestType::is_control", () => {
  const rs = readFileSync(fileURLToPath(new URL("../../../bridge/protocol.rs", import.meta.url)), "utf8");
  const fn = rs.slice(rs.indexOf("pub const fn is_control"), rs.indexOf("/// Error codes"));
  const variants = [...fn.matchAll(/Self::(\w+)/g)].map((m) => m[1]);
  const names = variants.map((v) => rs.match(new RegExp(`Self::${v} => "([a-z._]+)"`))[1]);
  assert.deepEqual(names, [...CONTROL_TYPES]);
});

test("a content script cannot send a control verb (R3-1)", () => {
  for (const t of CONTROL_TYPES) {
    assert.equal(mayHandle(t, page, ID), false, t);
    assert.equal(mayHandle(t, popup, ID), true, t);
  }
  assert.equal(mayHandle("canary.sighting", page, ID), true);
  assert.equal(mayHandle("capture.buffer", page, ID), true);
});

test("another extension or no sender is refused", () => {
  assert.equal(mayHandle("canary.sighting", { ...page, id: "other" }, ID), false);
  assert.equal(mayHandle("status", undefined, ID), false);
});

test("the menu opened in a tab is an extension page, not a content script", () => {
  const tabbed = { id: ID, tab: { id: 9 }, url: `chrome-extension://${ID}/ui/menu.html` };
  assert.equal(mayHandle("intercept.set", tabbed, ID), true);
  // A page cannot pass for one: its URL is its own, or another extension's.
  for (const url of [`https://chrome-extension.example/${ID}/`, `chrome-extension://${ID}`, `chrome-extension://${ID}x/`, undefined]) {
    assert.equal(mayHandle("intercept.set", { ...page, url }, ID), false, String(url));
  }
});

test("a page script's forged intercept.set is dropped and counted (R3-1, BX4)", () => {
  const gate = new Gate(ID);
  // What a page could make a content script relay: every control verb.
  for (const t of ["intercept.set", "scope.add_host", "hexe.go"]) assert.equal(gate.admit(t, page), false, t);
  assert.equal(gate.dropped, 3);
  // Garbage counts too; the popup's own verbs pass and are not counted.
  assert.equal(gate.admit(undefined, page), false);
  assert.equal(gate.admit("intercept.set", popup), true);
  assert.equal(gate.admit("scope.add_host", popup), true);
  assert.equal(gate.dropped, 4);
  // The popup's port verbs are control verbs or a read.
  const reads = ["scope.check", "history.find", "tag.known"];
  for (const t of POPUP_VERBS) assert.ok(CONTROL_TYPES.includes(t) || reads.includes(t), t);
});

test("a page script cannot send anything to HEXE (R3-1, BX5)", () => {
  const gate = new Gate(ID);
  for (const t of ["traffic.show", "recast.open", "ritual.open", "history.find"]) {
    assert.equal(gate.admit(t, page), false, t);
    assert.equal(gate.admit(t, popup), true, t);
  }
  assert.equal(gate.dropped, 4);
});

test("the worker answers page messages with no send-to verb (R3-1, BX5)", () => {
  // The worker's one-off onMessage acts on nothing; the verbs leave only from the
  // popup's port, a command handler or a context-menu click.
  const main = readFileSync(fileURLToPath(new URL("../background/main.js", import.meta.url)), "utf8");
  const onMessage = main.slice(main.indexOf("api.runtime.onMessage.addListener"));
  const body = onMessage.slice(0, onMessage.indexOf("});") + 3);
  assert.doesNotMatch(body, /bridge\.call|recast\.open|ritual\.open|traffic\.show|executeScript/);
  // executeScript runs only inside the context-menu path and, since BX6, the capture
  // the user chose (the popup's `capture` message or a capture context item).
  const uses = [...main.matchAll(/api\.scripting\.executeScript/g)].length;
  assert.equal(uses, 2);
  const fnBody = (name) => {
    const s = main.slice(main.indexOf(`async function ${name}(`));
    return s.slice(0, s.indexOf("\n}\n"));
  };
  assert.match(fnBody("sendFromMenu"), /executeScript/);
  assert.match(fnBody("capture"), /executeScript/);
  const calls = [...main.matchAll(/await capture\(/g)].length;
  assert.equal(calls, 3, "the popup's capture choice, the login the user named (BX9), and the context-menu click only");
  assert.doesNotMatch(body, /capture|login|replay|identity|tag\./);
});
