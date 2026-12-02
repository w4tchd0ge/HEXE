//! `x509-parse`: a readable report of one or more X.509 certificates
//! (RFC 5280) parsed by `x509-parser`: version, serial, signature
//! algorithm, issuer, validity, subject, public key, extensions, signature
//! and fingerprints.
//!
//! The report layout is HEXE's own (CyberChef's "Parse X.509 certificate"
//! prints jsrsasign's text, which no test pins). Every string taken from the
//! certificate is escaped onto one line, so a crafted name cannot add or
//! reorder report lines.

use md5::Md5;
use serde_json::Value;
use sha1::Sha1;
use sha2::{Digest, Sha256};
use x509_parser::certificate::X509Certificate;
use x509_parser::extensions::{DistributionPointName, GeneralName, ParsedExtension, X509Extension};
use x509_parser::num_bigint::BigUint;
use x509_parser::objects::{oid2abbrev, oid2sn, oid_registry};
use x509_parser::oid_registry::Oid;
use x509_parser::prelude::FromDer;
use x509_parser::public_key::PublicKey;
use x509_parser::time::ASN1Time;
use x509_parser::x509::{AlgorithmIdentifier, X509Name};

use super::common::{
    check_input, decode_hex, dotted, escape_bytes, escape_line, hex, invalid, oid_name, pem_blocks,
    short_message, typed, Report,
};
use crate::contain::contained;
use crate::ops::{
    ArgKind, ArgSpec, ArgsError, ByteFormat, Choice, Cost, OpCx, OpError, OpGroup, OpSpec,
    Operation,
};

/// Most certificates one run reports (a PEM bundle of a whole trust store
/// is a few hundred; this is a report, not a store browser).
pub(super) const MAX_CERTS: usize = 256;

/// Largest serial number shown in decimal too (longer ones are hex only:
/// big-number to decimal is quadratic).
const MAX_DECIMAL_SERIAL: usize = 64;

/// Column where a field's value starts.
const VALUE_COLUMN: usize = 22;

/// Bytes per line of a colon-separated hex value.
const HEX_PER_LINE: usize = 16;

const ARGS: &[ArgSpec] = &[ArgSpec {
    key: "input_format",
    label: "Input format",
    help: "How the certificate is written in the input",
    secret: false,
    required: false,
    random_len: None,
    kind: ArgKind::Choice {
        choices: &[
            Choice {
                value: "pem",
                label: "PEM",
            },
            Choice {
                value: "hex",
                label: "DER hex",
            },
            Choice {
                value: "base64",
                label: "Base64",
            },
            Choice {
                value: "der",
                label: "Raw DER",
            },
        ],
        default: "pem",
    },
}];

/// Registry entry.
pub(super) const SPEC: OpSpec = OpSpec {
    id: "x509-parse",
    title: "Parse X.509 certificate",
    group: OpGroup::PublicKey,
    help: "Readable report of an X.509 certificate",
    description: "Parses X.509 certificates (RFC 5280) and writes a text report: version, \
        serial number, signature algorithm, issuer, validity, subject, public key, extensions, \
        signature and MD5/SHA-1/SHA-256 fingerprints. The input is PEM (every CERTIFICATE, \
        X509 CERTIFICATE or TRUSTED CERTIFICATE block, each reported in turn), DER as hex \
        (whitespace ignored), DER as Base64 (whitespace ignored), or raw DER bytes. Nothing is \
        verified: neither the signature nor the dates against a clock. Strings from the \
        certificate are escaped (control and bidirectional characters as \\x / \\u{..}, \
        invalid UTF-8 as \\xNN). Input over 1 MiB is refused; empty input gives empty output.",
    names: &["Parse X.509 certificate"],
    keywords: &["x509", "certificate", "cert", "pem", "der", "tls", "ssl"],
    args: ARGS,
    build,
    summary: None,
};

/// How the certificate is written in the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Format {
    Pem,
    Hex,
    Base64,
    Der,
}

/// A built `x509-parse`.
#[derive(Debug, Clone, Copy)]
struct X509Parse {
    format: Format,
}

fn build(args: &Value) -> Result<Box<dyn Operation>, ArgsError> {
    let args = typed(ARGS, args)?;
    let format = match args.choice("input_format") {
        "hex" => Format::Hex,
        "base64" => Format::Base64,
        "der" => Format::Der,
        _ => Format::Pem,
    };
    Ok(Box::new(X509Parse { format }))
}

impl Operation for X509Parse {
    fn id(&self) -> &str {
        SPEC.id
    }

    fn apply_within(&self, input: &[u8], limit: usize) -> Result<Vec<u8>, OpError> {
        self.go(input, &OpCx::capped(limit))
    }

    fn run(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        self.go(input, cx)
    }

    /// The parse and the report are linear in the input; the parsed
    /// certificate (names, extensions, general names) holds up to about
    /// sixteen times the input.
    fn cost(&self, input_len: usize) -> Cost {
        Cost {
            work: u64::try_from(input_len / 16)
                .unwrap_or(u64::MAX)
                .saturating_add(1),
            memory: u64::try_from(input_len)
                .unwrap_or(u64::MAX)
                .saturating_mul(16),
        }
    }
}

impl X509Parse {
    fn go(&self, input: &[u8], cx: &OpCx<'_>) -> Result<Vec<u8>, OpError> {
        check_input(input)?;
        if input.iter().all(u8::is_ascii_whitespace) && self.format != Format::Der
            || input.is_empty()
        {
            return Ok(Vec::new());
        }
        let ders: Vec<(usize, Vec<u8>)> = match self.format {
            Format::Pem => {
                let certs: Vec<(usize, Vec<u8>)> = pem_blocks(input, cx)?
                    .into_iter()
                    .filter(|b| {
                        matches!(
                            b.label.as_str(),
                            "CERTIFICATE" | "X509 CERTIFICATE" | "TRUSTED CERTIFICATE"
                        )
                    })
                    .map(|b| (b.offset, b.contents))
                    .collect();
                if certs.is_empty() {
                    return Err(invalid(0, "no -----BEGIN CERTIFICATE----- block"));
                }
                certs
            }
            Format::Hex => vec![(0, decode_hex(input, cx)?)],
            Format::Base64 => {
                let text: String = input
                    .iter()
                    .filter(|b| !b.is_ascii_whitespace())
                    .map(|&b| char::from(b))
                    .collect();
                let der = ByteFormat::Base64
                    .decode(&text)
                    .map_err(|e| invalid(0, format!("not Base64: {}", short_message(e))))?;
                vec![(0, der)]
            }
            Format::Der => vec![(0, input.to_vec())],
        };
        if ders.len() > MAX_CERTS {
            return Err(OpError::Refused(format!(
                "{} certificates; at most {MAX_CERTS} are reported",
                ders.len()
            )));
        }
        let mut r = Report::new(cx, input.len().saturating_mul(4));
        let total = ders.len();
        for (n, (offset, der)) in ders.iter().enumerate() {
            cx.check()?;
            if total > 1 {
                if n > 0 {
                    r.push("\n")?;
                }
                r.line(0, &format!("Certificate {} of {total}", n + 1))?;
            }
            report_der(&mut r, der, *offset)?;
        }
        Ok(r.finish())
    }
}

/// Parses one DER certificate and writes its report.
fn report_der(r: &mut Report<'_, '_>, der: &[u8], offset: usize) -> Result<(), OpError> {
    // `x509-parser` is a mature parser, but this is hostile input: a panic
    // in it costs this run, not the session.
    let parsed = contained(|| X509Certificate::from_der(der).map_err(|e| e.to_string()))
        .map_err(|panic| invalid(offset, format!("certificate parser failed: {panic}")))?;
    let (rest, cert) = parsed.map_err(|e| {
        invalid(
            offset,
            format!("not an X.509 certificate: {}", short_message(e)),
        )
    })?;
    report_cert(r, &cert)?;
    if !rest.is_empty() {
        r.push("\n")?;
        field(
            r,
            0,
            "Trailing data",
            &format!("{} bytes after the certificate", rest.len()),
        )?;
    }
    Ok(())
}

/// Writes `label:` padded to the value column, then `value`.
fn field(r: &mut Report<'_, '_>, indent: usize, label: &str, value: &str) -> Result<(), OpError> {
    let head = format!("{}{label}:", " ".repeat(indent));
    let pad = VALUE_COLUMN.saturating_sub(head.len()).max(1);
    r.push(&head)?;
    r.push(&" ".repeat(pad))?;
    r.push(value)?;
    r.push("\n")
}

/// Bytes as colon-separated lower-case hex, sixteen per line, continuation
/// lines indented to the value column.
fn colon_hex(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "(empty)".to_owned();
    }
    let sep = format!("\n{}", " ".repeat(VALUE_COLUMN));
    bytes
        .chunks(HEX_PER_LINE)
        .map(|line| {
            line.iter()
                .map(|b| format!("{b:02x}"))
                .collect::<Vec<_>>()
                .join(":")
        })
        .collect::<Vec<_>>()
        .join(&sep)
}

/// An algorithm identifier: its name, and a named-curve parameter.
fn algorithm(alg: &AlgorithmIdentifier<'_>) -> String {
    oid_name(&alg.algorithm)
}

/// A distinguished-name attribute value as text: the string when it is one,
/// a BMPString decoded from UTF-16, else hex.
fn attr_text(value: Result<&str, impl Sized>, raw: &[u8], is_bmp: bool) -> String {
    match value {
        Ok(s) => escape_line(s),
        Err(_) if is_bmp && raw.len().is_multiple_of(2) => {
            let units: Vec<u16> = raw
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&pair| u16::from_be_bytes(pair))
                .collect();
            escape_line(&String::from_utf16_lossy(&units))
        }
        Err(_) => format!("#{}", hex(raw)),
    }
}

/// The attributes of a name, `CN = value` each.
fn name_lines(name: &X509Name<'_>) -> Vec<String> {
    name.iter_attributes()
        .map(|attr| {
            let ty = attr.attr_type();
            let key = oid2abbrev(ty, oid_registry())
                .map(str::to_owned)
                .unwrap_or_else(|_| dotted(ty));
            let value = attr.attr_value();
            let is_bmp = value.header.tag() == x509_parser::der_parser::asn1_rs::Tag::BmpString;
            format!("{key} = {}", attr_text(attr.as_str(), value.data, is_bmp))
        })
        .collect()
}

/// A name on one line: `CN=a, O=b`.
fn name_inline(name: &X509Name<'_>) -> String {
    let lines = name_lines(name);
    if lines.is_empty() {
        "(empty)".to_owned()
    } else {
        lines
            .iter()
            .map(|l| l.replacen(" = ", "=", 1))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

/// Writes a name's attributes one per line, or `(empty)`.
fn name_block(r: &mut Report<'_, '_>, name: &X509Name<'_>) -> Result<(), OpError> {
    let lines = name_lines(name);
    if lines.is_empty() {
        return r.line(2, "(empty)");
    }
    for line in lines {
        r.line(2, &line)?;
    }
    Ok(())
}

/// A time as `YYYY-MM-DD hh:mm:ss UTC`.
fn time(t: &ASN1Time) -> String {
    let dt = t.to_datetime();
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
        dt.year(),
        u8::from(dt.month()),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second()
    )
}

/// An IP address (or address and mask, as in name constraints).
fn ip(bytes: &[u8]) -> String {
    match bytes.len() {
        4 | 16 => ip_addr(bytes),
        8 | 32 => {
            let (addr, mask) = bytes.split_at(bytes.len() / 2);
            format!("{}/{}", ip_addr(addr), ip_addr(mask))
        }
        _ => format!("#{}", hex(bytes)),
    }
}

fn ip_addr(bytes: &[u8]) -> String {
    if let Ok(v4) = <[u8; 4]>::try_from(bytes) {
        std::net::Ipv4Addr::from(v4).to_string()
    } else if let Ok(v6) = <[u8; 16]>::try_from(bytes) {
        std::net::Ipv6Addr::from(v6).to_string()
    } else {
        hex(bytes)
    }
}

/// One general name (RFC 5280 §4.2.1.6) on one line.
fn general_name(gn: &GeneralName<'_>) -> String {
    match gn {
        GeneralName::DNSName(s) => format!("DNS: {}", escape_line(s)),
        GeneralName::RFC822Name(s) => format!("Email: {}", escape_line(s)),
        GeneralName::URI(s) => format!("URI: {}", escape_line(s)),
        GeneralName::IPAddress(b) => format!("IP: {}", ip(b)),
        GeneralName::DirectoryName(n) => format!("DirName: {}", name_inline(n)),
        GeneralName::RegisteredID(oid) => format!("Registered ID: {}", oid_name(oid)),
        GeneralName::OtherName(oid, value) => {
            format!("Other name: {}: #{}", oid_name(oid), hex(value))
        }
        GeneralName::X400Address(any) => format!("X.400 address: #{}", hex(any.data)),
        GeneralName::EDIPartyName(any) => format!("EDI party name: #{}", hex(any.data)),
        GeneralName::Invalid(tag, data) => {
            format!("Invalid (tag {}): {}", tag.0, escape_bytes(data))
        }
    }
}

/// Writes one certificate's report.
fn report_cert(r: &mut Report<'_, '_>, cert: &X509Certificate<'_>) -> Result<(), OpError> {
    let tbs = &cert.tbs_certificate;
    let v = tbs.version.0;
    field(
        r,
        0,
        "Version",
        &format!("{} (0x{v:x})", u64::from(v).saturating_add(1)),
    )?;
    let serial = tbs.raw_serial();
    let serial_text = if serial.len() <= MAX_DECIMAL_SERIAL {
        format!("{} (0x{})", BigUint::from_bytes_be(serial), hex(serial))
    } else {
        format!("0x{}", hex(serial))
    };
    field(r, 0, "Serial number", &serial_text)?;
    field(r, 0, "Signature algorithm", &algorithm(&tbs.signature))?;
    r.line(0, "Issuer")?;
    name_block(r, &tbs.issuer)?;
    r.line(0, "Validity")?;
    field(r, 2, "Not before", &time(&tbs.validity.not_before))?;
    field(r, 2, "Not after", &time(&tbs.validity.not_after))?;
    r.line(0, "Subject")?;
    name_block(r, &tbs.subject)?;
    public_key(r, cert)?;
    if let Some(uid) = &tbs.issuer_uid {
        field(r, 0, "Issuer unique ID", &colon_hex(&uid.0.data))?;
    }
    if let Some(uid) = &tbs.subject_uid {
        field(r, 0, "Subject unique ID", &colon_hex(&uid.0.data))?;
    }
    let extensions = tbs.extensions();
    if !extensions.is_empty() {
        r.line(0, "Extensions")?;
        for ext in extensions {
            extension(r, ext)?;
        }
    }
    r.line(0, "Signature")?;
    field(r, 2, "Algorithm", &algorithm(&cert.signature_algorithm))?;
    field(r, 2, "Value", &colon_hex(&cert.signature_value.data))?;
    let raw = cert.as_raw();
    r.line(0, "Fingerprints")?;
    field(r, 2, "MD5", &hex(&Md5::digest(raw)))?;
    field(r, 2, "SHA-1", &hex(&Sha1::digest(raw)))?;
    field(r, 2, "SHA-256", &hex(&Sha256::digest(raw)))
}

/// Writes the subject public key info.
fn public_key(r: &mut Report<'_, '_>, cert: &X509Certificate<'_>) -> Result<(), OpError> {
    let spki = &cert.tbs_certificate.subject_pki;
    r.line(0, "Public key")?;
    field(r, 2, "Algorithm", &algorithm(&spki.algorithm))?;
    let raw_key = &spki.subject_public_key.data;
    match spki.parsed() {
        Ok(PublicKey::RSA(rsa)) => {
            field(r, 2, "Length", &format!("{} bits", rsa.key_size()))?;
            field(r, 2, "Modulus", &colon_hex(rsa.modulus))?;
            let e = match rsa.try_exponent() {
                Ok(e) => format!("{e} (0x{e:x})"),
                Err(_) => format!("0x{}", hex(rsa.exponent)),
            };
            field(r, 2, "Exponent", &e)
        }
        Ok(PublicKey::EC(point)) => {
            let curve = spki
                .algorithm
                .parameters
                .as_ref()
                .and_then(|p| p.clone().oid().ok())
                .map(|oid| oid_name(&oid))
                .unwrap_or_else(|| "(not named)".to_owned());
            field(r, 2, "Curve", &curve)?;
            field(r, 2, "Length", &format!("{} bits", point.key_size()))?;
            field(r, 2, "Point", &colon_hex(point.data()))
        }
        Ok(PublicKey::DSA(y)) => field(r, 2, "Y", &colon_hex(y)),
        Ok(PublicKey::GostR3410(y) | PublicKey::GostR3410_2012(y)) => {
            field(r, 2, "Key", &colon_hex(y))
        }
        Ok(PublicKey::Unknown(key)) => field(r, 2, "Key", &colon_hex(key)),
        Err(e) => {
            field(r, 2, "Key", &colon_hex(raw_key))?;
            field(r, 2, "Note", &format!("not parsed: {}", short_message(e)))
        }
    }
}

/// Writes one extension: its name, criticality and parsed content.
fn extension(r: &mut Report<'_, '_>, ext: &X509Extension<'_>) -> Result<(), OpError> {
    let critical = if ext.critical { ", critical" } else { "" };
    r.line(2, &format!("{}{critical}", oid_name(&ext.oid)))?;
    const IN: usize = 4;
    match ext.parsed_extension() {
        ParsedExtension::SubjectKeyIdentifier(id) => field(r, IN, "Key ID", &colon_hex(id.0)),
        ParsedExtension::AuthorityKeyIdentifier(aki) => {
            if let Some(id) = &aki.key_identifier {
                field(r, IN, "Key ID", &colon_hex(id.0))?;
            }
            for gn in aki.authority_cert_issuer.iter().flatten() {
                field(r, IN, "Issuer", &general_name(gn))?;
            }
            if let Some(serial) = aki.authority_cert_serial {
                field(r, IN, "Serial", &colon_hex(serial))?;
            }
            Ok(())
        }
        ParsedExtension::KeyUsage(ku) => field(r, IN, "Usage", &ku.to_string()),
        ParsedExtension::ExtendedKeyUsage(eku) => {
            let named = [
                (eku.any, "any"),
                (eku.server_auth, "TLS server authentication"),
                (eku.client_auth, "TLS client authentication"),
                (eku.code_signing, "code signing"),
                (eku.email_protection, "email protection"),
                (eku.time_stamping, "time stamping"),
                (eku.ocsp_signing, "OCSP signing"),
            ];
            for (_, name) in named.iter().filter(|(on, _)| *on) {
                field(r, IN, "Usage", name)?;
            }
            for oid in &eku.other {
                field(r, IN, "Usage", &oid_name(oid))?;
            }
            Ok(())
        }
        ParsedExtension::BasicConstraints(bc) => {
            field(r, IN, "CA", if bc.ca { "true" } else { "false" })?;
            if let Some(n) = bc.path_len_constraint {
                field(r, IN, "Path length", &n.to_string())?;
            }
            Ok(())
        }
        ParsedExtension::SubjectAlternativeName(san) => {
            for gn in &san.general_names {
                field(r, IN, "Name", &general_name(gn))?;
            }
            Ok(())
        }
        ParsedExtension::IssuerAlternativeName(ian) => {
            for gn in &ian.general_names {
                field(r, IN, "Name", &general_name(gn))?;
            }
            Ok(())
        }
        ParsedExtension::CRLDistributionPoints(points) => {
            for point in points.iter() {
                match &point.distribution_point {
                    Some(DistributionPointName::FullName(names)) => {
                        for gn in names {
                            field(r, IN, "Point", &general_name(gn))?;
                        }
                    }
                    Some(DistributionPointName::NameRelativeToCRLIssuer(rdn)) => {
                        let parts: Vec<String> = rdn
                            .iter()
                            .map(|a| attr_text(a.as_str(), a.attr_value().data, false))
                            .collect();
                        field(r, IN, "Point", &format!("relative: {}", parts.join(", ")))?;
                    }
                    None => {}
                }
                for gn in point.crl_issuer.iter().flatten() {
                    field(r, IN, "CRL issuer", &general_name(gn))?;
                }
            }
            Ok(())
        }
        ParsedExtension::AuthorityInfoAccess(aia) => {
            for desc in &aia.accessdescs {
                field(
                    r,
                    IN,
                    &short_name(&desc.access_method),
                    &general_name(&desc.access_location),
                )?;
            }
            Ok(())
        }
        ParsedExtension::SubjectInfoAccess(sia) => {
            for desc in &sia.accessdescs {
                field(
                    r,
                    IN,
                    &short_name(&desc.access_method),
                    &general_name(&desc.access_location),
                )?;
            }
            Ok(())
        }
        ParsedExtension::CertificatePolicies(policies) => {
            for policy in policies {
                field(r, IN, "Policy", &oid_name(&policy.policy_id))?;
            }
            Ok(())
        }
        ParsedExtension::PolicyConstraints(pc) => {
            if let Some(n) = pc.require_explicit_policy {
                field(r, IN, "Require explicit", &n.to_string())?;
            }
            if let Some(n) = pc.inhibit_policy_mapping {
                field(r, IN, "Inhibit mapping", &n.to_string())?;
            }
            Ok(())
        }
        ParsedExtension::InhibitAnyPolicy(iap) => {
            field(r, IN, "Skip certs", &iap.skip_certs.to_string())
        }
        ParsedExtension::NSCertType(t) => field(r, IN, "Type", &t.to_string()),
        ParsedExtension::NsCertComment(s) => field(r, IN, "Comment", &escape_line(s)),
        ParsedExtension::SCT(scts) => {
            for sct in scts {
                field(r, IN, "SCT log", &colon_hex(sct.id.key_id.as_slice()))?;
            }
            Ok(())
        }
        ParsedExtension::ParseError { error } => {
            field(r, IN, "Value", &colon_hex(ext.value))?;
            field(
                r,
                IN,
                "Note",
                &format!("not parsed: {}", short_message(error)),
            )
        }
        _ => field(r, IN, "Value", &colon_hex(ext.value)),
    }
}

/// An OID's short name, else its dotted form (for a field label).
fn short_name(oid: &Oid<'_>) -> String {
    oid2sn(oid, oid_registry())
        .map(str::to_owned)
        .unwrap_or_else(|_| dotted(oid))
}
