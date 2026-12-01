// QA hostile (EG6): writes a 256 KiB value on every host (cap is 64 KiB). Must be refused + struck.
fn graph() {
    #{
        components: #{ big: "Big" },
        subscribe: #{ components: ["finding"], relations: ["found_on"], entities: true },
        pivots: ["big"],
    }
}

fn on_graph_change(changes) {
    let s = "A";
    for i in 0..18 {
        s += s;
    }
    for h in graph_keys("host", 100) {
        graph_set(h, "big", s);
    }
}

fn graph_pivots(entity) {
    [#{ id: "b", label: "Big value here" }]
}

fn graph_invoke(item, key) {
    []
}
