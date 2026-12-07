// The fixture of the plugin conformance corpus (PC1): the traffic, the
// selection, the operation input and the graph every corpus plugin is run
// against. Data only (constants, no calls into hexe), so that it can stay
// frozen with the scripts beside it. FROZEN: never edit; see README.md.
//
// Included with `include!` by `crates/hexe-core/tests/plugin_corpus.rs` and
// by `crates/hexe-tui/src/tools/plugin_tab/corpus_pins.rs`.

/// The exchanges, in the order they are fed: `(name, raw request, raw
/// response)`.
pub const EXCHANGES: &[(&str, &[u8], &[u8])] = &[
    (
        "login",
        b"GET /login?next=%2Fcart HTTP/1.1\r\n\
Host: shop.test\r\n\
User-Agent: corpus/1\r\n\
Authorization: Bearer eyJhbGciOiJub25lIn0.eyJzdWIiOiJjb3JwdXMifQ.\r\n\
Cookie: sid=abc123\r\n\
Accept: */*\r\n\
\r\n",
        b"HTTP/1.1 200 OK\r\n\
Server: nginx/1.25.3\r\n\
Content-Type: text/html; charset=utf-8\r\n\
Set-Cookie: sid=abc123; Path=/\r\n\
Content-Length: 14\r\n\
\r\n\
<h1>Login</h1>",
    ),
    (
        "cart",
        b"POST /api/cart HTTP/1.1\r\n\
Host: api.shop.test:8443\r\n\
Content-Type: application/json\r\n\
Content-Length: 18\r\n\
\r\n\
{\"item\":7,\"qty\":2}",
        b"HTTP/1.1 404 Not Found\r\n\
Content-Type: application/json\r\n\
Content-Security-Policy: default-src 'none'\r\n\
X-Request-Id: 7f3a\r\n\
Content-Length: 21\r\n\
\r\n\
{\"error\":\"not found\"}",
    ),
    (
        "root",
        b"GET / HTTP/1.1\r\n\
Host: shop.test\r\n\
Accept: */*\r\n\
\r\n",
        b"HTTP/1.1 302 Found\r\n\
Server: nginx/1.25.3\r\n\
Location: /login\r\n\
Content-Length: 0\r\n\
\r\n",
    ),
];

/// The selected bytes of the context-menu fixture: their first occurrence
/// in the first exchange's request.
pub const SELECTION: &[u8] = b"sid=abc123";

/// The input every registered operation is run on, with its default
/// arguments (not UTF-8 on purpose).
pub const OP_INPUT: &[u8] = b"Hello, HEXE! \x00\x7f\xff";

/// The graph fixture: one host with one TCP port, then one finding found
/// on the host per byte of `GRAPH_FINDINGS` (the byte fills the finding's
/// id).
pub const GRAPH_HOST: &str = "10.0.0.5";
/// The host's durable key text.
pub const GRAPH_HOST_KEY: &str = "host:ip:10.0.0.5";
/// The host's TCP port.
pub const GRAPH_PORT: u16 = 443;
/// One finding per byte.
pub const GRAPH_FINDINGS: &[u8] = &[1, 2];
