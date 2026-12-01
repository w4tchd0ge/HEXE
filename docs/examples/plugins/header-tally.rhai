// A view: a tab of its own, declared as data and drawn by hexe.
//
// Copy this file into hexe's plugins directory (`<config>/plugins/`) and run
// `Load plugins` in the Extensions tab. It loads as a Rhai plugin with id
// `script.header-tally` and adds the tab `Header tally`: a table of the
// response header names seen through the proxy with a count each, beside the
// details of the selected one. `docs/PLUGIN_VIEWS.md` describes every map
// used here.
//
// A script keeps nothing between two calls. What it must remember goes into
// its store: `state_set(key, value)` and `state_get(key)`. After any call
// that wrote to the store, hexe asks `view(id)` again, so the tab follows.
// `view(id)` itself only reads.
//
// The script runs sandboxed, under an operation and time budget; it has no
// file, network or process access, and it never sends anything.

// Most header names the tally keeps (the store is small on purpose).
fn max_names() { 100 }

// Called once when the script is loaded: the views it offers.
fn views() {
    [#{
        id: "tally",
        title: "Header tally",
        panes: [
            #{ title: "Headers", kind: "table" },
            #{ title: "About", kind: "key_value" },
        ],
        split: #{ axis: "cols", shares: [60, 40] },
        // Suggestions only: the user's keys and hexe's own win.
        keys: [
            #{ key: "m", action: "mark" },
            #{ key: "c", action: "clear" },
        ],
    }]
}

// An HTTP handler: counts the header names of every response.
fn on_response(req, resp) {
    let tally = stored_map("tally");
    let changed = false;
    for name in resp.headers.keys() {
        if name in tally {
            tally[name] += 1;
            changed = true;
        } else if tally.len() < max_names() {
            tally[name] = 1;
            changed = true;
        }
    }
    if changed {
        state_set("tally", tally);
    }
    #{}
}

// What the view shows now.
fn view(id) {
    let tally = stored_map("tally");
    let marks = stored_map("marks");
    let names = sorted_names(tally);
    let sel = selected(names);

    let rows = [];
    for name in names {
        let mark = if name in marks { "marked" } else { "" };
        rows.push([
            #{ text: name, role: "code" },
            tally[name],
            #{ text: mark, role: "accent" },
        ]);
    }

    let about = [];
    if names.len() > 0 {
        let name = names[sel];
        about.push(["header", #{ text: name, role: "code" }]);
        about.push(["responses", tally[name]]);
        about.push(["marked", if name in marks { "yes" } else { "no" }]);
    } else {
        about.push(["header", #{ text: "none yet", role: "muted" }]);
        about.push(["hint", "send a request through the proxy"]);
    }

    let some = names.len() > 0;
    #{
        status: names.len().to_string() + " header names",
        panes: [
            #{
                kind: "table",
                columns: ["Header", #{ header: "Responses", align: "right" }, "Mark"],
                rows: rows,
            },
            #{ kind: "key_value", pairs: about },
        ],
        actions: [
            #{ id: "mark", label: "Mark this header", enabled: some, reason: "no header seen yet" },
            #{ id: "clear", label: "Clear the tally", enabled: some, reason: "nothing to clear" },
        ],
    }
}

// What the user did. `ev.kind` is "opened", "closed", "select", "activate"
// or "invoke". The answer may carry effects (only after "activate" and
// "invoke") and a model; `()` means "nothing".
fn on_view_event(id, ev) {
    if ev.kind == "select" {
        // Writing to the store makes hexe ask view(id) again.
        state_set("sel", ev.row);
        return ();
    }
    if ev.kind == "activate" {
        state_set("sel", ev.row);
        return toggle_mark();
    }
    if ev.kind == "invoke" {
        if ev.action == "mark" {
            return toggle_mark();
        }
        if ev.action == "clear" {
            state_set("tally", #{});
            state_set("marks", #{});
            state_set("sel", 0);
            return #{ effects: [#{ effect: "notify", text: "tally cleared" }] };
        }
    }
    ()
}

// Flips the mark on the selected header and says so.
fn toggle_mark() {
    let names = sorted_names(stored_map("tally"));
    if names.len() == 0 {
        return ();
    }
    let name = names[selected(names)];
    let marks = stored_map("marks");
    let text = "";
    if name in marks {
        marks.remove(name);
        text = "mark cleared on " + name;
    } else {
        marks[name] = true;
        text = "marked " + name;
    }
    state_set("marks", marks);
    #{ effects: [#{ effect: "notify", text: text }] }
}

// The map stored under `key`, or an empty one.
fn stored_map(key) {
    let value = state_get(key);
    if type_of(value) == "map" { value } else { #{} }
}

// The tally's header names, sorted.
fn sorted_names(tally) {
    let names = tally.keys();
    names.sort();
    names
}

// The selected row, kept inside the list.
fn selected(names) {
    let sel = state_get("sel");
    if type_of(sel) != "i64" || sel < 0 {
        return 0;
    }
    if names.len() == 0 {
        return 0;
    }
    if sel >= names.len() { names.len() - 1 } else { sel }
}
