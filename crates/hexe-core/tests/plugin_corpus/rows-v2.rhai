// rows-v2.rhai: a corpus entry for plugin API 1.9 (ST6.3), the `rows`
// pane. FROZEN with the corpus once pinned: never edit; add a new entry.
//
// One view, `hosts`, with two `rows` panes:
// - a table of hosts, each row keyed by its host name, standing for the host
//   entity (`host:<name>`), offering the row actions `scan` and `forget`;
// - a list of notes keyed `n1`, `n2`, … with no entity and no actions.
// The view's own actions are `refresh` and `scan` (`scan` disabled while
// nothing is marked, so the row action is disabled too).
//
// What the user does arrives as `row_select`, `row_activate` and
// `row_invoke` with the row's key; the script records the last event in its
// store and shows it in the notes. A pivot from a host row is HEXE's: the
// script hears nothing about it.

fn views() {
    [#{
        id: "hosts",
        title: "Hosts seen",
        panes: [
            #{ title: "Hosts", kind: "rows" },
            #{ title: "Notes", kind: "rows" },
        ],
        split: #{ axis: "cols", shares: [60, 40] },
        keys: [#{ key: "r", action: "refresh" }],
    }]
}

fn hosts() {
    ["a.example", "b.example", "c.example"]
}

fn view(id) {
    let marked = state_get("marked");
    if marked == () {
        marked = "";
    }
    let last = state_get("last");
    let rows = [];
    for h in hosts() {
        let mark = if marked == h { "yes" } else { "" };
        rows.push(#{
            key: h,
            cells: [h, #{ text: mark, role: "accent" }],
            entity: "host:" + h,
            actions: ["scan", "forget"],
        });
    }
    let notes = [#{ key: "n1", line: "Pick a host and press Enter to mark it" }];
    if last != () {
        notes.push(#{ key: "n2", line: #{ text: "last: " + last, role: "muted" } });
    }
    #{
        panes: [
            #{
                kind: "rows",
                columns: ["Host", #{ header: "Marked", align: "right" }],
                rows: rows,
                empty: "No hosts yet",
            },
            #{ kind: "rows", rows: notes },
        ],
        actions: [
            #{ id: "refresh", label: "Refresh" },
            #{ id: "scan", label: "Scan", enabled: marked != "", reason: "mark a host first" },
            #{ id: "forget", label: "Forget" },
        ],
        status: "3 hosts",
    }
}

fn on_view_event(id, ev) {
    if ev.kind == "row_activate" && ev.pane == 0 {
        state_set("marked", ev.key);
    }
    if ev.kind == "row_select" || ev.kind == "row_activate" {
        state_set("last", ev.kind + " " + ev.key);
    }
    if ev.kind == "row_invoke" {
        state_set("last", ev.kind + " " + ev.action + " " + ev.key);
        if ev.action == "forget" {
            state_set("marked", "");
        }
        return #{ effects: [#{ effect: "notify", text: ev.action + " " + ev.key }] };
    }
    #{}
}
