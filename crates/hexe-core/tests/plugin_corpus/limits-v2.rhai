// limits-v2.rhai: a test-only corpus entry for plugin API 1.9 (ST6.3), the
// `rows` pane. FROZEN with the corpus once pinned: never edit; add a new
// entry. Like limits.rhai it asks for more than hexe allows, on purpose, so
// that every fix and cut of a `rows` pane is in a pin:
//
// - `keys`: rows with a missing key, an empty key, a repeated key, a key
//   with a control character, a key one byte too long, a number as a key,
//   a map as a key; entities that are no ref, too long, not text, and good
//   ones; row actions that are unknown, repeated, not text, past the
//   eight a row may offer, and a list row with more than one cell;
// - `over`: more rows than the cap and more columns than the cap, with
//   cells that are too long, and an empty line that is too long. The many
//   rows carry a line and no key: a script's data budget (10,000 map
//   entries in all) holds 5001 one-entry rows, not 5001 keyed ones.

fn fill(n, ch) {
    let s = "";
    s.pad(n, ch);
    s
}

fn views() {
    [
        #{ id: "keys", title: "Row keys", panes: [#{ title: "Rows", kind: "rows" }] },
        #{
            id: "over",
            title: "Rows over the caps",
            panes: [
                #{ title: "List", kind: "rows" },
                #{ title: "Table", kind: "rows" },
                #{ title: "Empty", kind: "rows" },
            ],
        },
    ]
}

fn actions() {
    let out = [];
    for i in 0..10 {
        out.push(#{ id: "a" + i, label: "Action " + i });
    }
    out
}

fn view(id) {
    if id == "keys" {
        let nine = [];
        for i in 0..10 {
            nine.push("a" + i);
        }
        return #{
            panes: [#{
                kind: "rows",
                rows: [
                    #{ key: "good", line: "a good row", entity: "host:a.example", actions: ["a1"] },
                    #{ line: "no key" },
                    #{ key: "", line: "empty key" },
                    #{ key: "good", line: "repeated key" },
                    #{ key: "x\ty", line: "control in the key" },
                    #{ key: fill(65, "k"), line: "key one byte too long" },
                    #{ key: fill(64, "k"), line: "key at the cap" },
                    #{ key: 42, line: "a number as the key" },
                    #{ key: #{ a: 1 }, line: "a map as the key" },
                    #{ key: "e1", line: "not a ref", entity: "nonsense" },
                    #{ key: "e2", line: "unknown kind", entity: "planet:mars" },
                    #{ key: "e3", line: "ref too long", entity: "host:" + fill(300, "h") },
                    #{ key: "e4", line: "ref not text", entity: 7 },
                    #{ key: "e5", line: "a request", entity: "request:42" },
                    #{ key: "e6", line: "an endpoint", entity: "endpoint:GET https://a.example/login" },
                    #{ key: "r1", line: "unknown and repeated actions", actions: ["a1", "nope", "a1", 5, "A.B"] },
                    #{ key: "r2", line: "ten actions", actions: nine },
                    #{ key: "c1", cells: ["one", "two", "three"] },
                ],
            }],
            actions: actions(),
        };
    }
    let many = [];
    for i in 0..5001 {
        many.push(#{ line: "row " + i });
    }
    let columns = [];
    let cells = [];
    for i in 0..17 {
        columns.push("C" + i);
        cells.push(fill(600, "c"));
    }
    #{
        panes: [
            #{ kind: "rows", rows: many },
            #{ kind: "rows", columns: columns, rows: [#{ key: "wide", cells: cells }] },
            #{ kind: "rows", rows: [], empty: fill(600, "e") },
        ],
    }
}
