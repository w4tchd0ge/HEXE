
// HTTP handler: note responses that do not set a Content-Security-Policy.
fn on_response(req, resp) {
    if resp.headers["content-security-policy"] == () {
        #{ notes: ["response has no Content-Security-Policy header"] }
    } else {
        #{}
    }
}
