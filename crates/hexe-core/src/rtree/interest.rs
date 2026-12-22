//! Which names are worth a pentester's look, read from the name alone (no
//! request, no content). A short built-in list; making it a user-editable
//! rule file is a follow-up (`docs/arch/remote-tree.md`).

/// Why a name is interesting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Interest {
    /// Likely holds credentials or keys.
    Creds,
    /// Configuration that often carries secrets.
    Config,
    /// A backup, an archive of one, a disk or database image.
    Backup,
}

impl Interest {
    /// The word a badge shows.
    pub fn word(self) -> &'static str {
        match self {
            Self::Creds => "creds",
            Self::Config => "config",
            Self::Backup => "backup",
        }
    }

    pub(crate) fn code(self) -> i64 {
        match self {
            Self::Creds => 1,
            Self::Config => 2,
            Self::Backup => 3,
        }
    }

    pub(crate) fn from_code(c: i64) -> Option<Self> {
        match c {
            1 => Some(Self::Creds),
            2 => Some(Self::Config),
            3 => Some(Self::Backup),
            _ => None,
        }
    }
}

const CREDS_EXT: [&str; 10] = [
    "kdbx", "kdb", "pfx", "p12", "ppk", "pem", "key", "ovpn", "rdg", "jks",
];
const CREDS_NAME: [&str; 9] = [
    "unattend.xml",
    "autounattend.xml",
    "sysprep.inf",
    "sysprep.xml",
    "groups.xml",
    "id_rsa",
    "id_ed25519",
    ".netrc",
    ".git-credentials",
];
const CREDS_WORD: [&str; 4] = ["password", "passwort", "credential", "secret"];
const CONFIG_NAME: [&str; 7] = [
    "web.config",
    "appsettings.json",
    "wp-config.php",
    ".env",
    "applicationhost.config",
    "connectionstrings.config",
    "machine.config",
];
const BACKUP_EXT: [&str; 10] = [
    "bak", "bkf", "vhd", "vhdx", "vmdk", "dit", "dmp", "sql", "old", "tib",
];

/// The interest of a file called `name`, if any.
pub fn of(name: &str) -> Option<Interest> {
    let n = name.to_lowercase();
    let ext = n.rsplit_once('.').map_or("", |(_, e)| e);
    if CREDS_EXT.contains(&ext)
        || CREDS_NAME.contains(&n.as_str())
        || CREDS_WORD.iter().any(|w| n.contains(w))
    {
        return Some(Interest::Creds);
    }
    if CONFIG_NAME.contains(&n.as_str()) {
        return Some(Interest::Config);
    }
    if BACKUP_EXT.contains(&ext) || n.contains("backup") {
        return Some(Interest::Backup);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_read_case_folded_and_by_extension() {
        assert_eq!(of("Finance-Vault.KDBX"), Some(Interest::Creds));
        assert_eq!(of("Passwords 2026.xlsx"), Some(Interest::Creds));
        assert_eq!(of("web.config"), Some(Interest::Config));
        assert_eq!(of("ERP_2026-12-14.bak"), Some(Interest::Backup));
        assert_eq!(of("desktop.ini"), None);
        assert_eq!(of(""), None);
    }
}
