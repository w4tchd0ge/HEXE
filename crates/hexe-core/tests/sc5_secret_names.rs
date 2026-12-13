//! QA-2649: a parameter is masked when it is flagged `secret = true` or
//! when its name looks secret (token, password, passwd, secret, key, auth,
//! cookie, session; case-insensitive), whatever the flag says.

use hexe_core::scanner::{secret_name, Check, NoFileResolver};

#[test]
fn secret_looking_names_are_secrets() {
    for n in [
        "token",
        "API_KEY",
        "Password",
        "passwd",
        "client_secret",
        "X-Auth",
        "cookie",
        "SessionId",
    ] {
        assert!(secret_name(n), "{n}");
    }
    for n in ["read_url", "page", "tag", "q"] {
        assert!(!secret_name(n), "{n}");
    }
}

#[test]
fn a_secret_looking_param_is_masked_even_when_flagged_false() {
    let src = br#"
[check]
id = "names"
name = "Names"
kind = "single"
severity = "info"
contexts = ["param.value"]
payloads = ["{{params.api_key}}{{params.page}}"]

[check.params.api_key]
secret = false
[check.params.page]
label = "Page"

[check.detect]
mode = "any"
  [[check.detect.of]]
  type = "reflect"
"#;
    let check = Check::from_toml(src, &NoFileResolver).expect("loads");
    let secret: Vec<(&str, bool)> = check
        .params()
        .iter()
        .map(|p| (p.name.as_str(), p.secret))
        .collect();
    assert_eq!(secret, [("api_key", true), ("page", false)]);
}
