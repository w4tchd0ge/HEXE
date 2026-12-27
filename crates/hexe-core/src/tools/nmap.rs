//! nmap adapter (G4a): `nmap <args> -v --stats-every 2s -oX <file> <hosts…>`
//! with a result file ([`ToolOptions::output_file`], what the jobs use), so
//! stdout is nmap's own readable text with its progress lines
//! ([`crate::jobs::parse_progress`]; a range goes without `-v`); without one the XML report goes to
//! stdout (`-oX -`, how every job before 0.4.2 ran: a stored command runs
//! again as it was).
//!
//! The XML is read with `quick-xml`'s streaming [`Reader`] into the public
//! [`NmapRun`] (S1 extended it with tunnels, extrainfo, CPEs, OS matches,
//! hostname types, port and host scripts and run metadata). Unknown
//! elements (`hosthint`, `taskbegin`, `times`, script `<table>`s, …) are
//! skipped.
//!
//! The report may come from a hostile scan target or be a crafted file, so
//! the reader is defensive ([`NmapLimits`]): a DTD that declares entities
//! is refused and undeclared entities are an error (quick-xml never
//! expands custom entities, so a billion-laughs document cannot blow up);
//! element nesting, host count and ports per host are capped (over a cap
//! the whole report is refused); scripts, hostnames and CPEs beyond their
//! caps are dropped and over-long text is cut at a character boundary
//! (script output at 64 KiB, marked [`NmapScript::truncated`]).
//!
//! An element with more than [`MAX_ATTRIBUTES`] attributes is refused
//! (quick-xml's duplicate check is quadratic). Memory is bounded too: the parsed form is charged against
//! [`NmapLimits::max_parsed_bytes`] (each kept element's struct size plus
//! its text), so a file of millions of tiny `<port/>` or `<script/>`
//! elements is refused instead of growing to many times its own size
//! (an `NmapPort` alone is ~250 bytes, a minimal `<port>` 18). For an
//! import of the largest allowed file (256 MiB) the peak is the input,
//! plus a lossy UTF-8 copy only when it is not valid UTF-8 (at most
//! [`MAX_INVALID_UTF8`] bad bytes, else refused), plus at most
//! `max_parsed_bytes` (512 MiB) of parsed report: about 1 GiB worst case,
//! and roughly 1-1.5x the file for a real scan.
//!
//! Nothing is ever fetched: quick-xml has no notion of external entities
//! or DTD loading, so `SYSTEM "file:///etc/passwd"` and parameter entities
//! are inert (and a DTD declaring them is refused anyway). The document
//! must be UTF-8 (nmap writes UTF-8); UTF-16/32 is refused with a clear
//! message and stray non-UTF-8 bytes become U+FFFD. Attribute and text
//! values keep every other character as reported, control characters and
//! NUL included: consumers must escape them for display. Parse error
//! messages, which can quote the document, are escaped and capped with
//! [`crate::assets::validate::preview`].

use std::net::IpAddr;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use super::command::{path_arg, CommandSpec, OutputSource};
use super::discovery::Discovery;
use super::error::ToolError;
use super::target::ToolTarget;
use super::{base_args, program_for, HostOs, Tool, ToolOptions, ToolResult};

/// Default scan arguments (overridable via [`ToolOptions::args`]).
pub const NMAP_DEFAULT_ARGS: [&str; 4] = ["-sV", "-T4", "--top-ports", "1000"];

/// nmap's default arguments for a target that names its port: the port is
/// added as `-p <port>` in place of the top ports (QA-2980).
pub const NMAP_PORT_ARGS: [&str; 2] = ["-sV", "-T4"];

/// The `-p` list the targets name, deduplicated in order; `None` when no
/// target names a port. Every target names one or none does: nmap scans
/// the same ports on every host. A port over 65535 is refused.
fn target_ports(target: &ToolTarget) -> Result<Option<String>, ToolError> {
    let invalid = |reason| ToolError::InvalidTarget {
        target: target.values().join(" "),
        reason,
    };
    let ports = target.ports();
    if ports.iter().all(Option::is_none) {
        return Ok(None);
    }
    let mut out: Vec<u16> = Vec::new();
    for port in ports {
        let port = port.ok_or_else(|| {
            invalid("nmap scans the same ports on every host: give every target its port, or none")
        })?;
        let port: u16 = port
            .parse()
            .map_err(|_| invalid("a port is a number from 0 to 65535"))?;
        if !out.contains(&port) {
            out.push(port);
        }
    }
    let list: Vec<String> = out.iter().map(u16::to_string).collect();
    Ok(Some(list.join(",")))
}

/// An nmap argument that chooses which ports to scan.
fn selects_ports(arg: &str) -> bool {
    arg.starts_with("-p")
        || arg == "-F"
        || arg.starts_with("--top-ports")
        || arg.starts_with("--port-ratio")
}

/// How often nmap says how far it is (`--stats-every`).
const STATS_EVERY: &str = "2s";

/// Whether `arg` is one of nmap's verbosity flags (`-v`, `-vv`, `-v3`).
fn is_verbose(arg: &str) -> bool {
    arg.strip_prefix("-v")
        .is_some_and(|r| r.bytes().all(|b| b == b'v' || b.is_ascii_digit()))
}

/// Default most hosts in a report.
pub const MAX_NMAP_HOSTS: usize = 65_536;
/// Default most ports per host.
pub const MAX_NMAP_PORTS_PER_HOST: usize = 65_536;
/// Default deepest element nesting.
pub const MAX_NMAP_DEPTH: usize = 64;
/// Default longest script output (64 KiB).
pub const MAX_SCRIPT_OUTPUT: usize = 64 * 1024;
/// Most attributes on one element (over it the report is refused).
pub const MAX_ATTRIBUTES: usize = 64;
/// Default most memory the parsed report may take (512 MiB, estimated).
const MAX_PARSED_BYTES: usize = 512 * 1024 * 1024;
/// Most bytes of a document that may be invalid UTF-8 (each becomes a
/// 3-byte U+FFFD); more and it is not a text file.
pub const MAX_INVALID_UTF8: usize = 64 * 1024;

/// The nmap adapter.
#[derive(Debug, Clone, Copy, Default)]
pub struct Nmap;

/// A parsed nmap report (XML, or grepable via `assets::parse_gnmap`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NmapRun {
    /// `scanner` attribute (`nmap`).
    pub scanner: Option<String>,
    /// nmap version that produced the report.
    pub version: Option<String>,
    /// Command line recorded by nmap.
    pub args: Option<String>,
    /// Scan start, Unix seconds.
    pub start: Option<i64>,
    /// Scan start as nmap printed it.
    pub start_str: Option<String>,
    /// Scan end (`<runstats><finished time>`), Unix seconds.
    pub finished: Option<i64>,
    /// Scanned hosts (up and down).
    pub hosts: Vec<NmapHost>,
    /// `<port>`s dropped for a `portid` that is not a port number
    /// (`99999`, `abc`; L4 counts them).
    pub ports_skipped: usize,
}

/// One `<host>`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NmapHost {
    /// `up`, `down`, … (absent in some reports).
    pub state: Option<String>,
    /// Addresses (`ipv4`, `ipv6`, `mac`).
    pub addresses: Vec<NmapAddress>,
    /// Hostnames (user-supplied and PTR); untrusted.
    pub hostnames: Vec<NmapHostname>,
    /// Port results, any state.
    pub ports: Vec<NmapPort>,
    /// Best OS match, if OS detection ran.
    pub os: Option<NmapOs>,
    /// `<hostscript>` results.
    pub scripts: Vec<NmapScript>,
    /// `starttime`, Unix seconds.
    pub start: Option<i64>,
    /// `endtime`, Unix seconds.
    pub end: Option<i64>,
}

impl NmapHost {
    /// First IP (v4 or v6) address, if any.
    pub fn ip(&self) -> Option<IpAddr> {
        self.addresses
            .iter()
            .filter(|a| a.addrtype != "mac")
            .find_map(|a| a.addr.parse().ok())
    }

    /// The MAC address, if nmap saw one.
    pub fn mac(&self) -> Option<&str> {
        self.addresses
            .iter()
            .find(|a| a.addrtype == "mac")
            .map(|a| a.addr.as_str())
    }

    /// Whether nmap considered the host up (missing status counts as up).
    pub fn is_up(&self) -> bool {
        self.state.as_deref().is_none_or(|s| s == "up")
    }
}

/// One `<address>`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NmapAddress {
    /// The address text.
    pub addr: String,
    /// `ipv4`, `ipv6` or `mac`.
    pub addrtype: String,
}

/// One `<hostname>`: untrusted text (a PTR record is the target's to choose).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NmapHostname {
    /// The name as nmap reported it.
    pub name: String,
    /// `type`: `user` (given on the command line), `PTR` (reverse DNS), …
    pub kind: Option<String>,
}

/// One `<port>`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NmapPort {
    /// `tcp`, `udp`, `sctp`.
    pub protocol: String,
    /// Port number.
    pub port: u16,
    /// `open`, `closed`, `filtered`, `open|filtered`, …
    pub state: String,
    /// Service name.
    pub service: Option<String>,
    /// Product banner.
    pub product: Option<String>,
    /// Product version.
    pub version: Option<String>,
    /// Extra service information (`protocol 2.0`, `(Ubuntu)`).
    pub extrainfo: Option<String>,
    /// `tunnel` (`ssl` when the service runs over TLS).
    pub tunnel: Option<String>,
    /// How nmap named the service: `probed` (-sV) or `table` (a guess
    /// from the port number).
    pub method: Option<String>,
    /// OS type guessed from the service (`Linux`).
    pub ostype: Option<String>,
    /// CPE names of the service.
    pub cpe: Vec<String>,
    /// NSE script results.
    pub scripts: Vec<NmapScript>,
}

/// One NSE `<script>` result.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NmapScript {
    /// Script id (`http-title`).
    pub id: String,
    /// Its `output` text (untrusted, may hold control bytes), capped.
    pub output: String,
    /// Whether `output` was cut at [`NmapLimits::max_script_output`].
    pub truncated: bool,
}

/// The best `<osmatch>` of a host.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NmapOs {
    /// OS name (`Linux 4.15 - 5.8`).
    pub name: String,
    /// Accuracy in percent.
    pub accuracy: Option<u8>,
    /// CPE names of the match's OS classes.
    pub cpe: Vec<String>,
}

/// Caps on an nmap report: over a structural cap the report is refused,
/// over a list cap the extras are dropped, over a text cap the text is cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NmapLimits {
    /// Most `<host>` elements.
    pub max_hosts: usize,
    /// Most `<port>` elements in one host.
    pub max_ports_per_host: usize,
    /// Deepest element nesting.
    pub max_depth: usize,
    /// Longest script output in bytes (longer is cut).
    pub max_script_output: usize,
    /// Longest other text field in bytes (longer is cut).
    pub max_field: usize,
    /// Most scripts kept per port or host.
    pub max_scripts: usize,
    /// Most hostnames (and addresses) kept per host.
    pub max_hostnames: usize,
    /// Most CPEs kept per service or OS.
    pub max_cpes: usize,
    /// Most memory the parsed report may take, estimated as the struct
    /// size of every kept element plus its text (over it the report is
    /// refused).
    pub max_parsed_bytes: usize,
}

impl Default for NmapLimits {
    fn default() -> Self {
        Self {
            max_hosts: MAX_NMAP_HOSTS,
            max_ports_per_host: MAX_NMAP_PORTS_PER_HOST,
            max_depth: MAX_NMAP_DEPTH,
            max_script_output: MAX_SCRIPT_OUTPUT,
            max_field: 4096,
            max_scripts: 256,
            max_hostnames: 64,
            max_cpes: 32,
            max_parsed_bytes: MAX_PARSED_BYTES,
        }
    }
}

// ---- streaming reader ---------------------------------------------------------

/// Where an element sits, as far as the reader cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ctx {
    Run,
    Host,
    Hostnames,
    Ports,
    Port,
    Service,
    ServiceCpe,
    HostScripts,
    Os,
    OsMatch {
        first: bool,
    },
    OsClass {
        first: bool,
    },
    OsCpe,
    RunStats,
    /// Anything else (and everything below it).
    Skip,
}

/// A parse error. Messages can quote the document (quick-xml puts tag
/// and entity names in its errors), so control characters are escaped and
/// the text is capped: it ends up in a toast.
fn parse_err(message: impl Into<String>) -> ToolError {
    let message = message.into();
    let clean = crate::assets::validate::preview(&message, 300).to_string();
    ToolError::parse("nmap", clean)
}

/// The longest prefix of `s` of at most `max` bytes ending on a character
/// boundary.
pub(crate) fn prefix(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s.get(..end).unwrap_or_default()
}

/// Cuts `s` to at most `max` bytes at a character boundary, releasing the
/// spare capacity; `true` if cut.
pub(crate) fn cut(s: &mut String, max: usize) -> bool {
    if s.len() <= max {
        return false;
    }
    let end = prefix(s, max).len();
    s.truncate(end);
    s.shrink_to_fit();
    true
}

struct Parser<'l> {
    limits: &'l NmapLimits,
    run: NmapRun,
    host: Option<NmapHost>,
    /// The port being read and its raw `portid`.
    port: Option<(String, NmapPort)>,
    stack: Vec<Ctx>,
    hosts_seen: usize,
    /// Estimated bytes of the parsed report so far.
    used: usize,
}

impl Parser<'_> {
    /// An attribute's unescaped value, cut to `max` bytes.
    fn attr(e: &BytesStart<'_>, name: &[u8], max: usize) -> Result<Option<String>, ToolError> {
        Ok(Self::attr_cut(e, name, max)?.map(|(v, _)| v))
    }

    /// An attribute's unescaped value cut to `max` bytes, and whether it
    /// was cut.
    fn attr_cut(
        e: &BytesStart<'_>,
        name: &[u8],
        max: usize,
    ) -> Result<Option<(String, bool)>, ToolError> {
        for a in e.attributes() {
            let a = a.map_err(|e| parse_err(e.to_string()))?;
            if a.key.as_ref() == name {
                let v = a.unescape_value().map_err(|e| parse_err(e.to_string()))?;
                // Cut before copying: a huge value never stays allocated.
                let kept = prefix(&v, max);
                return Ok(Some((kept.to_owned(), kept.len() < v.len())));
            }
        }
        Ok(None)
    }

    /// A non-empty attribute cut to [`NmapLimits::max_field`].
    fn field(&self, e: &BytesStart<'_>, name: &[u8]) -> Result<Option<String>, ToolError> {
        Ok(Self::attr(e, name, self.limits.max_field)?.filter(|s| !s.is_empty()))
    }

    fn int(&self, e: &BytesStart<'_>, name: &[u8]) -> Result<Option<i64>, ToolError> {
        Ok(self.field(e, name)?.and_then(|s| s.trim().parse().ok()))
    }

    /// Charges `bytes` to [`NmapLimits::max_parsed_bytes`].
    fn charge(&mut self, bytes: usize) -> Result<(), ToolError> {
        self.used = self.used.saturating_add(bytes);
        if self.used > self.limits.max_parsed_bytes {
            return Err(parse_err(format!(
                "report too large to load (over {} MiB parsed)",
                self.limits.max_parsed_bytes / (1024 * 1024)
            )));
        }
        Ok(())
    }

    fn script(&self, e: &BytesStart<'_>) -> Result<NmapScript, ToolError> {
        let id = self.field(e, b"id")?.unwrap_or_default();
        let (output, truncated) =
            Self::attr_cut(e, b"output", self.limits.max_script_output)?.unwrap_or_default();
        Ok(NmapScript {
            id,
            output,
            truncated,
        })
    }

    fn start(&mut self, e: &BytesStart<'_>) -> Result<(), ToolError> {
        if self.stack.len() >= self.limits.max_depth {
            return Err(parse_err(format!(
                "elements nested deeper than {}",
                self.limits.max_depth
            )));
        }
        // quick-xml's duplicate-attribute check is quadratic and every
        // field lookup walks the list: cap it (nmap writes at most ~16).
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
        let local = e.local_name();
        let name = local.as_ref();
        let ctx = match (self.stack.last().copied(), name) {
            (None, b"nmaprun") => {
                self.run.scanner = self.field(e, b"scanner")?;
                self.run.version = self.field(e, b"version")?;
                self.run.args = self.field(e, b"args")?;
                self.run.start = self.int(e, b"start")?;
                self.run.start_str = self.field(e, b"startstr")?;
                Ctx::Run
            }
            (None, _) => return Err(parse_err("not an nmap XML report (no <nmaprun>)")),
            (Some(Ctx::Skip), _) => Ctx::Skip,
            (Some(Ctx::Run), b"host") => {
                self.hosts_seen += 1;
                if self.hosts_seen > self.limits.max_hosts {
                    return Err(parse_err(format!(
                        "more than {} hosts",
                        self.limits.max_hosts
                    )));
                }
                self.charge(size_of::<NmapHost>())?;
                self.host = Some(NmapHost {
                    start: self.int(e, b"starttime")?,
                    end: self.int(e, b"endtime")?,
                    ..NmapHost::default()
                });
                Ctx::Host
            }
            (Some(Ctx::Run), b"runstats") => Ctx::RunStats,
            (Some(Ctx::RunStats), b"finished") => {
                self.run.finished = self.int(e, b"time")?;
                Ctx::Skip
            }
            (Some(Ctx::Host), b"status") => {
                let state = self.field(e, b"state")?;
                if let Some(h) = &mut self.host {
                    h.state = state;
                }
                Ctx::Skip
            }
            (Some(Ctx::Host), b"address") => {
                let addr = self.field(e, b"addr")?.unwrap_or_default();
                // nmap's DTD default for addrtype is ipv4.
                let addrtype = self
                    .field(e, b"addrtype")?
                    .unwrap_or_else(|| "ipv4".to_owned());
                let max = self.limits.max_hostnames;
                if self.host.as_ref().is_some_and(|h| h.addresses.len() < max) {
                    self.charge(size_of::<NmapAddress>() + addr.len() + addrtype.len())?;
                    if let Some(h) = &mut self.host {
                        h.addresses.push(NmapAddress { addr, addrtype });
                    }
                }
                Ctx::Skip
            }
            (Some(Ctx::Host), b"hostnames") => Ctx::Hostnames,
            (Some(Ctx::Hostnames), b"hostname") => {
                let name = self.field(e, b"name")?;
                let kind = self.field(e, b"type")?;
                let max = self.limits.max_hostnames;
                if let Some(name) = name {
                    if self.host.as_ref().is_some_and(|h| h.hostnames.len() < max) {
                        let size = size_of::<NmapHostname>()
                            + name.len()
                            + kind.as_ref().map_or(0, String::len);
                        self.charge(size)?;
                        if let Some(h) = &mut self.host {
                            h.hostnames.push(NmapHostname { name, kind });
                        }
                    }
                }
                Ctx::Skip
            }
            (Some(Ctx::Host), b"ports") => Ctx::Ports,
            (Some(Ctx::Ports), b"port") => {
                let count = self.host.as_ref().map_or(0, |h| h.ports.len());
                if count >= self.limits.max_ports_per_host {
                    return Err(parse_err(format!(
                        "more than {} ports on one host",
                        self.limits.max_ports_per_host
                    )));
                }
                let portid = Self::attr(e, b"portid", 16)?.unwrap_or_default();
                let protocol = self.field(e, b"protocol")?.unwrap_or_default();
                self.charge(size_of::<NmapPort>() + portid.len() + protocol.len())?;
                self.port = Some((
                    portid,
                    NmapPort {
                        protocol,
                        ..NmapPort::default()
                    },
                ));
                Ctx::Port
            }
            (Some(Ctx::Port), b"state") => {
                let state = self.field(e, b"state")?.unwrap_or_default();
                if let Some((_, p)) = &mut self.port {
                    p.state = state;
                }
                Ctx::Skip
            }
            (Some(Ctx::Port), b"service") => {
                let service = self.field(e, b"name")?;
                let product = self.field(e, b"product")?;
                let version = self.field(e, b"version")?;
                let extrainfo = self.field(e, b"extrainfo")?;
                let tunnel = self.field(e, b"tunnel")?;
                let ostype = self.field(e, b"ostype")?;
                let method = Self::attr(e, b"method", 16)?.filter(|m| !m.is_empty());
                self.charge(
                    [
                        &service, &product, &version, &extrainfo, &tunnel, &ostype, &method,
                    ]
                    .iter()
                    .map(|f| f.as_ref().map_or(0, String::len))
                    .sum(),
                )?;
                if let Some((_, p)) = &mut self.port {
                    p.service = service;
                    p.product = product;
                    p.version = version;
                    p.extrainfo = extrainfo;
                    p.tunnel = tunnel;
                    p.ostype = ostype;
                    p.method = method;
                }
                Ctx::Service
            }
            (Some(Ctx::Service), b"cpe") => {
                let max = self.limits.max_cpes;
                if self.port.as_ref().is_some_and(|(_, p)| p.cpe.len() < max) {
                    self.charge(size_of::<String>())?;
                }
                match &mut self.port {
                    Some((_, p)) if p.cpe.len() < max => {
                        p.cpe.push(String::new());
                        Ctx::ServiceCpe
                    }
                    _ => Ctx::Skip,
                }
            }
            (Some(Ctx::Port), b"script") => {
                let max = self.limits.max_scripts;
                if self
                    .port
                    .as_ref()
                    .is_some_and(|(_, p)| p.scripts.len() < max)
                {
                    let script = self.script(e)?;
                    self.charge(script_size(&script))?;
                    if let Some((_, p)) = &mut self.port {
                        p.scripts.push(script);
                    }
                }
                Ctx::Skip
            }
            (Some(Ctx::Host), b"hostscript") => Ctx::HostScripts,
            (Some(Ctx::HostScripts), b"script") => {
                let max = self.limits.max_scripts;
                if self.host.as_ref().is_some_and(|h| h.scripts.len() < max) {
                    let script = self.script(e)?;
                    self.charge(script_size(&script))?;
                    if let Some(h) = &mut self.host {
                        h.scripts.push(script);
                    }
                }
                Ctx::Skip
            }
            (Some(Ctx::Host), b"os") => Ctx::Os,
            (Some(Ctx::Os), b"osmatch") => {
                // nmap lists matches best first; only the first is kept.
                let first = self.host.as_ref().is_some_and(|h| h.os.is_none());
                if first {
                    let name = self.field(e, b"name")?.unwrap_or_default();
                    let accuracy = self
                        .field(e, b"accuracy")?
                        .and_then(|a| a.trim().parse().ok());
                    self.charge(size_of::<NmapOs>() + name.len())?;
                    if let Some(h) = &mut self.host {
                        h.os = Some(NmapOs {
                            name,
                            accuracy,
                            cpe: Vec::new(),
                        });
                    }
                }
                Ctx::OsMatch { first }
            }
            (Some(Ctx::OsMatch { first }), b"osclass") => Ctx::OsClass { first },
            (Some(Ctx::OsClass { first: true }), b"cpe") => {
                let max = self.limits.max_cpes;
                if self
                    .host
                    .as_ref()
                    .and_then(|h| h.os.as_ref())
                    .is_some_and(|os| os.cpe.len() < max)
                {
                    self.charge(size_of::<String>())?;
                }
                match self.host.as_mut().and_then(|h| h.os.as_mut()) {
                    Some(os) if os.cpe.len() < max => {
                        os.cpe.push(String::new());
                        Ctx::OsCpe
                    }
                    _ => Ctx::Skip,
                }
            }
            _ => Ctx::Skip,
        };
        self.stack.push(ctx);
        Ok(())
    }

    /// Text inside the innermost element (only `<cpe>` text is kept).
    fn text(&mut self, text: &str) -> Result<(), ToolError> {
        let max = self.limits.max_field;
        let mut added = 0;
        let target = match self.stack.last() {
            Some(Ctx::ServiceCpe) => self.port.as_mut().and_then(|(_, p)| p.cpe.last_mut()),
            Some(Ctx::OsCpe) => self
                .host
                .as_mut()
                .and_then(|h| h.os.as_mut())
                .and_then(|o| o.cpe.last_mut()),
            _ => None,
        };
        if let Some(t) = target {
            // Only what fits is copied, however long the text node.
            let kept = prefix(text.trim(), max.saturating_sub(t.len()));
            t.push_str(kept);
            added = kept.len();
        }
        self.charge(added)
    }

    /// Closes the innermost element; `true` when it was the root.
    fn end(&mut self) -> bool {
        match self.stack.pop() {
            Some(Ctx::Port) => {
                // A port without a valid number is useless; skip it.
                if let (Some((portid, mut port)), Some(h)) = (self.port.take(), &mut self.host) {
                    if let Ok(n) = portid.trim().parse() {
                        port.cpe.shrink_to_fit();
                        port.scripts.shrink_to_fit();
                        h.ports.push(NmapPort { port: n, ..port });
                    } else {
                        self.run.ports_skipped += 1;
                    }
                }
            }
            Some(Ctx::ServiceCpe) => {
                if let Some((_, p)) = &mut self.port {
                    if p.cpe.last().is_some_and(String::is_empty) {
                        p.cpe.pop();
                    }
                }
            }
            Some(Ctx::OsCpe) => {
                if let Some(os) = self.host.as_mut().and_then(|h| h.os.as_mut()) {
                    if os.cpe.last().is_some_and(String::is_empty) {
                        os.cpe.pop();
                    }
                }
            }
            Some(Ctx::Host) => {
                if let Some(mut h) = self.host.take() {
                    // Vec doubling would otherwise hide up to 2x the charge.
                    h.ports.shrink_to_fit();
                    h.scripts.shrink_to_fit();
                    h.addresses.shrink_to_fit();
                    h.hostnames.shrink_to_fit();
                    self.run.hosts.push(h);
                }
            }
            Some(Ctx::Run) => return true,
            _ => {}
        }
        false
    }
}

/// Parses an nmap `-oX` document with the default [`NmapLimits`].
pub fn parse_nmap_xml(output: &[u8]) -> Result<NmapRun, ToolError> {
    parse_nmap_xml_with(output, &NmapLimits::default())
}

/// Estimated memory of a kept script result.
fn script_size(s: &NmapScript) -> usize {
    size_of::<NmapScript>() + s.id.len() + s.output.len()
}

/// The document as UTF-8 text (see the module docs). UTF-16 (a
/// PowerShell `>` redirect writes it) is decoded (L4, QA-191).
fn document_text(output: &[u8]) -> Result<std::borrow::Cow<'_, str>, ToolError> {
    match crate::assets::sniff::text_encoding(output) {
        crate::assets::sniff::Encoding::Utf32 => {
            return Err(parse_err(
                "UTF-32 text · save the scan as UTF-8 or re-run nmap with -oX",
            ))
        }
        crate::assets::sniff::Encoding::Utf16 { big_endian } => {
            return crate::assets::sniff::decode_utf16(output, big_endian)
                .map(std::borrow::Cow::Owned)
                .ok_or_else(|| parse_err("broken UTF-16 text"));
        }
        crate::assets::sniff::Encoding::Utf8 => {}
    }
    if std::str::from_utf8(output).is_err() {
        let bad = output
            .utf8_chunks()
            .map(|c| c.invalid().len())
            .fold(0, usize::saturating_add);
        if bad > MAX_INVALID_UTF8 {
            return Err(parse_err(format!("not UTF-8 text ({bad} invalid bytes)")));
        }
    }
    Ok(String::from_utf8_lossy(output))
}

/// Why a document that stops before `</nmaprun>` is refused (QA-184).
pub const ENDS_EARLY: &str =
    "the scan file ends early · nmap was stopped before it finished? Re-run it, or import its -oG file";

/// Parses an nmap `-oX` document within `limits`. Anything after the
/// closing `</nmaprun>` is ignored.
pub fn parse_nmap_xml_with(output: &[u8], limits: &NmapLimits) -> Result<NmapRun, ToolError> {
    let text = document_text(output)?;
    let mut reader = Reader::from_str(&text);
    {
        let config = reader.config_mut();
        config.trim_text(true);
        config.check_end_names = true;
        // One code path: `<a/>` arrives as Start + End.
        config.expand_empty_elements = true;
    }
    let mut p = Parser {
        limits,
        run: NmapRun::default(),
        host: None,
        port: None,
        stack: Vec::new(),
        hosts_seen: 0,
        used: 0,
    };
    loop {
        let event = match reader.read_event() {
            Ok(event) => event,
            // An error at the very end: a scan cut short (QA-184).
            Err(_) if reader.buffer_position() >= text.len() as u64 && !p.stack.is_empty() => {
                return Err(parse_err(ENDS_EARLY));
            }
            Err(e) => {
                return Err(parse_err(format!(
                    "malformed XML at byte {}: {e}",
                    reader.error_position()
                )))
            }
        };
        match event {
            Event::Start(e) => p.start(&e)?,
            Event::End(_) => {
                if p.end() {
                    return Ok(p.run);
                }
            }
            Event::Text(t) => {
                // Unescaping rejects undeclared entities anywhere in the tree.
                let s = t.unescape().map_err(|e| parse_err(e.to_string()))?;
                p.text(&s)?;
            }
            Event::CData(c) => {
                let bytes = c.into_inner();
                p.text(&String::from_utf8_lossy(&bytes))?;
            }
            Event::DocType(d) => {
                // nmap writes a bare `<!DOCTYPE nmaprun>`; an internal
                // subset that declares entities is never nmap's.
                let decl: &[u8] = &d;
                if decl.windows(8).any(|w| w.eq_ignore_ascii_case(b"<!ENTITY")) {
                    return Err(parse_err("DTD entity declarations are not allowed"));
                }
            }
            Event::Eof => {
                return Err(parse_err(if p.stack.is_empty() {
                    "not an nmap XML report (no <nmaprun>)"
                } else {
                    ENDS_EARLY
                }));
            }
            Event::Empty(_) | Event::Comment(_) | Event::Decl(_) | Event::PI(_) => {}
        }
    }
}

impl Tool for Nmap {
    fn id(&self) -> &str {
        "nmap"
    }

    fn display_name(&self) -> &str {
        "Nmap"
    }

    fn binary(&self) -> &str {
        "nmap"
    }

    fn install_hint(&self, os: HostOs) -> String {
        match os {
            HostOs::Linux => "sudo apt install nmap  (Fedora: sudo dnf install nmap)",
            HostOs::MacOs => "brew install nmap",
            HostOs::Windows => "winget install Insecure.Nmap  (or the installer from nmap.org)",
            HostOs::Other => "install nmap from https://nmap.org/download",
        }
        .to_owned()
    }

    fn command(&self, target: &ToolTarget, opts: &ToolOptions) -> Result<CommandSpec, ToolError> {
        // nmap scans one address family per run and needs `-6` for IPv6
        // (G4+). Hosts are canonical (no brackets, no port), so only an
        // IPv6 address or range contains `:`.
        let v6 = target.hosts().iter().any(|h| h.contains(':'));
        let v4 = target.hosts().iter().any(|h| {
            let addr = h.split_once('/').map_or(h.as_str(), |(a, _)| a);
            addr.parse::<std::net::Ipv4Addr>().is_ok()
        });
        if v6 && v4 {
            return Err(ToolError::InvalidTarget {
                target: target.values().join(" "),
                reason: "nmap scans IPv4 and IPv6 in separate runs",
            });
        }
        // QA-2980: a target that names a port scans that port (`-p`), so
        // what the confirmation shows is what runs.
        let ports = target_ports(target)?;
        let defaults: &[&str] = if ports.is_some() {
            &NMAP_PORT_ARGS
        } else {
            &NMAP_DEFAULT_ARGS
        };
        let mut args = base_args(opts, defaults);
        if let Some(ports) = ports {
            if args.iter().any(|a| selects_ports(a)) {
                return Err(ToolError::InvalidTarget {
                    target: target.values().join(" "),
                    reason: "the target names a port but the nmap arguments choose the ports",
                });
            }
            args.push("-p".to_owned());
            args.push(ports);
        }
        if v6 && !args.iter().any(|a| a == "-6") {
            args.insert(0, "-6".to_owned());
        }
        let mut spec = CommandSpec::new(program_for(self, opts));
        spec = match &opts.output_file {
            // The report goes to the job's file, stdout is for the reader.
            Some(out) => {
                // `-v` names every open port as it is found. nmap also
                // lists each address that is down with it, so a range goes
                // without: its report would hold every empty address.
                let range = target.hosts().iter().any(|h| h.contains('/'));
                if !range && !args.iter().any(|a| is_verbose(a)) {
                    args.push("-v".to_owned());
                }
                if !args.iter().any(|a| a.starts_with("--stats-every")) {
                    args.extend(["--stats-every".to_owned(), STATS_EVERY.to_owned()]);
                }
                let mut spec = spec.args(args).arg("-oX").arg(path_arg(out)?);
                spec.output = OutputSource::File(out.clone());
                spec
            }
            None => spec.args(args).args(["-oX", "-"]),
        }
        .args(target.hosts().iter().cloned());
        spec.env.clone_from(&opts.env);
        Ok(spec)
    }

    fn parse(&self, output: &[u8]) -> Result<ToolResult, ToolError> {
        parse_nmap_xml(output).map(ToolResult::Nmap)
    }

    fn into_discoveries(&self, result: &ToolResult) -> Vec<Discovery> {
        let ToolResult::Nmap(run) = result else {
            return Vec::new();
        };
        let mut findings = Vec::new();
        for host in run.hosts.iter().filter(|h| h.is_up()) {
            let ip = host.ip();
            let name = host.hostnames.first().map(|h| h.name.clone());
            let Some(label) = ip.map(|ip| ip.to_string()).or_else(|| name.clone()) else {
                continue;
            };
            findings.push(Discovery::Host { name, ip });
            findings.extend(host.ports.iter().filter(|p| p.state == "open").map(|p| {
                Discovery::OpenPort {
                    host: label.clone(),
                    port: p.port,
                    proto: p.protocol.clone(),
                    service: p.service.clone(),
                    product: p.product.clone(),
                    version: p.version.clone(),
                    tunnel: p.tunnel.clone(),
                }
            }));
        }
        findings
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With a result file nmap prints text and progress on stdout and the
    /// report goes to the file; flags the user gave are not doubled, and a
    /// range goes without `-v` (it would list every address that is down).
    #[test]
    fn a_result_file_leaves_stdout_readable() {
        let opts = |args: Option<&[&str]>| ToolOptions {
            args: args.map(|a| a.iter().map(|x| (*x).to_owned()).collect()),
            output_file: Some("{output_file}".into()),
            ..ToolOptions::default()
        };
        let cmd = |t: &str, o: &ToolOptions| {
            Nmap.command(&ToolTarget::parse(t).unwrap(), o)
                .unwrap()
                .args
                .join(" ")
        };
        assert_eq!(
            cmd("a.example", &opts(None)),
            "-sV -T4 --top-ports 1000 -v --stats-every 2s -oX {output_file} a.example"
        );
        assert_eq!(
            cmd("a.example", &opts(Some(&["-vv", "--stats-every", "5s"]))),
            "-vv --stats-every 5s -oX {output_file} a.example"
        );
        assert_eq!(
            cmd("10.0.0.0/24", &opts(Some(&["-sV"]))),
            "-sV --stats-every 2s -oX {output_file} 10.0.0.0/24"
        );
        // `--version-intensity` is no `-v`.
        assert!(cmd("a.example", &opts(Some(&["--version-intensity", "2"]))).contains(" -v "));
        let spec = Nmap
            .command(&ToolTarget::parse("a.example").unwrap(), &opts(None))
            .unwrap();
        assert_eq!(spec.output, OutputSource::File("{output_file}".into()));
    }

    #[test]
    fn command_uses_defaults_and_hosts() {
        let t = ToolTarget::many(["scanme.example", "http://Web.example/x"]).unwrap();
        let spec = Nmap.command(&t, &ToolOptions::default()).unwrap();
        assert_eq!(
            spec.to_string(),
            "nmap -sV -T4 --top-ports 1000 -oX - scanme.example web.example"
        );
    }

    /// QA-2980: a target's `:port` is scanned (`-p`), never dropped for
    /// the top 1000 ports while the confirmation shows the port.
    #[test]
    fn a_target_port_is_the_port_scanned_qa2980() {
        let cmd = |targets: &[&str], opts: &ToolOptions| {
            let t = ToolTarget::many(targets.iter().copied()).unwrap();
            Nmap.command(&t, opts).map(|s| s.to_string())
        };
        let none = ToolOptions::default();
        assert_eq!(
            cmd(&["127.0.0.1:18881"], &none).unwrap(),
            "nmap -sV -T4 -p 18881 -oX - 127.0.0.1"
        );
        assert_eq!(
            cmd(
                &["a.example:443", "https://B.example:8443/x", "c.example:443"],
                &none
            )
            .unwrap(),
            "nmap -sV -T4 -p 443,8443 -oX - a.example b.example c.example"
        );
        assert_eq!(
            cmd(&["[::1]:22"], &none).unwrap(),
            "nmap -6 -sV -T4 -p 22 -oX - ::1"
        );
        // An empty port is none; a bare IPv6 address has none.
        assert_eq!(
            cmd(&["http://a.example:/"], &none).unwrap(),
            "nmap -sV -T4 --top-ports 1000 -oX - a.example"
        );
        assert_eq!(
            cmd(&["::1"], &none).unwrap(),
            "nmap -6 -sV -T4 --top-ports 1000 -oX - ::1"
        );
        // Every target names its port or none does; a port is a u16.
        assert!(cmd(&["a.example:80", "b.example"], &none).is_err());
        assert!(cmd(&["a.example:99999"], &none).is_err());
        // The user's own arguments: a port is added unless they choose
        // the ports themselves, which is refused rather than overridden.
        let own = |args: &[&str]| ToolOptions {
            args: Some(args.iter().map(|a| (*a).to_owned()).collect()),
            ..ToolOptions::default()
        };
        assert_eq!(
            cmd(&["10.0.0.5:8080"], &own(&["-sT"])).unwrap(),
            "nmap -sT -p 8080 -oX - 10.0.0.5"
        );
        for chooser in [
            ["-p", "1-100"],
            ["-p-", "-sT"],
            ["--top-ports", "10"],
            ["-F", "-sT"],
        ] {
            assert!(
                cmd(&["10.0.0.5:8080"], &own(&chooser)).is_err(),
                "{chooser:?}"
            );
        }
        // Not a port: `-Pn` and a CIDR block.
        assert_eq!(
            cmd(&["10.0.0.0/24"], &own(&["-Pn"])).unwrap(),
            "nmap -Pn -oX - 10.0.0.0/24"
        );
    }

    #[test]
    fn args_override_and_extra() {
        let t = ToolTarget::parse("10.0.0.0/24").unwrap();
        let opts = ToolOptions {
            args: Some(vec!["-sn".into()]),
            extra_args: vec!["--script".into(), "http-title and safe".into()],
            binary_path: Some("/opt/nmap bin/nmap".into()),
            ..ToolOptions::default()
        };
        let spec = Nmap.command(&t, &opts).unwrap();
        assert_eq!(
            spec.to_string(),
            "'/opt/nmap bin/nmap' -sn --script 'http-title and safe' -oX - 10.0.0.0/24"
        );
    }

    #[test]
    fn ipv6_targets_get_dash_6_and_families_do_not_mix() {
        let t = ToolTarget::parse("http://[2001:db8::1]:8080/").unwrap();
        let spec = Nmap.command(&t, &ToolOptions::default()).unwrap();
        assert_eq!(
            spec.to_string(),
            "nmap -6 -sV -T4 -p 8080 -oX - 2001:db8::1"
        );
        // A user's own -6 is not doubled; a v6 range counts.
        let t = ToolTarget::parse("2001:db8::/120").unwrap();
        let opts = ToolOptions {
            args: Some(vec!["-6".into(), "-sn".into()]),
            ..ToolOptions::default()
        };
        let spec = Nmap.command(&t, &opts).unwrap();
        assert_eq!(spec.to_string(), "nmap -6 -sn -oX - 2001:db8::/120");
        // Names alone stay as they are; v4 and v6 together are refused.
        let t = ToolTarget::many(["scanme.example", "::1"]).unwrap();
        assert!(Nmap.command(&t, &ToolOptions::default()).is_ok());
        let t = ToolTarget::many(["10.0.0.0/24", "::1"]).unwrap();
        assert!(matches!(
            Nmap.command(&t, &ToolOptions::default()),
            Err(ToolError::InvalidTarget { .. })
        ));
        let t = ToolTarget::parse("10.0.0.1").unwrap();
        let spec = Nmap.command(&t, &ToolOptions::default()).unwrap();
        assert!(!spec.args.contains(&"-6".to_owned()));
    }

    #[test]
    fn garbage_is_a_parse_error() {
        assert!(matches!(
            Nmap.parse(b"Starting Nmap 7.94 ( https://nmap.org )"),
            Err(ToolError::Parse { .. })
        ));
        assert!(Nmap.parse(b"").is_err());
        assert!(Nmap.parse(b"<nmaprun><host>").is_err());
        assert!(Nmap.parse(b"<other/>").is_err());
        assert!(Nmap
            .parse(b"<nmaprun><host></ports></host></nmaprun>")
            .is_err());
    }

    #[test]
    fn empty_run_and_bad_port_ids() {
        let run = parse_nmap_xml(b"<nmaprun/>").unwrap();
        assert!(run.hosts.is_empty());
        let run = parse_nmap_xml(
            br#"<nmaprun><host><address addr="10.0.0.1"/><ports>
                <port protocol="tcp" portid="99999"><state state="open"/></port>
                <port protocol="tcp" portid="8080"><state state="open"/></port>
               </ports></host></nmaprun>"#,
        )
        .unwrap();
        let host = &run.hosts[0];
        assert_eq!(host.addresses[0].addrtype, "ipv4");
        assert!(host.is_up());
        assert_eq!(host.ports.len(), 1);
        assert_eq!(host.ports[0].port, 8080);
    }

    const RICH: &[u8] = br#"<?xml version="1.0"?>
<!DOCTYPE nmaprun>
<nmaprun scanner="nmap" args="nmap -sV -O --script=default 192.0.2.7" start="1700000000" startstr="Tue Nov 14 22:13:20 2023" version="7.94">
<host starttime="1700000001" endtime="1700000050"><status state="up"/>
<address addr="192.0.2.7" addrtype="ipv4"/>
<address addr="AA:BB:CC:DD:EE:FF" addrtype="mac"/>
<hostnames><hostname name="www.example" type="user"/><hostname name="-oX /tmp/x" type="PTR"/></hostnames>
<ports>
<port protocol="tcp" portid="443"><state state="open"/>
<service name="http" product="nginx" version="1.25" extrainfo="Ubuntu" tunnel="ssl" ostype="Linux"><cpe>cpe:/a:igor_sysoev:nginx:1.25</cpe><cpe>cpe:/o:linux:linux_kernel</cpe></service>
<script id="http-title" output="Welcome&#xa;&#x1b;]52;c;x&#x7;"><elem key="title">Welcome</elem><table><elem>deep</elem></table></script>
<script id="ssl-cert" output="Subject: commonName=www.example"/>
</port>
</ports>
<os><osmatch name="Linux 5.0 - 5.14" accuracy="98"><osclass vendor="Linux"><cpe>cpe:/o:linux:linux_kernel:5</cpe></osclass></osmatch>
<osmatch name="Linux 4.15" accuracy="90"><osclass><cpe>cpe:/o:other</cpe></osclass></osmatch></os>
<hostscript><script id="smb-os-discovery" output="OS: Unix"/></hostscript>
</host>
<runstats><finished time="1700000060"/></runstats>
</nmaprun>"#;

    #[test]
    fn rich_report_fields() {
        let run = parse_nmap_xml(RICH).unwrap();
        assert_eq!(run.scanner.as_deref(), Some("nmap"));
        assert_eq!(run.start, Some(1_700_000_000));
        assert_eq!(run.finished, Some(1_700_000_060));
        assert!(run.args.as_deref().unwrap().contains("--script=default"));
        let h = &run.hosts[0];
        assert_eq!((h.start, h.end), (Some(1_700_000_001), Some(1_700_000_050)));
        assert_eq!(h.mac(), Some("AA:BB:CC:DD:EE:FF"));
        assert_eq!(
            h.hostnames,
            [
                NmapHostname {
                    name: "www.example".into(),
                    kind: Some("user".into())
                },
                NmapHostname {
                    name: "-oX /tmp/x".into(),
                    kind: Some("PTR".into())
                },
            ]
        );
        let p = &h.ports[0];
        assert_eq!(p.tunnel.as_deref(), Some("ssl"));
        assert_eq!(p.extrainfo.as_deref(), Some("Ubuntu"));
        assert_eq!(p.ostype.as_deref(), Some("Linux"));
        assert_eq!(
            p.cpe,
            ["cpe:/a:igor_sysoev:nginx:1.25", "cpe:/o:linux:linux_kernel"]
        );
        assert_eq!(p.scripts.len(), 2);
        assert_eq!(p.scripts[0].id, "http-title");
        assert_eq!(p.scripts[0].output, "Welcome\n\x1b]52;c;x\x07");
        assert!(!p.scripts[0].truncated);
        let os = h.os.as_ref().unwrap();
        assert_eq!(os.name, "Linux 5.0 - 5.14");
        assert_eq!(os.accuracy, Some(98));
        assert_eq!(os.cpe, ["cpe:/o:linux:linux_kernel:5"]);
        assert_eq!(h.scripts[0].id, "smb-os-discovery");
    }

    #[test]
    fn script_output_is_capped() {
        let long = "é".repeat(40_000); // 80 000 bytes
        let doc = format!(
            r#"<nmaprun><host><address addr="10.0.0.1"/><ports><port protocol="tcp" portid="1"><state state="open"/><script id="s" output="{long}"/></port></ports></host></nmaprun>"#
        );
        let run = parse_nmap_xml(doc.as_bytes()).unwrap();
        let s = &run.hosts[0].ports[0].scripts[0];
        assert!(s.truncated);
        assert!(s.output.len() <= MAX_SCRIPT_OUTPUT);
        assert!(s.output.len() >= MAX_SCRIPT_OUTPUT - 1);
        // Exactly at the cap is not a cut.
        let exact = "a".repeat(MAX_SCRIPT_OUTPUT);
        let doc = format!(
            r#"<nmaprun><host><hostscript><script id="s" output="{exact}"/></hostscript></host></nmaprun>"#
        );
        let run = parse_nmap_xml(doc.as_bytes()).unwrap();
        assert!(!run.hosts[0].scripts[0].truncated);
    }

    #[test]
    fn entity_declarations_and_unknown_entities_are_refused() {
        let laughs = br#"<?xml version="1.0"?>
<!DOCTYPE nmaprun [
 <!ENTITY lol "lol">
 <!ENTITY lol1 "&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;&lol;">
 <!ENTITY lol2 "&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;&lol1;">
]>
<nmaprun><host><hostnames><hostname name="&lol2;"/></hostnames></host></nmaprun>"#;
        assert!(parse_nmap_xml(laughs).is_err());
        // Without the DTD the reference is simply undeclared.
        assert!(parse_nmap_xml(br#"<nmaprun args="&lol9;"/>"#).is_err());
        assert!(parse_nmap_xml(b"<nmaprun><x>&lol9;</x></nmaprun>").is_err());
        assert!(
            parse_nmap_xml(br#"<!DOCTYPE nmaprun SYSTEM "file:///etc/passwd"><nmaprun/>"#).is_ok()
        );
    }

    #[test]
    fn deep_nesting_is_refused() {
        let depth = 10_000;
        let doc = format!(
            "<nmaprun><host>{}{}</host></nmaprun>",
            "<a>".repeat(depth),
            "</a>".repeat(depth)
        );
        let err = parse_nmap_xml(doc.as_bytes()).unwrap_err();
        assert!(err.to_string().contains("nested deeper"), "{err}");
        // Just under the limit is fine.
        let ok = format!(
            "<nmaprun><host>{}{}</host></nmaprun>",
            "<a>".repeat(MAX_NMAP_DEPTH - 2),
            "</a>".repeat(MAX_NMAP_DEPTH - 2)
        );
        assert!(parse_nmap_xml(ok.as_bytes()).is_ok());
    }

    #[test]
    fn host_and_port_caps_refuse_the_report() {
        let limits = NmapLimits {
            max_hosts: 2,
            max_ports_per_host: 2,
            ..NmapLimits::default()
        };
        let hosts = "<host/>".repeat(3);
        let doc = format!("<nmaprun>{hosts}</nmaprun>");
        assert!(parse_nmap_xml_with(doc.as_bytes(), &limits).is_err());
        let doc = format!("<nmaprun>{}</nmaprun>", "<host/>".repeat(2));
        assert_eq!(
            parse_nmap_xml_with(doc.as_bytes(), &limits)
                .unwrap()
                .hosts
                .len(),
            2
        );
        let ports = r#"<port protocol="tcp" portid="1"/>"#.repeat(3);
        let doc = format!("<nmaprun><host><ports>{ports}</ports></host></nmaprun>");
        assert!(parse_nmap_xml_with(doc.as_bytes(), &limits).is_err());
    }

    #[test]
    fn cut_respects_char_boundaries() {
        let mut s = "aé".to_owned();
        assert!(cut(&mut s, 2));
        assert_eq!(s, "a");
        let mut s = "abc".to_owned();
        assert!(!cut(&mut s, 3));
    }

    // ---- QA S1 review: bounded memory, encodings, error text ----------------

    #[test]
    fn tiny_elements_hit_the_parsed_memory_budget() {
        let limits = NmapLimits {
            max_parsed_bytes: 1024 * 1024,
            ..NmapLimits::default()
        };
        // 18 bytes of XML per port, ~250 bytes parsed: 100k ports would be
        // ~25 MiB from 1.8 MB of input. Refused instead.
        let ports = r#"<port portid="1"/>"#.repeat(100_000);
        let doc = format!("<nmaprun><host><ports>{ports}</ports></host></nmaprun>");
        let err = parse_nmap_xml_with(doc.as_bytes(), &limits).unwrap_err();
        assert!(err.to_string().contains("too large"), "{err}");
        // Same for scripts and CPEs.
        let scripts = "<script/>".repeat(200_000);
        let doc = format!(
            r#"<nmaprun><host><ports><port portid="1">{scripts}</port></ports></host></nmaprun>"#
        );
        let limits = NmapLimits {
            max_scripts: usize::MAX,
            ..limits
        };
        assert!(parse_nmap_xml_with(doc.as_bytes(), &limits).is_err());
        // The default budget takes a real-sized report.
        let ports = r#"<port protocol="tcp" portid="1"><state state="open"/></port>"#.repeat(5000);
        let doc = format!("<nmaprun><host><ports>{ports}</ports></host></nmaprun>");
        assert_eq!(
            parse_nmap_xml(doc.as_bytes()).unwrap().hosts[0].ports.len(),
            5000
        );
    }

    #[test]
    fn cut_values_do_not_keep_their_capacity() {
        let big = "A".repeat(MAX_SCRIPT_OUTPUT * 16);
        let cpe = "c".repeat(100_000);
        let doc = format!(
            r#"<nmaprun><host><ports><port protocol="tcp" portid="1"><service name="{big}"><cpe>{cpe}</cpe></service><script id="s" output="{big}"/></port></ports></host></nmaprun>"#
        );
        let run = parse_nmap_xml(doc.as_bytes()).unwrap();
        let port = &run.hosts[0].ports[0];
        let script = &port.scripts[0];
        assert!(script.truncated);
        assert!(script.output.capacity() <= MAX_SCRIPT_OUTPUT);
        let name = port.service.as_ref().unwrap();
        assert!(name.capacity() <= NmapLimits::default().max_field);
        assert!(port.cpe[0].capacity() <= NmapLimits::default().max_field);
    }

    #[test]
    fn encodings_boms_and_nul() {
        // QA-191: UTF-16 (a PowerShell `>` redirect) is decoded, with or
        // without its BOM, whatever the declaration says; UTF-32 is not.
        let doc = "<?xml version=\"1.0\" encoding=\"UTF-16\"?><nmaprun args=\"x\"/>";
        let utf16: Vec<u8> = doc.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(parse_nmap_xml(&utf16).unwrap().args.as_deref(), Some("x"));
        let mut bom16 = vec![0xFE, 0xFF];
        bom16.extend(doc.encode_utf16().flat_map(u16::to_be_bytes));
        assert_eq!(parse_nmap_xml(&bom16).unwrap().args.as_deref(), Some("x"));
        let utf32: Vec<u8> = doc
            .chars()
            .flat_map(|c| u32::from(c).to_le_bytes())
            .collect();
        let err = parse_nmap_xml(&utf32).unwrap_err();
        assert!(err.to_string().contains("UTF-32"), "{err}");
        // A UTF-8 BOM is fine; a few stray Latin-1 bytes become U+FFFD.
        let run = parse_nmap_xml(b"\xEF\xBB\xBF<nmaprun args=\"x\"/>").unwrap();
        assert_eq!(run.args.as_deref(), Some("x"));
        let latin1 = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><nmaprun args=\"caf\xe9\"/>";
        assert_eq!(
            parse_nmap_xml(latin1).unwrap().args.as_deref(),
            Some("caf\u{fffd}")
        );
        // A binary blob is not inflated 3x into a lossy copy.
        let mut blob = b"<nmaprun args=\"".to_vec();
        blob.extend(std::iter::repeat_n(0xFF, MAX_INVALID_UTF8 + 1));
        blob.extend_from_slice(b"\"/>");
        let err = parse_nmap_xml(&blob).unwrap_err();
        assert!(err.to_string().contains("not UTF-8"), "{err}");
        // NUL: as a reference it is refused (XML forbids it), raw it is
        // kept as reported.
        assert!(parse_nmap_xml(br#"<nmaprun args="a&#0;b"/>"#).is_err());
        assert_eq!(
            parse_nmap_xml(b"<nmaprun args=\"a\0b\"/>")
                .unwrap()
                .args
                .as_deref(),
            Some("a\0b")
        );
    }

    #[test]
    fn dtd_tricks_never_reach_outside() {
        for doc in [
            &br#"<!DOCTYPE x [<!ENTITY % p SYSTEM "http://192.0.2.1/x.dtd">%p;]><nmaprun/>"#[..],
            br#"<!DOCTYPE x [<!entity e SYSTEM "file:///etc/passwd">]><nmaprun args="&e;"/>"#,
            br#"<!DOCTYPE nmaprun SYSTEM "file:///etc/passwd"><nmaprun args="&e;"/>"#,
            br#"<!DOCTYPE nmaprun PUBLIC "-//x//EN" "http://192.0.2.1/x.dtd"><nmaprun><x>&e;</x></nmaprun>"#,
        ] {
            assert!(parse_nmap_xml(doc).is_err(), "{}", String::from_utf8_lossy(doc));
        }
        // CDATA is plain text: no markup inside it is read.
        let run = parse_nmap_xml(
            b"<nmaprun><![CDATA[<host><address addr=\"192.0.2.1\"/></host>]]></nmaprun>",
        )
        .unwrap();
        assert!(run.hosts.is_empty());
    }

    #[test]
    fn many_and_huge_attributes() {
        let attrs = |n: usize| -> String { (0..n).map(|i| format!(r#" a{i}="v""#)).collect() };
        let doc = format!(r#"<nmaprun{} args="x"/>"#, attrs(MAX_ATTRIBUTES - 1));
        assert_eq!(
            parse_nmap_xml(doc.as_bytes()).unwrap().args.as_deref(),
            Some("x")
        );
        // Quadratic duplicate checks over a million attributes: refused,
        // in skipped elements too.
        let doc = format!(
            r#"<nmaprun><x><y{} args="x"/></x></nmaprun>"#,
            attrs(1_000_000)
        );
        let started = crate::test_clock::Work::start();
        let err = parse_nmap_xml(doc.as_bytes()).unwrap_err();
        assert!(err.to_string().contains("attributes"), "{err}");
        assert!(started.cpu() < std::time::Duration::from_secs(5));
        let huge = "&amp;".repeat(1_000_000);
        let doc = format!(r#"<nmaprun args="{huge}"/>"#);
        let args = parse_nmap_xml(doc.as_bytes()).unwrap().args.unwrap();
        assert_eq!(args.len(), NmapLimits::default().max_field);
        assert!(args.capacity() <= NmapLimits::default().max_field);
    }

    #[test]
    fn error_messages_are_escaped_and_short() {
        let long = "b".repeat(10_000);
        for doc in [
            b"<nmaprun></nmaprun\x1b]52;c;eA==\x07>".to_vec(),
            format!("<nmaprun><a></{long}\x1b[31m></nmaprun>").into_bytes(),
            b"<nmaprun args=\"&\x1b[2J;\"/>".to_vec(),
        ] {
            let err = parse_nmap_xml(&doc).unwrap_err().to_string();
            assert!(!err.chars().any(char::is_control), "{err:?}");
            assert!(err.chars().count() < 400, "{}", err.len());
        }
    }

    fn xmlish() -> impl proptest::strategy::Strategy<Value = String> {
        use proptest::prelude::*;
        let atom = prop_oneof![
            Just("<nmaprun args=\"x\">".to_owned()),
            Just("</nmaprun>".to_owned()),
            Just("<host><status state=\"up\"/>".to_owned()),
            Just("</host>".to_owned()),
            Just("<address addr=\"192.0.2.1\" addrtype=\"ipv4\"/>".to_owned()),
            Just("<hostnames><hostname name=\"a&#x1b;[2J\"/></hostnames>".to_owned()),
            Just("<ports>".to_owned()),
            Just("</ports>".to_owned()),
            any::<u32>().prop_map(|p| format!(
                "<port protocol=\"tcp\" portid=\"{p}\"><state state=\"open\"/></port>"
            )),
            (1u16..9).prop_map(|p| format!(
                "<port protocol=\"tcp\" portid=\"{p}\"><state state=\"open\"/></port>"
            )),
            Just("<script id=\"s\" output=\"&#xD800;\"/>".to_owned()),
            Just("<![CDATA[x]]>".to_owned()),
            Just("</x\u{1b}[31m>".to_owned()),
            "[^<>&]{0,6}",
        ];
        proptest::collection::vec(atom, 0..40)
            .prop_map(|v| format!("<nmaprun>{}</nmaprun>", v.concat()))
    }

    proptest::proptest! {
        #[test]
        fn hostile_xml_never_panics_and_stays_capped(doc in xmlish()) {
            let limits = NmapLimits {
                max_hosts: 2,
                max_ports_per_host: 3,
                ..NmapLimits::default()
            };
            match parse_nmap_xml_with(doc.as_bytes(), &limits) {
                Ok(run) => {
                    proptest::prop_assert!(run.hosts.len() <= 2);
                    proptest::prop_assert!(run.hosts.iter().all(|h| h.ports.len() <= 3));
                    let _ = Nmap.into_discoveries(&ToolResult::Nmap(run));
                }
                Err(e) => proptest::prop_assert!(!e.to_string().chars().any(char::is_control)),
            }
        }

        #[test]
        fn hostile_bytes_never_panic(
            bytes in proptest::collection::vec(proptest::prelude::any::<u8>(), 0..512),
        ) {
            let _ = parse_nmap_xml(&bytes);
            let _ = parse_nmap_xml(&[b"<nmaprun ".as_slice(), bytes.as_slice()].concat());
        }
    }
}
