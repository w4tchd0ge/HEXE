// Settings and storage: two settings of its own and a list that survives a
// restart.
//
// Copy this file into hexe's plugins directory (`<config>/plugins/`) and run
// `Load plugins` in the Extensions tab. It loads as a Rhai plugin with id
// `script.tagger`. Select text in a request or a response, open the context
// menu and choose `Tag the selection`: the text is kept, with the prefix
// from the settings in front, and listed in the tab `Tagger`.
// `docs/EXTENSIONS.md` ("Settings", "Storage") describes every function
// used here.
//
// Settings: `settings()` declares the fields. hexe draws them, checks what
// the user types and keeps the values in `config.toml` under
// `[plugins.script-tagger]`. The script only reads them, with
// `setting(key)`: it gets what the user set, or the field's default.
//
// Storage: `store_set(scope, key, value)` and `store_get(scope, key)` keep
// JSON-like values (text, numbers, true/false, arrays, maps) in a small
// store that survives reload and restart. Scope "project" belongs to the
// open project, scope "user" to you, across projects. `state_set` is still
// there for what may be forgotten on reload.
//
// The script runs sandboxed, under an operation and time budget; it has no
// file, network or process access, and it never sends anything.

// Called once when the script is loaded: its settings section.
fn settings() {
    #{
        title: "Tagger",
        fields: [
            #{
                key: "prefix",
                label: "Tag prefix",
                help: "Put in front of every new tag",
                kind: "text",
                max: 32,
                "default": "todo",
            },
            #{
                key: "limit",
                label: "Rows kept",
                help: "Older tags are dropped past this many",
                kind: "int",
                min: 10,
                max: 200,
                "default": 50,
                unit: "rows",
            },
        ],
    }
}

// The tags go with the project when one is open, else with the user.
fn scope() {
    if store_available("project") { "project" } else { "user" }
}

// The stored tags, newest first.
fn tags() {
    let value = store_get(scope(), "tags");
    if type_of(value) == "array" { value } else { [] }
}

// Keeps at most `limit` tags. A store has caps of its own (256 keys, 64 KiB
// a value, 1 MiB in all); a write past one fails the call, so stay well
// inside them.
fn keep(list) {
    let limit = setting("limit");
    while list.len() > limit {
        list.pop();
    }
    store_set(scope(), "tags", list);
}

fn context_menu(cx) {
    if cx.selection == () {
        return [];
    }
    [#{ id: "tag", label: "Tag the selection" }]
}

fn invoke(item_id, cx) {
    if item_id != "tag" || cx.selection == () {
        return [];
    }
    let text = cx.selection.text;
    if text.len() > 120 {
        text = text.sub_string(0, 120);
    }
    let tag = setting("prefix") + ": " + text;
    let list = tags();
    list.insert(0, tag);
    // Writing to a store makes hexe ask view(id) again.
    keep(list);
    [#{ effect: "notice", text: "tagged" }]
}

// Called after the user changed a setting of this plugin; `keys` are the
// fields whose value is another now.
fn on_settings_changed(keys) {
    if "limit" in keys {
        keep(tags());
    }
}

fn views() {
    [#{
        id: "tagger",
        title: "Tagger",
        panes: [#{ title: "Tags", kind: "table" }],
    }]
}

// What the tab shows now. `view(id)` only reads: `store_set` is refused
// here, as `state_set` is.
fn view(id) {
    let rows = [];
    for tag in tags() {
        rows.push([tag]);
    }
    #{
        status: rows.len().to_string() + " of " + setting("limit").to_string() + " tags, kept with the " + scope(),
        panes: [#{ kind: "table", columns: ["Tag"], rows: rows }],
        actions: [],
    }
}

// Commands (plugin API 1.5): global actions with no menu or view of their
// own. hexe lists each in the command palette (`Extensions: ◇ script.tagger:
// Clear tags`), in the Space menu's `◇ Plugins` group, in help and in the
// Extensions tab. A command has no key until you bind one in `keymap.toml`:
//
//   [plugincmd-script-tagger]
//   clear_tags = "F7"
//
// `key` is only a suggestion hexe shows (`suggests F7`); it never binds it.
// `run_command` gets what is selected in the tab on screen (the same `cx`
// as `invoke`) and answers like a view action: `#{ effects: [...] }`.
fn commands() {
    [
        #{ id: "clear_tags", title: "Clear tags", hint: "Empty the tag list", key: "F7" },
        #{ id: "tag_selection", title: "Tag the selection", hint: "Keep the selected text as a tag" },
    ]
}

fn run_command(id, cx) {
    if id == "clear_tags" {
        store_set(scope(), "tags", []);
        return #{ effects: [#{ effect: "notice", text: "tags cleared" }] };
    }
    if id == "tag_selection" {
        if cx.selection == () {
            return #{ effects: [#{ effect: "notice", text: "select some text first" }] };
        }
        return #{ effects: invoke("tag", cx) };
    }
    ()
}
