// Token echo: a passive check that flags a response whose body contains the
// API token you set in its settings (a reflected credential).
//
// This is the entry of the directory plugin in this folder; `plugin.toml`
// declares its settings (so there is no `fn settings()` here) and asks for
// the `secrets` capability, which `setting_secret` needs. If you enable it
// without that access, `setting_secret` answers `()` and the check finds
// nothing; Extensions counts the refused read.
//
// The script runs sandboxed, under an operation and time budget; it has no
// file, network or process access, and it never sends anything.

fn inspect(msg) {
    let token = setting_secret("token");
    if type_of(token) != "string" || token.len() < setting("min_length") {
        return [];
    }
    if type_of(msg.body) != "string" || !msg.body.contains(token) {
        return [];
    }
    [#{
        title: "Response echoes your API token",
        severity: "medium",
        detail: "The response body contains the API token set for Token echo.",
        side: "response",
    }]
}
