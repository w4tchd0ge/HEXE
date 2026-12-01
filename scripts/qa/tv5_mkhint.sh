#!/bin/bash
# tv5_mkhint.sh OUTDIR : writes hint-good/bad/traf rhai view scripts (lens hints Findings / Nowhere / Traffic)
D=${1:-./tv5_plugins}
mkdir -p "$D"
for n in good:Findings bad:Nowhere traf:Traffic; do
  name=${n%%:*}
  lens=${n##*:}
  cat > "$D/hint-$name.rhai" <<EOF
fn views() { [#{ id: "v", title: "Hint $name", lens: "$lens", panes: [#{ title: "Items", kind: "list" }, #{ title: "Info", kind: "text" }], keys: [#{ key: "n", action: "ping" }] }] }
fn view(id) { #{ panes: [ #{ kind: "list", rows: ["one", "two", "three"] }, #{ kind: "text", lines: ["hello from hint-$name"] } ], actions: [ #{ id: "ping", label: "Ping" } ] } }
fn on_view_event(id, ev) { if ev.kind == "invoke" { return #{ effects: [#{ effect: "notify", text: "pong" }] }; } () }
EOF
done
