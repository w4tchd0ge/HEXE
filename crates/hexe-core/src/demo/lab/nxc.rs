//! What answers instead of nxc in the example project.
//!
//! nxc is never looked up or started there. [`answer`] takes the very
//! arguments a real run would get (the browse gate built them) and prints
//! what nxc would, from the made-up trees in `trees.txt`; the ordinary
//! parsers read it. It is a pure function of its arguments.

use std::net::Ipv4Addr;

use super::when::Stamp;

/// The file server's address.
pub const FILE_SERVER: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 20);
/// The NAS's address.
pub const NAS: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 30);

const TREES: &str = include_str!("trees.txt");

/// Largest made-up file body.
const MAX_BODY: usize = 64 * 1024;

/// Which of the two seeded passes over the trees a listing belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pass {
    /// The earlier listing.
    First,
    /// The later one, and every listing asked for afterwards.
    Second,
}

/// What a run printed, and the file it left (its name and bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// Its output.
    pub stdout: String,
    /// The downloaded file.
    pub file: Option<Vec<u8>>,
}

/// The protocols the trees are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proto {
    /// SMB, on [`FILE_SERVER`].
    Smb,
    /// NFS, on [`NAS`].
    Nfs,
    /// FTP, on [`NAS`].
    Ftp,
}

impl Proto {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "smb" => Some(Self::Smb),
            "nfs" => Some(Self::Nfs),
            "ftp" => Some(Self::Ftp),
            _ => None,
        }
    }

    /// The address it answers on.
    pub fn address(self) -> Ipv4Addr {
        match self {
            Self::Smb => FILE_SERVER,
            Self::Nfs | Self::Ftp => NAS,
        }
    }

    /// Its port.
    pub fn port(self) -> u16 {
        match self {
            Self::Smb => 445,
            Self::Nfs => 2049,
            Self::Ftp => 21,
        }
    }

    /// The head of every line nxc prints.
    fn head(self) -> String {
        let (word, name) = match self {
            Self::Smb => ("SMB", "FS01"),
            Self::Nfs => ("NFS", "nas01"),
            Self::Ftp => ("FTP", "nas01"),
        };
        format!(
            "{word:<12}{:<16}{:<7}{name:<17}",
            self.address(),
            self.port()
        )
    }
}

/// One entry of a folder.
#[derive(Debug, Clone, Copy)]
struct Item<'a> {
    mark: char,
    dir: bool,
    at: Stamp,
    size: u64,
    name: &'a str,
}

/// A folder of a root.
#[derive(Debug, Clone)]
pub(super) struct Folder<'a> {
    /// Segments from the top.
    pub path: Vec<&'a str>,
    /// Seeded listings (0–2).
    pub listed: u8,
    /// Refused.
    pub denied: bool,
    items: Vec<Item<'a>>,
}

/// A share, an export or the FTP root.
#[derive(Debug, Clone)]
pub(super) struct Root<'a> {
    /// Its protocol.
    pub proto: Proto,
    /// Its name.
    pub name: &'a str,
    access: &'a str,
    remark: &'a str,
    /// Its folders, parents first.
    pub folders: Vec<Folder<'a>>,
}

/// The trees, as `trees.txt` has them (a test reads every line of it).
pub(super) fn roots() -> Vec<Root<'static>> {
    let mut out: Vec<Root<'static>> = Vec::new();
    for line in TREES.lines() {
        // A line that does not read is left out; the test refuses it.
        let _ = read_line(&mut out, line);
    }
    out
}

fn segments(path: &str) -> Vec<&str> {
    path.split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect()
}

fn read_line(out: &mut Vec<Root<'static>>, line: &'static str) -> Option<()> {
    if line.is_empty() || line.starts_with('#') {
        return Some(());
    }
    if let Some(rest) = line.strip_prefix("= ") {
        let mut cols = rest.split('|').map(str::trim);
        let (proto, name) = cols.next()?.split_once(' ')?;
        out.push(Root {
            proto: Proto::parse(proto)?,
            name,
            access: cols.next()?,
            remark: cols.next()?,
            folders: Vec::new(),
        });
        return Some(());
    }
    let root = out.last_mut()?;
    if let Some(rest) = line.strip_prefix("@ ") {
        let (listed, path) = rest.split_once(' ')?;
        root.folders.push(Folder {
            path: segments(path),
            listed: listed.parse().ok()?,
            denied: false,
            items: Vec::new(),
        });
        return Some(());
    }
    if let Some(path) = line.strip_prefix("! ") {
        root.folders.push(Folder {
            path: segments(path),
            listed: 1,
            denied: true,
            items: Vec::new(),
        });
        return Some(());
    }
    let mut chars = line.chars();
    let (mark, kind) = (chars.next()?, chars.next()?);
    let mut cols = chars.as_str().trim_start().splitn(4, ' ');
    let at = Stamp::parse(cols.next()?, cols.next()?)?;
    let size = cols.next()?.parse().ok()?;
    let name = cols.next()?;
    root.folders.last_mut()?.items.push(Item {
        mark: Some(mark).filter(|m| ".+-".contains(*m))?,
        dir: match kind {
            'd' => true,
            'f' => false,
            _ => return None,
        },
        at,
        size,
        name,
    });
    Some(())
}

impl Folder<'_> {
    fn items(&self, pass: Pass) -> impl Iterator<Item = &Item<'_>> {
        let hidden = match pass {
            Pass::First => '+',
            Pass::Second => '-',
        };
        self.items.iter().filter(move |i| i.mark != hidden)
    }
}

/// The value of `--flag=value` among `args`.
fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .find_map(|a| a.strip_prefix(name)?.strip_prefix('='))
}

/// The account nxc would name for `-u`.
fn user(args: &[String]) -> &str {
    let at = args.iter().position(|a| a == "-u");
    at.and_then(|i| args.get(i + 1)).map_or("", String::as_str)
}

/// Answers nxc's arguments (without the program). `None`: not one of the
/// made-up hosts, or nothing the example can answer.
pub fn answer(args: &[String], pass: Pass) -> Option<Answer> {
    let proto = Proto::parse(args.first()?)?;
    if args.get(1)?.parse() != Ok(proto.address()) {
        return None;
    }
    let roots = roots();
    let mut out = greeting(proto, args);
    if args.iter().any(|a| a == "--shares") {
        out.push_str(&shares(proto, &roots));
        return Some(text(out));
    }
    let name = match proto {
        Proto::Ftp => "/",
        _ => flag(args, "--share")?,
    };
    let same = |r: &&Root<'_>| {
        r.proto == proto
            && if proto == Proto::Smb {
                r.name.eq_ignore_ascii_case(name)
            } else {
                r.name == name
            }
    };
    let root = roots.iter().find(same)?;
    if let Some(path) = wanted_file(proto, args) {
        return Some(download(root, &path, out));
    }
    let dir = flag(args, "--dir").or_else(|| flag(args, "--ls"));
    let Some(dir) = dir else {
        return (proto == Proto::Ftp).then(|| text(out));
    };
    let path = split(proto, dir);
    out.push_str(&listing(root, &path, pass));
    Some(text(out))
}

fn text(stdout: String) -> Answer {
    Answer { stdout, file: None }
}

fn split(proto: Proto, path: &str) -> Vec<&str> {
    let sep = if proto == Proto::Smb { '\\' } else { '/' };
    path.split(sep)
        .filter(|s| !s.is_empty() && *s != ".")
        .collect()
}

fn wanted_file(proto: Proto, args: &[String]) -> Option<Vec<&str>> {
    let path = match proto {
        Proto::Ftp => flag(args, "--get")?,
        _ => {
            let at = args.iter().position(|a| a == "--get-file")?;
            args.get(at + 1)?
        }
    };
    Some(split(proto, path))
}

fn greeting(proto: Proto, args: &[String]) -> String {
    let h = proto.head();
    match proto {
        Proto::Smb => {
            let user = user(args);
            let guest = if user == "guest" { " (Guest)" } else { "" };
            format!(
                "{h}[*] Windows Server 2019 Build 17763 x64 (name:FS01) (domain:acme.example) \
(signing:False) (SMBv1:False)\n{h}[+] acme.example\\{user}:{guest}\n"
            )
        }
        Proto::Nfs => format!("{h}[*] Supported NFS versions: (3, 4) (root escape:False)\n"),
        Proto::Ftp => format!("{h}[+] anonymous: - Anonymous Login!\n"),
    }
}

fn shares(proto: Proto, roots: &[Root<'_>]) -> String {
    let h = proto.head();
    let mut out = match proto {
        Proto::Smb => format!(
            "{h}[*] Enumerated shares\n{h}{:<16}{:<16}Remark\n{h}{:<16}{:<16}------\n",
            "Share", "Permissions", "-----", "-----------"
        ),
        Proto::Nfs => format!(
            "{h}[*] Enumerating NFS Shares\n{h}{:<11}{:<9}{:<17}{:<31}Access List\n\
{h}{:<11}{:<9}{:<17}{:<31}-----------\n",
            "UID", "Perms", "Storage Usage", "Share", "---", "-----", "-------------", "-----"
        ),
        Proto::Ftp => String::new(),
    };
    for r in roots.iter().filter(|r| r.proto == proto) {
        let row = match proto {
            Proto::Smb => format!("{:<16}{:<16}{}", r.name, r.access, r.remark),
            Proto::Nfs => format!(
                "{:<11}{:<9}{:<17}{:<31}{}",
                1000, r.access, "212.4GB/931.5GB", r.name, r.remark
            ),
            Proto::Ftp => continue,
        };
        out.push_str(&format!("{h}{}\n", row.trim_end()));
    }
    out
}

fn listing(root: &Root<'_>, path: &[&str], pass: Pass) -> String {
    let h = root.proto.head();
    let shown = path.join(if root.proto == Proto::Smb { "\\" } else { "/" });
    let folder = root.folders.iter().find(|f| f.path == path);
    let Some(folder) = folder.filter(|f| !f.denied) else {
        let denied = folder.is_some() || root.access.is_empty();
        return match (root.proto, denied) {
            (Proto::Smb, true) => format!(
                "{h}[-] Error enumerating '{shown}\\*': SMB SessionError: STATUS_ACCESS_DENIED\n"
            ),
            (Proto::Smb, false) => format!(
                "{h}[-] Error enumerating '{shown}\\*': SMB SessionError: STATUS_OBJECT_PATH_NOT_FOUND\n"
            ),
            (Proto::Nfs, true) => {
                format!("{h}[-] Error listing directory: NFSSTAT3[NFS3ERR_ACCES]\n")
            }
            (Proto::Nfs, false) => {
                format!("{h}[-] Error listing directory: NFSSTAT3[NFS3ERR_NOENT]\n")
            }
            (Proto::Ftp, true) => {
                format!("{h}[-] Failed to list directory. Response: (550 Permission denied.)\n")
            }
            (Proto::Ftp, false) => {
                format!("{h}[-] Failed to list directory. Response: (550 No such directory.)\n")
            }
        };
    };
    let mut out = match root.proto {
        Proto::Smb => format!(
            "{h}{:<9}{:<15}{:<30}File Path\n{h}{:<9}{:<15}{:<30}---------\n",
            "Perms", "File Size", "Date", "-----", "---------", "----"
        ),
        Proto::Nfs => format!(
            "{h}{:<11}{:<7}{:<14}File Path\n{h}{:<11}{:<7}{:<14}---------\n",
            "UID", "Perms", "File Size", "---", "-----", "---------"
        ),
        Proto::Ftp => format!("{h}[*] Directory Listing\n"),
    };
    for i in folder.items(pass) {
        let row = match root.proto {
            Proto::Smb => {
                let perms = if i.dir { "dr--" } else { "fr--" };
                let full = if shown.is_empty() {
                    i.name.to_owned()
                } else {
                    format!("{shown}\\{}", i.name)
                };
                format!("{perms:<9}{:<15}{:<30}{full}", i.size, i.at.ctime())
            }
            Proto::Nfs => {
                let perms = if i.dir { "drwx" } else { "-r--" };
                let sub = if shown.is_empty() {
                    String::new()
                } else {
                    format!("{shown}/")
                };
                format!(
                    "{:<11}{perms:<7}{:<14}{}/{sub}{}",
                    1000,
                    rounded(i.size),
                    root.name,
                    i.name
                )
            }
            Proto::Ftp => {
                let perms = if i.dir { "drwxr-xr-x" } else { "-rw-r--r--" };
                format!(
                    "{perms}   1 ftp      ftp      {:>12} {} {}",
                    i.size,
                    i.at.ls(),
                    i.name
                )
            }
        };
        out.push_str(&format!("{h}{row}\n"));
    }
    out
}

/// A size as nxc's NFS listing rounds it.
fn rounded(size: u64) -> String {
    let mut n = size as f64;
    for unit in ["B", "KB", "MB"] {
        if n < 1024.0 {
            return format!("{n:.1}{unit}");
        }
        n /= 1024.0;
    }
    format!("{n:.1}GB")
}

fn download(root: &Root<'_>, path: &[&str], mut out: String) -> Answer {
    let h = root.proto.head();
    let found = path.split_last().and_then(|(name, dir)| {
        let f = root.folders.iter().find(|f| f.path == dir && !f.denied)?;
        let item = f.items(Pass::Second).find(|i| !i.dir && i.name == *name)?;
        Some((*name, item.size))
    });
    let Some((name, size)) = found else {
        out.push_str(&format!(
            "{h}[-] Error writing file: STATUS_OBJECT_NAME_NOT_FOUND\n"
        ));
        return text(out);
    };
    out.push_str(&match root.proto {
        Proto::Ftp => format!("{h}[+] Downloaded: {name}\n"),
        _ => format!("{h}[+] File \"{name}\" was downloaded to \"download.bin\"\n"),
    });
    Answer {
        stdout: out,
        file: Some(body(name, size)),
    }
}

/// A file's made-up content: it says what it is, then (for the kinds
/// worth reading) shows a harmless sample, padded to the listed size up to
/// [`MAX_BODY`].
pub(super) fn body(name: &str, size: u64) -> Vec<u8> {
    let sample = match name {
        "web.config" => {
            "<configuration>\n  <connectionStrings>\n    <add name=\"shop\" \
connectionString=\"Server=db01.acme.example;User=shop;Password=made-up-example\"/>\n  \
</connectionStrings>\n</configuration>\n"
        }
        "appsettings.json" => {
            "{ \"Database\": \"db01.acme.example\", \"ApiKey\": \"made-up-example\" }\n"
        }
        ".env" => "DB_HOST=db01.acme.example\nDB_USER=shop\nDB_PASSWORD=made-up-example\n",
        "deploy.sh" => "#!/bin/sh\necho 'this example deploys nothing'\n",
        "inventory.ini" => "[web]\nwww.acme.example\n[db]\ndb01.acme.example\n",
        "README - restore.txt" => "Restore order: Databases, Config, Mail.\n",
        "todo-elke.txt" => "- take the old customers.sql off Backups\n- ask who still needs FTP\n",
        "unattend.xml" => {
            "<unattend><AutoLogon><Username>setup</Username>\
<Password>made-up-example</Password></AutoLogon></unattend>\n"
        }
        "passwd" => "root:x:0:0:root:/root:/bin/sh\nbackup:x:34:34:backup:/home/backup:/bin/sh\n",
        "exports" => {
            "/srv/export/media 192.0.2.0/24(ro)\n/srv/export/backup *(rw,no_root_squash)\n"
        }
        _ => "",
    };
    let mut out = format!(
        "EXAMPLE FILE ({name}): made up by HEXE for its example project. Nothing in it is real.\n{sample}"
    )
    .into_bytes();
    let want = usize::try_from(size).unwrap_or(MAX_BODY).min(MAX_BODY);
    if out.len() < want {
        out.resize(want.saturating_sub(1), b'.');
        out.push(b'\n');
    }
    out
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn args(s: &[&str]) -> Vec<String> {
        s.iter().map(|a| (*a).to_owned()).collect()
    }

    #[test]
    fn every_line_of_the_trees_reads_and_every_folder_is_reachable() {
        let mut out = Vec::new();
        for line in TREES.lines() {
            assert!(read_line(&mut out, line).is_some(), "{line:?}");
        }
        for r in &out {
            for f in &r.folders {
                let Some((name, parent)) = f.path.split_last() else {
                    continue;
                };
                let p = r.folders.iter().find(|p| p.path == parent);
                let p = p.unwrap_or_else(|| panic!("{}: {:?} has no parent", r.name, f.path));
                assert!(
                    p.items(Pass::Second).any(|i| i.dir && i.name == *name),
                    "{}: {:?} is not in its parent",
                    r.name,
                    f.path
                );
                assert!(
                    p.listed >= f.listed.min(1),
                    "{:?} before its parent",
                    f.path
                );
            }
        }
    }

    #[test]
    fn only_the_made_up_hosts_answer() {
        let ls = ["smb", "192.0.2.20", "--share=Backups", "--dir="];
        assert!(answer(&args(&ls), Pass::First).is_some());
        for ip in ["192.0.2.21", "127.0.0.1", "fs01.acme.example"] {
            assert!(answer(&args(&["smb", ip, "--shares"]), Pass::First).is_none());
        }
        assert!(answer(&args(&["ssh", "192.0.2.20"]), Pass::First).is_none());
        assert!(answer(&[], Pass::First).is_none());
    }

    #[test]
    fn a_download_says_that_it_is_made_up() {
        let get = [
            "smb",
            "192.0.2.20",
            "--share=IT",
            "--get-file",
            "\\Team-Vault.kdbx",
            "x",
        ];
        let a = answer(&args(&get), Pass::Second).unwrap();
        let file = a.file.unwrap();
        assert!(file.starts_with(b"EXAMPLE FILE"));
        assert_eq!(file.len(), 24_110);
        let huge = body("win11-base.vhdx", 6_442_450_944);
        assert_eq!(huge.len(), MAX_BODY);
    }
}
