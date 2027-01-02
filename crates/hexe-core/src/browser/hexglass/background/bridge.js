// The connection to HEXE (docs/design/hexglass.md §5, "Lifetime").
// Reads bridge.json (written by HEXE into this extension's directory at every launch),
// connects to ws://127.0.0.1:<port>, runs the mutual handshake from protocol.js,
// keeps the worker alive with a `ping` every 20 s and, on close, retries with back-off
// (1 s, 2 s, 4 s … 30 s), re-reading bridge.json each time.
// The pure parts (back-off, bridge.json, reasons, the status line) are exported for
// `node --test`; the Bridge class takes the browser's pieces as arguments.

import { MAX_FRAME, VERSION, KEY_LEN, bytesToHex, clientMac, hexToBytes, parseIncoming, randomNonce, request, verifyServer } from "../protocol.js";

export const BRIDGE_FILE = "bridge.json";
export const KEEPALIVE_MS = 20_000;
export const BACKOFF_FIRST_MS = 1_000;
export const BACKOFF_MAX_MS = 30_000;
export const ANSWER_MS = 10_000;
/** How long the handshake may take, from the socket's creation to `welcome`. */
export const HANDSHAKE_MS = 10_000;
/** Close code for Hexglass's own reasons (a timeout, an unreadable frame). A browser's
 * WebSocket.close() accepts only 1000 and 3000–4999. */
export const CLOSE_HEXGLASS = 4000;
/** Close code for a failed handshake (either side's MAC). */
export const CLOSE_UNAUTHORIZED = 4003;
/** Close code for no common protocol version. */
export const CLOSE_UNSUPPORTED_VERSION = 4001;

/** A string's UTF-8 length in bytes (what the WebSocket sends). */
export function utf8Length(s) {
  return new TextEncoder().encode(s).length;
}

/** The wait before retry number `attempt` (0-based): 1 s doubling, capped at 30 s. */
export function backoffMs(attempt) {
  if (!Number.isSafeInteger(attempt) || attempt < 0) return BACKOFF_FIRST_MS;
  return Math.min(BACKOFF_MAX_MS, BACKOFF_FIRST_MS * 2 ** Math.min(attempt, 16));
}

/**
 * Parse bridge.json: `{"v": 1, "port": <1..65535>, "secret": "<64 hex>"}`.
 * Returns `{port, secret: Uint8Array}`; throws an Error whose message is the reason.
 */
export function parseBridgeFile(text) {
  let m;
  try { m = JSON.parse(text); } catch { throw new Error("bridge.json is not JSON"); }
  if (m === null || typeof m !== "object" || Array.isArray(m)) throw new Error("bridge.json is not an object");
  if (m.v !== VERSION) throw new Error(`bridge.json version ${m.v} is not ${VERSION}`);
  if (!Number.isSafeInteger(m.port) || m.port < 1 || m.port > 65535) throw new Error("bridge.json has no valid port");
  let secret;
  try { secret = hexToBytes(m.secret); } catch { throw new Error(`bridge.json secret is not ${KEY_LEN} bytes of hex`); }
  return { port: m.port, secret };
}

/** The bridge's URL for `port` (always loopback; the proxy bypass names exactly this). */
export function bridgeUrl(port) {
  return `ws://127.0.0.1:${port}/`;
}

/**
 * Why a socket ended, in the popup's words. `opened`: the socket had opened;
 * `authed`: the handshake had finished.
 */
export function closeReason(code, reason, opened, authed) {
  if (!opened) return "HEXE is not running";
  if (code === CLOSE_UNAUTHORIZED) return "HEXE refused the handshake";
  if (code === CLOSE_UNSUPPORTED_VERSION) return "HEXE speaks another protocol version";
  if (code === 1001 && reason === "replaced") return "replaced by another connection";
  if (code === 1001) return "HEXE closed the connection";
  if (code === 1011) return "HEXE did not answer";
  if (!authed) return "the handshake did not finish";
  return "the connection was lost";
}

/** The popup's one status line. Before the first attempt has a result: `connecting…`. */
export function statusLine(state) {
  if (state && state.connected) return `connected · ${state.project || "(unnamed project)"}`;
  const reason = state && state.reason;
  if (!reason || reason === "connecting") return "connecting…";
  return `not connected · ${reason}`;
}

/** The parts of an `event.status` body the menu reads, as plain data (an object,
 * else null). */
export function statusOf(body) {
  return body && typeof body === "object" && !Array.isArray(body) ? body : null;
}

/** An `error` reply as an Error carrying HEXE's `code` (`busy`, `no_project` …). */
export function bridgeError(body) {
  const b = body && typeof body === "object" ? body : {};
  const code = typeof b.code === "string" ? b.code : "error";
  return Object.assign(new Error(String(b.message ?? code)), { code, field: String((b.detail && b.detail.field) ?? "") });
}

/** The popup's hint while not connected: HEXE's own way to open this browser. */
export const LAUNCH_HINT =
  "Open it from HEXE: navigation menu › HEXE's browser, or Open HEXE's browser… in the command palette";

/**
 * One connection to HEXE at a time, retried for ever.
 *
 * deps:
 *  - readConfig(): Promise<string>  the text of bridge.json
 *  - makeSocket(url): WebSocket-like (onopen, onmessage, onclose, send, close)
 *  - onState(state): called on every change
 *  - onPush(type, body): every push from HEXE, after the state followed it (optional)
 *  - setTimeout / clearTimeout / now / random (optional; globals by default)
 */
export class Bridge {
  constructor(deps) {
    this.deps = {
      setTimeout: (f, ms) => globalThis.setTimeout(f, ms),
      clearTimeout: (t) => globalThis.clearTimeout(t),
      now: () => Date.now(),
      random: randomNonce,
      onState: () => {},
      ...deps,
    };
    // `status`: HEXE's last `event.status` body (intercept, menu, capabilities),
    // read by the menu only through menu_model.js's checks.
    this.state = { connected: false, project: "", reason: "connecting", status: null };
    this.attempt = 0;
    this.socket = null;
    this.retry = null;
    this.keepalive = null;
    this.nextId = 1;
    this.pending = new Map();
    this.stopped = false;
  }

  /** Connect now (and keep reconnecting). */
  start() {
    this.stopped = false;
    this.connect();
  }

  /** Stop for good (tests). */
  stop() {
    this.stopped = true;
    this.clearTimers();
    if (this.socket) this.socket.close(1000, "");
  }

  setState(patch) {
    this.state = { ...this.state, ...patch };
    this.deps.onState(this.state);
  }

  clearTimers() {
    if (this.retry !== null) this.deps.clearTimeout(this.retry);
    if (this.keepalive !== null) this.deps.clearTimeout(this.keepalive);
    this.retry = null;
    this.keepalive = null;
  }

  schedule() {
    if (this.stopped) return;
    const wait = backoffMs(this.attempt);
    this.attempt += 1;
    this.retry = this.deps.setTimeout(() => { this.retry = null; this.connect(); }, wait);
  }

  async connect() {
    if (this.stopped) return;
    let config;
    try {
      config = parseBridgeFile(await this.deps.readConfig());
    } catch (e) {
      this.setState({ connected: false, reason: e && e.message ? e.message : "no bridge.json" });
      this.schedule();
      return;
    }
    const s = { ws: this.deps.makeSocket(bridgeUrl(config.port)), opened: false, authed: false, nonce: null, clientNonce: null, secret: config.secret, why: null, queue: Promise.resolve(), handshake: null };
    this.socket = s.ws;
    this.nextId = 1;
    // A peer that accepts the socket and then says nothing must not hold it for ever.
    s.handshake = this.deps.setTimeout(() => {
      s.handshake = null;
      if (!s.authed) this.fail(s, CLOSE_HEXGLASS, "handshake timeout", "the handshake did not finish in time");
    }, HANDSHAKE_MS);
    s.ws.onopen = () => { s.opened = true; };
    // Frames are handled one after another: the handshake awaits WebCrypto, and
    // HEXE pushes `event.status` right behind `welcome`.
    s.ws.onmessage = (ev) => {
      s.queue = s.queue
        .then(() => this.onFrame(s, ev.data))
        .catch(() => this.fail(s, CLOSE_UNAUTHORIZED, "bad frame", "HEXE sent a frame Hexglass cannot read"));
    };
    s.ws.onclose = (ev) => this.onClose(s, ev.code, ev.reason);
  }

  fail(s, code, why, reason) {
    // The first failure is the reason; frames still in flight are ignored.
    if (s.why !== null) return;
    s.why = reason;
    try {
      s.ws.close(code, why);
    } catch {
      // A close that throws fires no `close` event: end the socket here so it reconnects.
      this.onClose(s, 1006, "");
    }
  }

  async onFrame(s, data) {
    if (s.why !== null) return undefined;
    if (typeof data !== "string") return this.fail(s, CLOSE_HEXGLASS, "text only", "HEXE sent a binary frame");
    const m = parseIncoming(data);
    if (!s.authed) {
      if (s.nonce === null) {
        if (m.kind !== "push" || m.type !== "challenge") return this.fail(s, CLOSE_UNAUTHORIZED, "challenge first", "the handshake did not finish");
        s.nonce = hexToBytes(m.body.nonce);
        s.clientNonce = this.deps.random();
        const mac = await clientMac(s.secret, s.nonce, s.clientNonce);
        s.ws.send(request(this.nextId++, "hello", { mac, client_nonce: bytesToHex(s.clientNonce), versions: [VERSION] }));
        return undefined;
      }
      if (m.kind !== "reply" || m.type !== "welcome") return this.fail(s, CLOSE_UNAUTHORIZED, "welcome expected", "HEXE refused the handshake");
      // R3-2: a process that took the port after HEXE died cannot answer this.
      if (!(await verifyServer(s.secret, s.nonce, s.clientNonce, m.body.mac))) {
        return this.fail(s, CLOSE_UNAUTHORIZED, "bad server mac", "not HEXE (its identity check failed)");
      }
      s.authed = true;
      if (s.handshake !== null) { this.deps.clearTimeout(s.handshake); s.handshake = null; }
      this.attempt = 0;
      this.armKeepalive(s);
      return undefined;
    }
    if (m.kind === "push") {
      this.onPush(m.type, m.body);
      return undefined;
    }
    const waiter = this.pending.get(m.re);
    if (waiter) {
      this.pending.delete(m.re);
      this.deps.clearTimeout(waiter.timer);
      if (m.type === "error") waiter.reject(bridgeError(m.body));
      else waiter.resolve(m);
    }
    return undefined;
  }

  /** A push from HEXE: the state follows `event.status`, and the parts that move
   * on their own (`event.intercept`, `event.scope_changed`); every push also goes to
   * `deps.onPush` (`event.scope_decision` answers the popup and the context menu). */
  onPush(type, body) {
    const b = body && typeof body === "object" && !Array.isArray(body) ? body : {};
    if (type === "event.status") {
      this.setState({ connected: true, project: String(b.project ?? ""), reason: "", status: statusOf(b) });
    } else if (this.state.status && type === "event.intercept") {
      this.setState({ status: { ...this.state.status, intercept: { on: b.on === true, pending: Number(b.pending) || 0 } } });
    } else if (this.state.status && type === "event.scope_changed" && Number.isSafeInteger(b.generation)) {
      this.setState({ status: { ...this.state.status, scope_generation: b.generation } });
    }
    if (this.deps.onPush) this.deps.onPush(type, b);
  }

  armKeepalive(s) {
    this.keepalive = this.deps.setTimeout(() => {
      this.keepalive = null;
      if (this.socket !== s.ws || !s.authed) return;
      // A missed answer means HEXE is gone or stuck: close and reconnect.
      this.call("ping").catch(() => {
        if (this.socket === s.ws) this.fail(s, CLOSE_HEXGLASS, "keepalive", "HEXE stopped answering");
      });
      this.armKeepalive(s);
    }, KEEPALIVE_MS);
  }

  onClose(s, code, reason) {
    if (this.socket !== s.ws) return;
    this.socket = null;
    this.clearTimers();
    if (s.handshake !== null) { this.deps.clearTimeout(s.handshake); s.handshake = null; }
    for (const [, w] of this.pending) { this.deps.clearTimeout(w.timer); w.reject(new Error("not connected")); }
    this.pending.clear();
    this.setState({ connected: false, project: "", status: null, reason: s.why ?? closeReason(code, reason, s.opened, s.authed) });
    this.schedule();
  }

  /** Send one request; resolves with the reply, rejects on `error`, close or timeout. */
  call(type, body = {}) {
    const ws = this.socket;
    if (!ws || !this.state.connected) return Promise.reject(Object.assign(new Error("not connected"), { code: "not_connected" }));
    const id = this.nextId++;
    let frame;
    try {
      frame = request(id, type, body);
    } catch (e) {
      return Promise.reject(Object.assign(new Error(String((e && e.message) || e)), { code: "error" }));
    }
    // Over HEXE's cap the frame would close the connection and the caller would wait
    // for nothing: refused here at once, with the reason (BX6 review).
    if (utf8Length(frame) > MAX_FRAME) return Promise.reject(Object.assign(new Error("over HEXE's 1 MiB frame cap"), { code: "too_large" }));
    return new Promise((resolve, reject) => {
      const timer = this.deps.setTimeout(() => { this.pending.delete(id); reject(Object.assign(new Error("HEXE did not answer"), { code: "timeout" })); }, ANSWER_MS);
      this.pending.set(id, { resolve, reject, timer });
      ws.send(frame);
    });
  }

  /** Round-trip time of one `ping`, in ms. */
  async ping() {
    const start = this.deps.now();
    await this.call("ping");
    return this.deps.now() - start;
  }
}
