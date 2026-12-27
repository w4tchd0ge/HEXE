//! What HEXE says to a proxy before the target's bytes flow: the TCP
//! connection to it, HTTP `CONNECT`, the SOCKS5 greeting, login and
//! request, and the absolute form of an ordinary HTTP request.
//!
//! A proxy's answers are untrusted: every read is bounded, nothing it says
//! is repeated in an error, and the caller bounds the time.

use std::net::IpAddr;

use base64::Engine as _;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;

use super::{Hop, ProxyFailure, Trial};
use crate::http::HttpMessage;
use crate::net::client::DialProbe;
use crate::net::h1;
use crate::net::io::{BoxIo, BufConn, Io, Rewind};
use crate::net::Target;

/// Most bytes of an answer to `CONNECT` (interim answers included).
pub const MAX_CONNECT_HEAD: usize = 16 * 1024;

type Outcome<T> = Result<T, ProxyFailure>;

/// Opens a TCP connection to the proxy itself. Its name is resolved here;
/// a target's never is.
pub(crate) async fn dial(hop: &Hop, probe: Option<&DialProbe>) -> Outcome<TcpStream> {
    let host = hop.addr.host.as_str();
    let addrs: Vec<_> = match host.parse::<IpAddr>() {
        Ok(ip) => vec![(ip, hop.addr.port).into()],
        Err(_) => {
            if let Some(p) = probe {
                p.note_resolve(host);
            }
            tokio::net::lookup_host((host, hop.addr.port))
                .await
                .map_err(|_| ProxyFailure::Resolve)?
                .collect()
        }
    };
    let mut last = ProxyFailure::Resolve;
    for addr in addrs {
        if hop.is_own_listener(addr) {
            return Err(ProxyFailure::Loop);
        }
        if let Some(p) = probe {
            p.note_dial(addr);
        }
        match TcpStream::connect(addr).await {
            Ok(s) => {
                let _ = s.set_nodelay(true);
                return Ok(s);
            }
            Err(e) => last = ProxyFailure::Connect(e.to_string()),
        }
    }
    Err(last)
}

fn io_failed(e: &std::io::Error) -> ProxyFailure {
    if e.kind() == std::io::ErrorKind::TimedOut {
        ProxyFailure::Timeout
    } else {
        ProxyFailure::Closed
    }
}

/// The `Proxy-Authorization` line for a proxy, or nothing. Wiped on drop and
/// never shown.
#[derive(Default)]
pub(crate) struct AuthLine(zeroize::Zeroizing<String>);

impl std::fmt::Debug for AuthLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_empty() {
            "AuthLine(none)"
        } else {
            "AuthLine(hidden)"
        })
    }
}

/// The login line for the proxy, if it has a user name.
pub(crate) fn auth_line(hop: &Hop) -> Outcome<AuthLine> {
    let Some((user, password)) = hop.login()? else {
        return Ok(AuthLine::default());
    };
    let login = zeroize::Zeroizing::new(format!("{user}:{password}"));
    let login =
        zeroize::Zeroizing::new(base64::engine::general_purpose::STANDARD.encode(login.as_bytes()));
    Ok(AuthLine(zeroize::Zeroizing::new(format!(
        "Proxy-Authorization: Basic {}\r\n",
        login.as_str()
    ))))
}

/// `host:port` for a `CONNECT` line; refuses a host that would end it.
fn connect_authority(target: &Target) -> Outcome<String> {
    if target.host.is_empty()
        || target
            .host
            .bytes()
            .any(|b| b.is_ascii_control() || b == b' ')
    {
        return Err(ProxyFailure::TargetName);
    }
    Ok(if target.host.contains(':') {
        format!("[{}]:{}", target.host, target.port)
    } else {
        format!("{}:{}", target.host, target.port)
    })
}

/// What the start of an answer to `CONNECT` says.
#[derive(Debug, PartialEq, Eq)]
pub enum ConnectReply {
    /// Not complete yet.
    More,
    /// A final status, and where the head ends.
    Status(u16, usize),
    /// Not an HTTP answer.
    Bad,
}

/// Reads an answer to `CONNECT`; interim `1xx` heads are skipped.
pub fn connect_reply(buf: &[u8]) -> ConnectReply {
    let mut start = 0;
    loop {
        let rest = buf.get(start..).unwrap_or_default();
        let known = rest.len().min(b"HTTP/1.".len());
        if rest.get(..known) != b"HTTP/1.".get(..known) {
            return ConnectReply::Bad;
        }
        let Some(end) = h1::find_head_end(rest, 0) else {
            return ConnectReply::More;
        };
        let line = rest
            .split(|&b| b == b'\n')
            .next()
            .map(|l| l.strip_suffix(b"\r").unwrap_or(l))
            .unwrap_or_default();
        let mut words = line.splitn(3, |&b| b == b' ');
        let version = words.next().unwrap_or_default();
        let code = words.next().unwrap_or_default();
        if version.len() != 8 || code.len() != 3 || !code.iter().all(u8::is_ascii_digit) {
            return ConnectReply::Bad;
        }
        let status = code
            .iter()
            .fold(0u16, |n, d| n * 10 + u16::from(d.wrapping_sub(b'0')));
        match status {
            101 | 0..=99 => return ConnectReply::Bad,
            100..=199 => start += end,
            _ => return ConnectReply::Status(status, start + end),
        }
    }
}

/// `CONNECT` through an HTTP proxy. What the target sent right behind the
/// proxy's answer stays in the stream.
pub async fn http_connect<S: Io + 'static>(io: S, hop: &Hop, target: &Target) -> Outcome<BoxIo> {
    let authority = connect_authority(target)?;
    let request = zeroize::Zeroizing::new(format!(
        "CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n{}\r\n",
        auth_line(hop)?.0.as_str()
    ));
    let mut conn = BufConn::new(io, None);
    conn.write_all(request.as_bytes())
        .await
        .map_err(|e| io_failed(&e))?;
    let end = loop {
        match connect_reply(conn.buffer()) {
            ConnectReply::Status(200..=299, end) if end <= MAX_CONNECT_HEAD => break end,
            ConnectReply::Status(407, _) => {
                return Err(login_failure(hop));
            }
            ConnectReply::Status(200..=299, _) | ConnectReply::Bad => {
                return Err(ProxyFailure::Protocol("an HTTP"));
            }
            ConnectReply::Status(status, _) => return Err(ProxyFailure::Status(status)),
            ConnectReply::More if conn.buffer().len() >= MAX_CONNECT_HEAD => {
                return Err(ProxyFailure::Protocol("an HTTP"));
            }
            ConnectReply::More => {
                if conn.fill().await.map_err(|e| io_failed(&e))? == 0 {
                    return Err(ProxyFailure::Closed);
                }
            }
        }
    };
    conn.discard(end);
    let (io, early) = conn.into_parts();
    Ok(if early.is_empty() {
        Box::new(io)
    } else {
        Box::new(Rewind::new(early, io))
    })
}

/// What a request for a login means: none was sent, or it was wrong.
pub(crate) fn login_failure(hop: &Hop) -> ProxyFailure {
    if hop.addr.user.is_some() {
        ProxyFailure::LoginRefused
    } else {
        ProxyFailure::LoginWanted
    }
}

async fn read<const N: usize, S: AsyncRead + Unpin>(io: &mut S) -> Outcome<[u8; N]> {
    let mut buf = [0u8; N];
    io.read_exact(&mut buf).await.map_err(|e| io_failed(&e))?;
    Ok(buf)
}

async fn write<S: AsyncWrite + Unpin>(io: &mut S, bytes: &[u8]) -> Outcome<()> {
    io.write_all(bytes).await.map_err(|e| io_failed(&e))?;
    io.flush().await.map_err(|e| io_failed(&e))
}

const NOT_SOCKS: ProxyFailure = ProxyFailure::Protocol("a SOCKS5");

/// The SOCKS5 greeting and login (RFC 1928 §3, RFC 1929). `true`: the
/// proxy took a login. Reads exactly what the protocol says and no more.
/// `trial` ends when the proxy goes on.
pub async fn socks5_greet<S: AsyncRead + AsyncWrite + Unpin>(
    io: &mut S,
    hop: &Hop,
    trial: &mut Option<Trial>,
) -> Outcome<bool> {
    let sent = greet(io, hop).await;
    match &sent {
        Ok(_) => {
            if let Some(trial) = trial.take() {
                trial.accept();
            }
        }
        Err(ProxyFailure::LoginRefused) => hop.refuse(),
        Err(_) => {}
    }
    sent
}

async fn greet<S: AsyncRead + AsyncWrite + Unpin>(io: &mut S, hop: &Hop) -> Outcome<bool> {
    let login = hop.login()?;
    let offer: &[u8] = if login.is_some() {
        &[5, 2, 0, 2]
    } else {
        &[5, 1, 0]
    };
    write(io, offer).await?;
    let [version, method] = read(io).await?;
    match (version, method, login) {
        (5, 0, _) => Ok(false),
        (5, 2, Some((user, password))) => {
            let mut msg = zeroize::Zeroizing::new(Vec::with_capacity(3 + 2 * super::MAX_LOGIN));
            msg.push(1);
            for part in [user, password] {
                msg.push(u8::try_from(part.len()).map_err(|_| ProxyFailure::BadPassword)?);
                msg.extend_from_slice(part.as_bytes());
            }
            write(io, &msg).await?;
            let [version, status] = read(io).await?;
            match (version, status) {
                (1, 0) => Ok(true),
                (1, _) => Err(ProxyFailure::LoginRefused),
                _ => Err(NOT_SOCKS),
            }
        }
        (5, 0xff, Some(_)) => Err(ProxyFailure::LoginRefused),
        (5, 0xff, None) => Err(ProxyFailure::LoginWanted),
        _ => Err(NOT_SOCKS),
    }
}

/// A SOCKS5 connection to `target` (RFC 1928 §4 to §6). A name goes to the
/// proxy as a name. `trial` as for [`socks5_greet`].
pub async fn socks5_connect<S: AsyncRead + AsyncWrite + Unpin>(
    io: &mut S,
    hop: &Hop,
    target: &Target,
    trial: &mut Option<Trial>,
) -> Outcome<()> {
    // Checked before a byte is sent.
    let mut msg = vec![5, 1, 0];
    match target.host.parse::<IpAddr>().map(|ip| ip.to_canonical()) {
        Ok(IpAddr::V4(ip)) => {
            msg.push(1);
            msg.extend_from_slice(&ip.octets());
        }
        Ok(IpAddr::V6(ip)) => {
            msg.push(4);
            msg.extend_from_slice(&ip.octets());
        }
        Err(_) => {
            connect_authority(target)?;
            msg.push(3);
            msg.push(u8::try_from(target.host.len()).map_err(|_| ProxyFailure::TargetName)?);
            msg.extend_from_slice(target.host.as_bytes());
        }
    }
    msg.extend_from_slice(&target.port.to_be_bytes());
    socks5_greet(io, hop, trial).await?;
    write(io, &msg).await?;
    let [version, code, _reserved, kind] = read(io).await?;
    if version != 5 {
        return Err(NOT_SOCKS);
    }
    if code != 0 {
        return Err(ProxyFailure::Socks(match code {
            1 => "general failure",
            2 => "its rules do not allow it",
            3 => "network unreachable",
            4 => "host unreachable or name not found",
            5 => "connection refused",
            6 => "expired on the way",
            7 => "it cannot do CONNECT",
            8 => "it cannot do this kind of address",
            _ => "unknown reason",
        }));
    }
    // The address it is bound to: read off, not used.
    let len = match kind {
        1 => 4,
        4 => 16,
        3 => usize::from(read::<1, S>(io).await?[0]),
        _ => return Err(NOT_SOCKS),
    };
    let mut bound = [0u8; 255 + 2];
    let bound = bound.get_mut(..len + 2).ok_or(NOT_SOCKS)?;
    io.read_exact(bound).await.map_err(|e| io_failed(&e))?;
    Ok(())
}

/// Where the method ends in the request line, if an HTTP proxy can pass
/// `request` on to `target` as it is meant: `METHOD /path HTTP/1.x`, no
/// upgrade, one reading of where it ends and nothing behind that, no login
/// that would be the target's, and exactly the `Host` the proxy will write.
fn forward_split(request: &HttpMessage, target: &Target) -> Option<usize> {
    let bytes = request.as_bytes();
    let end = bytes.iter().position(|&b| b == b'\n')?;
    let line = bytes.get(..end)?.strip_suffix(b"\r")?;
    let mut words = line.split(|&b| b == b' ');
    let (method, path, version) = (words.next()?, words.next()?, words.next()?);
    let plain = words.next().is_none()
        && !method.is_empty()
        && method.iter().all(|b| b.is_ascii_graphic())
        && path.first() == Some(&b'/')
        && !path.iter().any(u8::is_ascii_control)
        && matches!(version, b"HTTP/1.1" | b"HTTP/1.0")
        && h1::header_tokens(request, "upgrade").is_empty()
        && request.header_value("proxy-authorization").is_none()
        && names_target(request, target)
        && !h1::framing_is_ambiguous(request)
        && !h1::request_overruns_framing(request);
    plain.then_some(method.len())
}

/// True if `request` has one `Host`, written as the absolute form names
/// `target`. A proxy replaces `Host` with that name (RFC 9112 §3.2.2), so
/// with any other, or one written in an odd way, the target would get
/// something else than HEXE shows.
fn names_target(request: &HttpMessage, target: &Target) -> bool {
    let mut hosts = request.headers_named("host");
    let plain = hosts.next().is_some_and(|h| {
        let colon = h
            .separator
            .is_some_and(|s| request.span_bytes(s).first() == Some(&b':'));
        colon && !h.folded && request.span_bytes(h.value) == target.authority().as_bytes()
    });
    plain && hosts.next().is_none()
}

/// True if an HTTP proxy can pass `request` on to `target`; else it needs a
/// tunnel.
pub(crate) fn can_forward(request: &HttpMessage, target: &Target) -> bool {
    forward_split(request, target).is_some()
}

/// `request` as an HTTP proxy gets it: the absolute form of its target and
/// `auth` (a [`auth_line`]) behind the request line. `None` when it
/// [cannot](can_forward) be put that way.
pub(crate) fn absolute_form(
    request: &HttpMessage,
    target: &Target,
    auth: &AuthLine,
) -> Option<zeroize::Zeroizing<Vec<u8>>> {
    let method = forward_split(request, target)?;
    let bytes = request.as_bytes();
    let line = bytes.iter().position(|&b| b == b'\n')? + 1;
    let origin = target.to_string();
    let mut out = Vec::with_capacity(bytes.len() + origin.len() + auth.0.len());
    out.extend_from_slice(bytes.get(..=method)?);
    out.extend_from_slice(origin.as_bytes());
    out.extend_from_slice(bytes.get(method + 1..line)?);
    out.extend_from_slice(auth.0.as_bytes());
    out.extend_from_slice(bytes.get(line..)?);
    Some(zeroize::Zeroizing::new(out))
}
