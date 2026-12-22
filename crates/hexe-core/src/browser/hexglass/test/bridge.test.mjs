import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import * as b from "../background/bridge.js";
import * as p from "../protocol.js";

const v = JSON.parse(readFileSync(fileURLToPath(new URL("../../../bridge/testdata/handshake.json", import.meta.url)), "utf8"));
const file = JSON.stringify({ v: 1, port: 41999, secret: v.secret });

test("back-off doubles from 1 s and stops at 30 s", () => {
  assert.deepEqual([0, 1, 2, 3, 4, 5, 6, 7, 100].map(b.backoffMs), [1000, 2000, 4000, 8000, 16000, 30000, 30000, 30000, 30000]);
  assert.equal(b.backoffMs(-1), 1000);
  assert.equal(b.backoffMs(NaN), 1000);
});

test("bridge.json parses or names what is wrong", () => {
  const c = b.parseBridgeFile(file);
  assert.equal(c.port, 41999);
  assert.equal(p.bytesToHex(c.secret), v.secret);
  for (const [bad, why] of [
    ["", /not JSON/],
    ["[]", /not an object/],
    ['{"v":2,"port":1,"secret":"00"}', /version/],
    [JSON.stringify({ v: 1, port: 0, secret: v.secret }), /port/],
    [JSON.stringify({ v: 1, port: 65536, secret: v.secret }), /port/],
    [JSON.stringify({ v: 1, port: "1", secret: v.secret }), /port/],
    [JSON.stringify({ v: 1, port: 1, secret: "abcd" }), /secret/],
    [JSON.stringify({ v: 1, port: 1 }), /secret/],
  ]) {
    assert.throws(() => b.parseBridgeFile(bad), why, bad);
  }
  assert.equal(b.bridgeUrl(41999), "ws://127.0.0.1:41999/");
});

test("close reasons and the status line", () => {
  assert.equal(b.closeReason(1006, "", false, false), "HEXE is not running");
  assert.equal(b.closeReason(4003, "bad mac", true, false), "HEXE refused the handshake");
  assert.equal(b.closeReason(4001, "", true, false), "HEXE speaks another protocol version");
  assert.equal(b.closeReason(1001, "replaced", true, true), "replaced by another connection");
  assert.equal(b.closeReason(1001, "closing", true, true), "HEXE closed the connection");
  assert.equal(b.closeReason(1006, "", true, true), "the connection was lost");
  assert.equal(b.closeReason(1011, "status timed out", true, true), "HEXE did not answer");
  assert.equal(b.statusLine({ connected: true, project: "shop" }), "connected · shop");
  assert.equal(b.statusLine({ connected: false, reason: "HEXE is not running" }), "not connected · HEXE is not running");
  assert.equal(b.statusLine(undefined), "connecting…");
  assert.equal(b.statusLine({ connected: false, reason: "connecting" }), "connecting…");
  assert.match(b.LAUNCH_HINT, /navigation menu › HEXE's browser/);
});

/** A fake socket and fake timers driving one Bridge. */
function rig({ serverMac = v.server_mac } = {}) {
  const timers = [];
  const sockets = [];
  const states = [];
  const pushes = [];
  const bridge = new b.Bridge({
    readConfig: async () => file,
    makeSocket: (url) => {
      const ws = {
        url, sent: [], closed: null,
        send(t) { this.sent.push(t); },
        // As browsers do: only 1000 and 3000–4999 may be sent.
        close(code, why) {
          if (code !== undefined && code !== 1000 && (code < 3000 || code > 4999)) {
            throw new DOMException(`invalid close code ${code}`, "InvalidAccessError");
          }
          this.closed = { code, why };
        },
      };
      sockets.push(ws);
      return ws;
    },
    onState: (s) => states.push(s),
    onPush: (type, body) => pushes.push({ type, body }),
    setTimeout: (f, ms) => { timers.push({ f, ms }); return timers.length; },
    clearTimeout: () => {},
    now: () => 0,
    random: () => p.hexToBytes(v.client_nonce),
  });
  const frame = async (ws, obj) => { ws.onmessage({ data: JSON.stringify(obj) }); await new Promise((r) => setTimeout(r, 20)); };
  const handshake = async (ws) => {
    ws.onopen();
    await frame(ws, { v: 1, type: "challenge", body: { nonce: v.nonce } });
    await frame(ws, { v: 1, re: 1, type: "welcome", body: { version: 1, mac: serverMac } });
    await frame(ws, { v: 1, type: "event.status", body: { project: "shop" } });
  };
  return { pushes,  bridge, timers, sockets, states, frame, handshake };
}

const tick = () => new Promise((r) => setTimeout(r, 20));

test("the handshake, the status, the keepalive and a ping", async () => {
  const r = rig();
  r.bridge.start();
  await tick();
  const ws = r.sockets[0];
  assert.equal(ws.url, "ws://127.0.0.1:41999/");
  await r.handshake(ws);
  const hello = JSON.parse(ws.sent[0]);
  assert.equal(hello.type, "hello");
  assert.equal(hello.body.mac, v.client_mac);
  assert.equal(hello.body.client_nonce, v.client_nonce);
  assert.deepEqual(hello.body.versions, [1]);
  assert.equal(ws.closed, null);
  assert.equal(b.statusLine(r.bridge.state), "connected · shop");
  // The keepalive is armed at 20 s and sends a ping.
  const keep = r.timers.find((t) => t.ms === b.KEEPALIVE_MS);
  assert.ok(keep);
  keep.f();
  assert.equal(JSON.parse(ws.sent.at(-1)).type, "ping");
  // A popup ping resolves with its reply.
  const pinged = r.bridge.ping();
  const id = JSON.parse(ws.sent.at(-1)).id;
  await r.frame(ws, { v: 1, re: id, type: "ok", body: { t: 1 } });
  assert.equal(await pinged, 0);
  r.bridge.stop();
});

test("a wrong server MAC closes with 4003 and says so (R3-2)", async () => {
  const r = rig({ serverMac: v.client_mac });
  r.bridge.start();
  await tick();
  const ws = r.sockets[0];
  await r.handshake(ws);
  assert.equal(ws.closed.code, 4003);
  ws.onclose({ code: 4003, reason: "bad server mac" });
  assert.equal(b.statusLine(r.bridge.state), "not connected · not HEXE (its identity check failed)");
  assert.equal(r.timers.at(-1).ms, 1000);
});

test("HEXE gone: retries back off and re-read bridge.json", async () => {
  const r = rig();
  r.bridge.start();
  await tick();
  for (let i = 0; i < 7; i++) {
    const ws = r.sockets.at(-1);
    ws.onclose({ code: 1006, reason: "" });
    assert.equal(b.statusLine(r.bridge.state), "not connected · HEXE is not running");
    r.timers.at(-1).f();
    await tick();
  }
  const waits = r.timers.map((t) => t.ms).filter((ms) => ms !== b.HANDSHAKE_MS);
  assert.deepEqual(waits, [1000, 2000, 4000, 8000, 16000, 30000, 30000]);
  assert.equal(r.sockets.length, 8, "each retry opened a new socket");
  // A successful session resets the back-off.
  await r.handshake(r.sockets.at(-1));
  r.sockets.at(-1).onclose({ code: 1001, reason: "closing" });
  assert.equal(b.statusLine(r.bridge.state), "not connected · HEXE closed the connection");
  assert.equal(r.timers.at(-1).ms, 1000);
  r.bridge.stop();
});

test("a ping while not connected fails at once", async () => {
  const r = rig();
  await assert.rejects(r.bridge.ping(), /not connected/);
});

test("no welcome within 10 s: closed with a valid code, then a retry", async () => {
  const r = rig();
  r.bridge.start();
  await tick();
  const ws = r.sockets[0];
  ws.onopen();
  const timer = r.timers.find((t) => t.ms === b.HANDSHAKE_MS);
  assert.ok(timer, "a handshake timer is armed");
  timer.f();
  assert.equal(ws.closed.code, b.CLOSE_HEXGLASS);
  ws.onclose({ code: b.CLOSE_HEXGLASS, reason: "handshake timeout" });
  assert.equal(b.statusLine(r.bridge.state), "not connected · the handshake did not finish in time");
  assert.equal(r.timers.at(-1).ms, 1000, "a retry is scheduled");
  r.bridge.stop();
});

test("a binary frame closes with a code the browser accepts", async () => {
  const r = rig();
  r.bridge.start();
  await tick();
  const ws = r.sockets[0];
  ws.onopen();
  ws.onmessage({ data: new ArrayBuffer(2) });
  await tick();
  assert.equal(ws.closed.code, b.CLOSE_HEXGLASS);
  r.bridge.stop();
});

test("a close that throws still ends the socket and retries", async () => {
  const r = rig();
  r.bridge.start();
  await tick();
  const ws = r.sockets[0];
  ws.close = () => { throw new Error("boom"); };
  r.bridge.fail({ ws, why: null, handshake: null }, 4000, "x", "gone");
  assert.equal(r.bridge.socket, null);
  assert.equal(b.statusLine(r.bridge.state), "not connected · gone");
  assert.equal(r.timers.at(-1).ms, 1000);
  r.bridge.stop();
});

test("a missed keepalive answer closes and reconnects", async () => {
  const r = rig();
  r.bridge.start();
  await tick();
  const ws = r.sockets[0];
  await r.handshake(ws);
  r.timers.find((t) => t.ms === b.KEEPALIVE_MS).f();
  // The ping's answer timer runs out.
  r.timers.filter((t) => t.ms === b.ANSWER_MS).at(-1).f();
  await tick();
  assert.equal(ws.closed.code, b.CLOSE_HEXGLASS);
  ws.onclose({ code: b.CLOSE_HEXGLASS, reason: "keepalive" });
  assert.equal(b.statusLine(r.bridge.state), "not connected · HEXE stopped answering");
  assert.equal(r.timers.at(-1).ms, 1000);
  r.bridge.stop();
});

test("the status body is kept and an error carries HEXE's code (BX3)", async () => {
  const r = rig();
  r.bridge.start();
  await tick();
  const ws = r.sockets[0];
  await r.handshake(ws);
  await r.frame(ws, { v: 1, type: "event.status", body: { project: "shop", intercept: { on: true, pending: 2 }, capabilities: ["hexe.go"], menu: { letters: { traffic: "t" } } } });
  assert.equal(r.bridge.state.status.intercept.pending, 2);
  assert.deepEqual(r.bridge.state.status.capabilities, ["hexe.go"]);
  const going = r.bridge.call("hexe.go", { to: "held" });
  const id = JSON.parse(ws.sent.at(-1)).id;
  const refused = assert.rejects(going, (e) => e.code === "busy" && /busy/.test(e.message));
  await r.frame(ws, { v: 1, re: id, type: "error", body: { code: "busy", message: "HEXE is busy · close its dialog first" } });
  await refused;
  assert.equal(b.bridgeError(null).code, "error");
  assert.equal(b.statusOf([1]), null);
  // A lost connection drops the status, and a call says why with a code.
  ws.onclose({ code: 1006, reason: "" });
  assert.equal(r.bridge.state.status, null);
  await assert.rejects(r.bridge.call("hexe.go", {}), (e) => e.code === "not_connected");
  r.bridge.stop();
});

test("pushes move the status: intercept, scope generation, decisions (BX4)", async () => {
  const r = rig();
  r.bridge.start();
  await tick();
  const ws = r.sockets[0];
  await r.handshake(ws);
  await r.frame(ws, { v: 1, type: "event.status", body: { project: "shop", scope_generation: 1, intercept: { on: false, pending: 0 } } });
  await r.frame(ws, { v: 1, type: "event.intercept", body: { on: true, pending: 1 } });
  assert.deepEqual(r.bridge.state.status.intercept, { on: true, pending: 1 });
  assert.equal(r.bridge.state.status.project, "shop", "the rest is kept");
  await r.frame(ws, { v: 1, type: "event.scope_changed", body: { generation: 2 } });
  assert.equal(r.bridge.state.status.scope_generation, 2);
  // A generation that is not an integer is ignored.
  await r.frame(ws, { v: 1, type: "event.scope_changed", body: { generation: "x" } });
  assert.equal(r.bridge.state.status.scope_generation, 2);
  await r.frame(ws, { v: 1, type: "event.scope_decision", body: { host: "shop.example", accepted: true } });
  assert.deepEqual(r.pushes.slice(-5).map((p) => p.type), ["event.status", "event.intercept", "event.scope_changed", "event.scope_changed", "event.scope_decision"]);
  assert.equal(r.pushes.at(-1).body.accepted, true);
  r.bridge.stop();
});

test("a frame over HEXE's cap is refused at once with its reason, never sent (BX6 review)", async () => {
  const r = rig();
  r.bridge.start();
  await tick();
  const ws = r.sockets[0];
  await r.handshake(ws);
  const sent = ws.sent.length;
  const timers = r.timers.length;
  // Multi-byte text: the cap is in UTF-8 bytes, not string length.
  const big = { x: "é".repeat(p.MAX_FRAME / 2) };
  await assert.rejects(r.bridge.call("capture.state", big), (e) => e.code === "too_large" && /1 MiB/.test(e.message));
  assert.equal(ws.sent.length, sent, "nothing sent");
  assert.equal(r.timers.length, timers, "no answer awaited");
  assert.equal(r.bridge.pending.size, 0);
  assert.equal(ws.closed, null, "the connection stays");
  assert.equal(b.utf8Length("é"), 2);
  r.bridge.stop();
});
