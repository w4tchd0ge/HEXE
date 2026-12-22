//! SMB results (S7): what NetExec (`nxc smb`) reported about one SMB
//! endpoint, how several runs add up ([`SmbSummary`]) and the weaknesses
//! hexe reads from them ([`SmbSummary::issues`]).
//!
//! Every string here came from the scanned host (OS, names, domain, share
//! names and remarks) or the tool: untrusted, capped by the parser
//! ([`crate::tools::parse_nxc_smb`]), rendered escaped. The issues are
//! hexe's own reading of the parsed fields; nothing in the output can add
//! an issue directly, and a finding draft makes every quoted string
//! Markdown-inert.
//!
//! Each nxc action reports a part: every run prints the host banner (OS,
//! name, domain, signing, SMBv1), the null and guest session checks a
//! login, the share enumeration a share table. [`SmbSummary::from_records`]
//! takes each part from the newest run that reported it.

use std::time::SystemTime;

use serde::{Deserialize, Serialize};

use super::model::ServiceId;
use super::tls::{cut_detail, inert};
use crate::findings::{Asset, FindingDraft, Origin, OriginKind, Reference, Severity};
use crate::jobs::JobId;

/// One share and what the session that listed it may do there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SmbShare {
    /// Share name (`C$`, `Public`).
    pub name: String,
    /// The session may read it.
    pub read: bool,
    /// The session may write it.
    pub write: bool,
    /// Remark, if nxc printed one.
    pub remark: Option<String>,
    /// The share's type (`DISK`, `IPC`, `PRINTER`), if nxc printed its
    /// `Type` column (newer releases; absent in results stored before).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

/// One login nxc reported (`[+]`/`[-] DOMAIN\user:…`). The secret part of
/// the line is never kept.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SmbLogin {
    /// Domain (or workgroup / host name) as printed.
    pub domain: String,
    /// User name; empty for a null session.
    pub user: String,
    /// `[+]`: it worked.
    pub ok: bool,
    /// nxc marked it `(Guest)`: the server mapped it to the guest account.
    pub guest: bool,
    /// nxc marked it `(Pwn3d!)`: local administrator.
    pub admin: bool,
    /// The `STATUS_…` code of a failure, if printed.
    pub status: Option<String>,
}

impl SmbLogin {
    /// `null session`, `guest`, or `DOMAIN\user`.
    pub fn who(&self) -> String {
        if self.user.is_empty() {
            "null session".to_owned()
        } else if self.domain.is_empty() {
            self.user.clone()
        } else {
            format!("{}\\{}", self.domain, self.user)
        }
    }

    /// Who the session was, as a key: `null`, `guest`, or `domain\user`
    /// lower-cased (Windows names are case-insensitive), so runs as the
    /// same identity fold into one share list (UX §15.17 #4).
    pub fn identity(&self) -> String {
        if self.is_null() {
            "null".to_owned()
        } else if self.is_guest() {
            "guest".to_owned()
        } else {
            format!(
                "{}\\{}",
                self.domain.to_lowercase(),
                self.user.to_lowercase()
            )
        }
    }

    /// A null session (empty user name).
    pub fn is_null(&self) -> bool {
        self.user.is_empty()
    }

    /// The guest account, by name or as the server mapped it.
    pub fn is_guest(&self) -> bool {
        self.guest || self.user.eq_ignore_ascii_case("guest")
    }

    /// Anonymous: a null session or guest.
    pub fn is_anonymous(&self) -> bool {
        self.is_null() || self.is_guest()
    }
}

/// What one nxc run reported about one SMB endpoint.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SmbResult {
    /// Host as nxc printed it (its second column).
    pub host: String,
    /// Port as printed.
    pub port: Option<u16>,
    /// NetBIOS name (`(name:…)`).
    pub name: Option<String>,
    /// Domain (`(domain:…)`).
    pub domain: Option<String>,
    /// OS banner (`Windows Server 2019 Build 17763 x64`).
    pub os: Option<String>,
    /// SMB signing required (`(signing:True)`), if reported.
    pub signing_required: Option<bool>,
    /// SMBv1 enabled (`(SMBv1:True)`), if reported.
    pub smbv1: Option<bool>,
    /// nxc's own null-auth probe in the banner (`(Null Auth:True)`), if
    /// reported.
    pub null_auth: Option<bool>,
    /// Logins tried, in order.
    pub logins: Vec<SmbLogin>,
    /// The share table, if nxc printed one (`--shares`).
    pub shares: Option<Vec<SmbShare>>,
    /// The login the shares were listed as (the last one that worked).
    pub shares_as: Option<SmbLogin>,
    /// Why share enumeration failed (`STATUS_ACCESS_DENIED`), if it did.
    pub shares_error: Option<String>,
    /// A parser cap cut something (lines, shares, logins).
    pub truncated: bool,
}

impl SmbResult {
    /// Whether the run said nothing at all about the endpoint. A result a
    /// parser cap cut is never empty (QA-183): the cap may have hidden
    /// the lines that mattered, and the detail says so.
    pub fn is_empty(&self) -> bool {
        !self.truncated
            && self.name.is_none()
            && self.domain.is_none()
            && self.os.is_none()
            && self.signing_required.is_none()
            && self.smbv1.is_none()
            && self.null_auth.is_none()
            && self.logins.is_empty()
            && self.shares.is_none()
            && self.shares_error.is_none()
    }

    /// Whether a null session worked (`Some(false)`: refused), from the
    /// logins, else the banner's null-auth probe.
    pub fn null_session(&self) -> Option<bool> {
        let tried: Vec<&SmbLogin> = self.logins.iter().filter(|l| l.is_null()).collect();
        if tried.is_empty() {
            return self.null_auth;
        }
        Some(tried.iter().any(|l| l.ok))
    }

    /// Whether a guest session worked: a login as `guest`, or any login
    /// the server mapped to guest.
    pub fn guest_session(&self) -> Option<bool> {
        if self.logins.iter().any(|l| l.ok && l.guest) {
            return Some(true);
        }
        let tried: Vec<&SmbLogin> = self
            .logins
            .iter()
            .filter(|l| l.user.eq_ignore_ascii_case("guest"))
            .collect();
        if tried.is_empty() {
            return None;
        }
        Some(tried.iter().any(|l| l.ok))
    }
}

/// A stored nxc result of one job, under its service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmbRecord {
    /// Row id.
    pub id: i64,
    /// The job that produced it.
    pub job_id: JobId,
    /// The service it is about.
    pub service_id: ServiceId,
    /// When it was stored.
    pub at: SystemTime,
    /// The result.
    pub result: SmbResult,
}

/// A value and the job that reported it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FromJob<T> {
    /// The value.
    pub value: T,
    /// The job.
    pub job_id: JobId,
    /// When the job's result was stored.
    pub at: SystemTime,
}

/// The shares one run listed, as one identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmbShares {
    /// The shares.
    pub shares: Vec<SmbShare>,
    /// The session they were listed as, if known.
    pub listed_as: Option<SmbLogin>,
    /// The list was cut.
    pub truncated: bool,
}

impl SmbShares {
    /// Whether they were listed without credentials (null or guest).
    pub fn anonymous(&self) -> bool {
        self.listed_as.as_ref().is_none_or(SmbLogin::is_anonymous)
    }

    /// The identity key they were listed as ([`SmbLogin::identity`];
    /// `null` when nxc did not say, as [`Self::anonymous`] assumes).
    pub fn identity(&self) -> String {
        self.listed_as
            .as_ref()
            .map_or_else(|| "null".to_owned(), SmbLogin::identity)
    }

    /// Sort rank: null session, guest, then credentials.
    fn rank(&self) -> u8 {
        match self.listed_as.as_ref() {
            None => 0,
            Some(l) if l.is_null() => 0,
            Some(l) if l.is_guest() => 1,
            Some(_) => 2,
        }
    }

    /// The writable ones.
    pub fn writable(&self) -> impl Iterator<Item = &SmbShare> {
        self.shares.iter().filter(|s| s.write)
    }
}

/// Every SMB result of a service, folded: each field from the newest run
/// that reported it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SmbSummary {
    /// NetBIOS name.
    pub name: Option<FromJob<String>>,
    /// Domain.
    pub domain: Option<FromJob<String>>,
    /// OS banner.
    pub os: Option<FromJob<String>>,
    /// Signing required.
    pub signing_required: Option<FromJob<bool>>,
    /// SMBv1 enabled.
    pub smbv1: Option<FromJob<bool>>,
    /// Null session allowed.
    pub null_session: Option<FromJob<bool>>,
    /// Guest session allowed.
    pub guest_session: Option<FromJob<bool>>,
    /// One share list per identity (null session, guest, each
    /// `DOMAIN\user`), the newest run of each: anonymous ones first, then
    /// the credentialed ones newest first. More testing never hides what
    /// an earlier identity could reach (UX §15.17 #4, QA S7).
    pub shares: Vec<FromJob<SmbShares>>,
    /// The newest share enumeration failure, when it is newer than every
    /// list.
    pub shares_error: Option<FromJob<String>>,
    /// The newest run a parser cap cut (QA-183): its output may hold more
    /// than was read.
    pub cut: Option<FromJob<()>>,
    /// How many runs it is made of.
    pub runs: usize,
}

/// A kind of SMB weakness.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SmbIssueKind {
    /// Signing is not required (NTLM relay).
    SigningNotRequired,
    /// SMBv1 is enabled.
    Smbv1,
    /// A null session is accepted.
    NullSession,
    /// A guest session is accepted.
    GuestSession,
    /// A share is writable (high when listed anonymously).
    WritableShare,
}

impl SmbIssueKind {
    /// Short label.
    pub fn label(self) -> &'static str {
        match self {
            Self::SigningNotRequired => "SMB signing not required",
            Self::Smbv1 => "SMBv1 enabled",
            Self::NullSession => "Null session allowed",
            Self::GuestSession => "Guest session allowed",
            Self::WritableShare => "Writable share",
        }
    }

    /// The CWE it maps to: 924 (message integrity not enforced) for
    /// signing, 327 (broken or risky protocol) for SMBv1, 287 (improper
    /// authentication) for null and guest sessions, 732 (incorrect
    /// permissions) for writable shares.
    pub fn cwe(self) -> u32 {
        match self {
            Self::SigningNotRequired => 924,
            Self::Smbv1 => 327,
            Self::NullSession | Self::GuestSession => 287,
            Self::WritableShare => 732,
        }
    }

    fn remediation(self) -> &'static str {
        match self {
            Self::SigningNotRequired => {
                "Require SMB signing on every server and client (Group Policy: \
                 \"Microsoft network server: Digitally sign communications (always)\")."
            }
            Self::Smbv1 => "Disable SMBv1 (Set-SmbServerConfiguration -EnableSMB1Protocol $false).",
            Self::NullSession => {
                "Refuse anonymous (null) sessions: restrict anonymous access to named pipes \
                 and shares and enumeration of SAM accounts and shares."
            }
            Self::GuestSession => {
                "Disable the guest account and refuse guest fallback for failed logins."
            }
            Self::WritableShare => {
                "Remove write access for anonymous users and review share and NTFS \
                 permissions so only the users who need it can write."
            }
        }
    }
}

/// One weakness, with what triggered it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmbIssue {
    /// What kind.
    pub kind: SmbIssueKind,
    /// The suggested severity.
    pub severity: Severity,
    /// What triggered it (share names; untrusted tool text).
    pub detail: String,
    /// The run that showed it.
    pub job_id: JobId,
}

/// Most share names listed in one issue's detail.
const DETAIL_SHARES: usize = 6;

fn newer<T>(slot: &mut Option<FromJob<T>>, value: Option<T>, rec: &SmbRecord) {
    if slot.is_none() {
        if let Some(value) = value {
            *slot = Some(FromJob {
                value,
                job_id: rec.job_id,
                at: rec.at,
            });
        }
    }
}

impl SmbSummary {
    /// Folds `records` (newest first, as [`super::AssetStore::smb_results`]
    /// returns them): each field from the first record that has it.
    pub fn from_records(records: &[SmbRecord]) -> Self {
        let mut s = Self {
            runs: records.len(),
            ..Self::default()
        };
        for rec in records {
            let r = &rec.result;
            newer(&mut s.name, r.name.clone(), rec);
            newer(&mut s.domain, r.domain.clone(), rec);
            newer(&mut s.os, r.os.clone(), rec);
            newer(&mut s.signing_required, r.signing_required, rec);
            newer(&mut s.smbv1, r.smbv1, rec);
            newer(&mut s.null_session, r.null_session(), rec);
            newer(&mut s.guest_session, r.guest_session(), rec);
            if s.shares.is_empty() && s.shares_error.is_none() {
                newer(&mut s.shares_error, r.shares_error.clone(), rec);
            }
            newer(&mut s.cut, r.truncated.then_some(()), rec);
            if let Some(shares) = r.shares.clone() {
                let list = SmbShares {
                    shares,
                    listed_as: r.shares_as.clone(),
                    truncated: r.truncated,
                };
                let who = list.identity();
                // Newest first: the first list of an identity is its newest.
                if !s.shares.iter().any(|l| l.value.identity() == who) {
                    s.shares.push(FromJob {
                        value: list,
                        job_id: rec.job_id,
                        at: rec.at,
                    });
                }
            }
        }
        // Anonymous first (null, guest), each rank newest first (stable).
        s.shares.sort_by_key(|l| l.value.rank());
        s
    }

    /// Whether no run reported anything.
    pub fn is_empty(&self) -> bool {
        self.name.is_none()
            && self.domain.is_none()
            && self.os.is_none()
            && self.signing_required.is_none()
            && self.smbv1.is_none()
            && self.null_session.is_none()
            && self.guest_session.is_none()
            && self.shares.is_empty()
            && self.shares_error.is_none()
            && self.cut.is_none()
    }

    /// The weaknesses, most severe first (kind order breaks ties).
    pub fn issues(&self) -> Vec<SmbIssue> {
        let mut out = Vec::new();
        let flag = |v: &Option<FromJob<bool>>, want: bool| {
            v.as_ref().filter(|f| f.value == want).map(|f| f.job_id)
        };
        if let Some(job_id) = flag(&self.signing_required, false) {
            out.push(SmbIssue {
                kind: SmbIssueKind::SigningNotRequired,
                severity: Severity::Medium,
                detail: String::new(),
                job_id,
            });
        }
        if let Some(job_id) = flag(&self.smbv1, true) {
            out.push(SmbIssue {
                kind: SmbIssueKind::Smbv1,
                severity: Severity::Medium,
                detail: String::new(),
                job_id,
            });
        }
        if let Some(job_id) = flag(&self.null_session, true) {
            out.push(SmbIssue {
                kind: SmbIssueKind::NullSession,
                severity: Severity::Medium,
                detail: String::new(),
                job_id,
            });
        }
        if let Some(job_id) = flag(&self.guest_session, true) {
            out.push(SmbIssue {
                kind: SmbIssueKind::GuestSession,
                severity: Severity::Medium,
                detail: String::new(),
                job_id,
            });
        }
        for sh in &self.shares {
            let names: Vec<&str> = sh.value.writable().map(|s| s.name.as_str()).collect();
            if !names.is_empty() {
                let more = names.len().saturating_sub(DETAIL_SHARES);
                let mut detail = names
                    .iter()
                    .take(DETAIL_SHARES)
                    .copied()
                    .collect::<Vec<_>>()
                    .join(", ");
                if more > 0 {
                    detail.push_str(&format!(" +{more} more"));
                }
                let anonymous = sh.value.anonymous();
                if let Some(l) = &sh.value.listed_as {
                    detail.push_str(&format!(" (as {})", l.who()));
                }
                out.push(SmbIssue {
                    kind: SmbIssueKind::WritableShare,
                    severity: if anonymous {
                        Severity::High
                    } else {
                        Severity::Low
                    },
                    detail,
                    job_id: sh.job_id,
                });
            }
        }
        out.sort_by_key(|i| std::cmp::Reverse(i.severity));
        out
    }

    /// The prefilled draft for "Create finding" from these results: a
    /// title naming the one issue (or `Weak SMB configuration on …`), the
    /// most severe issue's severity, the service as asset, each issue's
    /// CWE, a description listing the issues with the run that showed
    /// each, remediation per issue, and the most severe issue's run as
    /// origin. `None` without issues.
    pub fn finding_draft(
        &self,
        service_id: ServiceId,
        host: &str,
        port: u16,
        author: &str,
    ) -> Option<FindingDraft> {
        let issues = self.issues();
        let first = issues.first()?;
        let host = host.to_ascii_lowercase();
        let authority = if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        let title = match issues.as_slice() {
            [one] => format!("{} on {authority}", one.kind.label()),
            _ => format!("Weak SMB configuration on {authority}"),
        };
        let mut d = FindingDraft::titled(title);
        d.severity = first.severity;
        d.assets.push(Asset {
            host,
            port: Some(port),
            scheme: Some("smb".to_owned()),
            service_ref: Some(service_id.0.to_string()),
            ..Asset::default()
        });
        let mut cwes: Vec<u32> = issues.iter().map(|i| i.kind.cwe()).collect();
        let mut seen = Vec::new();
        cwes.retain(|c| {
            let fresh = !seen.contains(c);
            seen.push(*c);
            fresh
        });
        d.references = cwes.into_iter().map(Reference::Cwe).collect();
        let mut text = format!("NetExec (nxc smb) reported on {authority}:\n\n");
        for i in &issues {
            let detail = cut_detail(&i.detail);
            if detail.is_empty() {
                text.push_str(&format!(
                    "- {} ({}, job #{})\n",
                    i.kind.label(),
                    i.severity.label(),
                    i.job_id.0
                ));
            } else {
                text.push_str(&format!(
                    "- {} ({}, job #{}): {}\n",
                    i.kind.label(),
                    i.severity.label(),
                    i.job_id.0,
                    inert(&detail)
                ));
            }
        }
        let host_line = [
            self.os.as_ref().map(|v| ("OS", v.value.as_str())),
            self.name.as_ref().map(|v| ("Name", v.value.as_str())),
            self.domain.as_ref().map(|v| ("Domain", v.value.as_str())),
        ];
        let known: Vec<String> = host_line
            .into_iter()
            .flatten()
            .map(|(k, v)| format!("{k}: {}", inert(&cut_detail(v))))
            .collect();
        if !known.is_empty() {
            text.push_str(&format!("\nHost: {}\n", known.join(" · ")));
        }
        d.description = text;
        let mut kinds: Vec<SmbIssueKind> = issues.iter().map(|i| i.kind).collect();
        kinds.sort();
        kinds.dedup();
        d.remediation = kinds
            .iter()
            .map(|k| k.remediation())
            .collect::<Vec<_>>()
            .join("\n\n");
        d.tags.insert("smb".to_owned());
        d.author = author.to_owned();
        d.origin = Some(Origin {
            kind: OriginKind::Job,
            reference: format!("Job #{}", first.job_id.0),
        });
        Some(d)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn login(user: &str, ok: bool) -> SmbLogin {
        SmbLogin {
            domain: "CORP".into(),
            user: user.into(),
            ok,
            ..SmbLogin::default()
        }
    }

    fn rec(job: i64, at: u64, result: SmbResult) -> SmbRecord {
        SmbRecord {
            id: job,
            job_id: JobId(job),
            service_id: ServiceId(5),
            at: SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(at),
            result,
        }
    }

    fn banner(signing: bool, smbv1: bool) -> SmbResult {
        SmbResult {
            host: "192.0.2.20".into(),
            port: Some(445),
            name: Some("FS01".into()),
            domain: Some("corp.example".into()),
            os: Some("Windows Server 2016 [x](y) <b>".into()),
            signing_required: Some(signing),
            smbv1: Some(smbv1),
            ..SmbResult::default()
        }
    }

    #[test]
    fn sessions_come_from_logins_then_the_banner() {
        let mut r = banner(true, false);
        assert_eq!(r.null_session(), None);
        r.null_auth = Some(true);
        assert_eq!(r.null_session(), Some(true));
        r.logins.push(login("", false));
        assert_eq!(r.null_session(), Some(false), "a tried login wins");
        r.logins.push(login("Guest", true));
        assert_eq!(r.guest_session(), Some(true));
        let mut mapped = banner(true, false);
        mapped.logins.push(SmbLogin {
            guest: true,
            ..login("nobody", true)
        });
        assert_eq!(mapped.guest_session(), Some(true));
        assert_eq!(banner(true, false).guest_session(), None);
    }

    #[test]
    fn summary_takes_each_field_from_the_newest_run() {
        let mut shares = banner(false, true);
        shares.logins.push(login("", true));
        shares.shares = Some(vec![
            SmbShare {
                name: "IPC$".into(),
                read: true,
                ..SmbShare::default()
            },
            SmbShare {
                name: "Public".into(),
                read: true,
                write: true,
                remark: None,
                kind: None,
            },
        ]);
        shares.shares_as = Some(login("", true));
        let newest = SmbResult {
            os: None,
            ..banner(true, false)
        };
        let records = vec![rec(9, 30, newest), rec(7, 20, shares)];
        let s = SmbSummary::from_records(&records);
        assert_eq!(s.runs, 2);
        assert!(s.signing_required.as_ref().unwrap().value);
        assert_eq!(s.signing_required.as_ref().unwrap().job_id, JobId(9));
        assert_eq!(s.os.as_ref().unwrap().job_id, JobId(7));
        assert!(s.null_session.as_ref().unwrap().value);
        let issues = s.issues();
        let kinds: Vec<_> = issues.iter().map(|i| i.kind).collect();
        assert_eq!(
            kinds,
            [SmbIssueKind::WritableShare, SmbIssueKind::NullSession],
            "signing/SMBv1 from the newer run are fine"
        );
        assert_eq!(issues[0].severity, Severity::High);
        assert_eq!(issues[0].detail, "Public (as null session)");
        assert!(SmbSummary::from_records(&[]).is_empty());
    }

    #[test]
    fn writable_share_with_a_credential_is_low() {
        let mut r = banner(true, false);
        r.shares = Some(vec![SmbShare {
            name: "Data".into(),
            read: true,
            write: true,
            remark: None,
            kind: None,
        }]);
        r.shares_as = Some(login("alice", true));
        let s = SmbSummary::from_records(&[rec(3, 1, r)]);
        let i = s.issues();
        assert_eq!(i.len(), 1);
        assert_eq!(i[0].severity, Severity::Low);
        assert_eq!(i[0].detail, "Data (as CORP\\alice)");
    }

    /// QA S7: a credentialed share run newer than an anonymous one must
    /// not hide the anonymous run's writable share (High) behind its own
    /// list (Low); an anonymous run newer than both replaces the older
    /// anonymous list.
    #[test]
    fn a_newer_credentialed_list_keeps_the_anonymous_writable_issue() {
        let share = |name: &str, write: bool| SmbShare {
            name: name.into(),
            read: true,
            write,
            remark: None,
            kind: None,
        };
        let mut anon = banner(true, false);
        anon.logins.push(login("", true));
        anon.shares = Some(vec![share("IPC$", false), share("Drop", true)]);
        anon.shares_as = Some(login("", true));
        let mut cred = banner(true, false);
        cred.logins.push(login("alice", true));
        cred.shares = Some(vec![share("Data", true), share("Drop", true)]);
        cred.shares_as = Some(login("alice", true));
        let s = SmbSummary::from_records(&[rec(8, 20, cred.clone()), rec(5, 10, anon.clone())]);
        // One list per identity, anonymous first (UX §15.17 #4).
        let jobs: Vec<i64> = s.shares.iter().map(|l| l.job_id.0).collect();
        assert_eq!(jobs, [5, 8]);
        let w: Vec<(Severity, String, i64)> = s
            .issues()
            .into_iter()
            .filter(|i| i.kind == SmbIssueKind::WritableShare)
            .map(|i| (i.severity, i.detail, i.job_id.0))
            .collect();
        assert_eq!(
            w,
            [
                (Severity::High, "Drop (as null session)".to_owned(), 5),
                (Severity::Low, "Data, Drop (as CORP\\alice)".to_owned(), 8),
            ]
        );
        let d = s.finding_draft(ServiceId(5), "h", 445, "t").unwrap();
        assert_eq!(d.severity, Severity::High);
        assert!(d.clone().normalise().is_ok());

        // A newer run as the same identity replaces that identity's list
        // (no second copy), and leaves the other identity's alone.
        let mut anon2 = anon.clone();
        anon2.shares = Some(vec![share("IPC$", false)]);
        let s = SmbSummary::from_records(&[rec(9, 30, anon2), rec(8, 20, cred), rec(5, 10, anon)]);
        let jobs: Vec<i64> = s.shares.iter().map(|l| l.job_id.0).collect();
        assert_eq!(jobs, [9, 8]);
        let w: Vec<Severity> = s
            .issues()
            .iter()
            .filter(|i| i.kind == SmbIssueKind::WritableShare)
            .map(|i| i.severity)
            .collect();
        assert_eq!(w, [Severity::Low], "the newer null listing is read-only");
    }

    /// Identities fold case-insensitively; guest sits between null and
    /// the credentials.
    #[test]
    fn share_lists_are_one_per_identity_anonymous_first() {
        let list = |who: SmbLogin| SmbResult {
            shares: Some(vec![SmbShare {
                name: "S".into(),
                read: true,
                ..SmbShare::default()
            }]),
            shares_as: Some(who),
            ..banner(true, false)
        };
        let upper = login("Alice", true);
        let mut lower = login("alice", true);
        lower.domain = "corp".into();
        let s = SmbSummary::from_records(&[
            rec(6, 60, list(upper)),
            rec(5, 50, list(lower)),
            rec(4, 40, list(login("guest", true))),
            rec(3, 30, list(login("bob", true))),
            rec(2, 20, list(login("", true))),
        ]);
        let jobs: Vec<i64> = s.shares.iter().map(|l| l.job_id.0).collect();
        assert_eq!(jobs, [2, 4, 6, 3]);
    }

    /// QA-183: a run a parser cap cut before anything was read is kept
    /// (not dropped as empty) and the summary says so.
    #[test]
    fn a_cut_run_is_not_empty() {
        let cut = SmbResult {
            host: "192.0.2.20".into(),
            port: Some(445),
            truncated: true,
            ..SmbResult::default()
        };
        assert!(!cut.is_empty());
        let s = SmbSummary::from_records(&[rec(7, 1, cut)]);
        assert!(!s.is_empty());
        assert_eq!(s.cut.as_ref().map(|c| c.job_id), Some(JobId(7)));
        assert!(s.issues().is_empty());
        assert!(SmbSummary::from_records(&[rec(2, 1, banner(true, false))])
            .cut
            .is_none());
    }

    #[test]
    fn finding_draft_is_prefilled_and_inert() {
        let mut r = banner(false, true);
        r.logins.push(login("guest", true));
        let s = SmbSummary::from_records(&[rec(4, 1, r)]);
        let d = s
            .finding_draft(ServiceId(5), "192.0.2.20", 445, "tester")
            .unwrap();
        assert_eq!(d.title, "Weak SMB configuration on 192.0.2.20:445");
        assert_eq!(d.severity, Severity::Medium);
        assert_eq!(
            d.references,
            vec![
                Reference::Cwe(924),
                Reference::Cwe(327),
                Reference::Cwe(287)
            ]
        );
        assert_eq!(d.assets[0].scheme.as_deref(), Some("smb"));
        assert_eq!(d.assets[0].service_ref.as_deref(), Some("5"));
        assert!(d.description.contains("job #4"), "{}", d.description);
        assert!(
            d.description.contains("\\[x\\](y) \\<b\\>"),
            "{}",
            d.description
        );
        assert!(d.remediation.contains("SMBv1"));
        assert!(d.tags.contains("smb"));
        assert!(d.clone().normalise().is_ok());

        let one = SmbSummary::from_records(&[rec(2, 1, banner(false, false))]);
        assert_eq!(
            one.finding_draft(ServiceId(5), "2001:DB8::1", 445, "t")
                .unwrap()
                .title,
            "SMB signing not required on [2001:db8::1]:445"
        );
        let fine = SmbSummary::from_records(&[rec(2, 1, banner(true, false))]);
        assert!(fine.finding_draft(ServiceId(5), "h", 445, "t").is_none());
    }
}
