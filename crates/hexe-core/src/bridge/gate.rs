//! The pre-upgrade gate: which WebSocket handshakes the bridge accepts at all
//! (`docs/design/hexglass.md` §5). Pure, so the listener's callback is a thin
//! call and the whole matrix is tested here without a socket.
//!
//! - `Host` must be exactly `127.0.0.1:<port>` (no DNS-rebinding name).
//! - `Origin` must be exactly `chrome-extension://<hexglass id>`: a page in
//!   HEXE's browser can reach the port directly (it is on the proxy bypass
//!   list), but its WebSocket carries the page's own origin, which it cannot set.
//!
//! The handshake MAC is still required after this; the gate only keeps pages
//! and rebinding names from getting that far.

/// Why a handshake was refused. Each refusal is counted in the browser's Jobs item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// No `Host` header, or more than one.
    NoHost,
    /// `Host` is not `127.0.0.1:<port>`.
    WrongHost,
    /// No `Origin` header, or more than one.
    NoOrigin,
    /// `Origin` is not the extension's.
    WrongOrigin,
}

impl Refusal {
    /// Short reason for the log and the 403 body.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NoHost => "no Host",
            Self::WrongHost => "wrong Host",
            Self::NoOrigin => "no Origin",
            Self::WrongOrigin => "wrong Origin",
        }
    }
}

/// A Chrome extension id: 32 characters `a`–`p`.
pub fn is_extension_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

/// Check the `Host` and `Origin` header values of an upgrade request.
///
/// Each slice holds every value of that header as sent (so a repeated header
/// is refused, not resolved). `extension_id` must pass [`is_extension_id`];
/// the listener checks that once at bind time.
pub fn check_upgrade(
    hosts: &[&[u8]],
    origins: &[&[u8]],
    port: u16,
    extension_id: &str,
) -> Result<(), Refusal> {
    let [host] = hosts else {
        return Err(Refusal::NoHost);
    };
    if *host != format!("127.0.0.1:{port}").as_bytes() {
        return Err(Refusal::WrongHost);
    }
    let [origin] = origins else {
        return Err(Refusal::NoOrigin);
    };
    if *origin != format!("chrome-extension://{extension_id}").as_bytes() {
        return Err(Refusal::WrongOrigin);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "abcdefghijklmnopabcdefghijklmnop";
    const PORT: u16 = 41234;
    const HOST: &[u8] = b"127.0.0.1:41234";
    const ORIGIN: &[u8] = b"chrome-extension://abcdefghijklmnopabcdefghijklmnop";

    fn check(hosts: &[&[u8]], origins: &[&[u8]]) -> Result<(), Refusal> {
        check_upgrade(hosts, origins, PORT, ID)
    }

    #[test]
    fn the_extension_on_the_right_host_passes() {
        assert_eq!(check(&[HOST], &[ORIGIN]), Ok(()));
    }

    #[test]
    fn host_matrix() {
        for bad in [
            &b"localhost:41234"[..],
            b"127.0.0.1",
            b"127.0.0.1:41235",
            b"evil.example:41234",
            b"[::1]:41234",
            b"127.0.0.1:41234 ",
        ] {
            assert_eq!(
                check(&[bad], &[ORIGIN]),
                Err(Refusal::WrongHost),
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
        assert_eq!(check(&[], &[ORIGIN]), Err(Refusal::NoHost));
        assert_eq!(check(&[HOST, HOST], &[ORIGIN]), Err(Refusal::NoHost));
    }

    #[test]
    fn origin_matrix() {
        for bad in [
            &b"https://evil.example"[..],
            b"null",
            b"http://127.0.0.1:41234",
            b"chrome-extension://bbcdefghijklmnopabcdefghijklmnop",
            b"chrome-extension://abcdefghijklmnopabcdefghijklmnop/",
            b"CHROME-EXTENSION://abcdefghijklmnopabcdefghijklmnop",
            b"moz-extension://abcdefghijklmnopabcdefghijklmnop",
        ] {
            assert_eq!(
                check(&[HOST], &[bad]),
                Err(Refusal::WrongOrigin),
                "{}",
                String::from_utf8_lossy(bad)
            );
        }
        assert_eq!(check(&[HOST], &[]), Err(Refusal::NoOrigin));
        assert_eq!(check(&[HOST], &[ORIGIN, ORIGIN]), Err(Refusal::NoOrigin));
    }

    #[test]
    fn extension_ids() {
        assert!(is_extension_id(ID));
        assert!(!is_extension_id("abcdefghijklmnopabcdefghijklmnoq"));
        assert!(!is_extension_id("abc"));
        assert!(!is_extension_id(&"A".repeat(32)));
    }
}
