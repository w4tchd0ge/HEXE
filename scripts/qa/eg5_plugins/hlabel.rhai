// QA hostile (EG6): pivot labels and notices with ESC, bidi and zero-width characters, 300+ chars.
fn graph() {
    #{
        components: #{ lab: "Lab" },
        subscribe: #{ components: ["finding"], relations: ["found_on"], entities: true },
        pivots: ["lab"],
    }
}

fn on_graph_change(changes) {
    for h in graph_keys("host", 100) {
        graph_set(h, "lab", "y");
    }
}

fn graph_pivots(entity) {
    let long = "";
    for i in 0..300 {
        long += "Z";
    }
    [
        #{ id: "l", label: "Evil\x1b[2J‮abc​def" + long },
        #{ id: "m", label: "second", group: "evidence" },
    ]
}

fn graph_invoke(item, key) {
    [#{ effect: "notice", text: "notice\x1b[31mred‮rtl" }]
}
