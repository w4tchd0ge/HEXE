// The HEXE menu (BX3/BX4, docs/ux/hexglass.md §1, §5): draws what menu_model.js
// decides. Every string from HEXE or a page (project, host, counts) is set with
// textContent, never as HTML; theme tokens are validated before they become custom
// properties. A row's letter, a click, Enter and Space all go through run(): one
// handler. Add to scope opens the D9 choice (each parent down to two labels, exact or
// with its subdomains); a choice's digit, a click, Enter and Space go through ask().
// BX5: the page's history row is looked up once per URL and scope generation;
// Recast and Ritual open it (never sent), Traffic selects it.
// BX6: Capture state… opens its own choice (§9.2: keys and digests, also values, save
// as credential); the choice goes to the worker as a `capture` message, which reads
// the page and sends the verb itself.
// BX7: Watch canaries switches watching for the tab's site (a `watch` message; the
// worker registers the scripts, §10.1).

// BX9: Save login as… and Tag… open one field in place of the columns (§11.4); Enter
// sends what it holds. The name goes to the worker, which reads the page and answers
// with counts; no value of the login ever comes here.

import { api } from "../browser.js";
import { LAUNCH_HINT, statusLine } from "../background/bridge.js";
import {
  ROWS, DEFAULT_LETTERS, rowReason, letterOf, nameParts, rowForKey, moveFocus, firstEnabled,
  sanitizeTheme, headerParts, rowDetail, goBody, errorText, okText, footerKeys, hostOf, pageKind,
  interceptFlip, interceptText, scopeChoices, scopeAskText, decisionText, watchOf, watchText,
} from "./menu_model.js";
import { findState, rowBody, sentText } from "../background/send.js";
import { FIELDS, complete, fieldNote, fieldReason, fieldTitle, knownTags, movePick, suggest } from "./field_model.js";
import { CAPTURE_CHOICES, OFFER_TEXT, capturedText, savedText } from "../background/capture.js";

/** How long a row waits for HEXE's answer, and how long a done result shows. */
const ANSWER_MS = 3_000;
/** A capture reads and hashes the page first: it waits longer. */
const CAPTURE_MS = 10_000;
const ADD_TO_SCOPE = "Add to scope · HEXE asks you to confirm";
const CAPTURE_TITLE = "Capture state · this page";
const CLOSE_MS = 600;
/** A saved login says more than one glance reads. */
const CLOSE_SAVED_MS = 1_500;

const el = (id) => document.getElementById(id);
const view = {
  state: null,
  url: "",
  focus: -1,
  noProject: false,
  running: null,
  waiting: new Map(),
  nextId: 1,
  // This page's `scope.check` answer, and the URL and generation it was for.
  scope: null,
  checked: null,
  // Add to scope's choice (D9) while open, its focus, and the host last asked.
  choices: null,
  choiceFocus: 0,
  chooseTitle: ADD_TO_SCOPE,
  asked: null,
  // BX9: the open field: `{ kind, pin, id, known, pick, asked, busy }`; `asked` is the
  // `{ origin, name }` HEXE said exists.
  field: null,
  // BX9: the document this menu is about (capture.js `pinOf`), or why there is none.
  pin: null,
  pinError: "",
  // The tab's URL is known (a shortcut's focus waits for it: its reason depends on it).
  urlKnown: false,
  // BX5: the tab, and this page's `history.find` answer and what it was for.
  tabId: null,
  find: null,
  found: null,
  pendingFocus: null,
};

const port = api.runtime.connect({ name: "menu" });
el("hint").textContent = LAUNCH_HINT;

function status() {
  return (view.state && view.state.status) || {};
}

function ctx() {
  const s = view.state;
  const phase = !s ? "connecting" : s.connected ? "up" : s.reason && s.reason !== "connecting" ? "down" : "connecting";
  return {
    phase, noProject: view.noProject, page: pageKind(view.url), capabilities: status().capabilities, scope: view.scope, find: view.find,
    watch: watchOf(s && s.watch, view.url), canaries: status().canaries,
  };
}

function menuData() {
  const m = status().menu;
  return m && typeof m === "object" ? m : {};
}

function letters() {
  const l = menuData().letters;
  return l && typeof l === "object" ? l : DEFAULT_LETTERS;
}

function applyTheme() {
  const t = sanitizeTheme(menuData().theme);
  for (const [k, v] of Object.entries(t)) document.documentElement.style.setProperty(`--${k}`, v);
}

function footer(text, warn = false) {
  const r = el("result");
  r.textContent = text;
  r.className = warn ? "warn" : "";
}

/** Sends `verb` through the worker; `done` gets { ok, kind, body } or { ok:false, code }. */
function call(verb, body, done) {
  port.postMessage({ type: "call", id: wait(ANSWER_MS, done), verb, body });
}

/** A new message id whose answer goes to `done` (or `timeout` after `ms`). */
function wait(ms, done) {
  const id = view.nextId++;
  const timer = setTimeout(() => answered(id, { ok: false, code: "timeout" }), ms);
  view.waiting.set(id, { timer, done });
  return id;
}

function answered(id, m) {
  const w = view.waiting.get(id);
  if (w === undefined) return;
  clearTimeout(w.timer);
  view.waiting.delete(id);
  w.done(m);
}

function drawHeader() {
  const c = ctx();
  const s = view.state;
  const mark = el("state");
  let text;
  if (c.phase === "up" && view.noProject) text = "HEXE has no project open";
  else if (c.phase === "up") text = ["HEXE", ...headerParts(s.status, hostOf(view.url), view.scope)].join(" · ");
  else text = statusLine(s);
  mark.textContent = c.phase === "up" && !view.noProject ? "●" : "○";
  mark.className = c.phase === "up" && !view.noProject ? "ok" : "off";
  el("head").textContent = text;
  el("hint").hidden = c.phase !== "down";
  el("card").className = c.phase === "connecting" ? "connecting" : "";
  const dropped = Number(s && s.dropped) || 0;
  el("dropped").hidden = dropped === 0;
  el("dropped").textContent = dropped > 0 ? `refused ${dropped} message${dropped === 1 ? "" : "s"} from pages` : "";
}

function rowButton(i, focused, parts) {
  const b = document.createElement("button");
  b.type = "button";
  b.className = "row";
  b.setAttribute("role", "menuitem");
  const marker = document.createElement("span");
  marker.className = "marker";
  marker.textContent = focused ? "▸" : " ";
  b.append(marker, ...parts);
  if (focused) b.classList.add("focus");
  return b;
}

function drawRows() {
  const c = ctx();
  const ls = letters();
  const counts = menuData().counts;
  const host = hostOf(view.url);
  const cols = [el("col0"), el("col1")];
  for (const col of cols) col.replaceChildren();
  ROWS.forEach((row, i) => {
    const reason = rowReason(row, c);
    const name = document.createElement("span");
    name.className = "name";
    const letter = letterOf(row, ls);
    const p = nameParts(row.name, letter);
    if (p.cell) {
      const cell = document.createElement("span");
      cell.className = "cell";
      cell.textContent = `[${p.cell}]`;
      name.append(cell, " ");
    }
    name.append(p.before);
    if (p.mark) {
      const m = document.createElement("mark");
      m.textContent = p.mark;
      name.append(m);
    }
    name.append(p.after);
    const detail = document.createElement("span");
    detail.className = "detail";
    if (view.running === row.id) detail.textContent = "…";
    else if (reason && (row.page || row.cap)) detail.textContent = reason;
    else {
      const d = rowDetail(row, counts, host, status().intercept, view.scope, view.find, c.watch);
      detail.textContent = d.text;
      if (d.zero) detail.classList.add("zero");
      if (d.title) detail.title = d.title;
    }
    const key = document.createElement("span");
    key.className = "letter";
    key.textContent = letter ?? "";
    const b = rowButton(i, i === view.focus, [name, detail, key]);
    b.dataset.row = row.id;
    b.setAttribute("aria-disabled", reason ? "true" : "false");
    if (reason) b.title = reason;
    b.addEventListener("click", () => { view.focus = i; run(row); });
    b.addEventListener("focus", () => { view.focus = i; markFocus(); });
    cols[row.column].append(b);
  });
}

/** Add to scope's choice (D9): `1 shop.example  exact`, … */
function drawChoices() {
  const open = Array.isArray(view.choices);
  el("choose").hidden = !open;
  el("cols").hidden = open || view.field !== null;
  el("h-choose").textContent = view.chooseTitle;
  const list = el("choices");
  list.replaceChildren();
  if (!open) return;
  view.choices.forEach((c, i) => {
    const digit = document.createElement("span");
    digit.className = "cell";
    digit.textContent = i < 9 ? String(i + 1) : "";
    const name = document.createElement("span");
    name.className = "name";
    name.textContent = c.label;
    const detail = document.createElement("span");
    detail.className = "detail";
    detail.textContent = view.running === `choice${i}` ? "…" : c.detail;
    const b = rowButton(i, i === view.choiceFocus, [digit, name, detail]);
    b.dataset.choice = String(i);
    b.addEventListener("click", () => { view.choiceFocus = i; ask(c); });
    b.addEventListener("focus", () => { view.choiceFocus = i; });
    list.append(b);
  });
  list.querySelector(`button[data-choice="${view.choiceFocus}"]`)?.focus();
}

/** Moves the `▸` marker and the outline to the focused row (no redraw, so a click
 * in progress keeps its button). */
function markFocus() {
  document.querySelectorAll("#cols button.row").forEach((b) => {
    const on = b.dataset.row === (ROWS[view.focus] && ROWS[view.focus].id);
    b.classList.toggle("focus", on);
    const m = b.querySelector(".marker");
    if (m) m.textContent = on ? "▸" : " ";
  });
}

function focusRow() {
  if (Array.isArray(view.choices) || view.field) return;
  const row = ROWS[view.focus];
  if (row) document.querySelector(`button.row[data-row="${row.id}"]`)?.focus();
}

async function drawKeys() {
  let commands = [];
  try { commands = await api.commands.getAll(); } catch { commands = []; }
  const keys = el("keys");
  keys.replaceChildren();
  footerKeys(commands, menuData().keys).forEach((k, i) => {
    if (i > 0) keys.append(" · ");
    keys.append(k.text);
    if (k.note) {
      const n = document.createElement("span");
      n.className = "note";
      n.textContent = ` · ${k.note}`;
      keys.append(n);
    }
  });
}

function draw() {
  applyTheme();
  drawHeader();
  if (view.focus < 0 && view.state) view.focus = firstEnabled(ctx());
  drawRows();
  drawChoices();
  focusRow();
  checkScope();
  findPage();
}

/** Asks the worker for this page's history row (BX5), once per URL and generation. */
function findPage() {
  const c = ctx();
  const caps = Array.isArray(c.capabilities) ? c.capabilities : [];
  if (c.phase !== "up" || c.page !== "web" || !caps.includes("history.find") || view.tabId === null) return;
  const key = `${view.url}\n${status().scope_generation ?? ""}`;
  if (view.found === key) return;
  view.found = key;
  const id = view.nextId++;
  const timer = setTimeout(() => answered(id, { ok: false, code: "timeout" }), ANSWER_MS);
  view.waiting.set(id, {
    timer,
    done: (reply) => {
      view.find = findState(reply);
      drawRows();
      focusRow();
    },
  });
  port.postMessage({ type: "find", id, tabId: view.tabId, url: view.url });
}

/** Asks HEXE how this page stands with the scope, once per URL and scope generation. */
function checkScope() {
  const c = ctx();
  const caps = Array.isArray(c.capabilities) ? c.capabilities : [];
  if (c.phase !== "up" || c.page !== "web" || !caps.includes("scope.check")) return;
  const key = `${view.url}\n${status().scope_generation ?? ""}`;
  if (view.checked === key) return;
  view.checked = key;
  call("scope.check", { urls: [view.url] }, (m) => {
    const r = m.ok && m.body && Array.isArray(m.body.results) ? m.body.results[0] : null;
    view.scope = r && typeof r === "object" ? { status: String(r.status ?? ""), why: String(r.why ?? "") } : null;
    drawHeader();
    drawRows();
    focusRow();
  });
}

/** After an error: the reason in the footer, the menu stays open (§1.4). */
function failed(m) {
  view.running = null;
  if (m.code === "no_project") view.noProject = true;
  footer(errorText(m.code), true);
  draw();
}

/** Done: the result in the footer, then the popup closes. */
function done(text, ms = CLOSE_MS) {
  view.running = null;
  footer(text);
  drawRows();
  setTimeout(() => window.close(), ms);
}

/** Run `row`: its reason in the footer, or its verb to HEXE (§1.4, §5). */
function run(row) {
  const c = ctx();
  if (c.phase === "connecting") return footer("connecting… try again");
  const reason = rowReason(row, c);
  if (reason) return footer(`${row.name}: ${reason}`);
  if (view.running) return undefined;
  if (row.id === "scope") return choose();
  if (row.id === "capture") return chooseCapture();
  if (row.id === "watch") return switchWatch(c.watch);
  if (row.field) return openRowField(row);
  let verb;
  let body;
  const found = view.find && view.find.state === "found";
  if (row.send) {
    if (!foundRow() || (row.pinned && !pinned())) return undefined;
    verb = row.send;
    body = rowBody(view.find.id, view.url);
  } else if (row.show && found) {
    verb = "traffic.show";
    body = { history_id: view.find.id };
  } else if (row.to) {
    verb = "hexe.go";
    body = goBody(row, hostOf(view.url));
  } else if (row.id === "intercept") {
    verb = "intercept.set";
    body = interceptFlip(status().intercept);
  }
  if (!verb || !body) return undefined;
  view.running = row.id;
  footer("");
  drawRows();
  focusRow();
  const answer = (m) => {
    if (!m.ok) return failed(m);
    if (verb === "intercept.set") return done(interceptText(m.body));
    if (row.send) return done(sentText(m.body && m.body.place, row.pinned ? view.pin.host : ""));
    return done(okText(m.body && m.body.place));
  };
  if (row.pinned) callPinned(verb, view.pin, body, answer);
  else call(verb, body, answer);
  return undefined;
}

/** Whether HEXE's row for this page is known; the footer says why not. */
function foundRow() {
  if (view.find && view.find.state === "found") return true;
  if (view.find && view.find.state === "error") footer(errorText(view.find.code), true);
  else footer("looking for this page in HEXE… try again");
  return false;
}

/** `verb` on the row of the document `pin`; the worker checks it is still there. */
function callPinned(verb, pin, body, done) {
  port.postMessage({ type: "row", id: wait(ANSWER_MS, done), verb, pin, body });
}

/** Whether the document this menu is about is known; the footer says why not. */
function pinned() {
  if (view.pin) return true;
  if (view.pinError) footer(errorText(view.pinError), true);
  else footer("looking at this page… try again");
  return false;
}

/** Save login as… / Tag… on the tab's page. */
function openRowField(row) {
  if (!view.scope) return footer("checking this page's scope… try again");
  if ((row.row && !foundRow()) || !pinned()) return undefined;
  openField(row.field, { pin: view.pin, id: row.row ? view.find.id : null });
  return undefined;
}

/** Opens the field (BX9, §11.4) for one document: `{ pin, id, cross }`. */
function openField(kind, at) {
  const f = { kind, pin: at.pin, id: at.id, known: [], pick: -1, asked: null, busy: false };
  view.field = f;
  const input = el("text");
  input.value = "";
  input.readOnly = false;
  input.maxLength = FIELDS[kind].max;
  el("h-field").textContent = fieldTitle(kind, f.pin.host);
  el("field-hint").textContent = FIELDS[kind].hint;
  const note = fieldNote(kind, at);
  el("field-note").textContent = note;
  el("field-note").hidden = note === "";
  el("field").hidden = false;
  el("cols").hidden = true;
  // No letter runs a row here: the field's own keys stand in the footer.
  el("keyline").hidden = true;
  footer(FIELDS[kind].keys);
  drawSuggestions();
  input.focus();
  if (kind !== "tag") return;
  call("tag.known", {}, (m) => {
    if (view.field !== f || !m.ok) return;
    f.known = knownTags(m.body);
    drawSuggestions();
  });
}

/** Back to the menu, on the row the field came from. */
function closeField() {
  view.field = null;
  el("field").hidden = true;
  el("keyline").hidden = false;
  footer("");
  draw();
}

function suggestions() {
  const f = view.field;
  return f && f.kind === "tag" ? suggest(f.known, el("text").value) : [];
}

function drawSuggestions() {
  const f = view.field;
  const names = suggestions();
  if (f.pick >= names.length) f.pick = -1;
  el("suggest").replaceChildren(...names.map((n, i) => {
    const name = document.createElement("span");
    name.className = "name";
    name.textContent = n;
    const b = rowButton(i, i === f.pick, [name]);
    b.setAttribute("role", "option");
    b.setAttribute("aria-selected", i === f.pick ? "true" : "false");
    b.tabIndex = -1;
    b.addEventListener("click", () => { f.pick = i; submitField(); });
    return b;
  }));
}

/** The user edited the text: a question to replace is about the old one. */
function fieldEdited() {
  const f = view.field;
  if (!f) return;
  f.pick = -1;
  f.asked = null;
  footer(FIELDS[f.kind].keys);
  drawSuggestions();
}

function onFieldKey(ev) {
  const f = view.field;
  if (ev.key === "Escape") { ev.preventDefault(); if (!f.busy) closeField(); return; }
  if (f.busy) { ev.preventDefault(); return; }
  // An input method's Enter picks its own candidate.
  if (ev.isComposing || ev.ctrlKey || ev.altKey || ev.metaKey) return;
  if (ev.key === "Enter") { ev.preventDefault(); submitField(); return; }
  const names = suggestions();
  if (ev.key === "ArrowDown" || ev.key === "ArrowUp") {
    ev.preventDefault();
    f.pick = movePick(f.pick, ev.key, names.length);
    drawSuggestions();
  } else if (ev.key === "Tab") {
    ev.preventDefault();
    if (names.length === 0) return;
    el("text").value = complete(el("text").value, names[Math.max(0, f.pick)]);
    fieldEdited();
  }
}

/** Enter: the login to the worker, or the tag to HEXE. */
function submitField() {
  const f = view.field;
  if (!f || f.busy) return;
  const input = el("text");
  const names = suggestions();
  if (f.pick >= 0 && names[f.pick]) input.value = complete(input.value, names[f.pick]);
  const why = fieldReason(f.kind, input.value);
  if (why) { footer(why, true); return; }
  f.busy = true;
  input.readOnly = true;
  footer(f.kind === "login" ? "reading this page's login…" : "…");
  if (f.kind === "tag") {
    const said = () => `Tagged ${f.pin.host} · ${input.value.trim().toLowerCase()}`;
    callPinned("tag.add", f.pin, { history_id: f.id, tag: input.value }, (m) => fieldAnswered(f, m, said));
    return;
  }
  const id = wait(CAPTURE_MS, (m) => fieldAnswered(f, m, () => savedText(m.body)));
  port.postMessage({ type: "login", id, pin: f.pin, name: input.value, asked: f.asked });
}

function fieldAnswered(f, m, text) {
  if (view.field !== f) return;
  f.busy = false;
  if (m.ok) { done(text(), f.kind === "login" ? CLOSE_SAVED_MS : CLOSE_MS); return; }
  const input = el("text");
  input.readOnly = false;
  input.focus();
  if (m.code === "exists") {
    const name = input.value.trim();
    f.asked = { origin: f.pin.origin, name };
    footer(`! ${name} exists for ${f.pin.host} · Enter replaces it`, true);
  } else {
    footer(m.code === "bad_body" && m.message ? `! ${m.message}` : errorText(m.code), true);
  }
}

/** Watch canaries (BX7, §10.1): on or off for the tab's site; the worker answers. */
function switchWatch(w) {
  const on = !(w && w.on);
  view.running = "watch";
  footer("");
  drawRows();
  const id = wait(ANSWER_MS, (m) => {
    if (!m.ok) return failed(m);
    return done(watchText(m.body, hostOf(view.url)));
  });
  port.postMessage({ type: "watch", id, tabId: view.tabId, on });
  return undefined;
}

/** Add to scope: the D9 choice, or the one rule an address or a bare name has. */
function choose() {
  const choices = scopeChoices(hostOf(view.url));
  if (choices.length === 0) return;
  if (choices.length === 1) {
    ask(choices[0]);
    return;
  }
  view.choices = choices;
  view.choiceFocus = 0;
  view.chooseTitle = ADD_TO_SCOPE;
  footer("digit or Enter picks · Esc back");
  draw();
}

/** Capture state…: the §9.2 choice, Keys and digests first (D4: values are the second,
 * explicit choice). */
function chooseCapture() {
  if (!view.scope) return footer("checking this page's scope… try again");
  view.choices = CAPTURE_CHOICES.map((c) => ({ ...c }));
  view.choiceFocus = 0;
  view.chooseTitle = CAPTURE_TITLE;
  footer("digit or Enter picks · Esc back");
  draw();
  return undefined;
}

/** Runs one capture choice: the worker reads the page and sends the verb. */
function capture(choice) {
  const i = view.choices.indexOf(choice);
  view.running = `choice${i}`;
  drawChoices();
  const id = wait(CAPTURE_MS, (m) => {
    view.running = null;
    view.choices = null;
    if (!m.ok) return failed(m);
    draw();
    return done(choice.mode === "credential" ? OFFER_TEXT : capturedText(m.body));
  });
  port.postMessage({ type: "capture", id, tabId: view.tabId, mode: choice.mode });
}

/** Leaves the choice for the menu. */
function back() {
  view.choices = null;
  footer("");
  draw();
}

/** `scope.add_host` for one choice: HEXE asks its user; the answer follows. */
function ask(choice) {
  if (view.running) return;
  if (choice.mode) {
    capture(choice);
    return;
  }
  const i = Array.isArray(view.choices) ? view.choices.indexOf(choice) : -1;
  view.running = i >= 0 ? `choice${i}` : "scope";
  drawRows();
  drawChoices();
  call("scope.add_host", { host: choice.host, subdomains: choice.subdomains }, (m) => {
    view.running = null;
    if (!m.ok) return failed(m);
    view.asked = choice;
    view.choices = null;
    footer(scopeAskText({ type: m.kind, body: m.body }, choice.host));
    draw();
    return undefined;
  });
}

port.onMessage.addListener((m) => {
  if (!m || typeof m !== "object") return;
  if (m.type === "glass.state") {
    const was = view.state && view.state.connected;
    view.state = m.state;
    if (!m.state.connected) {
      view.noProject = false;
      view.scope = null;
      view.checked = null;
      view.find = null;
      view.found = null;
    }
    if (was !== m.state.connected && !view.field) view.focus = -1;
    draw();
    drawKeys();
  } else if (m.type === "glass.reply") {
    answered(m.id, m);
  } else if (m.type === "glass.find") {
    answered(m.id, m.reply);
  } else if (m.type === "glass.decision") {
    // The operator answered in HEXE (a question from here or from a shortcut).
    const b = m.body && typeof m.body === "object" ? m.body : {};
    footer(decisionText(b), b.accepted !== true);
    view.asked = null;
  } else if (m.type === "glass.focus") {
    if (view.urlKnown) focusAsked(m);
    else view.pendingFocus = m;
  }
});

/** A shortcut (Alt+T/R/A) opened the menu on its row: its reason, an error, or Add
 * to scope's choice. */
function focusAsked(m) {
  const i = ROWS.findIndex((r) => r.id === m.row);
  if (i < 0) return;
  view.focus = i;
  draw();
  // BX9: a clicked frame's own document, which the worker checked: the tab's
  // reasons are the top page's.
  const at = m.field && typeof m.field === "object" ? m.field : null;
  if (at && ROWS[i].field) {
    openField(ROWS[i].field, at);
    return;
  }
  const reason = rowReason(ROWS[i], ctx());
  if (reason) footer(`${ROWS[i].name}: ${reason}`);
  else if (m.error) footer(errorText(m.error), true);
  else if (m.choose) run(ROWS[i]);
}

function onChoiceKey(ev) {
  const n = view.choices.length;
  if (ev.key === "Escape" || ev.key === "Backspace" || ev.key === "ArrowLeft") {
    ev.preventDefault();
    back();
    return;
  }
  if (ev.ctrlKey || ev.altKey || ev.metaKey) return;
  if (ev.key === "ArrowDown" || ev.key === "ArrowUp" || ev.key === "Home" || ev.key === "End" || ev.key === "Tab") {
    ev.preventDefault();
    const step = ev.key === "ArrowUp" || (ev.key === "Tab" && ev.shiftKey) ? -1 : 1;
    if (ev.key === "Home") view.choiceFocus = 0;
    else if (ev.key === "End") view.choiceFocus = n - 1;
    else if (ev.key === "Tab") view.choiceFocus = (view.choiceFocus + step + n) % n;
    else view.choiceFocus = Math.min(n - 1, Math.max(0, view.choiceFocus + step));
    drawChoices();
    return;
  }
  if (ev.key === "Enter" || ev.key === " ") {
    ev.preventDefault();
    ask(view.choices[view.choiceFocus]);
    return;
  }
  if (/^[1-9]$/.test(ev.key) && Number(ev.key) <= n) {
    ev.preventDefault();
    view.choiceFocus = Number(ev.key) - 1;
    ask(view.choices[view.choiceFocus]);
  }
}

el("text").addEventListener("input", fieldEdited);
document.addEventListener("keydown", (ev) => {
  if (view.field) { onFieldKey(ev); return; }
  if (Array.isArray(view.choices)) { onChoiceKey(ev); return; }
  if (ev.key === "Escape") { window.close(); return; }
  const moved = moveFocus(view.focus < 0 ? 0 : view.focus, ev.key, ev.shiftKey);
  if (moved !== null && !ev.ctrlKey && !ev.altKey && !ev.metaKey) {
    ev.preventDefault();
    view.focus = moved;
    markFocus();
    focusRow();
    return;
  }
  if ((ev.key === "Enter" || ev.key === " ") && view.focus >= 0) {
    ev.preventDefault();
    run(ROWS[view.focus]);
    return;
  }
  const row = rowForKey(ev, letters());
  if (row) {
    ev.preventDefault();
    view.focus = ROWS.indexOf(row);
    run(row);
  }
});

function urlKnown(url) {
  view.url = url;
  view.urlKnown = true;
  if (view.tabId !== null && pageKind(url) === "web") {
    const id = wait(ANSWER_MS, (m) => {
      view.pin = m.ok ? m.body : null;
      view.pinError = m.ok ? "" : m.code;
    });
    port.postMessage({ type: "pin", id, tabId: view.tabId, url });
  }
  draw();
  const m = view.pendingFocus;
  view.pendingFocus = null;
  if (m) focusAsked(m);
}

api.tabs.query({ active: true, currentWindow: true }).then((tabs) => {
  // The menu opened as a tab is its own page: the page rows then say so.
  const id = tabs && tabs[0] && tabs[0].id;
  view.tabId = Number.isSafeInteger(id) ? id : null;
  urlKnown((tabs && tabs[0] && tabs[0].url) || "");
}, () => urlKnown(""));
draw();
drawKeys();
