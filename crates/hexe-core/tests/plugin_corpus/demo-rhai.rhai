
// Passive check: flag a response that advertises its server software.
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

// A transmutation operation (TX-T10): bytes in, bytes out, no text assumed.
fn operations() {
    [#{
        name: "swap-case",
        title: "Swap case (Rhai demo)",
        help: "Upper-case ASCII letters become lower case and back; other bytes stay",
        args: [],
    }]
}

fn run_operation(name, input, args) {
    let out = blob();
    for i in 0..input.len() {
        let b = input[i];
        if b >= 65 && b <= 90 {
            out.push(b + 32);
        } else if b >= 97 && b <= 122 {
            out.push(b - 32);
        } else {
            out.push(b);
        }
    }
    out
}
