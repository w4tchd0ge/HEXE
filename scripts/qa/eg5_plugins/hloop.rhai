// QA hostile (EG6): loops forever in on_graph_change. HEXE must interrupt it and strike.
fn graph() {
    #{
        components: #{ x: "X" },
        subscribe: #{ components: ["finding"], relations: ["found_on"], entities: true },
    }
}

fn on_graph_change(changes) {
    let i = 0;
    loop {
        i += 1;
    }
}
