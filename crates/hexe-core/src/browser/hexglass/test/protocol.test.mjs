import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import * as p from "../protocol.js";

const vectorsPath = fileURLToPath(new URL("../../../bridge/testdata/handshake.json", import.meta.url));
const v = JSON.parse(readFileSync(vectorsPath, "utf8"));
const protocolRs = readFileSync(fileURLToPath(new URL("../../../bridge/protocol.rs", import.meta.url)), "utf8");

test("shared handshake vectors", async () => {
  assert.equal(v.client_label, p.CLIENT_LABEL);
  assert.equal(v.server_label, p.SERVER_LABEL);
  const secret = p.hexToBytes(v.secret), nonce = p.hexToBytes(v.nonce), cn = p.hexToBytes(v.client_nonce);
  assert.equal(await p.clientMac(secret, nonce, cn), v.client_mac);
  assert.equal(await p.verifyServer(secret, nonce, cn, v.server_mac), true);
});

test("a reflected client MAC or garbage is not HEXE", async () => {
  const secret = p.hexToBytes(v.secret), nonce = p.hexToBytes(v.nonce), cn = p.hexToBytes(v.client_nonce);
  assert.equal(await p.verifyServer(secret, nonce, cn, v.client_mac), false);
  assert.equal(await p.verifyServer(secret, nonce, cn, "zz"), false);
  assert.equal(await p.verifyServer(p.randomNonce(), nonce, cn, v.server_mac), false);
});

test("request types equal the Rust list", () => {
  const names = [...protocolRs.matchAll(/Self::\w+ => "([a-z._]+)",/g)].map((m) => m[1]);
  // The first block of `as_str` arms is RequestType's; ErrorCode's follow.
  assert.deepEqual(names.slice(0, p.REQUEST_TYPES.length), [...p.REQUEST_TYPES]);
});

test("request frames and incoming parsing", () => {
  assert.deepEqual(JSON.parse(p.request(3, "ping")), { v: 1, id: 3, type: "ping", body: {} });
  assert.throws(() => p.request(0, "ping"));
  assert.throws(() => p.request(2 ** 53, "ping"));
  assert.throws(() => p.request(1, "nope"));
  assert.deepEqual(p.parseIncoming('{"v":1,"re":3,"type":"ok","body":{"t":1}}'), { kind: "reply", re: 3, type: "ok", body: { t: 1 } });
  assert.deepEqual(p.parseIncoming('{"v":1,"type":"event.intercept","body":{"on":true,"pending":2}}').kind, "push");
  assert.throws(() => p.parseIncoming('{"v":2,"type":"ok"}'));
  assert.throws(() => p.parseIncoming("[]"));
});
