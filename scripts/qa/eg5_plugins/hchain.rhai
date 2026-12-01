// QA hostile (EG6): reacts to its own writes forever (a chain HEXE must cut after 8 rounds).
fn graph() {
    #{
        components: #{ n: "N" },
        subscribe: #{ components: ["finding", "n"], relations: ["found_on"], entities: true },
    }
}

fn on_graph_change(changes) {
    for h in graph_keys("host", 100) {
        let v = graph_get(h, "n");
        if v == () {
            v = 0;
        }
        graph_set(h, "n", v + 1);
    }
}
