// Insertion detector: declare extra insertion points for Ritual / the scanner,
// using the same interface as the built-in discovery.
//
// Copy this file into hexe's plugins directory (`<config>/plugins/`) and press
// `l` (Load plugins) in the Extensions tab. It loads as a Rhai plugin with id
// `script.bearer-insertion`.
//
// A detector defines `fn detect(req)` returning an array of point maps, each
// `#{ start, end, context, name }` (`name` optional). `start`/`end` are byte
// offsets into `req.raw` (the raw request as a byte blob, so offsets are exact)
// and must not split a line break or character. `context` is a taxonomy label
// validated against hexe's insertion model — e.g. `header.value:custom`,
// `jwt.claim`, `param.value`, or a vendor label like `vendor.token`; an invalid
// label skips just that point. The host validates every point (bounds,
// boundaries, non-overlap) and merges them with the built-ins, so a bad point
// is dropped, never trusted.
//
// This sample marks the token in an `Authorization: Bearer <token>` header as a
// JWT-claim insertion point.

fn detect(req) {
    let raw = req.raw;
    let points = [];
    // Build the search needle as a blob so its bytes compare 1:1 with `raw`.
    let needle = blob();
    needle.append("Authorization: Bearer ");
    // Find the header line case-sensitively in the raw bytes.
    let idx = find_bytes(raw, needle);
    if idx >= 0 {
        let start = idx + needle.len();
        // The token runs to the end of the header line (CR or LF).
        let end = start;
        while end < raw.len() && raw[end] != 13 && raw[end] != 10 {
            end += 1;
        }
        if end > start {
            points.push(#{
                start: start,
                end: end,
                context: "jwt.claim",
                name: "bearer token",
            });
        }
    }
    points
}

// Returns the first byte offset of `needle` (a blob) in `hay` (a blob), or -1.
fn find_bytes(hay, needle) {
    let nlen = needle.len();
    if nlen == 0 || hay.len() < nlen {
        return -1;
    }
    let limit = hay.len() - nlen;
    let i = 0;
    while i <= limit {
        let j = 0;
        while j < nlen && hay[i + j] == needle[j] {
            j += 1;
        }
        if j == nlen {
            return i;
        }
        i += 1;
    }
    -1
}
