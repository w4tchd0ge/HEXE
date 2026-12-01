// graph-risk.rhai: an example entity-graph plugin for HEXE.
//
// Copy it into <config>/plugins/ and load plugins from the Extensions tab.
// Its id is then `script.graph-risk`, so its names are
// `plugin.script.graph-risk.*`.
//
// - component `risk` ("Risk"): how many findings sit on a host (on the
//   host itself or on one of its ports or endpoints), and a level;
// - system: whenever a finding is found on something, the risk of the host
//   underneath is computed again;
// - pivot: a host that carries `risk` offers "Explain risk".
//
// It names entities by key text only ("host:ip:10.0.0.5") and never sends
// anything.

// What the script owns and what it reacts to. Asked once, when it loads.
fn graph() {
    #{
        components: #{ risk: "Risk" },
        subscribe: #{ components: ["finding"], relations: ["found_on"] },
        pivots: ["risk"],
    }
}

// The host a key sits under (itself for a host), walking `contains` up.
fn host_of(key) {
    for step in 0..4 {
        if key.starts_with("host:") {
            return key;
        }
        let up = graph_neighbors(key, "contains", "in", 1);
        if up.is_empty() {
            return ();
        }
        key = up[0];
    }
    ()
}

// Findings on `host` and on everything it contains (two levels down).
fn findings_under(host) {
    let places = [host];
    let level = [host];
    for depth in 0..2 {
        let next = [];
        for k in level {
            next += graph_neighbors(k, "contains", "out", 1000);
        }
        places += next;
        level = next;
    }
    let seen = #{};
    for p in places {
        for f in graph_neighbors(p, "found_on", "in", 1000) {
            seen[f] = true;
        }
    }
    seen.len()
}

fn level_of(n) {
    if n <= 1 { "low" } else if n <= 3 { "medium" } else { "high" }
}

fn on_graph_change(changes) {
    let hosts = #{};
    for c in changes {
        if c.kind == "resync" {
            for f in graph_keys("finding", 1000) {
                for place in graph_neighbors(f, "found_on", "out", 100) {
                    let h = host_of(place);
                    if h != () { hosts[h] = true; }
                }
            }
        } else if c.kind == "relation_added" || c.kind == "relation_removed" {
            if "to" in c {
                let h = host_of(c.to);
                if h != () { hosts[h] = true; }
            }
        } else if c.kind == "component_set" && "key" in c {
            for place in graph_neighbors(c.key, "found_on", "out", 100) {
                let h = host_of(place);
                if h != () { hosts[h] = true; }
            }
        }
    }
    for h in hosts.keys() {
        let n = findings_under(h);
        graph_set(h, "risk", #{ findings: n, level: level_of(n) });
    }
}

// Rows for an entity that carries `risk`; `entity.values` holds this
// script's own components on it.
fn graph_pivots(entity) {
    let risk = entity.values.risk;
    [#{ id: "explain", label: `Explain risk (${risk.level}, ${risk.findings} findings)` }]
}

// What selecting a row does: effects, as for a context-menu item.
fn graph_invoke(item, key) {
    if item == "explain" {
        [#{ effect: "notice", text: `Risk of ${key}: counted from its findings` }]
    } else {
        []
    }
}
