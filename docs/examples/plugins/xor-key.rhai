// A transmutation operation (plugin API 1.2): XOR every byte with a key
// byte. Listed in the Transmuter's recipe view under Plugins as
// plugin.<plugin-id>.xor-key. Bytes in, bytes out: nothing assumes UTF-8.
fn operations() {
    [#{
        name: "xor-key",
        title: "XOR with a byte",
        help: "XOR every byte with k",
        args: [#{ key: "k", label: "Key", help: "The byte", kind: "int",
                  min: 0, max: 255, "default": 32 }],
    }]
}

fn run_operation(name, input, args) {
    let out = blob();
    for i in 0..input.len() { out.push(input[i] ^ args.k); }
    out // a blob, or a string (its UTF-8 bytes)
}
