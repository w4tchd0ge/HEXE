// Hexglass ↔ HEXE bridge, protocol v1: the extension's half.
// Mirrors crates/hexe-core/src/bridge/{protocol,auth}.rs; both read
// crates/hexe-core/src/bridge/testdata/handshake.json in their tests.
// Plain ES module, no dependencies: runs in the MV3 service worker and in `node --test`.

export const VERSION = 1;
export const MAX_ID = 2 ** 53 - 1;
/** Largest frame HEXE takes, in bytes (crates/hexe-core/src/bridge/protocol.rs MAX_FRAME);
 * a larger one would close the connection, so it is never sent. */
export const MAX_FRAME = 1 << 20;
export const CLIENT_LABEL = "hexe-bridge-v1 client";
export const SERVER_LABEL = "hexe-bridge-v1 server";
export const KEY_LEN = 32;

/** Every request type, in protocol-table order (bridge/protocol.rs RequestType::ALL). */
export const REQUEST_TYPES = Object.freeze([
  "hello", "ping", "status", "scope.check", "scope.add_host", "intercept.set", "hexe.go",
  "history.find", "traffic.show", "recast.open", "ritual.open", "capture.state", "credential.offer",
  "canary.watchlist", "canary.sighting", "replay.open", "identity.save", "tag.known", "tag.add",
]);

export function hexToBytes(hex) {
  if (typeof hex !== "string" || hex.length !== KEY_LEN * 2 || !/^[0-9a-fA-F]+$/.test(hex)) {
    throw new Error("expected 32 bytes of hex");
  }
  const out = new Uint8Array(KEY_LEN);
  for (let i = 0; i < KEY_LEN; i++) out[i] = parseInt(hex.slice(2 * i, 2 * i + 2), 16);
  return out;
}

export function bytesToHex(bytes) {
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

export function randomNonce() {
  return crypto.getRandomValues(new Uint8Array(KEY_LEN));
}

function macMessage(label, first, second) {
  const l = new TextEncoder().encode(label);
  const m = new Uint8Array(l.length + 1 + 2 * KEY_LEN);
  m.set(l, 0);
  m[l.length] = 0;
  m.set(first, l.length + 1);
  m.set(second, l.length + 1 + KEY_LEN);
  return m;
}

async function hmacKey(secret) {
  return crypto.subtle.importKey("raw", secret, { name: "HMAC", hash: "SHA-256" }, false, ["sign", "verify"]);
}

/** The MAC this extension sends in `hello`, as hex. */
export async function clientMac(secret, nonce, clientNonce) {
  const sig = await crypto.subtle.sign("HMAC", await hmacKey(secret), macMessage(CLIENT_LABEL, nonce, clientNonce));
  return bytesToHex(new Uint8Array(sig));
}

/** Check HEXE's MAC from `welcome` (constant time, via WebCrypto verify). */
export async function verifyServer(secret, nonce, clientNonce, macHex) {
  let mac;
  try { mac = hexToBytes(macHex); } catch { return false; }
  return crypto.subtle.verify("HMAC", await hmacKey(secret), mac, macMessage(SERVER_LABEL, clientNonce, nonce));
}

/** Build a request frame. */
export function request(id, type, body = {}) {
  if (!Number.isSafeInteger(id) || id < 1) throw new Error("id must be an integer in 1..2^53");
  if (!REQUEST_TYPES.includes(type)) throw new Error(`unknown request type ${type}`);
  return JSON.stringify({ v: VERSION, id, type, body });
}

/**
 * Parse a frame from HEXE. Returns `{kind: "reply", re, type, body}` or
 * `{kind: "push", type, body}`; throws on anything else (HEXE never sends it).
 */
export function parseIncoming(text) {
  const m = JSON.parse(text);
  if (m === null || typeof m !== "object" || Array.isArray(m)) throw new Error("not an object");
  if (m.v !== VERSION) throw new Error(`unsupported version ${m.v}`);
  if (typeof m.type !== "string") throw new Error("type must be a string");
  const body = m.body && typeof m.body === "object" && !Array.isArray(m.body) ? m.body : {};
  if (m.re === undefined) return { kind: "push", type: m.type, body };
  if (!Number.isSafeInteger(m.re) || m.re < 1) throw new Error("bad re");
  return { kind: "reply", re: m.re, type: m.type, body };
}
