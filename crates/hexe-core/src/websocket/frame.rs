//! RFC 6455 frame headers: parse, check, encode, (un)mask.
//!
//! The proxy relays frames as the bytes it read; this module only reads the
//! header (2–14 bytes) to learn where a frame ends and what it is. Payloads
//! are never buffered here, so a header that claims 2^62 bytes costs
//! nothing until the bytes actually arrive.

use super::{Opcode, WsDirection};

/// Longest possible header: 2 + 8 (64-bit length) + 4 (mask key).
pub const MAX_HEADER_LEN: usize = 14;

/// Largest payload a control frame may carry (RFC 6455 §5.5).
pub const MAX_CONTROL_PAYLOAD: u64 = 125;

/// RSV1: "per-message compressed" under `permessage-deflate` (RFC 7692).
pub const RSV1: u8 = 0b100;

/// A header that cannot be delimited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FrameError {
    /// A 64-bit length with its most significant bit set (RFC 6455 §5.2:
    /// it MUST be 0). Nothing that follows can be trusted to be framing.
    #[error("frame length {0:#x} has the most significant bit set")]
    LengthOverflow(u64),
}

/// One parsed frame header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameHeader {
    /// FIN bit.
    pub fin: bool,
    /// RSV1..RSV3 as the low three bits (`RSV1` = `0b100`).
    pub rsv: u8,
    /// The opcode.
    pub opcode: Opcode,
    /// The masking key, if the MASK bit is set.
    pub mask: Option<[u8; 4]>,
    /// Payload length.
    pub len: u64,
    /// Header length in bytes (2..=14).
    pub header_len: usize,
    /// The length used the shortest encoding (RFC 6455 §5.2 "minimal
    /// number of bytes").
    pub minimal: bool,
}

impl FrameHeader {
    /// True if RSV1 is set.
    pub fn rsv1(&self) -> bool {
        self.rsv & RSV1 != 0
    }

    /// The first RFC 6455 violation, judged as a frame sent in `direction`
    /// on a connection that did (`deflate`) or did not negotiate
    /// `permessage-deflate`. `in_message` says a fragmented data message is
    /// open. Violations do not stop the relay: the frame can still be
    /// delimited, and the receiving endpoint decides what to do with it.
    pub fn violation(
        &self,
        direction: WsDirection,
        deflate: bool,
        in_message: bool,
    ) -> Option<&'static str> {
        let control = self.opcode.is_control();
        if let Opcode::Reserved(_) = self.opcode {
            return Some("reserved opcode");
        }
        match (direction, self.mask.is_some()) {
            (WsDirection::ToServer, false) => return Some("unmasked client frame"),
            (WsDirection::ToClient, true) => return Some("masked server frame"),
            _ => {}
        }
        if control && !self.fin {
            return Some("fragmented control frame");
        }
        if control && self.len > MAX_CONTROL_PAYLOAD {
            return Some("control frame longer than 125 bytes");
        }
        let allowed_rsv = match self.opcode {
            // RSV1 marks the first frame of a compressed message only.
            Opcode::Text | Opcode::Binary if deflate => RSV1,
            _ => 0,
        };
        if self.rsv & !allowed_rsv != 0 {
            return Some("reserved bits set");
        }
        match (self.opcode, in_message) {
            (Opcode::Continuation, false) => return Some("continuation without a message"),
            (Opcode::Text | Opcode::Binary, true) => {
                return Some("new message inside a fragmented one")
            }
            _ => {}
        }
        if !self.minimal {
            return Some("length not minimally encoded");
        }
        None
    }
}

/// The first RFC 6455 §5.5.1/§7.4 violation in a Close frame's (unmasked)
/// payload: a lone byte, a status code that may not be sent, or a reason
/// that is not UTF-8. Like [`FrameHeader::violation`], only noted.
pub fn close_violation(payload: &[u8]) -> Option<&'static str> {
    match payload {
        [] => None,
        [_] => Some("close frame with a 1-byte payload"),
        [hi, lo, reason @ ..] => {
            let code = u16::from_be_bytes([*hi, *lo]);
            // 1004–1006 and 1015 are reserved for local use; 1016–2999 are
            // unassigned protocol codes; below 1000 is unused.
            let sendable = matches!(code, 1000..=1003 | 1007..=1014 | 3000..=4999);
            if !sendable {
                Some("close code may not be sent")
            } else if std::str::from_utf8(reason).is_err() {
                Some("close reason is not UTF-8")
            } else {
                None
            }
        }
    }
}

/// Parses the header at the start of `buf`. `Ok(None)`: more bytes needed.
pub fn parse_header(buf: &[u8]) -> Result<Option<FrameHeader>, FrameError> {
    let (Some(&b0), Some(&b1)) = (buf.first(), buf.get(1)) else {
        return Ok(None);
    };
    let masked = b1 & 0x80 != 0;
    let len7 = b1 & 0x7f;
    let ext = match len7 {
        126 => 2,
        127 => 8,
        _ => 0,
    };
    let header_len = 2 + ext + if masked { 4 } else { 0 };
    let Some(rest) = buf.get(2..header_len) else {
        return Ok(None);
    };
    let (len_bytes, mask_bytes) = rest.split_at(ext);
    let (len, minimal) = match ext {
        0 => (u64::from(len7), true),
        2 => {
            let n = len_bytes
                .iter()
                .fold(0u64, |acc, b| (acc << 8) | u64::from(*b));
            (n, n > 125)
        }
        _ => {
            let n = len_bytes
                .iter()
                .fold(0u64, |acc, b| (acc << 8) | u64::from(*b));
            if n >> 63 != 0 {
                return Err(FrameError::LengthOverflow(n));
            }
            (n, n > 0xffff)
        }
    };
    let mask = match mask_bytes {
        [a, b, c, d] => Some([*a, *b, *c, *d]),
        _ => None,
    };
    Ok(Some(FrameHeader {
        fin: b0 & 0x80 != 0,
        rsv: (b0 >> 4) & 0b111,
        opcode: Opcode::from_u8(b0 & 0x0f),
        mask,
        len,
        header_len,
        minimal,
    }))
}

/// XORs `data` with `mask`, starting at payload offset `offset` (so a
/// payload can be unmasked chunk by chunk).
pub fn apply_mask(data: &mut [u8], mask: [u8; 4], offset: u64) {
    // `offset % 4` is < 4, so the cast cannot truncate.
    let start = (offset % 4) as usize;
    for (i, b) in data.iter_mut().enumerate() {
        *b ^= mask[(start + i) % 4];
    }
}

/// One complete frame: header (minimal length encoding) and payload,
/// masked with `mask` if given. `rsv` is the low three RSV bits.
pub fn encode_frame(
    fin: bool,
    rsv: u8,
    opcode: Opcode,
    mask: Option<[u8; 4]>,
    payload: &[u8],
) -> Vec<u8> {
    let len = payload.len();
    let mut out = Vec::with_capacity(len + MAX_HEADER_LEN);
    out.push(u8::from(fin) << 7 | (rsv & 0b111) << 4 | opcode.as_u8());
    let mask_bit = if mask.is_some() { 0x80 } else { 0 };
    // `len` fits each branch's width by its guard.
    if len <= 125 {
        out.push(mask_bit | len as u8);
    } else if len <= 0xffff {
        out.push(mask_bit | 126);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(mask_bit | 127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }
    if let Some(m) = mask {
        out.extend_from_slice(&m);
    }
    let body = out.len();
    out.extend_from_slice(payload);
    if let (Some(m), Some(tail)) = (mask, out.get_mut(body..)) {
        apply_mask(tail, m, 0);
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn parses_small_masked_text_frame() {
        let f = encode_frame(true, 0, Opcode::Text, Some([1, 2, 3, 4]), b"hello");
        let h = parse_header(&f).unwrap().unwrap();
        assert!(h.fin);
        assert_eq!(h.opcode, Opcode::Text);
        assert_eq!(h.mask, Some([1, 2, 3, 4]));
        assert_eq!((h.len, h.header_len), (5, 6));
        let mut p = f[6..].to_vec();
        apply_mask(&mut p, [1, 2, 3, 4], 0);
        assert_eq!(p, b"hello");
        assert_eq!(h.violation(WsDirection::ToServer, false, false), None);
        assert_eq!(
            h.violation(WsDirection::ToClient, false, false),
            Some("masked server frame")
        );
    }

    #[test]
    fn extended_lengths_round_trip() {
        for n in [125usize, 126, 0xffff, 0x1_0000] {
            let payload = vec![7u8; n];
            let f = encode_frame(false, RSV1, Opcode::Binary, None, &payload);
            let h = parse_header(&f).unwrap().unwrap();
            assert_eq!(h.len, n as u64);
            assert!(h.minimal);
            assert!(h.rsv1() && !h.fin);
            assert_eq!(f.len(), h.header_len + n);
        }
    }

    #[test]
    fn incomplete_headers_ask_for_more() {
        let f = encode_frame(true, 0, Opcode::Binary, Some([9; 4]), &[0u8; 70_000]);
        for cut in 0..14 {
            assert_eq!(parse_header(&f[..cut]).unwrap(), None, "cut {cut}");
        }
        assert!(parse_header(&f[..14]).unwrap().is_some());
    }

    #[test]
    fn huge_and_overflowing_lengths() {
        // 2^62: parsed (never allocated here).
        let mut f = vec![0x82, 127];
        f.extend_from_slice(&(1u64 << 62).to_be_bytes());
        assert_eq!(parse_header(&f).unwrap().unwrap().len, 1 << 62);
        f[2] = 0x80;
        assert!(matches!(
            parse_header(&f),
            Err(FrameError::LengthOverflow(_))
        ));
    }

    #[test]
    fn violations() {
        let h = |b0: u8, b1: u8| parse_header(&[b0, b1, 0, 0, 0, 0]).unwrap().unwrap();
        let c = WsDirection::ToServer;
        assert_eq!(
            h(0x83, 0x80).violation(c, false, false),
            Some("reserved opcode")
        );
        assert_eq!(
            h(0x09, 0x80).violation(c, false, false),
            Some("fragmented control frame")
        );
        assert_eq!(
            h(0xc1, 0x80).violation(c, false, false),
            Some("reserved bits set")
        );
        assert_eq!(h(0xc1, 0x80).violation(c, true, false), None);
        assert_eq!(
            h(0xc0, 0x80).violation(c, true, true),
            Some("reserved bits set")
        );
        assert_eq!(
            h(0x80, 0x80).violation(c, false, false),
            Some("continuation without a message")
        );
        assert_eq!(
            h(0x81, 0x80).violation(c, false, true),
            Some("new message inside a fragmented one")
        );
        assert_eq!(
            h(0x81, 0x00).violation(c, false, false),
            Some("unmasked client frame")
        );
        let long_ping = parse_header(&[0x89, 0xfe, 0, 200, 0, 0, 0, 0])
            .unwrap()
            .unwrap();
        assert_eq!(
            long_ping.violation(c, false, false),
            Some("control frame longer than 125 bytes")
        );
        let padded = parse_header(&[0x81, 0xfe, 0, 5, 0, 0, 0, 0])
            .unwrap()
            .unwrap();
        assert_eq!(
            padded.violation(c, false, false),
            Some("length not minimally encoded")
        );
    }

    #[test]
    fn close_payloads() {
        assert_eq!(close_violation(b""), None);
        assert_eq!(close_violation(&[0x03, 0xe8]), None); // 1000
        assert_eq!(close_violation(b"\x03\xe8bye"), None);
        assert_eq!(close_violation(b"\x0f\xa0app"), None); // 4000
        assert_eq!(
            close_violation(&[0x03]),
            Some("close frame with a 1-byte payload")
        );
        for code in [0u16, 999, 1004, 1005, 1006, 1015, 1016, 2999, 5000] {
            assert_eq!(
                close_violation(&code.to_be_bytes()),
                Some("close code may not be sent"),
                "{code}"
            );
        }
        assert_eq!(
            close_violation(b"\x03\xe8\xff\xfe"),
            Some("close reason is not UTF-8")
        );
    }

    #[test]
    fn mask_is_offset_aware() {
        let mask = [0xa, 0xb, 0xc, 0xd];
        let mut whole = b"abcdefghij".to_vec();
        apply_mask(&mut whole, mask, 0);
        let mut parts = b"abcdefghij".to_vec();
        let (a, b) = parts.split_at_mut(3);
        apply_mask(a, mask, 0);
        apply_mask(b, mask, 3);
        assert_eq!(whole, parts);
    }

    proptest! {
        /// Arbitrary bytes never panic, and a parsed header never claims
        /// more header bytes than it was given.
        #[test]
        fn parser_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..32)) {
            let _ = close_violation(&bytes);
            match parse_header(&bytes) {
                Ok(Some(h)) => {
                    prop_assert!(h.header_len <= bytes.len());
                    prop_assert!((2..=MAX_HEADER_LEN).contains(&h.header_len));
                    prop_assert!(h.len >> 63 == 0);
                    let _ = h.violation(WsDirection::ToServer, true, true);
                    let _ = h.violation(WsDirection::ToClient, false, false);
                }
                Ok(None) => prop_assert!(bytes.len() < MAX_HEADER_LEN),
                Err(FrameError::LengthOverflow(n)) => prop_assert!(n >> 63 == 1),
            }
        }

        /// Encoding then parsing gives back the frame.
        #[test]
        fn encode_parse_round_trip(
            fin in any::<bool>(),
            rsv in 0u8..8,
            op in prop_oneof![Just(0u8), Just(1), Just(2), Just(8), Just(9), Just(10), 3u8..8],
            mask in proptest::option::of(any::<[u8; 4]>()),
            payload in proptest::collection::vec(any::<u8>(), 0..300),
        ) {
            let opcode = Opcode::from_u8(op);
            let f = encode_frame(fin, rsv, opcode, mask, &payload);
            let h = parse_header(&f).unwrap().unwrap();
            prop_assert_eq!((h.fin, h.rsv, h.opcode, h.mask), (fin, rsv, opcode, mask));
            prop_assert_eq!(h.len as usize, payload.len());
            prop_assert!(h.minimal);
            let mut body = f[h.header_len..].to_vec();
            if let Some(m) = mask {
                apply_mask(&mut body, m, 0);
            }
            prop_assert_eq!(body, payload);
        }
    }
}
