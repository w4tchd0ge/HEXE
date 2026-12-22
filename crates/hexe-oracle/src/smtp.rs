//! A capture-only SMTP server (RFC 5321 subset), hand-rolled and bounded.
//!
//! It plays a receiving MTA long enough to learn who the mail was for:
//! greeting, `EHLO`/`HELO`, `MAIL`, `RCPT`, `DATA` (accepted and discarded
//! after the transcript cap), `RSET`, `NOOP`, `VRFY`, `HELP`, `QUIT`, and
//! `STARTTLS` when a certificate is configured (RFC 3207: any plaintext the
//! client pipelined after `STARTTLS` is discarded, never executed). Nothing
//! is ever relayed or delivered.
//!
//! [`Session`] is the pure state machine (line in → reply out) so it can be
//! fuzzed; [`serve`] drives it over a stream with line, transcript and time
//! caps, upgrading to TLS in place.

use std::net::SocketAddr;
use std::time::{Duration, Instant, SystemTime};

use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

use crate::correlate;
use crate::server::Shared;
use crate::store::{Details, Hit};

/// Longest command or text line read (RFC 5321 allows 512 / 1000).
pub const MAX_LINE: usize = 4096;
/// Most recipients accepted per session.
const MAX_RCPTS: usize = 100;
/// Most commands per session.
const MAX_COMMANDS: usize = 500;

/// How the session is protected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TlsState {
    /// Cleartext.
    None,
    /// Upgraded with STARTTLS.
    StartTls,
    /// Implicit TLS (SMTPS).
    Implicit,
}

impl TlsState {
    fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::StartTls => "starttls",
            Self::Implicit => "implicit",
        }
    }
}

/// What the driver must do after a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Send this reply and keep reading.
    Reply(String),
    /// Send this reply, then nothing (DATA lines).
    Silent,
    /// Send this reply, then upgrade to TLS.
    StartTls(String),
    /// Send this reply, then close.
    Close(String),
}

/// The SMTP state machine plus the transcript.
#[derive(Debug, Clone)]
pub struct Session {
    domain: String,
    tls: TlsState,
    can_starttls: bool,
    in_data: bool,
    data_bytes: usize,
    max_bytes: usize,
    helo: bool,
    mail: bool,
    rcpts: usize,
    commands: usize,
    transcript: String,
    cut: bool,
    /// The recipient domains seen (`RCPT TO:<x@domain>`), for the hit's host.
    pub recipients: Vec<String>,
}

/// `line` with control and non-ASCII bytes escaped `\xNN` (the transcript is
/// shown to a person and must not carry terminal escapes).
pub fn escape_line(line: &[u8]) -> String {
    let mut out = String::with_capacity(line.len());
    for &b in line {
        if (0x20..0x7f).contains(&b) && b != b'\\' {
            out.push(char::from(b));
        } else if b == b'\\' {
            out.push_str("\\\\");
        } else {
            out.push_str(&format!("\\x{b:02x}"));
        }
    }
    out
}

/// The address inside `<…>` after `prefix` (`TO:`), case-insensitive.
fn path_arg(args: &str, prefix: &str) -> Option<String> {
    let rest = args.get(..prefix.len())?;
    if !rest.eq_ignore_ascii_case(prefix) {
        return None;
    }
    let rest = args.get(prefix.len()..)?.trim_start();
    let inner = rest.strip_prefix('<')?;
    let end = inner.find('>')?;
    Some(inner.get(..end)?.to_owned())
}

impl Session {
    /// A session for `domain`; STARTTLS is offered when `can_starttls`;
    /// at most `max_bytes` of transcript are kept.
    pub fn new(domain: &str, tls: TlsState, can_starttls: bool, max_bytes: usize) -> Self {
        Self {
            domain: domain.to_owned(),
            tls,
            can_starttls: can_starttls && tls == TlsState::None,
            in_data: false,
            data_bytes: 0,
            max_bytes: max_bytes.max(1024),
            helo: false,
            mail: false,
            rcpts: 0,
            commands: 0,
            transcript: String::new(),
            cut: false,
            recipients: Vec::new(),
        }
    }

    fn note(&mut self, who: &str, line: &str) {
        if self.cut {
            return;
        }
        if self.transcript.len() + line.len() + 4 > self.max_bytes {
            self.transcript.push_str("…[transcript truncated]\n");
            self.cut = true;
            return;
        }
        self.transcript.push_str(who);
        self.transcript.push_str(line);
        self.transcript.push('\n');
    }

    /// The greeting to send first.
    pub fn greeting(&mut self) -> String {
        let g = format!("220 {} ESMTP hexe-oracle", self.domain);
        self.note("S: ", &g);
        g
    }

    /// The transcript so far.
    pub fn transcript(&self) -> &str {
        &self.transcript
    }

    /// The protection the session ended with.
    pub fn tls(&self) -> TlsState {
        self.tls
    }

    /// Marks the session as upgraded (the driver did the handshake).
    pub fn upgraded(&mut self) {
        self.tls = TlsState::StartTls;
        self.can_starttls = false;
        // RFC 3207 §4.2: the session starts over.
        self.helo = false;
        self.mail = false;
        self.rcpts = 0;
        self.note("", "-- TLS established --");
    }

    /// Records a protocol-level note (e.g. discarded pipelined bytes).
    pub fn remark(&mut self, text: &str) {
        self.note("", text);
    }

    /// Whether the client is inside `DATA`.
    pub fn in_data(&self) -> bool {
        self.in_data
    }

    fn reply(&mut self, text: String) -> Action {
        self.note("S: ", &text);
        Action::Reply(text)
    }

    /// Feeds one line (without its line ending).
    pub fn on_line(&mut self, line: &[u8]) -> Action {
        if self.in_data {
            self.data_bytes = self.data_bytes.saturating_add(line.len() + 2);
            if line == b"." {
                self.in_data = false;
                self.note("C: ", ".");
                self.mail = false;
                self.rcpts = 0;
                return self.reply("250 2.0.0 OK: queued as hexe-oracle".into());
            }
            self.note("C: ", &escape_line(line));
            if self.data_bytes > self.max_bytes.saturating_mul(4) {
                let text = "552 5.3.4 message too big".to_owned();
                self.note("S: ", &text);
                return Action::Close(text);
            }
            return Action::Silent;
        }
        self.commands += 1;
        let shown = escape_line(line);
        self.note("C: ", &shown);
        if self.commands > MAX_COMMANDS {
            let text = "421 4.7.0 too many commands".to_owned();
            self.note("S: ", &text);
            return Action::Close(text);
        }
        let text = String::from_utf8_lossy(line);
        let (verb, args) = match text.split_once(' ') {
            Some((v, a)) => (v.to_ascii_uppercase(), a.trim().to_owned()),
            None => (text.trim().to_ascii_uppercase(), String::new()),
        };
        match verb.as_str() {
            "EHLO" => {
                self.helo = true;
                let mut lines = vec![format!("250-{} greets you", self.domain)];
                lines.push("250-8BITMIME".into());
                lines.push("250-SIZE 10485760".into());
                if self.can_starttls {
                    lines.push("250-STARTTLS".into());
                }
                lines.push("250 SMTPUTF8".into());
                for l in &lines {
                    self.note("S: ", l);
                }
                Action::Reply(lines.join("\r\n"))
            }
            "HELO" => {
                self.helo = true;
                self.reply(format!("250 {}", self.domain))
            }
            "STARTTLS" if self.can_starttls => {
                let text = "220 2.0.0 ready to start TLS".to_owned();
                self.note("S: ", &text);
                Action::StartTls(text)
            }
            "STARTTLS" => self.reply("502 5.5.1 STARTTLS not available".into()),
            "MAIL" => {
                if !self.helo {
                    return self.reply("503 5.5.1 say EHLO first".into());
                }
                match path_arg(&args, "FROM:") {
                    Some(_) => {
                        self.mail = true;
                        self.rcpts = 0;
                        self.reply("250 2.1.0 OK".into())
                    }
                    None => self.reply("501 5.5.4 syntax: MAIL FROM:<address>".into()),
                }
            }
            "RCPT" => {
                if !self.mail {
                    return self.reply("503 5.5.1 need MAIL first".into());
                }
                if self.rcpts >= MAX_RCPTS {
                    return self.reply("452 4.5.3 too many recipients".into());
                }
                match path_arg(&args, "TO:") {
                    Some(addr) => {
                        self.rcpts += 1;
                        if let Some((_, domain)) = addr.rsplit_once('@') {
                            if self.recipients.len() < MAX_RCPTS {
                                self.recipients.push(escape_line(domain.as_bytes()));
                            }
                        }
                        self.reply("250 2.1.5 OK".into())
                    }
                    None => self.reply("501 5.5.4 syntax: RCPT TO:<address>".into()),
                }
            }
            "DATA" => {
                if self.rcpts == 0 {
                    return self.reply("503 5.5.1 need RCPT first".into());
                }
                self.in_data = true;
                self.data_bytes = 0;
                self.reply("354 end data with <CR><LF>.<CR><LF>".into())
            }
            "RSET" => {
                self.mail = false;
                self.rcpts = 0;
                self.reply("250 2.0.0 OK".into())
            }
            "NOOP" => self.reply("250 2.0.0 OK".into()),
            "VRFY" => self.reply("252 2.5.0 cannot verify, will accept".into()),
            "HELP" => {
                self.reply("214 2.0.0 hexe-oracle captures mail; nothing is delivered".into())
            }
            "QUIT" => {
                let text = "221 2.0.0 bye".to_owned();
                self.note("S: ", &text);
                Action::Close(text)
            }
            "" => self.reply("500 5.5.2 empty command".into()),
            _ => self.reply("502 5.5.1 command not implemented".into()),
        }
    }
}

/// How a line read ended.
enum LineRead {
    Line(Vec<u8>),
    TooLong,
    Eof,
}

/// Reads one line (CRLF or LF) of at most [`MAX_LINE`] bytes; an overlong
/// line is consumed up to its end and reported.
async fn read_line<R: AsyncBufRead + Unpin>(r: &mut R, idle: Duration) -> LineRead {
    let mut line = Vec::new();
    let mut too_long = false;
    loop {
        let buf = match tokio::time::timeout(idle, r.fill_buf()).await {
            Ok(Ok(b)) => b,
            _ => return LineRead::Eof,
        };
        if buf.is_empty() {
            return if line.is_empty() && !too_long {
                LineRead::Eof
            } else if too_long {
                LineRead::TooLong
            } else {
                LineRead::Line(line)
            };
        }
        let (take, done) = match buf.iter().position(|b| *b == b'\n') {
            Some(i) => (i + 1, true),
            None => (buf.len(), false),
        };
        if !too_long {
            let room = MAX_LINE.saturating_sub(line.len());
            let chunk = buf.get(..take.min(room)).unwrap_or_default();
            line.extend_from_slice(chunk);
            if take > room {
                too_long = true;
                line.clear();
            }
        }
        r.consume(take);
        if done {
            if too_long {
                return LineRead::TooLong;
            }
            if line.last() == Some(&b'\n') {
                line.pop();
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            return LineRead::Line(line);
        }
    }
}

/// How one pass of the loop ended.
enum Pass<S> {
    Done,
    Upgrade(S),
}

async fn run<S>(session: &mut Session, stream: S, deadline: Instant, idle: Duration) -> Pass<S>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let mut r = BufReader::new(stream);
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            let _ = tokio::time::timeout(
                Duration::from_secs(1),
                r.get_mut().write_all(b"421 4.4.2 timeout\r\n"),
            )
            .await;
            session.remark("-- session time limit --");
            return Pass::Done;
        }
        let line = match read_line(&mut r, idle.min(left)).await {
            LineRead::Eof => return Pass::Done,
            LineRead::TooLong => {
                session.remark("-- line too long --");
                if r.get_mut()
                    .write_all(b"500 5.5.6 line too long\r\n")
                    .await
                    .is_err()
                {
                    return Pass::Done;
                }
                continue;
            }
            LineRead::Line(l) => l,
        };
        let action = session.on_line(&line);
        let w = r.get_mut();
        match action {
            Action::Silent => {}
            Action::Reply(text) => {
                if w.write_all(format!("{text}\r\n").as_bytes()).await.is_err() {
                    return Pass::Done;
                }
            }
            Action::Close(text) => {
                let _ = w.write_all(format!("{text}\r\n").as_bytes()).await;
                let _ = w.shutdown().await;
                return Pass::Done;
            }
            Action::StartTls(text) => {
                if w.write_all(format!("{text}\r\n").as_bytes()).await.is_err() {
                    return Pass::Done;
                }
                if !r.buffer().is_empty() {
                    // STARTTLS command injection guard (RFC 3207 §5).
                    session.remark("-- discarded plaintext pipelined after STARTTLS --");
                }
                return Pass::Upgrade(r.into_inner());
            }
        }
    }
}

/// Serves one SMTP connection (implicit TLS already done when `tls` is
/// [`TlsState::Implicit`]) and records the session if it names a payload.
pub async fn serve<S>(shared: &Shared, stream: S, remote: SocketAddr, tls: TlsState)
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let limits = &shared.config.limits;
    let idle = Duration::from_secs(limits.idle_timeout_secs.max(1));
    let deadline = Instant::now() + Duration::from_secs(limits.session_timeout_secs.max(1));
    let acceptor = shared.tls.clone();
    let mut session = Session::new(
        &shared.config.domain,
        tls,
        acceptor.is_some(),
        limits.max_smtp_bytes,
    );
    let greeting = session.greeting();
    let mut stream = stream;
    if stream
        .write_all(format!("{greeting}\r\n").as_bytes())
        .await
        .is_err()
    {
        return;
    }
    match run(&mut session, stream, deadline, idle).await {
        Pass::Done => {}
        Pass::Upgrade(plain) => match acceptor {
            Some(acc) => {
                let left = deadline.saturating_duration_since(Instant::now());
                match tokio::time::timeout(left, acc.accept(plain)).await {
                    Ok(Ok(tls_stream)) => {
                        session.upgraded();
                        // A second STARTTLS is refused by the session.
                        let _ = run(&mut session, tls_stream, deadline, idle).await;
                    }
                    _ => session.remark("-- TLS handshake failed --"),
                }
            }
            None => session.remark("-- TLS not configured --"),
        },
    }
    record(shared, &session, remote);
}

fn record(shared: &Shared, session: &Session, remote: SocketAddr) {
    let mut cands = Vec::new();
    for d in &session.recipients {
        cands.extend(correlate::candidates(d.as_bytes(), 8));
    }
    cands.extend(correlate::candidates(session.transcript().as_bytes(), 8));
    cands.dedup();
    if shared.store.owner(&cands).is_none() {
        return;
    }
    if !shared.hit_limit.allow(remote.ip()) {
        tracing::debug!(%remote, "smtp hit over the rate limit; not recorded");
        return;
    }
    let host = session
        .recipients
        .iter()
        .find(|d| !correlate::candidates(d.as_bytes(), 1).is_empty())
        .cloned()
        .unwrap_or_default();
    tracing::info!(%remote, tls = session.tls().as_str(), %host, "smtp interaction");
    shared.store.record(
        &cands,
        Hit {
            at: SystemTime::now(),
            remote,
            host,
            details: Details::Smtp {
                tls: session.tls().as_str().to_owned(),
                transcript: session.transcript().to_owned(),
            },
        },
    );
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use proptest::prelude::*;

    fn session() -> Session {
        Session::new("oast.example", TlsState::None, true, 64 << 10)
    }

    #[test]
    fn a_full_conversation() {
        let mut s = session();
        assert!(s.greeting().starts_with("220 "));
        let Action::Reply(ehlo) = s.on_line(b"EHLO client.example") else {
            panic!()
        };
        assert!(ehlo.contains("250-STARTTLS"));
        assert!(ehlo.ends_with("250 SMTPUTF8"));
        assert_eq!(
            s.on_line(b"MAIL FROM:<a@b.c>"),
            Action::Reply("250 2.1.0 OK".into())
        );
        assert_eq!(
            s.on_line(b"rcpt to: <x@Label.oast.example>"),
            Action::Reply("250 2.1.5 OK".into())
        );
        assert!(matches!(s.on_line(b"DATA"), Action::Reply(r) if r.starts_with("354")));
        assert_eq!(s.on_line(b"Subject: hi"), Action::Silent);
        assert!(s.in_data());
        assert!(matches!(s.on_line(b"."), Action::Reply(r) if r.starts_with("250")));
        assert!(matches!(s.on_line(b"QUIT"), Action::Close(_)));
        assert_eq!(s.recipients, vec!["Label.oast.example".to_owned()]);
        assert!(s.transcript().contains("C: Subject: hi"));
        assert!(s.transcript().contains("S: 221"));
    }

    #[test]
    fn order_and_syntax_are_enforced() {
        let mut s = session();
        assert!(matches!(s.on_line(b"MAIL FROM:<a@b>"), Action::Reply(r) if r.starts_with("503")));
        s.on_line(b"HELO x");
        assert!(matches!(s.on_line(b"RCPT TO:<a@b>"), Action::Reply(r) if r.starts_with("503")));
        assert!(matches!(s.on_line(b"MAIL FROM:a@b"), Action::Reply(r) if r.starts_with("501")));
        assert!(matches!(s.on_line(b"DATA"), Action::Reply(r) if r.starts_with("503")));
        assert!(matches!(s.on_line(b"BDAT 10"), Action::Reply(r) if r.starts_with("502")));
        assert!(matches!(s.on_line(b"STARTTLS"), Action::StartTls(_)));
        s.upgraded();
        assert_eq!(s.tls(), TlsState::StartTls);
        assert!(matches!(s.on_line(b"STARTTLS"), Action::Reply(r) if r.starts_with("502")));
        let mut no_tls = Session::new("d", TlsState::Implicit, true, 1024);
        let Action::Reply(e) = no_tls.on_line(b"EHLO x") else {
            panic!()
        };
        assert!(!e.contains("STARTTLS"));
    }

    #[test]
    fn transcript_escapes_and_caps() {
        let mut s = Session::new("d", TlsState::None, false, 1024);
        s.on_line(b"HELO \x1b[31mred\x00");
        assert!(s.transcript().contains("\\x1b[31mred\\x00"));
        for _ in 0..200 {
            s.on_line(b"NOOP");
        }
        assert!(s.transcript().len() <= 1024 + 64);
        assert!(s.transcript().ends_with("…[transcript truncated]\n"));
    }

    #[tokio::test]
    async fn line_reader_caps_and_recovers() {
        let mut long = vec![b'a'; MAX_LINE * 2];
        long.extend_from_slice(b"\r\nNOOP\r\n");
        let mut r = BufReader::new(&long[..]);
        assert!(matches!(
            read_line(&mut r, Duration::from_secs(1)).await,
            LineRead::TooLong
        ));
        assert!(matches!(
            read_line(&mut r, Duration::from_secs(1)).await,
            LineRead::Line(l) if l == b"NOOP"
        ));
        assert!(matches!(
            read_line(&mut r, Duration::from_secs(1)).await,
            LineRead::Eof
        ));
    }

    proptest! {
        #[test]
        fn arbitrary_lines_never_panic(lines in proptest::collection::vec(
            proptest::collection::vec(any::<u8>(), 0..300), 0..60)) {
            let mut s = Session::new("oast.example", TlsState::None, true, 4096);
            s.greeting();
            for l in &lines {
                let _ = s.on_line(l);
            }
            prop_assert!(s.transcript().len() <= 4096 + 64);
            prop_assert!(s.recipients.len() <= MAX_RCPTS);
        }

        #[test]
        fn command_shapes_never_panic(
            verb in "(EHLO|HELO|MAIL|RCPT|DATA|RSET|NOOP|QUIT|STARTTLS|VRFY|mail|rcpt)",
            arg in "[ -~]{0,80}",
        ) {
            let mut s = session();
            s.on_line(b"EHLO x");
            s.on_line(b"MAIL FROM:<a@b>");
            let _ = s.on_line(format!("{verb} {arg}").as_bytes());
            let _ = s.on_line(format!("{verb}{arg}").as_bytes());
        }
    }
}
