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

import { api } from "../browser.js";
import { BRIDGE_FILE, Bridge } from "./bridge.js";
import { Gate, POPUP_VERBS } from "./origin.js";
import { badgeOf, contextItems, hostOf, interceptFlip, pageKind, rowOfCommand, sanitizeTheme } from "../ui/menu_model.js";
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

const bridge = new Bridge({
  readConfig: async () => {
    const r = await fetch(api.runtime.getURL(BRIDGE_FILE), { cache: "no-store" });
    if (!r.ok) throw new Error("no bridge.json (HEXE did not start this browser)");
    return r.text();
  },
  makeSocket: (url) => new WebSocket(url),
  onState: (state) => {
    broadcast({ type: "glass.state", state: withDrops(state) });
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

/** The state the popup sees: the bridge's, plus how many page messages were refused. */
function withDrops(state) {
  return { ...state, dropped: gate.dropped };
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
      const tab = Number.isSafeInteger(m.tabId) ? await api.tabs.get(m.tabId).catch(() => null) : null;
      port.postMessage({ type: "glass.find", id: m.id, reply: await findPage(m.tabId, 0, tab && tab.url) });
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
      port.postMessage({ type: "glass.reply", id, ok: false, code: (e && e.code) || "error" });
    }
  });
  port.postMessage({ type: "glass.state", state: withDrops(bridge.state) });
  if (focusAsk && Date.now() - focusAsk.at < FOCUS_ASK_MS) {
    port.postMessage({ type: "glass.focus", row: focusAsk.row, choose: focusAsk.choose === true, error: focusAsk.error ?? "" });
  }
  focusAsk = null;
});

// R3-1: one-off messages come only from content scripts and pages; nothing acts on
// them yet (canary reports land in BX7), and every refused one is counted.
api.runtime.onMessage.addListener((m, sender) => {
  gate.admit(m && m.type, sender);
  return false;
});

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
  for (const item of contextItems(bridge.state.connected, pageKind(url))) {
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

// A worker restarted without onInstalled/onStartup (MV3 wakes it on demand) still
// needs its menu items.
buildContextMenu().catch(() => {});
bridge.start();
drawBadge();
