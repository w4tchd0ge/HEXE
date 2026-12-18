// An Oracle provider over a small line protocol (plugin API 1.7).
//
//   POST <server>/register   body: the client's public id   -> 2xx
//   GET  <server>/poll?id=<public id>                       -> lines
//        <host>|<protocol>|<remote ip[:port]>|<unix seconds>|<raw>
//
// hexe keeps the secret key and mints the payloads; the script only
// says where the payloads live and how to read the server's answer.
// Entries for payloads that are not this client's are dropped by hexe.

fn oracle_providers() {
    [#{ name: "line", title: "Line OAST" }]
}

fn oracle_register(name, cfg, session) {
    #{ method: "POST", url: cfg.server + "/register", body: session.public_id }
}

fn oracle_payload(name, cfg, session, id) {
    id + "." + cfg.domain
}

fn oracle_poll(name, cfg, session) {
    #{ url: cfg.server + "/poll?id=" + session.public_id }
}

fn oracle_parse(name, cfg, session, response) {
    let out = [];
    if response.status != 200 {
        return out;
    }
    for line in response.body.split("\n") {
        let f = line.split("|");
        if f.len() < 5 {
            continue;
        }
        let at = 0;
        try { at = parse_int(f[3]); } catch { }
        out.push(#{ id: f[0], protocol: f[1], remote: f[2], at: at, raw: f[4] });
    }
    out
}
