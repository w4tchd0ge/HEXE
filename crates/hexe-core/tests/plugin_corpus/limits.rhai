// limits.rhai: a test-only plugin of the conformance corpus (PC1), written
// against plugin API 1.2. It is not an example: it asks for more than hexe
// allows, on purpose, so that every refusal, cap and cut a script can reach
// is in a pin. FROZEN with the corpus: never edit; see README.md.
//
// What it offers, and what of it hexe must refuse or cut:
// - views: one real view (`over`), one of every declaration that cannot be
//   read or registered, and more views than a plugin may have;
// - `view("over")`: more rows, columns, spans, panes and longer cells than
//   the caps, and a pane kind hexe does not know;
// - answers to events: effects where none are allowed, more effects than
//   the cap, effects that cannot be carried out, an effect kind hexe does
//   not know, and a model with too many and unusable actions;
// - operations: one that is accepted beside one of every refusal;
// - the graph: a component, a relation kind, one write it may not make,
//   and more and longer pivot rows than the caps;
// - the store: every limit of `state_set`, with the error text shown in
//   the view;
// - an insertion detector and an HTTP handler with ranges out of bounds.
//
// A text pane over 256 KiB is not here: a script cannot build one (Rhai's
// own string limit applies to the whole value it returns).

// A string of `n` times `ch`.
fn fill(n, ch) {
    let s = "";
    s.pad(n, ch);
    s
}

// ---- views ---------------------------------------------------------------------

fn views() {
    let one = [#{ title: "Only", kind: "text" }];
    let out = [];
    // The real view: a title and a pane title that are too long, a share
    // of zero, a key for an action id that cannot be one and a key text
    // that is too long.
    out.push(#{
        id: "over",
        title: "Limits: a view title that is longer than thirty-two characters",
        panes: [
            #{ title: "Rows over the cap, under a pane title that is too long", kind: "list" },
            #{ title: "Columns", kind: "table" },
            #{ title: "Newer widget", kind: "gauge" },
            #{ title: "Store", kind: "key_value" },
        ],
        split: #{ axis: "rows", shares: [40, 20, 20, 0] },
        keys: [
            #{ key: "f", action: "flood" },
            #{ key: "x", action: "Not An Id" },
            #{ key: "a-key-text-that-is-much-longer-than-thirty-two-bytes", action: "mixed" },
        ],
    });
    // Declarations that cannot stand.
    out.push(#{ id: "over", title: "The same id again", panes: one });
    out.push(42);
    out.push(#{ title: "No id", panes: one });
    out.push(#{ id: "Bad-Id", title: "A bad id", panes: one });
    out.push(#{ id: "nopanes", title: "No panes", panes: [] });
    out.push(#{ id: "missing", title: "Panes missing" });
    out.push(#{
        id: "wide",
        title: "Five panes",
        panes: [
            #{ title: "1", kind: "text" },
            #{ title: "2", kind: "text" },
            #{ title: "3", kind: "text" },
            #{ title: "4", kind: "text" },
            #{ title: "5", kind: "text" },
        ],
    });
    out.push(#{ id: "nokind", title: "A pane without a kind", panes: [#{ title: "x" }] });
    out.push(#{ id: "badlens", title: "A bad lens name", panes: one, lens: "in Findings" });
    out.push(#{ id: "badaxis", title: "A bad axis", panes: one, split: #{ axis: "diagonal" } });
    // Nine more: with `over` that is ten, two more than a plugin may have.
    for i in 1..10 {
        out.push(#{ id: "v" + i, title: "View " + i, panes: one });
    }
    out
}

fn view(id) {
    if id != "over" {
        return #{ panes: [#{ kind: "text", lines: ["view " + id] }] };
    }

    // Pane 0, a list: a line of 33 spans, a cell of 600 bytes, then rows
    // up to 5001.
    let spans = [];
    for i in 0..33 {
        spans.push(#{ text: "s" + i, role: "code" });
    }
    let rows = [spans, fill(600, "c")];
    for i in 2..5001 {
        rows.push("row " + i);
    }

    // Pane 1, a table: 17 columns, rows of 17 cells.
    let columns = [#{ header: "c0", align: "right" }];
    let cells = [0];
    for i in 1..17 {
        columns.push("c" + i);
        cells.push(i);
    }

    // Pane 3, key and value: what the store said (see `try_store`).
    let pairs = state_get("errs");
    if type_of(pairs) != "array" {
        pairs = [["store", #{ text: "not tried yet", role: "muted" }]];
    }

    #{
        status: ["status ", #{ text: fill(600, "s"), role: "warn" }],
        panes: [
            #{ kind: "list", rows: rows },
            #{ kind: "table", title: "Seventeen columns", columns: columns, rows: [cells, cells] },
            #{ kind: "gauge", title: "A gauge", value: 3 },
            #{ kind: "key_value", pairs: pairs },
            #{ kind: "text", lines: ["a fifth pane"] },
        ],
        actions: [
            #{ id: "flood", label: "Twelve effects" },
            #{ id: "mixed", label: "Effects that cannot all be carried out" },
            #{ id: "store", label: "Overflow the store" },
        ],
    }
}

// A model for an answer: 34 actions, among them an id that is too long, an
// id that cannot be one, and a label and a reason that are too long.
fn crowded_model() {
    let actions = [
        #{ id: "an_action_id_that_is_longer_than_thirty_two_bytes", label: "Long id" },
        #{ id: "Not An Id", label: "Not an id" },
        #{
            id: "wordy",
            label: fill(80, "L"),
            enabled: false,
            reason: fill(80, "R"),
        },
    ];
    for i in 0..31 {
        actions.push(#{ id: "a" + i, label: "Action " + i });
    }
    #{
        panes: [#{ kind: "text", lines: ["the model of an answer"] }],
        actions: actions,
    }
}

// Ten effects; hexe reads nine. Of those: a notice that is too long, an
// empty notice, a Recast request without a port, one for a host that is
// not one, a kind hexe does not know, a history id that cannot be one, a
// finding without a title, then a finding (with a long title and an
// unknown severity) and a Recast request that can be carried out. The
// tenth, a history row, is past what hexe reads.
fn mixed_effects() {
    let request = "GET / HTTP/1.1\r\nHost: shop.test\r\n\r\n";
    [
        #{ effect: "notify", text: fill(200, "n") },
        #{ effect: "notify", text: "   " },
        #{ effect: "recast", request: request, host: "shop.test", port: 0 },
        #{ effect: "recast", request: request, host: "shop.test/admin", port: 443, tls: true },
        #{ effect: "teleport", text: "a kind hexe does not know" },
        #{ effect: "open_exchange", id: 0 },
        #{ effect: "finding", title: "", severity: "high", detail: "no title" },
        #{ effect: "finding", title: fill(150, "T"), severity: "bogus", detail: "a long title" },
        #{ effect: "recast", request: request, host: "shop.test", port: 8443, tls: true },
        #{ effect: "open_exchange", id: 7 },
    ]
}

fn on_view_event(id, ev) {
    // Looking at a view is not a user action: none of these may arrive.
    if ev.kind == "opened" || ev.kind == "closed" || ev.kind == "select" {
        return #{ effects: [#{ effect: "notify", text: "must not arrive: " + ev.kind }] };
    }
    if id != "over" {
        return ();
    }
    if ev.kind == "activate" {
        return #{ model: crowded_model(), effects: mixed_effects() };
    }
    if ev.kind == "input" {
        return #{ effects: [#{ effect: "notify", text: "input: " + ev.text }] };
    }
    if ev.kind == "invoke" {
        if ev.action == "flood" {
            let effects = [#{ effect: "open_exchange", id: 7 }];
            for i in 1..12 {
                effects.push(#{ effect: "notify", text: "notice " + i });
            }
            return #{ effects: effects };
        }
        if ev.action == "mixed" {
            return #{ effects: mixed_effects() };
        }
        if ev.action == "store" {
            try_store();
            return #{ effects: [#{ effect: "notify", text: "store tried" }] };
        }
    }
    ()
}

// ---- the store -----------------------------------------------------------------

// Runs into every limit of `state_set`, keeps what each said under `errs`
// (the view shows it) and leaves nothing else behind.
fn try_store() {
    let errs = [];

    try {
        state_set(fill(65, "k"), 1);
        errs.push(["key of 65 bytes", "accepted"]);
    } catch (e) {
        errs.push(["key of 65 bytes", `${e}`]);
    }

    try {
        state_set("", 1);
        errs.push(["empty key", "accepted"]);
    } catch (e) {
        errs.push(["empty key", `${e}`]);
    }

    let deep = 1;
    for i in 0..17 {
        deep = [deep];
    }
    try {
        state_set("deep", deep);
        errs.push(["17 levels", "accepted"]);
    } catch (e) {
        errs.push(["17 levels", `${e}`]);
    }

    let kept = 0;
    let said = "accepted";
    for i in 0..70 {
        try {
            state_set("k" + i, i);
            kept += 1;
        } catch (e) {
            said = `${e}`;
        }
    }
    errs.push(["70 keys", said]);
    errs.push(["keys kept of 70", kept]);
    for i in 0..70 {
        try { state_set("k" + i, ()); } catch (e) { }
    }

    let big = fill(200000, "b");
    try {
        state_set("big1", big);
        state_set("big2", big);
        errs.push(["2 x 200000 bytes", "accepted"]);
    } catch (e) {
        errs.push(["2 x 200000 bytes", `${e}`]);
    }
    try { state_set("big1", ()); } catch (e) { }
    try { state_set("big2", ()); } catch (e) { }

    state_set("errs", errs);
}

// ---- operations ----------------------------------------------------------------

fn operations() {
    [
        // Accepted.
        #{
            name: "limit-ok",
            title: "Limits: accepted",
            help: "Returns its input, in upper case when asked",
            description: "The one operation of limits.rhai that hexe accepts.",
            names: ["Limits accepted"],
            keywords: ["corpus", "limits"],
            cost: 2,
            args: [
                #{ key: "mode", label: "Mode", help: "What to do with ASCII letters",
                   kind: "choice", choices: ["keep", "upper"], "default": "keep" },
                #{ key: "tag", label: "Tag", help: "Appended to the output",
                   kind: "text", max: 16, "default": "!" },
                #{ key: "twice", label: "Twice", help: "Append the tag twice", kind: "bool" },
            ],
        },
        // Refused, each for its own reason.
        #{ name: "limit-ok", title: "The same name again", help: "Taken", args: [] },
        #{ name: "Bad Name", title: "A name that is not canonical", help: "Refused", args: [] },
        #{ name: "a-name-that-is-much-longer-than-the-forty-eight-bytes-a-name-may-have",
           title: "A name that is too long", help: "Refused", args: [] },
        #{ name: "no-title", help: "Has no title", args: [] },
        #{ name: "no-help", title: "No help line", args: [] },
        #{ name: "no-arg-help", title: "An argument without help", help: "Refused",
           args: [#{ key: "k", label: "K", kind: "int" }] },
        #{ name: "odd-key", title: "A key hexe does not know", help: "Refused", colour: "red",
           args: [] },
        #{ name: "bad-kind", title: "An argument kind hexe does not know", help: "Refused",
           args: [#{ key: "k", label: "K", help: "A matrix", kind: "matrix" }] },
        #{ name: "bad-cost", title: "A cost out of range", help: "Refused", cost: 5000, args: [] },
        #{ name: "big-text", title: "A text argument that is too large", help: "Refused",
           args: [#{ key: "t", label: "T", help: "Text", kind: "text", max: 100000 }] },
        #{ name: "takes-a-name", title: "A name a built-in has", help: "Refused",
           names: ["To Base64"], args: [] },
        42,
    ]
}

fn run_operation(name, input, args) {
    let out = blob();
    for i in 0..input.len() {
        let b = input[i];
        if args.mode == "upper" && b >= 97 && b <= 122 {
            out.push(b - 32);
        } else {
            out.push(b);
        }
    }
    out.append(args.tag);
    if args.twice {
        out.append(args.tag);
    }
    out
}

// ---- the graph -----------------------------------------------------------------

fn graph() {
    #{
        components: #{ seen: "Seen (limits)" },
        relations: ["linked"],
        subscribe: #{ relations: ["found_on"] },
        pivots: ["seen"],
    }
}

fn on_graph_change(changes) {
    for c in changes {
        if c.kind == "resync" {
            // Not its own name: this write must be refused.
            graph_set("host:ip:10.0.0.5", "plugin.other.tag", 1);
        } else if c.kind == "relation_added" && "key" in c && "to" in c {
            graph_set(c.to, "seen", #{ by: c.key });
            graph_relate(c.key, "linked", c.to);
        }
    }
}

// Twenty rows, the first with a label and the second with an id that are
// too long.
fn graph_pivots(entity) {
    let rows = [
        #{ id: "long_label", label: fill(100, "P") },
        #{ id: fill(70, "i"), label: "An id that is too long" },
    ];
    for i in 2..20 {
        rows.push(#{ id: "row" + i, label: "Pivot row " + i });
    }
    rows
}

fn graph_invoke(item, key) {
    [
        #{ effect: "notice", text: `${item} on ${key}` },
        #{ effect: "teleport", text: "a kind hexe does not know" },
    ]
}

// ---- an insertion detector and an HTTP handler -----------------------------------

// One point that stands, one that overlaps it, one out of bounds and one
// with a context label that is not one.
fn detect(req) {
    [
        #{ start: 0, end: 3, context: "vendor.limits", name: "the first three bytes" },
        #{ start: 1, end: 2, context: "vendor.limits", name: "overlaps the first" },
        #{ start: 5, end: 999999, context: "vendor.limits", name: "out of bounds" },
        #{ start: 4, end: 5, context: "not a label!", name: "a bad context" },
    ]
}

// One annotation in range, one out of range and one with a level hexe
// does not know.
fn on_response(req, resp) {
    #{
        notes: ["limits saw " + resp.status],
        annotations: [
            #{ start: 0, end: 4, label: "in range", level: "warn" },
            #{ start: 5, end: 999999, label: "out of range", level: "info" },
            #{ start: 0, end: 1, label: "a level hexe does not know", level: "loud" },
        ],
    }
}
