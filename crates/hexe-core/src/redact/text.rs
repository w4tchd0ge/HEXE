//! Masking of credentials in free text (a message shown and kept in the
//! status line's Messages panel): the text can quote a target, a plugin or
//! a command, so whatever reads like a credential is replaced by
//! [`REDACTED`] before it is kept.
//!
//! This is a heuristic over words, on the safe side: a harmless value after
//! a name like `token:` is masked too (after `auth:`, `session:` and `pin:`,
//! which also start ordinary messages, only one that looks made up). It never panics, never grows the
//! text by more than the markers, and looks at each word once.

use super::REDACTED;
use crate::apprentice::observer::{self, redact_target, secret_name, secretish};

/// Beginnings that mark a credential whatever follows.
const PREFIXES: &[&str] = &[
    "ghp_",
    "gho_",
    "ghs_",
    "github_pat_",
    "glpat-",
    "xoxa-",
    "xoxb-",
    "xoxp-",
    "sk-",
    "sk_live_",
    "rk_live_",
    "AKIA",
    "ASIA",
    "AIza",
    "eyJ",
    "hvs.",
    "npm_",
    "pypi-",
];

/// Punctuation around a word that is not part of a value.
const AROUND: &[char] = &[
    '"', '\'', '`', '(', ')', '[', ']', '{', '}', '<', '>', ',', ';', '.', '!', '?', '·',
];

/// What the words after this one are.
enum Next {
    /// Ordinary text.
    Plain,
    /// The next word is a value (`token: x`, `--password x`, `Bearer x`).
    Value,
    /// The next word is a value only if it looks made up (`password hunter2`).
    Suspect,
    /// The same after `auth:`, where a scheme and its credential can follow
    /// (`auth: Bearer x`).
    Named,
    /// Everything up to the end of the line is (`Cookie: a=b; c=d`).
    Rest,
    /// Everything up to this closing quote is (`password="a b"`).
    Until(char),
}

/// `text` with every credential it seems to hold replaced by
/// [`REDACTED`]: URL userinfo, values of names that announce a secret
/// (`token=x`, `api-key: x`, `"password":"x"`, `--password x`, secret
/// parameters of a URL), `Bearer x` and `Basic x`, whole
/// `Authorization` and `Cookie` values, and words that look like a key, a
/// JWT or a session id by themselves.
pub fn redact_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut next = Next::Plain;
    for piece in text.split_inclusive(char::is_whitespace) {
        let word = piece.trim_end_matches(char::is_whitespace);
        let space = &piece[word.len()..];
        if word.is_empty() {
            out.push_str(space);
            // The line end after a space or a `\r`.
            if matches!(next, Next::Rest) && space.contains('\n') {
                next = Next::Plain;
            }
            continue;
        }
        next = match next {
            // One marker for all of it.
            Next::Rest if space.contains('\n') => {
                out.push_str(space);
                Next::Plain
            }
            Next::Rest => Next::Rest,
            Next::Until(quote) => {
                if word.contains(quote) {
                    out.push_str(space);
                    Next::Plain
                } else {
                    Next::Until(quote)
                }
            }
            Next::Value | Next::Named if scheme_word(word) => {
                out.push_str(word);
                out.push_str(space);
                Next::Value
            }
            Next::Value => {
                out.push_str(REDACTED);
                let open = opens_quote(word);
                if open.is_none() {
                    out.push_str(space);
                }
                open.map_or(Next::Plain, Next::Until)
            }
            // `password = x`, `"password" : "x"`.
            Next::Suspect | Next::Named if matches!(word, "=" | ":" | ":=" | "=>") => {
                out.push_str(piece);
                Next::Value
            }
            // `password is hunter2`: still only if it looks made up.
            Next::Suspect | Next::Named if word.eq_ignore_ascii_case("is") => {
                out.push_str(piece);
                Next::Suspect
            }
            Next::Suspect | Next::Named if made_up(word) => {
                out.push_str(REDACTED);
                out.push_str(space);
                Next::Plain
            }
            Next::Plain | Next::Suspect | Next::Named => {
                let mut after = push_word(&mut out, word);
                if matches!(after, Next::Rest) && space.contains('\n') {
                    after = Next::Plain;
                }
                if !matches!(after, Next::Rest | Next::Until(_)) {
                    out.push_str(space);
                }
                after
            }
        };
    }
    out
}

/// `Bearer` and `Basic`: the credential is the word after.
fn scheme_word(word: &str) -> bool {
    let w = word.trim_matches(AROUND);
    ["bearer", "basic", "digest", "ntlm", "negotiate"]
        .iter()
        .any(|s| w.eq_ignore_ascii_case(s))
}

/// Whether a word after `password` reads like one: letters with digits or
/// signs, not an ordinary word.
fn made_up(word: &str) -> bool {
    let w = word.trim_matches(AROUND);
    w.chars().any(|c| c.is_ascii_digit())
        || w.chars()
            .any(|c| c.is_ascii_punctuation() && !"-'/:".contains(c))
}

/// The quote `value` opens and does not close.
fn opens_quote(value: &str) -> Option<char> {
    let q = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    (!value[q.len_utf8()..].contains(q)).then_some(q)
}

/// Whether a header name's value is a list of credentials: all of the rest.
fn whole_value(name: &str) -> bool {
    [
        "authorization",
        "proxy-authorization",
        "cookie",
        "set-cookie",
    ]
    .iter()
    .any(|h| name.eq_ignore_ascii_case(h))
}

/// Names that start ordinary messages too (`auth: connection refused`).
fn everyday_name(name: &str) -> bool {
    ["auth", "session", "pin"]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
}

/// Writes `word`, masked where it holds a credential, and says what the
/// next word is.
fn push_word(out: &mut String, word: &str) -> Next {
    if let Some(at) = word.find("://") {
        // `token=abc,url=http://h/`: what is before the URL is pairs too.
        let from = word[..at]
            .rfind(|c: char| !c.is_ascii_alphanumeric() && !"+.-".contains(c))
            .and_then(|i| word[i..].chars().next().map(|c| i + c.len_utf8()))
            .unwrap_or(0);
        let (before, url) = word.split_at(from);
        match push_pairs(out, before) {
            Next::Plain | Next::Suspect | Next::Named => push_url(out, url, at - from),
            // `token=http://…`: the URL is the value.
            Next::Value => out.push_str(REDACTED),
            Next::Until(q) if !url.contains(q) => return Next::Until(q),
            Next::Until(_) => {}
            Next::Rest => return Next::Rest,
        }
        return Next::Plain;
    }
    let bare = word.trim_matches(AROUND);
    if scheme_word(word) {
        out.push_str(word);
        return Next::Suspect;
    }
    // `name=value` and `name:value`, also several in one word (`a=1&b=2`,
    // a compact JSON object).
    if word.contains(['=', ':']) {
        return push_pairs(out, word);
    }
    if let Some(flag) = bare.strip_prefix('-') {
        out.push_str(word);
        return if secret_name(flag) {
            Next::Value
        } else {
            Next::Plain
        };
    }
    if secret_name(bare) && bare.len() <= 32 && !looks_secret(bare) {
        out.push_str(word);
        return Next::Suspect;
    }
    push_value(out, word);
    Next::Plain
}

/// A URL in the text: userinfo gone, path and query through
/// [`redact_target`].
fn push_url(out: &mut String, word: &str, at: usize) {
    let (scheme, rest) = word.split_at(at + 3);
    out.push_str(scheme);
    let host_end = |s: &str| s.find(['/', '?', '#']).unwrap_or(s.len());
    let (mut authority, mut target) = rest.split_at(host_end(rest));
    // `http://u:p#w@h/`: a password with a sign that ends the host. What
    // follows the `:` is then no port.
    let no_port = !authority.starts_with('[')
        && authority
            .split_once(':')
            .is_some_and(|(_, p)| !p.bytes().all(|b| b.is_ascii_digit()));
    if no_port && !authority.contains('@') {
        if let Some((_, host)) = target.rsplit_once('@') {
            out.push_str(REDACTED);
            out.push('@');
            (authority, target) = host.split_at(host_end(host));
        }
    }
    match authority.rsplit_once('@') {
        Some((_, host)) => {
            out.push_str(REDACTED);
            out.push('@');
            out.push_str(host);
        }
        None => out.push_str(authority),
    }
    if !target.is_empty() {
        let kept = target.trim_end_matches(AROUND);
        // One mark in a message, whoever masked it.
        out.push_str(&redact_target(kept).replace(observer::REDACTED, REDACTED));
        out.push_str(&target[kept.len()..]);
    }
}

/// `name=value` pairs in one word, each value masked when its name or the
/// value itself says so.
fn push_pairs(out: &mut String, word: &str) -> Next {
    let mut next = Next::Plain;
    let mut parts = word.split_inclusive(['&', ';', ',']).peekable();
    while let Some(part) = parts.next() {
        let last = parts.peek().is_none();
        let body = part.trim_end_matches(['&', ';', ',']);
        let tail = &part[body.len()..];
        let Some(cut) = body.find(['=', ':']) else {
            push_value(out, part);
            continue;
        };
        let (name, rest) = body.split_at(cut);
        let sign = &rest[..1];
        let value = &rest[1..];
        let name_bare = name.trim_matches(AROUND).trim_start_matches('-');
        let announces = secret_name(name_bare) && !name_bare.is_empty();
        push_value(out, name);
        out.push_str(sign);
        if announces && (whole_value(name_bare) || (value.is_empty() && last)) {
            if whole_value(name_bare) {
                out.push_str(if sign == ":" { " " } else { "" });
                out.push_str(REDACTED);
                return Next::Rest;
            }
            next = if everyday_name(name_bare) && sign == ":" {
                Next::Named
            } else {
                Next::Value
            };
        } else if announces && !value.is_empty() {
            out.push_str(REDACTED);
            if last {
                if let Some(q) = opens_quote(value) {
                    return Next::Until(q);
                }
            }
        } else if value.contains(['=', ':']) && value.len() < body.len() {
            // `{"a":{"token":"x"}}`, `error:token=x`. Each step is shorter;
            // the depth is capped so a word of colons stays cheap.
            next = push_nested(out, value, 8);
        } else {
            push_value(out, value);
        }
        out.push_str(tail);
    }
    next
}

/// The pairs inside a value, at most `depth` deep (deeper is masked).
fn push_nested(out: &mut String, value: &str, depth: usize) -> Next {
    if depth == 0 {
        // Only a word with many signs gets here: a port or a time never.
        out.push_str(REDACTED);
        return Next::Plain;
    }
    let Some(cut) = value.find(['=', ':']) else {
        push_value(out, value);
        return Next::Plain;
    };
    let (name, rest) = value.split_at(cut);
    push_value(out, name);
    out.push_str(&rest[..1]);
    let inner = &rest[1..];
    let bare = name.trim_matches(AROUND);
    if !bare.is_empty() && secret_name(bare) {
        if inner.is_empty() {
            return Next::Value;
        }
        out.push_str(REDACTED);
        return opens_quote(inner).map_or(Next::Plain, Next::Until);
    }
    push_nested(out, inner, depth - 1)
}

/// Whether a word is a credential by its own looks.
fn looks_secret(word: &str) -> bool {
    word.len() >= 12 && PREFIXES.iter().any(|p| word.starts_with(p)) || secretish(word)
}

/// Writes a word that has no name: each `/`-separated part that looks like
/// a credential is masked, so a file path keeps its readable parts.
fn push_value(out: &mut String, word: &str) {
    for (i, part) in word.split('/').enumerate() {
        if i > 0 {
            out.push('/');
        }
        let bare = part.trim_matches(AROUND);
        if bare.is_empty() || !looks_secret(bare) {
            out.push_str(part);
            continue;
        }
        let from = part.len() - part.trim_start_matches(AROUND).len();
        out.push_str(&part[..from]);
        out.push_str(REDACTED);
        out.push_str(&part[from + bare.len()..]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn credentials_never_survive() {
        for (text, secret) in [
            ("login failed: password=hunter2", "hunter2"),
            ("login failed: password hunter2", "hunter2"),
            ("bad header Authorization: Bearer abc.def", "abc.def"),
            ("Cookie: sid=abc; theme=dark refused", "abc"),
            ("GET http://u:pw@h.test/x failed", "pw@"),
            ("GET http://h.test/x?token=abc&q=1 failed", "abc"),
            ("body {\"user\":\"a\",\"password\":\"x y\"} refused", "x y"),
            ("body {\"a\":{\"token\":\"zz9\"}} refused", "zz9"),
            ("ffuf --password s3 exited 1", "s3"),
            ("--api-key=s3cr3t rejected", "s3cr3t"),
            ("key ghp_abcdefghijklmnop refused", "abcdefghijklmnop"),
            (
                "jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2ln expired",
                "eyJzdWIiOiIxIn0",
            ),
            ("token: abc refused", "abc"),
            ("Authorization: Basic dTpw", "dTpw"),
            ("sent Bearer t0ken99", "t0ken99"),
            ("password = hunter2", "hunter2"),
            ("token = abc refused", "abc"),
            ("body \"password\" : \"xyz\" refused", "xyz"),
            ("the password is hunter2", "hunter2"),
            ("session: 9f3kq2 refused", "9f3kq2"),
            ("auth: Bearer abcdefgh refused", "abcdefgh"),
            ("token=abc,url=http://h.test/", "abc"),
            ("token=abc&next=http://h.test", "abc"),
            ("token=http://h.test/abc", "abc"),
            ("GET http://user:p#w@h.test/x failed", "p#w"),
            ("GET http://user:p/w@h.test/x failed", "p/w"),
        ] {
            let got = redact_text(text);
            assert!(!got.contains(secret), "{text:?} -> {got:?}");
            assert!(got.contains(REDACTED), "{text:?} -> {got:?}");
        }
    }

    #[test]
    fn ordinary_messages_stay_readable() {
        for text in [
            "Listener stopped: address already in use (os error 98)",
            "127.0.0.1:8080 is in use · another program holds it",
            "plugin tidy: no such file /home/a/plugins/tidy/main.wasm",
            "Recast tabs not saved · see log",
            "nmap exited 1 · 10.0.0.5",
            "https://shop.test/cart?id=3 answered 500",
            "saved 12:30:05 as report-2026.md",
            "auth: connection refused",
            "the password is wrong",
            "url=http://127.0.0.1:8080/a answered 500",
            "http://[::1]/a answered 500",
        ] {
            assert_eq!(redact_text(text), text);
        }
    }

    #[test]
    fn a_header_value_ends_with_its_line() {
        let got = redact_text("Cookie: sid=abc; b=c\nHost: h.test\nrefused");
        assert_eq!(got, format!("Cookie: {REDACTED}\nHost: h.test\nrefused"));
        let got = redact_text("Cookie: sid=abc; b=c\r\nHost: h.test");
        assert_eq!(got, format!("Cookie: {REDACTED}\nHost: h.test"));
        let got = redact_text("Cookie: sid=abc \nrefused");
        assert_eq!(got, format!("Cookie: {REDACTED}\nrefused"));
        let got = redact_text("Cookie:sid=abc\nrefused");
        assert_eq!(got, format!("Cookie: {REDACTED}\nrefused"));
    }

    proptest! {
        #[test]
        fn never_panics_and_stays_bounded(s in "\\PC{0,400}") {
            let got = redact_text(&s);
            prop_assert!(got.len() <= s.len() * (REDACTED.len() + 2) + REDACTED.len() + 2);
        }

        #[test]
        fn a_named_value_is_always_masked(v in "[A-Za-z0-9!$%^*_-]{6,40}") {
            let v = format!("Zq{v}");
            for text in [
                format!("failed: password={v}"),
                format!("failed: api_key: {v} refused"),
                format!("GET http://h.test/a?access_token={v} failed"),
            ] {
                prop_assert!(!redact_text(&text).contains(&v), "{}", text);
            }
        }
    }
}
