//! What the Map's hosts page and its column filter by (`docs/ux/map.md`
//! §31, MAP-E2): the **kind** of a service (the page's checklist: http(s),
//! smb, ssh, database, mail, rdp/vnc) and whether a path was **visited**
//! (a request to it is in the history) or only **found** (a tool or an
//! import named it, nothing was sent).
//!
//! Both are part of the Map's filter ([`super::tree::TreeFilter`]), so the
//! off-thread row build applies them and the rows the frame draws are
//! already narrowed.

use hexe_core::surface::SurfaceService;

/// A kind of service, as the hosts page's checklist names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Speaks HTTP (nmap says so, or traffic reached it).
    Http,
    /// SMB / NetBIOS.
    Smb,
    /// SSH.
    Ssh,
    /// A database (MySQL, PostgreSQL, Redis, MSSQL, MongoDB, Oracle).
    Database,
    /// Mail (SMTP, IMAP, POP3).
    Mail,
    /// A remote desktop (RDP, VNC).
    Remote,
    /// Anything else.
    Other,
}

impl Kind {
    /// Every kind, in the checklist's order.
    pub const ALL: [Kind; 7] = [
        Kind::Http,
        Kind::Smb,
        Kind::Ssh,
        Kind::Database,
        Kind::Mail,
        Kind::Remote,
        Kind::Other,
    ];

    /// Its place in [`Kind::ALL`].
    pub fn index(self) -> usize {
        match self {
            Kind::Http => 0,
            Kind::Smb => 1,
            Kind::Ssh => 2,
            Kind::Database => 3,
            Kind::Mail => 4,
            Kind::Remote => 5,
            Kind::Other => 6,
        }
    }

    /// Its bit in [`super::tree::TreeFilter::kinds_off`].
    pub fn bit(self) -> u8 {
        1 << self.index()
    }

    /// The checklist's word.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Http => "http(s)",
            Kind::Smb => "smb",
            Kind::Ssh => "ssh",
            Kind::Database => "database",
            Kind::Mail => "mail",
            Kind::Remote => "rdp/vnc",
            Kind::Other => "other",
        }
    }

    /// The node key and the action id's last part.
    pub fn key(self) -> &'static str {
        match self {
            Kind::Http => "http",
            Kind::Smb => "smb",
            Kind::Ssh => "ssh",
            Kind::Database => "database",
            Kind::Mail => "mail",
            Kind::Remote => "remote",
            Kind::Other => "other",
        }
    }

    /// The kind of service `s`: by what it speaks, then by its name, then
    /// by a port only one protocol uses.
    pub fn of(s: &SurfaceService) -> Kind {
        let name = s.name.as_deref().unwrap_or("").to_ascii_lowercase();
        let n = name.as_str();
        if s.http || n.starts_with("http") {
            Kind::Http
        } else if matches!(n, "microsoft-ds" | "netbios-ssn" | "smb")
            || (n.is_empty() && matches!(s.port, 139 | 445))
        {
            Kind::Smb
        } else if n == "ssh" {
            Kind::Ssh
        } else if matches!(
            n,
            "mysql" | "postgresql" | "redis" | "ms-sql-s" | "mongodb" | "mongod" | "oracle-tns"
        ) {
            Kind::Database
        } else if matches!(
            n,
            "smtp" | "smtps" | "submission" | "imap" | "imaps" | "pop3" | "pop3s"
        ) {
            Kind::Mail
        } else if matches!(n, "ms-wbt-server" | "rdp" | "vnc") {
            Kind::Remote
        } else {
            Kind::Other
        }
    }
}

/// Which paths the Map's column lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Seen {
    /// Every path.
    #[default]
    All,
    /// The ones a request went to (they are in the history).
    Visited,
    /// The ones only found: a tool or an import named them, nothing was
    /// requested.
    Found,
}

impl Seen {
    /// Every choice, in the chips' order.
    pub const ALL: [Seen; 3] = [Seen::All, Seen::Visited, Seen::Found];

    /// The chip's word and the action id's last part.
    pub fn word(self) -> &'static str {
        match self {
            Seen::All => "all",
            Seen::Visited => "visited",
            Seen::Found => "found",
        }
    }
}

/// How many paths of a host were visited and how many only found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SeenCount {
    /// Paths with a request of their own.
    pub visited: u32,
    /// Paths no request reached.
    pub found: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use hexe_core::assets::Proto;

    fn svc(name: Option<&str>, port: u16, http: bool) -> SurfaceService {
        SurfaceService {
            port,
            proto: Proto::Tcp,
            name: name.map(str::to_owned),
            product: None,
            version: None,
            state: "open".to_owned(),
            asset: None,
            origins: Vec::new(),
            not_in_last_scan: false,
            http,
        }
    }

    #[test]
    fn a_service_has_one_kind_by_what_it_speaks_then_its_name() {
        let cases = [
            (svc(Some("https"), 8443, true), Kind::Http),
            (svc(Some("http-proxy"), 3128, false), Kind::Http),
            // Traffic reached it: it speaks HTTP whatever nmap called it.
            (svc(Some("ppp"), 3000, true), Kind::Http),
            (svc(Some("microsoft-ds"), 445, false), Kind::Smb),
            (svc(Some("netbios-ssn"), 139, false), Kind::Smb),
            (svc(None, 445, false), Kind::Smb),
            // A name wins over the port: ssh on 445 is ssh.
            (svc(Some("ssh"), 445, false), Kind::Ssh),
            (svc(Some("postgresql"), 5432, false), Kind::Database),
            (svc(Some("smtp"), 25, false), Kind::Mail),
            (svc(Some("ms-wbt-server"), 3389, false), Kind::Remote),
            (svc(Some("domain"), 53, false), Kind::Other),
            (svc(None, 9999, false), Kind::Other),
        ];
        for (s, want) in cases {
            assert_eq!(Kind::of(&s), want, "{:?} {}", s.name, s.port);
        }
    }

    #[test]
    fn kinds_have_distinct_bits_keys_and_words() {
        let mut bits = 0u8;
        for (i, k) in Kind::ALL.iter().enumerate() {
            assert_eq!(k.index(), i);
            assert_eq!(bits & k.bit(), 0);
            bits |= k.bit();
        }
        let keys: std::collections::HashSet<_> = Kind::ALL.iter().map(|k| k.key()).collect();
        assert_eq!(keys.len(), Kind::ALL.len());
        let words: std::collections::HashSet<_> = Seen::ALL.iter().map(|s| s.word()).collect();
        assert_eq!(words.len(), 3);
    }
}
