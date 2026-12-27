//! sslscan adapter (S5): `--xml=-` parsed into [`TlsResult`]s.
//!
//! The report is the scanned server's to shape (certificate fields) and
//! the tool's (everything else), so the parser is strict and capped:
//!
//! - input over [`SslscanLimits::max_bytes`] is refused; text before the
//!   XML declaration or `<document>` (a banner on stdout) and anything
//!   after `</document>` is ignored;
//! - **any `<!DOCTYPE>` is refused** (sslscan never writes one, so there
//!   is no DTD and no entity declaration to expand); undeclared entities
//!   fail unescaping (`quick-xml` knows only the five predefined ones);
//! - nesting, elements, endpoints, protocols and suites are capped; a cut
//!   list sets [`TlsResult::truncated`]; every string is cut at
//!   [`SslscanLimits::max_field`] bytes on a character boundary;
//! - unknown elements and attributes are skipped, malformed XML is an
//!   error (a job then keeps its raw output and says why).
//!
//! Each `<ssltest>` becomes one [`TlsResult`], [`TlsResult::assess`]ed.

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use super::command::CommandSpec;
use super::discovery::Discovery;
use super::error::ToolError;
use super::nmap::MAX_ATTRIBUTES;
use super::target::ToolTarget;
use super::{HostOs, Tool, ToolOptions, ToolResult};
use crate::assets::{CipherStrength, TlsCert, TlsCipher, TlsProtocol, TlsResult};

/// Caps for [`parse_sslscan_xml_with`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SslscanLimits {
    /// Largest document.
    pub max_bytes: usize,
    /// Deepest element nesting.
    pub max_depth: usize,
    /// Most elements in the document.
    pub max_elements: usize,
    /// Most `<ssltest>` endpoints.
    pub max_tests: usize,
    /// Most protocols per endpoint.
    pub max_protocols: usize,
    /// Most cipher suites per endpoint.
    pub max_ciphers: usize,
    /// Longest kept string, in bytes.
    pub max_field: usize,
}

impl Default for SslscanLimits {
    fn default() -> Self {
        Self {
            max_bytes: 8 * 1024 * 1024,
            max_depth: 16,
            max_elements: 100_000,
            max_tests: 16,
            max_protocols: 16,
            max_ciphers: 512,
            max_field: 1024,
        }
    }
}

/// A parsed sslscan report.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SslscanReport {
    /// sslscan's version (`<document version>`).
    pub version: Option<String>,
    /// One result per endpoint.
    pub results: Vec<TlsResult>,
}

/// The sslscan adapter (parser only: S3's action templates build the
/// command).
#[derive(Debug, Clone, Copy, Default)]
pub struct Sslscan;

/// A parse error. quick-xml quotes the document's tag names in its own, so
/// control characters are escaped and the text is capped.
fn parse_err(m: impl Into<String>) -> ToolError {
    let m = m.into();
    let clean = crate::assets::validate::preview(&m, 300).to_string();
    ToolError::parse("sslscan", clean)
}

/// The longest prefix of `s` within `max` bytes, on a char boundary.
fn cut(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s.get(..end).unwrap_or_default().to_owned()
}

/// Which text-holding certificate child is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CertField {
    Subject,
    AltNames,
    Issuer,
    SigAlg,
    PkAlg,
    SelfSigned,
    NotBefore,
    NotAfter,
    Expired,
}

impl CertField {
    fn of(name: &[u8]) -> Option<Self> {
        Some(match name {
            b"subject" => Self::Subject,
            b"altnames" => Self::AltNames,
            b"issuer" => Self::Issuer,
            b"signature-algorithm" => Self::SigAlg,
            b"pk-algorithm" => Self::PkAlg,
            b"self-signed" => Self::SelfSigned,
            b"not-valid-before" => Self::NotBefore,
            b"not-valid-after" => Self::NotAfter,
            b"expired" => Self::Expired,
            _ => return None,
        })
    }
}

struct Parser<'l> {
    limits: &'l SslscanLimits,
    report: SslscanReport,
    test: Option<TlsResult>,
    /// The certificate being read (only the first of an endpoint is kept).
    cert: Option<TlsCert>,
    cert_done: bool,
    field: Option<(CertField, String)>,
    stack: Vec<Vec<u8>>,
    elements: usize,
    done: bool,
}

fn truthy(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" => Some(true),
        "0" | "false" | "no" => Some(false),
        _ => None,
    }
}

impl Parser<'_> {
    fn attr(&self, e: &BytesStart<'_>, name: &[u8]) -> Result<Option<String>, ToolError> {
        for a in e.attributes() {
            let a = a.map_err(|e| parse_err(e.to_string()))?;
            if a.key.as_ref() == name {
                let v = a.unescape_value().map_err(|e| parse_err(e.to_string()))?;
                return Ok(Some(cut(&v, self.limits.max_field)));
            }
        }
        Ok(None)
    }

    fn start(&mut self, e: &BytesStart<'_>) -> Result<(), ToolError> {
        if self.stack.len() >= self.limits.max_depth {
            return Err(parse_err(format!(
                "nested deeper than {} elements",
                self.limits.max_depth
            )));
        }
        // quick-xml compares every attribute with all earlier ones: cap
        // them, as the nmap reader does.
        if e.attributes()
            .with_checks(false)
            .take(MAX_ATTRIBUTES + 1)
            .count()
            > MAX_ATTRIBUTES
        {
            return Err(parse_err(format!(
                "an element has more than {MAX_ATTRIBUTES} attributes"
            )));
        }
        self.elements += 1;
        if self.elements > self.limits.max_elements {
            return Err(parse_err(format!(
                "more than {} elements",
                self.limits.max_elements
            )));
        }
        let name = e.name().as_ref().to_ascii_lowercase();
        let parent = self.stack.last().map(Vec::as_slice);
        match (parent, name.as_slice()) {
            (None, b"document") => {
                self.report.version = self.attr(e, b"version")?.filter(|v| !v.is_empty());
            }
            (None, _) => return Err(parse_err("not an sslscan XML report (no <document>)")),
            (Some(b"document"), b"ssltest") => {
                if self.report.results.len() >= self.limits.max_tests {
                    return Err(parse_err(format!(
                        "more than {} endpoints",
                        self.limits.max_tests
                    )));
                }
                self.test = Some(TlsResult {
                    host: self.attr(e, b"host")?.unwrap_or_default(),
                    port: self.attr(e, b"port")?.and_then(|p| p.trim().parse().ok()),
                    sni: self.attr(e, b"sniname")?.filter(|s| !s.is_empty()),
                    scanner_version: self.report.version.clone(),
                    ..TlsResult::default()
                });
                self.cert = None;
                self.cert_done = false;
            }
            (Some(b"ssltest"), _) => self.test_child(e, &name)?,
            (Some(b"certificates"), b"certificate") => self.open_cert(),
            (Some(b"certificate"), b"pk") => {
                let key_type = self.attr(e, b"type")?.filter(|s| !s.is_empty());
                let bits = self.attr(e, b"bits")?.and_then(|b| b.trim().parse().ok());
                if let Some(c) = self.cert.as_mut() {
                    c.key_type = key_type.or(c.key_type.take());
                    c.key_bits = bits.or(c.key_bits);
                }
            }
            (Some(b"certificate"), n) if self.cert.is_some() => {
                self.field = CertField::of(n).map(|f| (f, String::new()));
            }
            _ => {}
        }
        self.stack.push(name);
        Ok(())
    }

    fn open_cert(&mut self) {
        if self.test.is_some() && !self.cert_done && self.cert.is_none() {
            self.cert = Some(TlsCert::default());
        }
    }

    fn test_child(&mut self, e: &BytesStart<'_>, name: &[u8]) -> Result<(), ToolError> {
        let attr = |n: &[u8]| self.attr(e, n);
        match name {
            b"protocol" => {
                let kind = attr(b"type")?.unwrap_or_default().to_ascii_uppercase();
                let version = attr(b"version")?.unwrap_or_default();
                let enabled = attr(b"enabled")?.and_then(|v| truthy(&v)).unwrap_or(false);
                let name = cut(&format!("{kind}v{version}"), self.limits.max_field);
                let max = self.limits.max_protocols;
                if let Some(t) = self.test.as_mut() {
                    if t.protocols.len() < max {
                        t.protocols.push(TlsProtocol { name, enabled });
                    } else {
                        t.truncated = true;
                    }
                }
            }
            b"cipher" => {
                let c = TlsCipher {
                    protocol: attr(b"sslversion")?.unwrap_or_default(),
                    name: attr(b"cipher")?.unwrap_or_default(),
                    bits: attr(b"bits")?.and_then(|b| b.trim().parse().ok()),
                    strength: attr(b"strength")?
                        .map_or(CipherStrength::Unknown, |s| CipherStrength::parse(&s)),
                    preferred: attr(b"status")?
                        .is_some_and(|s| s.eq_ignore_ascii_case("preferred")),
                };
                let max = self.limits.max_ciphers;
                if let Some(t) = self.test.as_mut() {
                    if t.ciphers.len() < max {
                        t.ciphers.push(c);
                    } else {
                        t.truncated = true;
                    }
                }
            }
            b"heartbleed" => {
                let vulnerable = attr(b"vulnerable")?.and_then(|v| truthy(&v)) == Some(true);
                let version = attr(b"sslversion")?.unwrap_or_default();
                if let Some(t) = self.test.as_mut() {
                    if vulnerable && t.heartbleed.len() < self.limits.max_protocols {
                        t.heartbleed.push(version);
                    }
                }
            }
            b"renegotiation" => {
                let supported = attr(b"supported")?.and_then(|v| truthy(&v)) == Some(true);
                let secure = attr(b"secure")?.and_then(|v| truthy(&v)) == Some(true);
                if let Some(t) = self.test.as_mut() {
                    t.insecure_renegotiation = supported && !secure;
                }
            }
            b"compression" => {
                let supported = attr(b"supported")?.and_then(|v| truthy(&v)) == Some(true);
                if let Some(t) = self.test.as_mut() {
                    t.compression = supported;
                }
            }
            b"fallback" => {
                let supported = attr(b"supported")?.and_then(|v| truthy(&v));
                if let Some(t) = self.test.as_mut() {
                    t.fallback_scsv = supported;
                }
            }
            // sslscan 1.x: the certificate sits directly in <ssltest>.
            b"certificate" => self.open_cert(),
            _ => {}
        }
        Ok(())
    }

    fn text(&mut self, s: &str) {
        let max = self.limits.max_field;
        if let Some((_, buf)) = self.field.as_mut() {
            let room = max.saturating_sub(buf.len());
            buf.push_str(&cut(s, room));
        }
    }

    fn end(&mut self) {
        let Some(name) = self.stack.pop() else { return };
        match name.as_slice() {
            b"certificate" => {
                if let (Some(c), Some(t)) = (self.cert.take(), self.test.as_mut()) {
                    t.cert = Some(c);
                    self.cert_done = true;
                }
            }
            b"ssltest" => {
                if let Some(mut t) = self.test.take() {
                    t.assess();
                    self.report.results.push(t);
                }
            }
            b"document" => self.done = true,
            n => {
                if CertField::of(n).is_some() {
                    if let (Some((f, v)), Some(c)) = (self.field.take(), self.cert.as_mut()) {
                        let v = v.trim().to_owned();
                        let text = (!v.is_empty()).then(|| v.clone());
                        match f {
                            CertField::Subject => c.subject = text,
                            CertField::AltNames => c.alt_names = text,
                            CertField::Issuer => c.issuer = text,
                            CertField::SigAlg => c.signature_algorithm = text,
                            CertField::PkAlg => {
                                c.key_type = c.key_type.take().or(text);
                            }
                            CertField::SelfSigned => c.self_signed = truthy(&v),
                            CertField::NotBefore => c.not_before = text,
                            CertField::NotAfter => c.not_after = text,
                            CertField::Expired => c.expired = truthy(&v),
                        }
                    }
                }
            }
        }
    }
}

/// Where the XML starts: the declaration, else `<document`.
fn xml_start(bytes: &[u8]) -> Option<usize> {
    let find = |needle: &[u8]| bytes.windows(needle.len()).position(|w| w == needle);
    find(b"<?xml").or_else(|| find(b"<document"))
}

/// Parses an sslscan `--xml` report with the default caps.
pub fn parse_sslscan_xml(output: &[u8]) -> Result<SslscanReport, ToolError> {
    parse_sslscan_xml_with(output, &SslscanLimits::default())
}

/// Parses an sslscan `--xml` report within `limits`.
pub fn parse_sslscan_xml_with(
    output: &[u8],
    limits: &SslscanLimits,
) -> Result<SslscanReport, ToolError> {
    if output.len() > limits.max_bytes {
        return Err(parse_err(format!(
            "report is larger than {} bytes",
            limits.max_bytes
        )));
    }
    let start = xml_start(output).ok_or_else(|| parse_err("no sslscan XML in the output"))?;
    let text = String::from_utf8_lossy(output.get(start..).unwrap_or_default());
    let mut reader = Reader::from_str(&text);
    {
        let config = reader.config_mut();
        config.trim_text(true);
        config.check_end_names = true;
        config.expand_empty_elements = true;
    }
    let mut p = Parser {
        limits,
        report: SslscanReport::default(),
        test: None,
        cert: None,
        cert_done: false,
        field: None,
        stack: Vec::new(),
        elements: 0,
        done: false,
    };
    loop {
        let event = reader.read_event().map_err(|e| {
            parse_err(format!(
                "malformed XML at byte {}: {e}",
                reader.error_position()
            ))
        })?;
        match event {
            Event::Start(e) => p.start(&e)?,
            Event::End(_) => {
                p.end();
                if p.done {
                    return Ok(p.report);
                }
            }
            Event::Text(t) => {
                let s = t.unescape().map_err(|e| parse_err(e.to_string()))?;
                p.text(&s);
            }
            Event::CData(c) => {
                let bytes = c.into_inner();
                p.text(&String::from_utf8_lossy(&bytes));
            }
            Event::DocType(_) => return Err(parse_err("a DTD is not allowed in sslscan XML")),
            Event::Eof => {
                return Err(parse_err(if p.stack.is_empty() {
                    "not an sslscan XML report (no <document>)"
                } else {
                    "unexpected end of document"
                }));
            }
            Event::Empty(_) | Event::Comment(_) | Event::Decl(_) | Event::PI(_) => {}
        }
    }
}

impl Tool for Sslscan {
    fn id(&self) -> &str {
        "sslscan"
    }

    fn display_name(&self) -> &str {
        "sslscan"
    }

    fn binary(&self) -> &str {
        "sslscan"
    }

    fn install_hint(&self, os: HostOs) -> String {
        match os {
            HostOs::MacOs => "brew install sslscan",
            _ => "sudo apt install sslscan  (or build from github.com/rbsec/sslscan)",
        }
        .to_owned()
    }

    fn command(&self, target: &ToolTarget, opts: &ToolOptions) -> Result<CommandSpec, ToolError> {
        // PT-G2.3: the Run a tool form's options (and extra arguments) go
        // before the target: sslscan reads its target only as its last
        // argument.
        let mut spec = CommandSpec::new(super::program_for(self, opts))
            .args(["--no-colour", "--xml=-"])
            .args(super::base_args(opts, &[]))
            .arg(target.value());
        spec.env.clone_from(&opts.env);
        Ok(spec)
    }

    fn parse(&self, output: &[u8]) -> Result<ToolResult, ToolError> {
        parse_sslscan_xml(output).map(ToolResult::Sslscan)
    }

    fn into_discoveries(&self, result: &ToolResult) -> Vec<Discovery> {
        let ToolResult::Sslscan(report) = result else {
            return Vec::new();
        };
        report
            .results
            .iter()
            .map(|r| Discovery::Tls(Box::new(r.clone())))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assets::TlsIssueKind;

    const REPORT: &str = r#"Version: 2.0.15
<?xml version="1.0" encoding="UTF-8"?>
<document title="SSLScan Results" version="2.0.15-static" web="http://github.com/rbsec/sslscan">
 <ssltest host="192.0.2.10" sniname="www.example" port="443">
  <protocol type="ssl" version="2" enabled="0" />
  <protocol type="ssl" version="3" enabled="0" />
  <protocol type="tls" version="1.0" enabled="1" />
  <protocol type="tls" version="1.1" enabled="0" />
  <protocol type="tls" version="1.2" enabled="1" />
  <protocol type="tls" version="1.3" enabled="1" />
  <fallback supported="1" />
  <renegotiation supported="1" secure="0" />
  <compression supported="0" />
  <heartbleed sslversion="TLSv1.2" vulnerable="0" />
  <cipher status="preferred" sslversion="TLSv1.3" bits="128" cipher="TLS_AES_128_GCM_SHA256" id="0x1301" strength="strong" />
  <cipher status="accepted" sslversion="TLSv1.0" bits="112" cipher="DES-CBC3-SHA" id="0x000A" strength="medium" />
  <cipher status="accepted" sslversion="TLSv1.2" bits="0" cipher="NULL-SHA" id="0x0002" strength="null" />
  <certificates>
   <certificate type="short">
    <signature-algorithm>sha1WithRSAEncryption</signature-algorithm>
    <pk error="false" type="RSA" bits="1024" />
    <subject><![CDATA[www.example &amp; co]]></subject>
    <altnames><![CDATA[DNS:www.example]]></altnames>
    <issuer>Example CA &amp; friends</issuer>
    <self-signed>true</self-signed>
    <not-valid-before>Jan  1 00:00:00 2024 GMT</not-valid-before>
    <not-valid-after>Jan  1 00:00:00 2025 GMT</not-valid-after>
    <expired>true</expired>
   </certificate>
   <certificate type="full"><subject>ignored</subject></certificate>
  </certificates>
 </ssltest>
</document>
trailing junk <<<"#;

    #[test]
    fn parses_a_report() {
        let r = parse_sslscan_xml(REPORT.as_bytes()).unwrap();
        assert_eq!(r.version.as_deref(), Some("2.0.15-static"));
        let t = &r.results[0];
        assert_eq!(t.host, "192.0.2.10");
        assert_eq!(t.port, Some(443));
        assert_eq!(t.sni.as_deref(), Some("www.example"));
        assert_eq!(t.enabled_protocols(), vec!["TLSv1.0", "TLSv1.2", "TLSv1.3"]);
        assert_eq!(t.ciphers.len(), 3);
        assert!(t.ciphers[0].preferred);
        assert_eq!(t.ciphers[2].strength, CipherStrength::Null);
        let c = t.cert.as_ref().unwrap();
        // CDATA is literal; character data is unescaped.
        assert_eq!(c.subject.as_deref(), Some("www.example &amp; co"));
        assert_eq!(c.issuer.as_deref(), Some("Example CA & friends"));
        assert_eq!(c.key_type.as_deref(), Some("RSA"));
        assert_eq!(c.key_bits, Some(1024));
        assert_eq!(c.self_signed, Some(true));
        assert_eq!(c.expired, Some(true));
        assert!(t.insecure_renegotiation);
        assert!(!t.compression);
        assert_eq!(t.fallback_scsv, Some(true));
        let kinds: Vec<_> = t.issues.iter().map(|i| i.kind).collect();
        for k in [
            TlsIssueKind::NullCipher,
            TlsIssueKind::WeakCipher,
            TlsIssueKind::WeakKey,
            TlsIssueKind::LegacyProtocol,
            TlsIssueKind::WeakSignature,
            TlsIssueKind::SelfSigned,
            TlsIssueKind::Expired,
            TlsIssueKind::InsecureRenegotiation,
        ] {
            assert!(kinds.contains(&k), "{k:?} missing from {kinds:?}");
        }
        assert_eq!(kinds[0], TlsIssueKind::NullCipher);
        let d = Sslscan.into_discoveries(&Sslscan.parse(REPORT.as_bytes()).unwrap());
        assert!(matches!(d.as_slice(), [Discovery::Tls(_)]));
    }

    /// PT-G2.3: the form's options go between the fixed flags and the
    /// target (sslscan reads its target only as its last argument).
    #[test]
    fn command_puts_options_before_the_target() {
        let t = ToolTarget::parse("a.test:8443").unwrap();
        let spec = Sslscan.command(&t, &ToolOptions::default()).unwrap();
        assert_eq!(spec.args, ["--no-colour", "--xml=-", "a.test:8443"]);
        let opts = ToolOptions {
            args: Some(vec!["--tls12".into()]),
            extra_args: vec!["--ocsp".into()],
            ..ToolOptions::default()
        };
        let spec = Sslscan.command(&t, &opts).unwrap();
        assert_eq!(
            spec.args,
            ["--no-colour", "--xml=-", "--tls12", "--ocsp", "a.test:8443"]
        );
    }

    #[test]
    fn refuses_dtds_and_entities() {
        let bomb = r#"<?xml version="1.0"?>
<!DOCTYPE document [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;&a;&a;&a;&a;">]>
<document><ssltest host="&b;" port="443"></ssltest></document>"#;
        assert!(parse_sslscan_xml(bomb.as_bytes()).is_err());
        let plain_doctype = "<?xml version=\"1.0\"?><!DOCTYPE document><document></document>";
        assert!(parse_sslscan_xml(plain_doctype.as_bytes()).is_err());
        let undeclared = r#"<document><ssltest host="&xxe;" port="1"></ssltest></document>"#;
        assert!(parse_sslscan_xml(undeclared.as_bytes()).is_err());
        let ext = r#"<document><ssltest><certificate><subject>&ext;</subject></certificate></ssltest></document>"#;
        assert!(parse_sslscan_xml(ext.as_bytes()).is_err());
    }

    #[test]
    fn caps_hold() {
        let deep = format!("<document>{}</document>", "<a>".repeat(100));
        assert!(parse_sslscan_xml(deep.as_bytes()).is_err());
        let limits = SslscanLimits {
            max_ciphers: 2,
            max_field: 8,
            ..SslscanLimits::default()
        };
        let many = format!(
            "<document><ssltest host=\"{}\" port=\"443\">{}</ssltest></document>",
            "h".repeat(100),
            "<cipher cipher=\"X\" strength=\"strong\"/>".repeat(5)
        );
        let r = parse_sslscan_xml_with(many.as_bytes(), &limits).unwrap();
        assert_eq!(r.results[0].ciphers.len(), 2);
        assert!(r.results[0].truncated);
        assert_eq!(r.results[0].host.len(), 8);
        let big = vec![b' '; 9 * 1024 * 1024];
        assert!(parse_sslscan_xml(&big).is_err());
        let tests = format!(
            "<document>{}</document>",
            "<ssltest host=\"a\" port=\"1\"></ssltest>".repeat(17)
        );
        assert!(parse_sslscan_xml(tests.as_bytes()).is_err());
    }

    #[test]
    fn hostile_text_is_kept_as_text_and_never_panics() {
        let x = "<document><ssltest host=\"a\u{1b}]52;c;aGk=\u{7}\" port=\"x\"><certificate>\
                 <subject>\u{1b}[2J\u{202e}evil</subject></certificate></ssltest></document>";
        let r = parse_sslscan_xml(x.as_bytes()).unwrap();
        assert!(r.results[0].host.contains('\u{1b}'));
        assert_eq!(r.results[0].port, None);
        for junk in [
            &b""[..],
            b"<document",
            b"<document><ssltest>",
            b"<other/>",
            b"\xff\xfe<document></document>",
            b"<document></ssltest>",
        ] {
            let _ = parse_sslscan_xml(junk);
        }
        assert!(parse_sslscan_xml(b"no xml here").is_err());
        // A multi-byte character at the cut stays whole.
        assert_eq!(cut("aé", 2), "a");
    }

    /// Regression (S5 QA): namespaces, CDATA breaking out of a field,
    /// character references to control characters and an odd element
    /// order never panic; what is kept stays within the caps.
    #[test]
    fn odd_but_wellformed_xml() {
        // A prefixed root is not sslscan's.
        assert!(parse_sslscan_xml(b"<x:document xmlns:x=\"u\"></x:document>").is_err());
        let x =
            "<document><ssltest host=\"h\" port=\"443\"><certificate><subject><![CDATA[a]]>]]&gt;\
                 &#x1b;[2J&#x202e;</subject></certificate><certificate><subject>second</subject>\
                 </certificate><cipher cipher=\"NULL-MD5\" strength=\"null\"/></ssltest>\
                 <ssltest/></document>";
        let r = parse_sslscan_xml(x.as_bytes()).unwrap();
        assert_eq!(r.results.len(), 2);
        let c = r.results[0].cert.as_ref().unwrap();
        // Only the first certificate is kept; references became text.
        assert_eq!(c.subject.as_deref(), Some("a]]>\u{1b}[2J\u{202e}"));
        assert!(r.results[0]
            .issues
            .iter()
            .any(|i| i.kind == crate::assets::TlsIssueKind::NullCipher));
        // A surrogate reference is an error, not a panic.
        assert!(parse_sslscan_xml(b"<document><a>&#xD800;</a></document>").is_err());
        let huge = format!(
            "<document><ssltest host=\"{}\" port=\"1\"/></document>",
            "&amp;".repeat(200_000)
        );
        let r = parse_sslscan_xml(huge.as_bytes()).unwrap();
        assert_eq!(r.results[0].host.len(), SslscanLimits::default().max_field);
    }

    fn xmlish() -> impl proptest::strategy::Strategy<Value = String> {
        use proptest::prelude::*;
        let atom = prop_oneof![
            Just("<document version=\"2\">".to_owned()),
            Just("</document>".to_owned()),
            Just("<ssltest host=\"192.0.2.1\" port=\"443\">".to_owned()),
            Just("</ssltest>".to_owned()),
            Just("<certificates><certificate>".to_owned()),
            Just("</certificate></certificates>".to_owned()),
            Just("<certificate>".to_owned()),
            Just("</certificate>".to_owned()),
            Just("<subject>".to_owned()),
            Just("</subject>".to_owned()),
            Just("<pk type=\"RSA\" bits=\"512\"/>".to_owned()),
            Just("<protocol type=\"ssl\" version=\"3\" enabled=\"1\"/>".to_owned()),
            Just("<cipher cipher=\"X\" bits=\"40\" strength=\"weak\"/>".to_owned()),
            Just("<heartbleed sslversion=\"TLSv1.2\" vulnerable=\"1\"/>".to_owned()),
            Just("<!DOCTYPE document>".to_owned()),
            Just("<![CDATA[x]]>".to_owned()),
            Just("&amp;&#x1b;&#0;&bogus;".to_owned()),
            Just("<x:a xmlns:x=\"u\">".to_owned()),
            Just("<?pi x?><!-- c -->".to_owned()),
            "[^<>&]{0,6}".prop_map(|s| s),
        ];
        proptest::collection::vec(atom, 0..40).prop_map(|v| v.concat())
    }

    proptest::proptest! {
        #[test]
        fn never_panics_and_stays_capped(doc in xmlish()) {
            let limits = SslscanLimits::default();
            if let Ok(r) = parse_sslscan_xml(doc.as_bytes()) {
                proptest::prop_assert!(r.results.len() <= limits.max_tests);
                for t in &r.results {
                    proptest::prop_assert!(t.host.len() <= limits.max_field);
                    proptest::prop_assert!(t.ciphers.len() <= limits.max_ciphers);
                    proptest::prop_assert!(t.protocols.len() <= limits.max_protocols);
                    if let Some(c) = &t.cert {
                        for f in [&c.subject, &c.issuer].into_iter().flatten() {
                            proptest::prop_assert!(f.len() <= limits.max_field);
                        }
                    }
                }
            }
        }

        #[test]
        fn never_panics_on_bytes(bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..512)) {
            let _ = parse_sslscan_xml(&bytes);
        }
    }

    /// CRASHTOOLS-2: quick-xml checks each attribute against every earlier
    /// one, so an 8 MiB tag is quadratic. The nmap reader refuses more than
    /// 64 on one element; this one reads them all.
    #[test]
    fn an_element_with_too_many_attributes_is_refused() {
        let attrs: String = (0..1000).map(|i| format!(" a{i}=\"\"")).collect();
        let doc = format!("<document{attrs}></document>");
        assert!(parse_sslscan_xml(doc.as_bytes()).is_err());
    }

    /// CRASHTOOLS-3: the message ends up in the job's row and the store,
    /// and quick-xml quotes the document's own tag names in it.
    #[test]
    fn error_messages_are_escaped_and_short() {
        let long = "b".repeat(10_000);
        for doc in [
            "<document></document\u{1b}]52;c;eA==\u{7}>".to_owned(),
            format!("<document><a></{long}></document>"),
            "<document><ssltest host=\"&\u{1b}[2J;\"/></document>".to_owned(),
        ] {
            let err = parse_sslscan_xml(doc.as_bytes()).unwrap_err().to_string();
            assert!(!err.chars().any(char::is_control), "{err:?}");
            assert!(err.chars().count() < 400, "{}", err.len());
        }
    }
}
