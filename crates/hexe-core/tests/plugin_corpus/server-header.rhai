// Passive check: flag a response that advertises its server software.
//
// Copy this file into hexe's plugins directory (`<config>/plugins/`, e.g.
// `~/.config/hexe/plugins/`) and press `l` (Load plugins) in the Extensions
// tab. It loads as a Rhai plugin with id `script.server-header`.
//
// A passive check defines `fn inspect(msg)` and returns an array of finding
// maps. `msg` is a map: `method`, `path`, `status`, `headers` (lower-cased),
// `body`. The script runs sandboxed, under an operation and time budget; it
// has no file, network or process access.

fn inspect(msg) {
    let findings = [];
    let server = msg.headers["server"];
    if server != () {
        findings.push(#{
            title: "Server header discloses software",
            severity: "info",
            detail: "The response advertises its server software via the Server header.",
            side: "response",
        });
    }
    findings
}
