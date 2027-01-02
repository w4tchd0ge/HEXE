// The service worker's entry (docs/design/hexglass.md §9): starts the bridge and
// serves the HEXE menu over a runtime port named "menu", the four `commands`
// (docs/ux/hexglass.md §3.4, §5), the `HEXE` context menu (§4) and the toolbar
// badge (§1.8, HEXE's held count).
// Control verbs (`hexe.go`, `intercept.set`, `scope.add_host`, and since BX5
// `traffic.show`, `recast.open`, `ritual.open`) leave from here only on the popup's
// port, a command or a context-menu click; anything a content script or a page sends
// is refused and counted (origin.js `Gate`, R3-1). BX5 also keeps each tab's document
// request (webRequest, observe only) so HEXE can find its history row, and reads a
// form only through a one-shot executeScript after the user's context-menu click.
// BX6 (§9): Capture state reads the page the same way, only after the user's capture
// choice (the popup's `capture` message or a context-menu item), only for a page HEXE
// says is in scope; `capture.state` and `credential.offer` leave from here only then.
// BX7 (§10): Watch canaries is the user's per-site switch (the popup's `watch`
// message); only then are the content scripts registered (watch.js), and the one
// message a content script may send, `canary.sighting`, is matched here against the
// watchlist only this worker holds.
// BX9 (§11): Save login as… (the popup's `login` message, after the user typed a name)
// reads the page through the same `runCapture`; Replay as… and Tag… name this page's
// history row. All three only for a page in scope; nothing of an identity comes back.

import { api } from "../browser.js";
import { BRIDGE_FILE, Bridge } from "./bridge.js";
import { Gate, PINNED_VERBS, POPUP_VERBS } from "./origin.js";
import { badgeOf, captureModeOf, contextItems, fieldRowOf, hostOf, interceptFlip, pageKind, rowOfCommand, sanitizeTheme } from "../ui/menu_model.js";
import { CAPS, MODES, inCrossSiteFrame, pageCookies, pinOf, readPage, refused, runCapture, runPinned, verbOf } from "./capture.js";
import { Watch, originOf } from "./watch.js";
import { PageLog, findBody, findState, formBody, linkBody, pageRecord, readForm, rowBody, sendSource } from "./send.js";

const menus = new Set();
/** The row a command asked the next popup to focus, and when (it expires); `choose`
 * opens Add to scope's choice, `error` is a reply code to show. */
let focusAsk = null;
const FOCUS_ASK_MS = 3_000;
/** Every runtime message and port is admitted here; refusals are counted. */
const gate = new Gate(api.runtime.id);
/** A short badge shown over the held count, and its timer. */
let flash = null;

/** Watch canaries (BX7): the watched sites, the watchlist, the registrations. */
const watch = new Watch({
  call: (verb, body) => bridge.call(verb, body),
  register: (scripts) => api.scripting.registerContentScripts(scripts),
  unregister: (ids) => api.scripting.unregisterContentScripts({ ids }),
  scopeOf: (url) => scopeOf(url),
  save: (json) => { api.storage.session.set({ watch: json }).catch(() => {}); },
});

const bridge = new Bridge({
  readConfig: async () => {
    const r = await fetch(api.runtime.getURL(BRIDGE_FILE), { cache: "no-store" });
    if (!r.ok) throw new Error("no bridge.json (HEXE did not start this browser)");
    return r.text();
  },
  makeSocket: (url) => new WebSocket(url),
  onState: (state) => {
    broadcast({ type: "glass.state", state: withDrops(state) });
    watch.onStatus(state.connected ? state.status : null).catch(() => {});
    refreshContextMenu();
    drawBadge();
  },
  onPush: (type, body) => {
    // The operator answered in HEXE: an open menu says so.
    if (type === "event.scope_decision") broadcast({ type: "glass.decision", body });
  },
});

// ---- the page's own request (BX5) ------------------------------------------------

/** Each tab's and frame's document request, as webRequest saw it (observe only). */
const pages = new PageLog();
let saveTimer = null;

function savePages() {
  if (saveTimer) return;
  saveTimer = setTimeout(() => {
    saveTimer = null;
    api.storage.session.set({ pages: pages.toJSON() }).catch(() => {});
  }, 500);
}

api.webRequest.onBeforeRequest.addListener((d) => { pages.note(d); savePages(); }, { urls: ["<all_urls>"], types: ["main_frame", "sub_frame"] });
api.tabs.onRemoved.addListener((tabId) => { pages.forget(tabId); savePages(); });
api.storage.session.get("pages").then((v) => pages.restore(v && v.pages), () => {});

/** `history.find` for a tab's frame showing `url`: `{ok, body}` or `{ok:
 * false, code}` (no record for that URL: no rows; the menu says `not recorded
 * · reload the page`). */
async function findPage(tabId, frameId, url) {
  const rec = pageRecord(pages, tabId, frameId, url);
  if (!rec) return { ok: true, body: { rows: [], total: 0 } };
  try {
    const reply = await bridge.call("history.find", findBody(rec));
    return { ok: true, body: reply.body ?? {} };
  } catch (e) {
    return { ok: false, code: (e && e.code) || "error" };
  }
}

function broadcast(m) {
  for (const port of menus) port.postMessage(m);
}

/** The state the popup sees: the bridge's, plus how many page messages were refused
 * and the watched sites (BX7). */
function withDrops(state) {
  return { ...state, dropped: gate.dropped + watch.dropped, watch: watch.summary() };
}

/** The popup's Watch row (BX7, §10.1): turns watching on for the tab's site (only
 * in scope and with an active canary), or off (always). */
async function watchSwitch(tabId, on) {
  const tab = Number.isSafeInteger(tabId) ? await api.tabs.get(tabId).catch(() => null) : null;
  const origin = originOf(tab && tab.url);
  if (!origin) return { ok: false, code: "not_web" };
  if (on) {
    const status = bridge.state.status || {};
    if (!bridge.state.connected) return { ok: false, code: "not_connected" };
    if (!(Number(status.canaries) > 0)) return { ok: false, code: "no_canaries" };
    const scope = await scopeOf(tab.url);
    if (!scope || scope.status !== "in") return { ok: false, code: "out_of_scope" };
    await watch.onStatus(status);
  }
  try {
    await watch.set(origin, on);
  } catch {
    return { ok: false, code: "error" };
  }
  broadcast({ type: "glass.state", state: withDrops(bridge.state) });
  return { ok: true, body: { on, host: new URL(origin).hostname } };
}

// ---- the popup ------------------------------------------------------------------

api.runtime.onConnect.addListener((port) => {
  if (port.name !== "menu" || !gate.admit("status", port.sender)) {
    port.disconnect();
    return;
  }
  menus.add(port);
  port.onDisconnect.addListener(() => menus.delete(port));
  port.onMessage.addListener(async (m) => {
    // BX5: the menu asks for its page's history row (a read).
    if (m && m.type === "find") {
      if (!gate.admit("history.find", port.sender)) return;
      // For the URL the menu shows, not what the tab shows by now.
      port.postMessage({ type: "glass.find", id: m.id, reply: await findPage(m.tabId, 0, m.url) });
      return;
    }
    // BX9: the document the menu is about, before any row acts on it.
    if (m && m.type === "pin") {
      const pin = await pinPage(m.tabId, 0, String(m.url ?? ""));
      port.postMessage({ type: "glass.reply", id: m.id, ...(pin ? { ok: true, body: pin } : { ok: false, code: "navigated" }) });
      return;
    }
    // BX9: Replay as… and Tag… on that document's row.
    if (m && m.type === "row") {
      if (!PINNED_VERBS.includes(m.verb) || !gate.admit(m.verb, port.sender)) return;
      port.postMessage({ type: "glass.reply", id: m.id, ...(await runPinned({ frames, call }, m.verb, m.pin, m.body ?? {})) });
      return;
    }
    // BX6: the user picked a capture choice in the popup.
    if (m && m.type === "capture") {
      if (!MODES.includes(m.mode) || !gate.admit(verbOf(m.mode), port.sender)) return;
      port.postMessage({ type: "glass.reply", id: m.id, ...(await capture(m.tabId, 0, m.mode)) });
      return;
    }
    // BX9: the user named the login to save, for the document the field opened on.
    if (m && m.type === "login") {
      if (!gate.admit(verbOf("login"), port.sender)) return;
      const pin = m.pin && typeof m.pin === "object" ? m.pin : {};
      const r = await capture(pin.tabId, pin.frameId, "login", { name: String(m.name ?? ""), pin, asked: m.asked ?? null });
      port.postMessage({ type: "glass.reply", id: m.id, ...r });
      return;
    }
    // BX7: the user's Watch switch for the tab's site.
    if (m && m.type === "watch") {
      if (typeof m.on !== "boolean") return;
      port.postMessage({ type: "glass.reply", id: m.id, ...(await watchSwitch(m.tabId, m.on)) });
      return;
    }
    if (!m || m.type !== "call" || !POPUP_VERBS.includes(m.verb)) return;
    if (!gate.admit(m.verb, port.sender)) return;
    const id = m.id;
    try {
      const reply = await bridge.call(m.verb, m.body ?? {});
      if (m.verb === "intercept.set") noteIntercept(reply);
      port.postMessage({ type: "glass.reply", id, ok: true, kind: reply.type, body: reply.body ?? {} });
    } catch (e) {
      port.postMessage({ type: "glass.reply", id, ...refused(e) });
    }
  });
  port.postMessage({ type: "glass.state", state: withDrops(bridge.state) });
  if (focusAsk && Date.now() - focusAsk.at < FOCUS_ASK_MS) {
    port.postMessage({ type: "glass.focus", row: focusAsk.row, choose: focusAsk.choose === true, field: focusAsk.field ?? null, error: focusAsk.error ?? "" });
  }
  focusAsk = null;
});

// R3-1: one-off messages come only from content scripts and pages; every refused one
// is counted. A `canary.sighting` from a watched site's relay goes to watch.js (BX7);
// nothing is answered to the page.
api.runtime.onMessage.addListener((m, sender) => {
  const type = m && m.type;
  if (!gate.admit(type, sender)) return false;
  if (type === "canary.sighting") {
    watch.report(m, sender).then(() => {}, () => {});
  }
  return false;
});
// BX7: with WATCH_BY_DEFAULT (watch.js) a tab's navigation to an in-scope site turns
// watching on for it (on since the user's decision of 2026-12-19).
api.webNavigation.onCommitted.addListener((d) => {
  if (d && d.frameId === 0) watch.noticeVisit(d.url).catch(() => {});
});
api.storage.session.get("watch").then((v) => {
  watch.restore(v && v.watch);
  return watch.reconcile();
}, () => {}).catch(() => {});

// ---- the badge ----------------------------------------------------------------------

/** HEXE's held count on the toolbar button (D14), or a short flash over it. */
function drawBadge() {
  const b = badgeOf(bridge.state.connected ? bridge.state.status : null);
  const warn = sanitizeTheme(bridge.state.status && bridge.state.status.menu && bridge.state.status.menu.theme).warn;
  api.action.setBadgeText({ text: flash ?? b.text }).catch(() => {});
  api.action.setTitle({ title: b.title }).catch(() => {});
  if (warn) api.action.setBadgeBackgroundColor({ color: warn }).catch(() => {});
}

/** A short toolbar badge (`…`, `!`, `?`) for 2 s, the fallback where the popup
 * cannot be opened; then the held count again. */
function badge(text) {
  flash = text;
  drawBadge();
  setTimeout(() => { flash = null; drawBadge(); }, 2_000);
}

/** `intercept.set`'s reply moves the switch at once (the push follows). */
function noteIntercept(reply) {
  const body = reply && reply.body;
  if (!body || typeof body.on !== "boolean" || !bridge.state.status) return;
  const pending = body.on ? Number(bridge.state.status.intercept?.pending) || 0 : 0;
  bridge.setState({ status: { ...bridge.state.status, intercept: { on: body.on, pending } } });
}

// ---- shortcuts --------------------------------------------------------------------

/** Opens the menu on `row` (with Add to scope's choice, or an error to show). */
async function openMenuOn(row, extra = {}) {
  focusAsk = { row, at: Date.now(), ...extra };
  try {
    await api.action.openPopup();
    return true;
  } catch {
    focusAsk = null;
    return false;
  }
}

// `Alt+G` is `_execute_action` (Chrome opens the popup itself). `Alt+T` flips HEXE's
// intercept switch at once; `Alt+A` opens the menu on Add to scope's choice (D9);
// `Alt+R` sends this page's request to Recast at once (BX5), or opens the menu on
// its row with why it cannot.
api.commands.onCommand.addListener(async (name, tab) => {
  const row = rowOfCommand(name);
  if (!row) return;
  if (name === "intercept") return interceptCommand();
  if (name === "scope") return scopeCommand(tab);
  if (name === "recast") return recastCommand(tab);
  if (!(await openMenuOn(row))) badge("…");
  return undefined;
});

async function interceptCommand() {
  const flip = bridge.state.connected ? interceptFlip(bridge.state.status && bridge.state.status.intercept) : null;
  // Not connected (or no status yet): the menu says why.
  if (!flip) {
    if (!(await openMenuOn("intercept"))) badge("!");
    return;
  }
  try {
    noteIntercept(await bridge.call("intercept.set", flip));
  } catch (e) {
    if (!(await openMenuOn("intercept", { error: (e && e.code) || "error" }))) badge("!");
  }
}

/** `Alt+R`: the page's history row to a preloaded Recast tab (never sent). */
async function recastCommand(tab) {
  const caps = (bridge.state.status && bridge.state.status.capabilities) || [];
  if (!bridge.state.connected || !caps.includes("recast.open") || pageKind((tab && tab.url) || "") !== "web") {
    if (!(await openMenuOn("recast"))) badge("!");
    return;
  }
  const found = findState(await findPage(tab.id, 0, tab.url));
  if (found.state !== "found") {
    const error = found.state === "refused" ? "not_recorded" : found.state === "out" ? "out_of_scope" : found.state === "none" ? "not_found" : found.code;
    if (!(await openMenuOn("recast", { error }))) badge("!");
    return;
  }
  try {
    await bridge.call("recast.open", rowBody(found.id, tab.url));
    badge("✓");
  } catch (e) {
    if (!(await openMenuOn("recast", { error: (e && e.code) || "error" }))) badge("!");
  }
}

async function scopeCommand(tab) {
  if (await openMenuOn("scope", { choose: true })) return;
  // No popup: ask for the exact host; HEXE shows the question.
  const host = hostOf((tab && tab.url) || "");
  if (!host || !bridge.state.connected) { badge("!"); return; }
  try {
    await bridge.call("scope.add_host", { host, subdomains: false });
    badge("?");
  } catch {
    badge("!");
  }
}

// ---- the context menu ---------------------------------------------------------------

const PAGE_CONTEXTS = ["page", "frame", "link"];
/** Where each item shows: Send also in a form field (it sends the form, BX5). */
const CONTEXTS = Object.freeze({
  "show-traffic": PAGE_CONTEXTS,
  "add-scope": PAGE_CONTEXTS,
  "replay-as": ["page", "frame"],
  "save-login": ["page", "frame"],
  "add-tag": ["page", "frame"],
  "capture-state": ["page", "frame"],
  "capture-values": ["page", "frame"],
  "save-credential": ["page", "frame"],
  "send-recast": [...PAGE_CONTEXTS, "editable"],
  "send-ritual": [...PAGE_CONTEXTS, "editable"],
});
let menuBuilt = false;

async function buildContextMenu() {
  await api.contextMenus.removeAll();
  api.contextMenus.create({ id: "hexe", title: "HEXE", contexts: ["all"] });
  for (const item of contextItems(false, "web")) {
    api.contextMenus.create({
      id: item.id,
      parentId: "hexe",
      title: item.title,
      enabled: item.enabled,
      visible: item.visible,
      contexts: CONTEXTS[item.id] ?? ["all"],
    });
  }
  menuBuilt = true;
  refreshContextMenu();
}

/** Brings every child in line with the bridge and the active tab (§4). */
async function refreshContextMenu() {
  if (!menuBuilt) return;
  let url = "";
  try {
    const [tab] = await api.tabs.query({ active: true, lastFocusedWindow: true });
    url = (tab && tab.url) || "";
  } catch {
    url = "";
  }
  const items = contextItems(bridge.state.connected, pageKind(url), await captureState(url));
  for (const item of items) {
    api.contextMenus.update(item.id, { title: item.title, enabled: item.enabled, visible: item.visible }).catch(() => {});
  }
}

api.runtime.onInstalled.addListener(() => { buildContextMenu().catch(() => {}); });
api.runtime.onStartup.addListener(() => { buildContextMenu().catch(() => {}); });
api.tabs.onActivated.addListener(() => { refreshContextMenu(); });
api.tabs.onUpdated.addListener((_id, change) => { if (change.url) refreshContextMenu(); });
api.windows.onFocusChanged.addListener(() => { refreshContextMenu(); });

api.contextMenus.onClicked.addListener(async (info, tab) => {
  const id = info.menuItemId;
  const mode = captureModeOf(id);
  if (mode) {
    // The user's click on this extension's own item (R3-1); the clicked frame's page.
    const r = await capture(tab && tab.id, info.frameId ?? 0, mode);
    badge(!r.ok ? "!" : mode === "credential" ? "?" : "✓");
    return undefined;
  }
  if (fieldRowOf(id)) return fieldFromMenu(fieldRowOf(id), info, tab);
  if (id === "replay-as") return replayFromMenu(info, tab);
  if (id === "send-recast" || id === "send-ritual") return sendFromMenu(id === "send-recast" ? "recast.open" : "ritual.open", info, tab);
  if (id !== "show-traffic" && id !== "add-scope") return undefined;
  // onClicked fires only for this extension's own menu items, after the
  // user's click: a control verb from a context menu (R3-1). No sender to check.
  const host = hostOf(info.linkUrl || info.frameUrl || info.pageUrl || (tab && tab.url) || "");
  if (!host) return undefined;
  try {
    if (id === "show-traffic") {
      // BX5: the page's (frame's) own row when HEXE has it, else the host.
      const found = info.linkUrl ? null : findState(await findPage(tab && tab.id, info.frameId ?? 0, frameUrl(info, tab)));
      if (found && found.state === "found") await bridge.call("traffic.show", { history_id: found.id });
      else await bridge.call("hexe.go", { to: "traffic", context: { host } });
    } else {
      // The exact host (the menu offers its parents, D9); HEXE asks.
      await bridge.call("scope.add_host", { host, subdomains: false });
      badge("?");
    }
  } catch {
    badge("!");
  }
});

/** The capture items' state for the active tab's `url`: whether HEXE offers
 * `capture.state`, and `scope.check`'s answer for the page (asked once per URL and
 * scope generation). */
let captureScope = { key: "", scope: null };
async function captureState(url) {
  const status = bridge.state.status || {};
  const cap = bridge.state.connected && (status.capabilities || []).includes("capture.state");
  const caps = bridge.state.connected ? status.capabilities || [] : [];
  if (!cap || pageKind(url) !== "web") return { cap, caps, scope: null };
  const key = `${url}\n${status.scope_generation ?? ""}`;
  if (captureScope.key !== key) captureScope = { key, scope: await scopeOf(url) };
  return { cap, caps, scope: captureScope.scope };
}

/** `scope.check`'s answer for one URL: `{status, why}`, or null when HEXE did not say. */
async function scopeOf(url) {
  try {
    const reply = await bridge.call("scope.check", { urls: [url] });
    const r = reply.body && Array.isArray(reply.body.results) ? reply.body.results[0] : null;
    return r && typeof r === "object" ? { status: String(r.status ?? ""), why: String(r.why ?? "") } : null;
  } catch {
    return null;
  }
}

/** Capture state (BX6, §9) of the tab's frame after the user's choice `mode`: the
 * flow is `runCapture` (capture.js, tested in node) with this browser's pieces. Only
 * the checked document is read (`documentIds` where the browser has them), and what
 * was read must be on the checked origin (BX6 review: no TOCTOU). */
async function capture(tabId, frameId, mode, login = null) {
  return runCapture({
    frames,
    tab: (id) => api.tabs.get(id),
    scopeOf,
    read: async (target) => {
      const [res] = await api.scripting.executeScript({ target, func: readPage, args: [CAPS.keys, CAPS.endpoints] });
      return res && res.result;
    },
    cookies: (url) => api.cookies.getAll({ url }),
    pageCookies: (at) => pageCookies(api.cookies, at),
    call,
  }, tabId, frameId, mode, login);
}

const frames = (tabId) => api.webNavigation.getAllFrames({ tabId });
const call = (verb, body) => bridge.call(verb, body);

/** The document in a tab's frame when it is the one at `url`, else null. */
async function pinPage(tabId, frameId, url) {
  return pinOf(await Promise.resolve().then(() => frames(tabId)).catch(() => null), tabId, frameId, url);
}

/** The URL of the document a context-menu click was in. */
function frameUrl(info, tab) {
  return info.frameId ? info.frameUrl : info.pageUrl || (tab && tab.url);
}

/** Send to Recast / Ritual from the context menu (BX5): a link builds a GET, a
 * click in a form field reads that form (a one-shot executeScript in its frame,
 * started by this click), anything else is the page's own request. Never sent. */
async function sendFromMenu(verb, info, tab) {
  const pageUrl = info.pageUrl || (tab && tab.url) || "";
  let body = null;
  try {
    const source = sendSource(info);
    if (source === "link") body = linkBody(info.linkUrl, pageUrl);
    else if (source === "form") {
      const [res] = await api.scripting.executeScript({
        target: { tabId: tab.id, frameIds: [info.frameId ?? 0] },
        func: readForm,
        args: [],
      });
      body = formBody(res && res.result, info.frameUrl || pageUrl);
    } else {
      const found = findState(await findPage(tab && tab.id, info.frameId ?? 0, frameUrl(info, tab)));
      if (found.state === "found") body = rowBody(found.id, pageUrl);
    }
    if (!body) { badge("!"); return; }
    await bridge.call(verb, body);
    badge("✓");
  } catch {
    badge("!");
  }
}

/** Replay as… from the context menu (BX9): the clicked page's (frame's) own request in
 * HEXE's Replay-as view. Never sent; HEXE checks the scope. */
async function replayFromMenu(info, tab) {
  const url = frameUrl(info, tab) || "";
  const pin = await pinPage(tab && tab.id, info.frameId ?? 0, url);
  const found = pin ? findState(await findPage(pin.tabId, pin.frameId, url)) : null;
  if (!found || found.state !== "found") { badge("!"); return; }
  const r = await runPinned({ frames, call }, "replay.open", pin, rowBody(found.id, info.pageUrl || (tab && tab.url) || ""));
  badge(r.ok ? "✓" : "!");
}

/** Save login as… and Tag… from the context menu (BX9): the menu opens on the field
 * for the clicked frame's document, or with why it cannot. */
async function fieldFromMenu(row, info, tab) {
  const frameId = info.frameId ?? 0;
  const url = frameUrl(info, tab) || "";
  const pin = await pinPage(tab && tab.id, frameId, url);
  const scope = await scopeOf(url);
  let extra = { field: { pin, id: null } };
  if (!pin) extra = { error: hostOf(url) ? "navigated" : "not_web" };
  else if (!scope || scope.status !== "in") extra = { error: "out_of_scope" };
  else if (row === "tag") {
    const found = findState(await findPage(tab && tab.id, frameId, url));
    if (found.state === "found") extra.field.id = found.id;
    else extra = { error: found.state === "none" ? "not_found" : found.code ?? "not_recorded" };
  }
  if (extra.field && row === "login") extra.field.cross = await inCrossSiteFrame(api.cookies, pin);
  if (!(await openMenuOn(row, extra))) badge("!");
}

// A worker restarted without onInstalled/onStartup (MV3 wakes it on demand) still
// needs its menu items.
buildContextMenu().catch(() => {});
bridge.start();
drawBadge();
