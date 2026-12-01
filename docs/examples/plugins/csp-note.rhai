// HTTP handler: note responses that do not set a Content-Security-Policy.
//
// Copy this file into hexe's plugins directory (`<config>/plugins/`) and press
// `l` (Load plugins) in the Extensions tab. It loads as a Rhai plugin with id
// `script.csp-note`.
//
// An HTTP handler defines `fn on_request(req)` and/or `fn on_response(req,
// resp)` and returns an outcome map: `notes` (an array of strings) and
// `annotations` (byte-range overlays, each `#{ start, end, label, level }`).
// Observe/annotate only — the handler never rewrites the bytes. The message
// maps have `method`, `path`, `status`, `headers` (lower-cased) and `body`.

fn on_response(req, resp) {
    if resp.headers["content-security-policy"] == () {
        #{ notes: ["response has no Content-Security-Policy header"] }
    } else {
        #{}
    }
}
