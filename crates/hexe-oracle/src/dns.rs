//! A minimal authoritative DNS codec (RFC 1035), hand-rolled and bounded.
//!
//! Only what an OAST name server needs: parse one query (header + exactly one
//! question, no compression in the question), answer A / AAAA / TXT / MX /
//! CNAME / NS / SOA for every name under the delegated zone with records
//! pointing at this server, NODATA + SOA for other types, REFUSED outside the
//! zone, FORMERR / NOTIMP for malformed or non-query packets. Responses are
//! never sent for packets that are themselves responses (no reflection
//! loops) and never exceed the transport's size (512 bytes over UDP: a bigger
//! answer is cut and flagged TC, so no amplification beyond the query).
//!
//! Every function here is pure and total: hostile input yields an error or a
//! FORMERR, never a panic (`proptest` below).

use std::fmt::Write as _;
use std::net::{Ipv4Addr, Ipv6Addr};

/// Largest UDP response without EDNS (RFC 1035 §4.2.1).
pub const UDP_MAX: usize = 512;
/// Largest message over TCP (two-byte length prefix).
pub const TCP_MAX: usize = 65_535;
/// Longest wire-form name (RFC 1035 §2.3.4).
const MAX_NAME: usize = 255;
/// Most labels a name may have.
const MAX_LABELS: usize = 127;

/// RR type codes used here.
pub mod rtype {
    /// IPv4 address.
    pub const A: u16 = 1;
    /// Name server.
    pub const NS: u16 = 2;
    /// Canonical name.
    pub const CNAME: u16 = 5;
    /// Start of authority.
    pub const SOA: u16 = 6;
    /// Mail exchange.
    pub const MX: u16 = 15;
    /// Text.
    pub const TXT: u16 = 16;
    /// IPv6 address.
    pub const AAAA: u16 = 28;
    /// Any.
    pub const ANY: u16 = 255;
}

/// Response codes.
mod rcode {
    pub const NOERROR: u8 = 0;
    pub const FORMERR: u8 = 1;
    pub const NOTIMP: u8 = 4;
    pub const REFUSED: u8 = 5;
}

/// Why a packet is not a well-formed query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ParseError {
    /// Shorter than a header.
    #[error("packet shorter than a DNS header")]
    TooShort,
    /// The QR bit is set: this is a response.
    #[error("packet is a response")]
    Response,
    /// Not exactly one question.
    #[error("query must carry exactly one question")]
    QuestionCount,
    /// The question name is malformed (bad label, pointer, too long).
    #[error("malformed question name")]
    BadName,
    /// The question ends early.
    #[error("question truncated")]
    Truncated,
}

/// A parsed query.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Query {
    /// Transaction id.
    pub id: u16,
    /// Header flags as received.
    pub flags: u16,
    /// The question's labels, as received (case kept; 0x20 randomisation).
    pub labels: Vec<Vec<u8>>,
    /// QTYPE.
    pub qtype: u16,
    /// QCLASS.
    pub qclass: u16,
    /// Offset just past the question.
    pub question_end: usize,
}

impl Query {
    /// The opcode (bits 11..14 of the flags).
    pub fn opcode(&self) -> u8 {
        ((self.flags >> 11) & 0x0f) as u8
    }

    /// The name in presentation form: labels joined by dots, every byte
    /// outside `[A-Za-z0-9-_]` escaped `\DDD` (RFC 1035 §5.1), so it is
    /// safe to log and to hand to a client.
    pub fn name(&self) -> String {
        presentation(&self.labels)
    }

    /// The name lower-cased, dot-joined, without escapes (for matching).
    pub fn name_lower(&self) -> String {
        let mut out = String::new();
        for (i, l) in self.labels.iter().enumerate() {
            if i > 0 {
                out.push('.');
            }
            out.extend(l.iter().map(|b| char::from(b.to_ascii_lowercase())));
        }
        out
    }
}

/// `labels` in presentation form (see [`Query::name`]).
pub fn presentation(labels: &[Vec<u8>]) -> String {
    let mut out = String::new();
    for (i, l) in labels.iter().enumerate() {
        if i > 0 {
            out.push('.');
        }
        for &b in l {
            if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' {
                out.push(char::from(b));
            } else {
                let _ = write!(out, "\\{b:03}");
            }
        }
    }
    if out.is_empty() {
        out.push('.');
    }
    out
}

fn u16_at(p: &[u8], at: usize) -> Option<u16> {
    let b = p.get(at..at.checked_add(2)?)?;
    Some(u16::from_be_bytes([b[0], b[1]]))
}

/// Parses `packet` as a query.
pub fn parse_query(packet: &[u8]) -> Result<Query, ParseError> {
    if packet.len() < 12 {
        return Err(ParseError::TooShort);
    }
    let id = u16_at(packet, 0).ok_or(ParseError::TooShort)?;
    let flags = u16_at(packet, 2).ok_or(ParseError::TooShort)?;
    if flags & 0x8000 != 0 {
        return Err(ParseError::Response);
    }
    if u16_at(packet, 4) != Some(1) {
        return Err(ParseError::QuestionCount);
    }
    let mut at = 12usize;
    let mut labels = Vec::new();
    let mut wire_len = 0usize;
    loop {
        let len = *packet.get(at).ok_or(ParseError::Truncated)? as usize;
        at += 1;
        wire_len += 1;
        if len == 0 {
            break;
        }
        // 0b11 = compression pointer, 0b01/0b10 = reserved / extended labels:
        // none belongs in a question we answer.
        if len > 63 {
            return Err(ParseError::BadName);
        }
        let label = packet.get(at..at + len).ok_or(ParseError::Truncated)?;
        at += len;
        wire_len += len;
        if wire_len > MAX_NAME || labels.len() >= MAX_LABELS {
            return Err(ParseError::BadName);
        }
        labels.push(label.to_vec());
    }
    let qtype = u16_at(packet, at).ok_or(ParseError::Truncated)?;
    let qclass = u16_at(packet, at + 2).ok_or(ParseError::Truncated)?;
    Ok(Query {
        id,
        flags,
        labels,
        qtype,
        qclass,
        question_end: at + 4,
    })
}

/// The zone the server is authoritative for and what its records say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Zone {
    /// The delegated domain, lower case, as labels (`["oast", "example"]`).
    pub domain: Vec<String>,
    /// The server's public IPv4 address (A answers).
    pub ipv4: Option<Ipv4Addr>,
    /// The server's public IPv6 address (AAAA answers).
    pub ipv6: Option<Ipv6Addr>,
    /// Name server host names (NS answers, SOA MNAME = the first).
    pub ns: Vec<Vec<String>>,
    /// SOA RNAME (`hostmaster.<domain>`).
    pub hostmaster: Vec<String>,
    /// TTL of answers.
    pub ttl: u32,
    /// SOA serial.
    pub serial: u32,
    /// Static TXT records: (lower-case name labels, value).
    pub txt: Vec<(Vec<String>, String)>,
}

/// Splits a dotted name into lower-case labels (trailing dot ignored).
pub fn labels_of(name: &str) -> Vec<String> {
    name.trim()
        .trim_end_matches('.')
        .split('.')
        .filter(|l| !l.is_empty())
        .map(str::to_ascii_lowercase)
        .collect()
}

impl Zone {
    /// Whether `q`'s name is the apex or under it.
    fn contains(&self, q: &Query) -> bool {
        if q.labels.len() < self.domain.len() {
            return false;
        }
        let skip = q.labels.len() - self.domain.len();
        q.labels
            .iter()
            .skip(skip)
            .zip(&self.domain)
            .all(|(a, b)| a.eq_ignore_ascii_case(b.as_bytes()))
    }

    fn is_apex(&self, q: &Query) -> bool {
        q.labels.len() == self.domain.len() && self.contains(q)
    }

    fn name_is(&self, q: &Query, name: &[String]) -> bool {
        q.labels.len() == name.len()
            && q.labels
                .iter()
                .zip(name)
                .all(|(a, b)| a.eq_ignore_ascii_case(b.as_bytes()))
    }
}

/// What the server answered (for the log line).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Answers or NODATA inside the zone.
    Answered,
    /// Outside the zone (REFUSED).
    Refused,
    /// Malformed (FORMERR).
    FormErr,
    /// Not a standard query (NOTIMP).
    NotImp,
}

/// The reply to `packet`, or `None` when nothing must be sent (too short
/// for a header, or itself a response). `acme_txt` are extra TXT values for
/// `_acme-challenge.<domain>` (the DNS-01 hook file); `max_len` is the
/// transport's limit ([`UDP_MAX`] or [`TCP_MAX`]).
pub fn respond(
    packet: &[u8],
    zone: &Zone,
    acme_txt: &[String],
    max_len: usize,
) -> Option<(Vec<u8>, Outcome, Option<Query>)> {
    let q = match parse_query(packet) {
        Ok(q) => q,
        Err(ParseError::TooShort | ParseError::Response) => return None,
        Err(_) => {
            let id = u16_at(packet, 0)?;
            let flags = u16_at(packet, 2)?;
            return Some((
                header_only(id, flags, rcode::FORMERR),
                Outcome::FormErr,
                None,
            ));
        }
    };
    if q.opcode() != 0 {
        let reply = header_only(q.id, q.flags, rcode::NOTIMP);
        return Some((reply, Outcome::NotImp, Some(q)));
    }
    let question = packet.get(12..q.question_end)?;
    if !zone.contains(&q) || !(q.qclass == 1 || q.qclass == 255) {
        let reply = build(&q, question, false, rcode::REFUSED, &[], &[], max_len);
        return Some((reply, Outcome::Refused, Some(q)));
    }
    let answers = answers_for(&q, zone, acme_txt);
    let authority = if answers.is_empty() {
        vec![soa_rr(zone, &zone.domain)]
    } else {
        Vec::new()
    };
    let reply = build(
        &q,
        question,
        true,
        rcode::NOERROR,
        &answers,
        &authority,
        max_len,
    );
    Some((reply, Outcome::Answered, Some(q)))
}

/// A truncated empty answer to `packet` (header + question, TC set), sent
/// instead of the full answer to a source over its rate limit: a real
/// resolver retries over TCP, and a spoofed victim gets nothing larger than
/// the query (no amplification). `None` when `packet` is not a query.
pub fn slip(packet: &[u8]) -> Option<Vec<u8>> {
    let q = parse_query(packet).ok()?;
    let question = packet.get(12..q.question_end)?;
    let mut out = header(q.id, q.flags, false, rcode::NOERROR, [1, 0, 0, 0]);
    if let Some(f) = out.get_mut(2) {
        *f |= 0x02;
    }
    out.extend_from_slice(question);
    Some(out)
}

/// One resource record whose owner is the question name (`owner = None`)
/// or an explicit name.
struct Rr {
    owner: Option<Vec<String>>,
    rtype: u16,
    ttl: u32,
    rdata: Vec<u8>,
}

fn answers_for(q: &Query, zone: &Zone, acme_txt: &[String]) -> Vec<Rr> {
    let rr = |rtype, rdata| Rr {
        owner: None,
        rtype,
        ttl: zone.ttl,
        rdata,
    };
    let mut out = Vec::new();
    let want = |t: u16| q.qtype == t || q.qtype == rtype::ANY;
    if want(rtype::A) {
        if let Some(ip) = zone.ipv4 {
            out.push(rr(rtype::A, ip.octets().to_vec()));
        }
    }
    if q.qtype == rtype::ANY {
        // RFC 8482: a minimal answer to ANY.
        return out;
    }
    match q.qtype {
        rtype::AAAA => {
            if let Some(ip) = zone.ipv6 {
                out.push(rr(rtype::AAAA, ip.octets().to_vec()));
            }
        }
        rtype::CNAME if !zone.is_apex(q) => out.push(rr(rtype::CNAME, wire_name(&zone.domain))),
        rtype::MX => {
            let mut rdata = 10u16.to_be_bytes().to_vec();
            rdata.extend(wire_name(&zone.domain));
            out.push(rr(rtype::MX, rdata));
        }
        rtype::NS => {
            for ns in &zone.ns {
                out.push(rr(rtype::NS, wire_name(ns)));
            }
        }
        rtype::SOA => {
            let mut soa = soa_rr(zone, &zone.domain);
            soa.owner = None;
            out.push(soa);
        }
        rtype::TXT => {
            for (name, value) in &zone.txt {
                if zone.name_is(q, name) {
                    out.push(rr(rtype::TXT, txt_rdata(value)));
                }
            }
            let is_challenge = q
                .labels
                .first()
                .is_some_and(|l| l.eq_ignore_ascii_case(b"_acme-challenge"))
                && q.labels.len() > zone.domain.len();
            if is_challenge {
                for value in acme_txt {
                    out.push(Rr {
                        owner: None,
                        rtype: rtype::TXT,
                        // Challenges must not be cached past a renewal.
                        ttl: 0,
                        rdata: txt_rdata(value),
                    });
                }
            }
        }
        _ => {}
    }
    out
}

fn soa_rr(zone: &Zone, owner: &[String]) -> Rr {
    let mname = zone
        .ns
        .first()
        .cloned()
        .unwrap_or_else(|| zone.domain.clone());
    let mut rdata = wire_name(&mname);
    rdata.extend(wire_name(&zone.hostmaster));
    for v in [zone.serial, 3600, 600, 86_400, zone.ttl] {
        rdata.extend(v.to_be_bytes());
    }
    Rr {
        owner: Some(owner.to_vec()),
        rtype: rtype::SOA,
        ttl: zone.ttl,
        rdata,
    }
}

/// A TXT RDATA: the value cut into ≤255-byte character strings (capped at
/// 1 KiB in all).
fn txt_rdata(value: &str) -> Vec<u8> {
    let bytes = value.as_bytes();
    let bytes = bytes.get(..bytes.len().min(1024)).unwrap_or_default();
    let mut out = Vec::with_capacity(bytes.len() + 4);
    if bytes.is_empty() {
        out.push(0);
    }
    for chunk in bytes.chunks(255) {
        out.push(chunk.len() as u8);
        out.extend_from_slice(chunk);
    }
    out
}

/// A name in wire form (labels longer than 63 bytes are cut; the config
/// loader refuses them anyway).
pub fn wire_name(labels: &[String]) -> Vec<u8> {
    let mut out = Vec::new();
    for l in labels {
        let b = l.as_bytes();
        let b = b.get(..b.len().min(63)).unwrap_or_default();
        out.push(b.len() as u8);
        out.extend_from_slice(b);
    }
    out.push(0);
    out
}

fn header(id: u16, query_flags: u16, aa: bool, rc: u8, counts: [u16; 4]) -> Vec<u8> {
    let opcode = query_flags & 0x7800;
    let rd = query_flags & 0x0100;
    let mut flags = 0x8000 | opcode | rd | u16::from(rc & 0x0f);
    if aa {
        flags |= 0x0400;
    }
    let mut out = Vec::with_capacity(12);
    out.extend(id.to_be_bytes());
    out.extend(flags.to_be_bytes());
    for c in counts {
        out.extend(c.to_be_bytes());
    }
    out
}

fn header_only(id: u16, flags: u16, rc: u8) -> Vec<u8> {
    header(id, flags, false, rc, [0; 4])
}

fn build(
    q: &Query,
    question: &[u8],
    aa: bool,
    rc: u8,
    answers: &[Rr],
    authority: &[Rr],
    max_len: usize,
) -> Vec<u8> {
    let encode = |rrs: &[Rr]| -> Vec<u8> {
        let mut out = Vec::new();
        for rr in rrs {
            match &rr.owner {
                // A pointer to the question name at offset 12.
                None => out.extend([0xc0, 0x0c]),
                Some(name) => out.extend(wire_name(name)),
            }
            out.extend(rr.rtype.to_be_bytes());
            out.extend(1u16.to_be_bytes());
            out.extend(rr.ttl.to_be_bytes());
            let len = u16::try_from(rr.rdata.len()).unwrap_or(0);
            out.extend(len.to_be_bytes());
            out.extend_from_slice(rr.rdata.get(..usize::from(len)).unwrap_or_default());
        }
        out
    };
    let an = encode(answers);
    let ns = encode(authority);
    let count = |n: usize| u16::try_from(n).unwrap_or(u16::MAX);
    let mut out = header(
        q.id,
        q.flags,
        aa,
        rc,
        [1, count(answers.len()), count(authority.len()), 0],
    );
    out.extend_from_slice(question);
    if out.len() + an.len() + ns.len() > max_len {
        // Truncated: the question only, TC set (the resolver retries on TCP).
        let mut cut = header(q.id, q.flags, aa, rc, [1, 0, 0, 0]);
        if let Some(f) = cut.get_mut(2) {
            *f |= 0x02;
        }
        cut.extend_from_slice(question);
        cut.truncate(max_len);
        return cut;
    }
    out.extend(an);
    out.extend(ns);
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use proptest::prelude::*;

    pub(crate) fn query(name: &str, qtype: u16) -> Vec<u8> {
        let mut p = vec![0x12, 0x34, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0];
        for l in name.split('.').filter(|l| !l.is_empty()) {
            p.push(l.len() as u8);
            p.extend_from_slice(l.as_bytes());
        }
        p.push(0);
        p.extend(qtype.to_be_bytes());
        p.extend(1u16.to_be_bytes());
        p
    }

    fn zone() -> Zone {
        Zone {
            domain: labels_of("oast.example"),
            ipv4: Some(Ipv4Addr::new(203, 0, 113, 10)),
            ipv6: Some("2001:db8::10".parse().unwrap()),
            ns: vec![labels_of("ns1.oast.example"), labels_of("ns2.oast.example")],
            hostmaster: labels_of("hostmaster.oast.example"),
            ttl: 0,
            serial: 1,
            txt: vec![(labels_of("oast.example"), "hexe-oracle".into())],
        }
    }

    fn rcode_of(reply: &[u8]) -> u8 {
        reply[3] & 0x0f
    }

    fn ancount(reply: &[u8]) -> u16 {
        u16::from_be_bytes([reply[6], reply[7]])
    }

    #[test]
    fn answers_a_under_the_zone_with_our_address() {
        let (reply, outcome, q) =
            respond(&query("AbC.oast.example", rtype::A), &zone(), &[], UDP_MAX).unwrap();
        assert_eq!(outcome, Outcome::Answered);
        assert_eq!(q.unwrap().name(), "AbC.oast.example");
        assert_eq!(rcode_of(&reply), 0);
        assert_eq!(ancount(&reply), 1);
        assert!(reply[2] & 0x80 != 0, "QR set");
        assert!(reply[2] & 0x04 != 0, "AA set");
        assert_eq!(&reply[reply.len() - 4..], &[203, 0, 113, 10]);
        assert_eq!(&reply[..2], &[0x12, 0x34]);
    }

    #[test]
    fn every_supported_type_answers() {
        for t in [
            rtype::A,
            rtype::AAAA,
            rtype::MX,
            rtype::CNAME,
            rtype::NS,
            rtype::SOA,
        ] {
            let (reply, _, _) =
                respond(&query("x.oast.example", t), &zone(), &[], UDP_MAX).unwrap();
            assert_eq!(rcode_of(&reply), 0, "type {t}");
            assert!(ancount(&reply) >= 1, "type {t}");
        }
        let (reply, _, _) =
            respond(&query("oast.example", rtype::TXT), &zone(), &[], UDP_MAX).unwrap();
        assert_eq!(ancount(&reply), 1);
        let (reply, _, _) = respond(
            &query("_acme-challenge.oast.example", rtype::TXT),
            &zone(),
            &["tok1".into(), "tok2".into()],
            UDP_MAX,
        )
        .unwrap();
        assert_eq!(ancount(&reply), 2);
    }

    #[test]
    fn unknown_type_is_nodata_with_soa() {
        let (reply, _, _) = respond(&query("x.oast.example", 99), &zone(), &[], UDP_MAX).unwrap();
        assert_eq!(rcode_of(&reply), 0);
        assert_eq!(ancount(&reply), 0);
        assert_eq!(u16::from_be_bytes([reply[8], reply[9]]), 1, "SOA in NS");
    }

    #[test]
    fn outside_the_zone_is_refused() {
        let (reply, outcome, _) =
            respond(&query("example.org", rtype::A), &zone(), &[], UDP_MAX).unwrap();
        assert_eq!(outcome, Outcome::Refused);
        assert_eq!(rcode_of(&reply), 5);
        // A suffix that is not a label boundary.
        let (_, outcome, _) =
            respond(&query("evilast.example", rtype::A), &zone(), &[], UDP_MAX).unwrap();
        assert_eq!(outcome, Outcome::Refused);
    }

    #[test]
    fn responses_and_runts_get_no_reply() {
        let mut r = query("x.oast.example", rtype::A);
        r[2] |= 0x80;
        assert!(respond(&r, &zone(), &[], UDP_MAX).is_none());
        assert!(respond(&[0u8; 5], &zone(), &[], UDP_MAX).is_none());
    }

    #[test]
    fn malformed_is_formerr_and_pointer_refused() {
        let mut p = query("x.oast.example", rtype::A);
        p[12] = 0xc0; // pointer in the question
        let (reply, outcome, _) = respond(&p, &zone(), &[], UDP_MAX).unwrap();
        assert_eq!(outcome, Outcome::FormErr);
        assert_eq!(rcode_of(&reply), 1);
        let mut two = query("x.oast.example", rtype::A);
        two[5] = 2;
        assert_eq!(parse_query(&two), Err(ParseError::QuestionCount));
        let cut = &query("x.oast.example", rtype::A)[..20];
        assert_eq!(parse_query(cut), Err(ParseError::Truncated));
    }

    #[test]
    fn notimp_for_other_opcodes() {
        let mut p = query("x.oast.example", rtype::A);
        p[2] = 0x28; // opcode 5 (UPDATE)
        let (reply, outcome, _) = respond(&p, &zone(), &[], UDP_MAX).unwrap();
        assert_eq!(outcome, Outcome::NotImp);
        assert_eq!(rcode_of(&reply), 4);
    }

    #[test]
    fn oversized_answer_is_truncated_with_tc() {
        let mut z = zone();
        z.txt = (0..10)
            .map(|_| (labels_of("oast.example"), "v".repeat(200)))
            .collect();
        let (reply, _, _) = respond(&query("oast.example", rtype::TXT), &z, &[], UDP_MAX).unwrap();
        assert!(reply.len() <= UDP_MAX);
        assert!(reply[2] & 0x02 != 0, "TC set");
        let (full, _, _) = respond(&query("oast.example", rtype::TXT), &z, &[], TCP_MAX).unwrap();
        assert_eq!(ancount(&full), 10);
    }

    #[test]
    fn presentation_escapes_odd_bytes() {
        let labels = vec![b"a.b".to_vec(), vec![0x07, b'x'], b"ok".to_vec()];
        assert_eq!(presentation(&labels), "a\\046b.\\007x.ok");
        assert_eq!(presentation(&[]), ".");
    }

    #[test]
    fn slip_is_a_truncated_echo_never_larger_than_the_query() {
        let mut q = query("x.oast.example", rtype::TXT);
        // An EDNS OPT record in the additional section makes the query
        // longer than its question; the slip drops it.
        q[11] = 1;
        q.extend([0, 0, 41, 0x10, 0, 0, 0, 0, 0, 0, 0]);
        let reply = slip(&q).unwrap();
        assert!(reply.len() < q.len());
        assert!(reply[2] & 0x80 != 0, "QR");
        assert!(reply[2] & 0x02 != 0, "TC");
        assert_eq!(ancount(&reply), 0);
        assert_eq!(&reply[..2], &q[..2]);
        let mut r = q.clone();
        r[2] |= 0x80;
        assert!(slip(&r).is_none(), "never answer a response");
        assert!(slip(&[0u8; 5]).is_none());
    }

    proptest! {
        #[test]
        fn slips_never_outgrow_the_packet(bytes in proptest::collection::vec(any::<u8>(), 0..600)) {
            if let Some(reply) = slip(&bytes) {
                prop_assert!(reply.len() <= bytes.len());
            }
        }

        #[test]
        fn arbitrary_packets_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..600)) {
            let z = zone();
            if let Some((reply, _, _)) = respond(&bytes, &z, &["t".into()], UDP_MAX) {
                prop_assert!(reply.len() <= UDP_MAX);
                prop_assert!(reply.len() >= 12);
            }
            let _ = parse_query(&bytes);
        }

        #[test]
        fn mutated_queries_never_panic(
            name in "[a-z0-9]{1,20}(\\.[a-z0-9]{1,20}){0,3}",
            flips in proptest::collection::vec((0usize..64, any::<u8>()), 0..6),
        ) {
            let mut p = query(&format!("{name}.oast.example"), rtype::A);
            for (i, b) in flips {
                if let Some(x) = p.get_mut(i) {
                    *x = b;
                }
            }
            let _ = respond(&p, &zone(), &[], UDP_MAX);
            let _ = respond(&p, &zone(), &[], TCP_MAX);
        }
    }
}
