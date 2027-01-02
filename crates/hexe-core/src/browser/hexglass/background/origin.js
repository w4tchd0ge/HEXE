// Who may ask for what (docs/design/hexglass.md §6, R3-1).
// Control verbs act on HEXE; they come only from the popup, `commands` and context
// menus. A content script (any page, forgeable from the MAIN world) may only report.
// Mirrors RequestType::is_control in crates/hexe-core/src/bridge/protocol.rs.

export const CONTROL_TYPES = Object.freeze([
  "scope.add_host", "intercept.set", "hexe.go", "traffic.show", "recast.open", "ritual.open", "capture.state",
  "credential.offer", "replay.open", "identity.save", "tag.add",
]);

/** What a content script may relay: data only, never a verb (R3-1). BX6 reads the page
 * through a one-shot script the worker injects, so `capture.buffer` is still unused. */
export const CONTENT_SCRIPT_TYPES = Object.freeze(["canary.sighting", "capture.buffer"]);

/**
 * Whether a runtime message may be acted on. `sender` is the chrome.runtime
 * MessageSender: a content script's has `tab` and the page's URL; the popup's and the
 * worker's have no `tab`. One of this extension's own pages opened in a tab (the menu
 * as a tab) has `tab` too, but its URL is this extension's, which no page can have:
 * nothing is web-accessible. `extensionId` is chrome.runtime.id.
 */
export function mayHandle(type, sender, extensionId) {
  if (!sender || sender.id !== extensionId) return false;
  if (sender.tab && !isOwnPage(sender.url, extensionId)) return CONTENT_SCRIPT_TYPES.includes(type);
  return true;
}

/** Whether `url` is one of this extension's own pages. */
function isOwnPage(url, extensionId) {
  return typeof url === "string" && url.startsWith(`chrome-extension://${extensionId}/`);
}

/** The verbs the popup may ask the worker to send on its port (`call`): its rows'
 * verbs and the page's reads (scope check, history lookup). Anything else on the
 * port is dropped. `identity.save` is not here: the popup names the login, the worker
 * reads the page and sends it (BX9). */
export const POPUP_VERBS = Object.freeze([
  "hexe.go", "intercept.set", "scope.add_host", "scope.check",
  "history.find", "traffic.show", "recast.open", "ritual.open", "tag.known",
]);

/** The verbs about one document's row: the popup asks for them with the document it
 * was opened on (a `row` message), and the worker checks that it is still there. */
export const PINNED_VERBS = Object.freeze(["replay.open", "tag.add"]);

/**
 * The worker's door for runtime messages and ports: `admit` says whether a message
 * of `type` from `sender` may be acted on, and counts every one it refuses (a page
 * script that reaches a content script and forges `intercept.set` ends here, R3-1).
 */
export class Gate {
  constructor(extensionId) {
    this.id = extensionId;
    this.dropped = 0;
  }

  admit(type, sender) {
    const ok = typeof type === "string" && mayHandle(type, sender, this.id);
    if (!ok) this.dropped += 1;
    return ok;
  }
}
