//! Hand-built ZIP archives for install tests (PC11): every header field
//! can lie, so hostile archives can be made without a ZIP writer crate.
//! Test support only.

use std::io::Write as _;

/// One entry of a hand-built archive.
#[derive(Debug, Clone)]
pub struct E {
    pub name: Vec<u8>,
    pub data: Vec<u8>,
    /// 0 stored, 8 deflate, anything else as given.
    pub method: u16,
    /// Unix mode (`None`: made by MS-DOS, no mode).
    pub mode: Option<u32>,
    pub flags: u16,
    /// The CRC written (default: the right one).
    pub crc: Option<u32>,
    /// The uncompressed size written (default: the right one).
    pub size: Option<u32>,
    /// The name in the local header (default: the central one).
    pub local_name: Option<Vec<u8>>,
}

impl E {
    /// A deflated regular file.
    pub fn file(name: &str, data: &[u8]) -> Self {
        Self {
            name: name.as_bytes().to_vec(),
            data: data.to_vec(),
            method: 8,
            mode: Some(0o100_644),
            flags: 0,
            crc: None,
            size: None,
            local_name: None,
        }
    }

    /// A stored regular file.
    pub fn stored(name: &str, data: &[u8]) -> Self {
        Self {
            method: 0,
            ..Self::file(name, data)
        }
    }

    /// A folder entry (`name` ends in `/`).
    pub fn dir(name: &str) -> Self {
        Self {
            method: 0,
            mode: Some(0o040_755),
            ..Self::file(name, b"")
        }
    }
}

fn le16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn le32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// A ZIP archive of `entries`, local headers then the central directory.
pub fn zip_of(entries: &[E]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for e in entries {
        let packed = match e.method {
            8 => {
                let mut enc =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
                // Writing into a Vec cannot fail.
                let _ = enc.write_all(&e.data);
                enc.finish().unwrap_or_default()
            }
            _ => e.data.clone(),
        };
        let crc = e.crc.unwrap_or_else(|| crc32fast::hash(&e.data));
        let size = e.size.unwrap_or(e.data.len() as u32);
        let offset = out.len() as u32;
        le32(&mut out, 0x0403_4b50);
        le16(&mut out, 20);
        le16(&mut out, e.flags);
        le16(&mut out, e.method);
        le16(&mut out, 0);
        le16(&mut out, 0x21);
        le32(&mut out, crc);
        le32(&mut out, packed.len() as u32);
        le32(&mut out, size);
        let local = e.local_name.as_ref().unwrap_or(&e.name);
        le16(&mut out, local.len() as u16);
        le16(&mut out, 0);
        out.extend_from_slice(local);
        out.extend_from_slice(&packed);

        le32(&mut central, 0x0201_4b50);
        le16(&mut central, if e.mode.is_some() { 0x0314 } else { 0x0014 });
        le16(&mut central, 20);
        le16(&mut central, e.flags);
        le16(&mut central, e.method);
        le16(&mut central, 0);
        le16(&mut central, 0x21);
        le32(&mut central, crc);
        le32(&mut central, packed.len() as u32);
        le32(&mut central, size);
        le16(&mut central, e.name.len() as u16);
        le16(&mut central, 0);
        le16(&mut central, 0);
        le16(&mut central, 0);
        le16(&mut central, 0);
        let dos_dir = u32::from(e.name.ends_with(b"/")) * 0x10;
        le32(
            &mut central,
            e.mode.map_or(dos_dir, |m| (m << 16) | dos_dir),
        );
        le32(&mut central, offset);
        central.extend_from_slice(&e.name);
    }
    let cd_offset = out.len() as u32;
    out.extend_from_slice(&central);
    le32(&mut out, 0x0605_4b50);
    le16(&mut out, 0);
    le16(&mut out, 0);
    le16(&mut out, entries.len() as u16);
    le16(&mut out, entries.len() as u16);
    le32(&mut out, central.len() as u32);
    le32(&mut out, cd_offset);
    le16(&mut out, 0);
    out
}
