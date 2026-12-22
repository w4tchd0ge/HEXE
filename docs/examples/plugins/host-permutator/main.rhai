// A plugin tool over input "hosts" (plugin API 1.8), engine-only in PC10:
// an explicit PluginToolJob::start caller runs it; no Jobs-tab row/Action exists.
//
// hexe hands the run only the in-scope hosts (the scope cage) and the
// validated arguments; the script is pure computation under the Rhai
// budget — no process, network or file access. The lines it returns
// stream into the job's scrollback through hexe's redaction path; the
// findings become drafts for the user to promote.

fn tools() {
    [
        #{
            id: "permute",
            title: "Permute subdomains",
            hint: "try each word before each in-scope host",
            input: "hosts",
            args: [
                #{ key: "words", label: "Words", kind: "text",
                   help: "Comma-separated subdomain words (explicit tool data)",
                   "default": "www,api,dev,test" },
                #{ key: "limit", label: "Most lines", kind: "int",
                   min: 1, max: 4096, "default": 64 },
            ],
        },
    ]
}

fn tool_run(id, input, args) {
    if id != "permute" {
        return #{ lines: [], findings: [] };
    }
    // Every value is explicit tool data. In particular, this function does
    // not read the manifest's settings, state or stores.
    let words = args.words;
    let out = [];
    for host in input.hosts {
        for word in words.split(",") {
            if out.len() >= args.limit {
                return #{ lines: out, findings: [] };
            }
            word.trim(); // Rhai's trim mutates in place and returns ()
            if word != "" {
                out.push(word + "." + host);
            }
        }
    }
    #{ lines: out, findings: [] }
}
