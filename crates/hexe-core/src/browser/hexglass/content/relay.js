// Watch canaries, the isolated world (docs/ux/hexglass.md §10.3; BX7). Registered
// beside hooks.main.js for the watched sites only. It takes the MAIN world's
// `hexglass:sink` event, only a string detail of at most 16 KiB and at most 20 a
// second in this frame (more are dropped), and hands it to the worker as
// `canary.sighting`, the one type it ever sends (R3-1). It holds no list of
// canaries and never answers the page. A classic script; `node --test` runs it in a
// vm context (test/hooks.test.mjs).

(function hexglassRelay(g) {
  "use strict";
  const EVENT = "hexglass:sink";
  const MAX_DETAIL = 16 * 1024;
  const PER_SECOND = 20;
  const runtime = g.chrome && g.chrome.runtime;
  if (!runtime || !g.document || g.__hexglassRelay) return;
  g.__hexglassRelay = true;
  let windowStart = 0;
  let inWindow = 0;

  g.document.addEventListener(EVENT, (e) => {
    const raw = e && e.detail;
    if (typeof raw !== "string" || raw.length === 0 || raw.length > MAX_DETAIL) return;
    const now = Date.now();
    if (now - windowStart >= 1000) {
      windowStart = now;
      inWindow = 0;
    }
    if (inWindow >= PER_SECOND) return;
    inWindow += 1;
    try {
      const p = runtime.sendMessage({ type: "canary.sighting", raw });
      if (p && typeof p.catch === "function") p.catch(() => {});
    } catch {
      // The extension was reloaded: this frame's relay is gone.
    }
  }, true);
})(globalThis);
