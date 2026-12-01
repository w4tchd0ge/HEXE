// Context-menu contributor: add items to the right-click / keyboard context
// menu, declared against the current selection.
//
// Copy this file into hexe's plugins directory (`<config>/plugins/`) and press
// `l` (Load plugins) in the Extensions tab. It loads as a Rhai plugin with id
// `script.selection-menu`.
//
// A context-menu contributor defines `fn context_menu(cx)` returning an array
// of item maps, each `#{ id, label }`. `cx` is a map: `surface` (one of
// "request", "response", "list_row") and `selection` (present only when text is
// selected) `#{ text, start, end }` — `text` is the selected bytes as lossy,
// size-capped text; `start`/`end` are byte offsets into the message.
//
// Selecting an item calls `fn invoke(item_id, cx)`, which returns an array of
// effect maps the host carries out. Supported effects:
//   #{ effect: "notice", text }                       — a transient notice
//   #{ effect: "clipboard", text }                    — copy text
//   #{ effect: "transmuter", text }                   — open the Transmuter
//   #{ effect: "finding", title, severity, detail,    — a finding draft
//              side, start, end }
// An unknown or malformed effect is skipped, never faked. Always return an
// array (use `[]` for "nothing").

fn context_menu(cx) {
    let items = [];
    if cx.selection != () {
        items.push(#{ id: "to_transmuter", label: "Send selection to Transmuter" });
        items.push(#{ id: "len_notice", label: "Show selection length" });
    }
    items
}

fn invoke(item_id, cx) {
    if cx.selection == () {
        return [];
    }
    let sel = cx.selection;
    if item_id == "to_transmuter" {
        return [#{ effect: "transmuter", text: sel.text }];
    }
    if item_id == "len_notice" {
        let n = sel.end - sel.start;
        return [#{ effect: "notice", text: "selection is " + n + " bytes" }];
    }
    []
}
