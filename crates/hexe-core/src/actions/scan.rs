//! "Scan with nmap…" (L9): built-in nmap scan profiles run on the scope's
//! hosts, a typed target, or one imported host.
//!
//! A [`ScanProfile`] is a fixed nmap argument list shown with its name
//! (`Quick (top 1000)` = `-sV -T4 --top-ports 1000`). Unlike a
//! service action it is not matched to a service: it scans whole targets
//! (hosts, addresses, CIDR blocks), so it runs through the nmap adapter
//! ([`crate::tools::Nmap`], `nmap <args> … -oX {output_file} <hosts…>`) as the Tools
//! form's nmap does, and its job's parser is the adapter, so the job
//! manager imports the report into the assets when it ends (L1).
//!
//! # Targets
//!
//! [`scope_targets`] reads the enabled include rules: an exact name, an IP
//! address or a CIDR block becomes a target; patterns (`*.a.test`,
//! `re:…`) and rules for any host (path-only rules) cannot be handed to
//! nmap and are listed as skipped; so is a target the scope excludes
//! (a block with an excluded address in it), which the scope gate would
//! refuse, and one an exclude limited to a port or protocol meets (the
//! gate would ask for an override). nmap scans one address family per run: with IPv4 targets,
//! IPv6 ones are skipped (they need a run of their own). [`host_targets`]
//! is a host's addresses (IPv4 first, same rule), else its tool name.
//!
//! # The gate
//!
//! [`prepare_scan`] validates every target as the Tools form does
//! ([`ToolTarget`]), builds the exact command and checks each host with
//! the scope policy ([`ToolRunner::prepare`]): an excluded target never
//! runs; an out-of-scope one needs a recorded override in the confirm;
//! the job manager checks the scope again at submit.
//!
//! # Edit rules
//!
//! `Scripts + versions` is `-sC -sV`: nmap's `default` category, which nmap
//! documents as safe enough to run by default. Its class is `active`, like
//! the other profiles. The edit rules (`edit_rules`) keep refusing `-sC`
//! (and `--script default`) in an *edited* command of any action whose
//! definition does not name it: the built-in profile vouches for its own
//! arguments only ([`ScanProfile::edit_refused`]).

use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::Arc;

use super::def::ActionClass;
use crate::assets::Host;
use crate::jobs::{JobMeta, JobRequest, JobScope};
use crate::scope::{HostMatcher, Scope, ScopeStatus};
use crate::tools::{Decision, Nmap, TargetPolicy, Tool, ToolOptions, ToolRunner, ToolTarget};

/// One built-in nmap scan profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanProfile {
    /// Stable id (`nmap.scan.quick`); the job's action id.
    pub id: &'static str,
    /// What the menu calls it.
    pub name: &'static str,
    /// The nmap arguments before the adapter's own and the targets.
    pub args: &'static [&'static str],
    /// The same arguments as shown next to the name (one space apart).
    pub shown: &'static str,
    /// How much it does to its targets.
    pub class: ActionClass,
    /// nmap refuses it without root (raw sockets).
    pub needs_root: bool,
}

/// The built-in profiles, in menu order.
pub const SCAN_PROFILES: [ScanProfile; 4] = [
    ScanProfile {
        id: "nmap.scan.quick",
        name: "Quick (top 1000)",
        args: &["-sV", "-T4", "--top-ports", "1000"],
        shown: "-sV -T4 --top-ports 1000",
        class: ActionClass::Active,
        needs_root: false,
    },
    ScanProfile {
        id: "nmap.scan.all_tcp",
        name: "All TCP ports",
        args: &["-p-", "-sV", "-T4"],
        shown: "-p- -sV -T4",
        class: ActionClass::Active,
        needs_root: false,
    },
    ScanProfile {
        id: "nmap.scan.default_scripts",
        name: "Scripts + versions",
        args: &["-sC", "-sV"],
        shown: "-sC -sV",
        class: ActionClass::Active,
        needs_root: false,
    },
    ScanProfile {
        id: "nmap.scan.udp_top100",
        name: "UDP top 100 (root)",
        args: &["-sU", "--top-ports", "100"],
        shown: "-sU --top-ports 100",
        class: ActionClass::Active,
        needs_root: true,
    },
];

impl ScanProfile {
    /// The profile with this id.
    pub fn by_id(id: &str) -> Option<&'static ScanProfile> {
        SCAN_PROFILES.iter().find(|p| p.id == id)
    }

    /// Its arguments as owned strings.
    pub fn args_vec(&self) -> Vec<String> {
        self.args.iter().map(|a| (*a).to_owned()).collect()
    }

    /// Its arguments as shown next to the name (`-sV -T4 --top-ports 1000`).
    pub fn args_text(&self) -> &'static str {
        self.shown
    }

    /// The job's label (`nmap: Quick (top 1000)`).
    pub fn label(&self) -> String {
        format!("nmap: {}", self.name)
    }

    /// Why `args`, an edit of this profile's arguments, may not run: the
    /// rules of an edited action command, with the profile's own
    /// arguments as the definition (so `-sC` stays allowed in `Default
    /// scripts` and is refused when added to any other profile).
    pub fn edit_refused(&self, args: &[String]) -> Option<String> {
        super::edit_rules::refused("nmap", args, &self.args_vec()).map(|(_, why)| why)
    }
}

/// Above this many addresses a scan's confirm warns (QA-312).
pub const LARGE_SCAN: u128 = 4096;

impl ScanProfile {
    /// Whether it probes many ports per address (all TCP ports, or UDP),
    /// so a large range takes very long (QA-312).
    pub fn is_slow(&self) -> bool {
        args_slow(self.args)
    }
}

/// Whether nmap arguments `args` probe many ports per address (all TCP
/// ports, or UDP): [`ScanProfile::is_slow`] of an edited scan (PT-G2.3).
pub fn args_slow<S: AsRef<str>>(args: &[S]) -> bool {
    args.iter().any(|a| matches!(a.as_ref(), "-p-" | "-sU"))
}

/// Whether nmap refuses arguments `args` without root (raw sockets: a
/// UDP or SYN scan, OS detection): [`ScanProfile::needs_root`] of an
/// edited scan (PT-G2.3).
pub fn args_need_root<S: AsRef<str>>(args: &[S]) -> bool {
    args.iter().any(|a| {
        matches!(
            a.as_ref(),
            "-sU" | "-sS" | "-O" | "-sA" | "-sW" | "-sN" | "-sF" | "-sX"
        )
    })
}

/// How many addresses `hosts` (as [`ToolTarget::hosts`]: names, addresses,
/// `addr/prefix` blocks) cover: a name or address counts 1, a block its
/// size (saturating; `::/0` is `u128::MAX`).
pub fn address_count(hosts: &[String]) -> u128 {
    hosts
        .iter()
        .map(|h| match h.split_once('/') {
            Some((addr, prefix)) => {
                let bits: u32 = if addr.parse::<std::net::Ipv6Addr>().is_ok() {
                    128
                } else {
                    32
                };
                let free = bits.saturating_sub(prefix.parse::<u32>().unwrap_or(bits));
                1u128.checked_shl(free).unwrap_or(u128::MAX)
            }
            None => 1,
        })
        .fold(0u128, u128::saturating_add)
}

/// `n` grouped by thousands with spaces (`16 777 216`).
pub fn grouped(n: u128) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(' ');
        }
        out.push(c);
    }
    out
}

/// The confirm's size line when `hosts` cover more than [`LARGE_SCAN`]
/// addresses (QA-312): `10.0.0.0/8 · 16 777 216 addresses`, and how much
/// a slow profile does on each.
pub fn size_warning(profile: &ScanProfile, hosts: &[String]) -> Option<String> {
    size_warning_for(profile.name, profile.is_slow(), hosts)
}

/// [`size_warning`] of a scan named `name` (an edited one, PT-G2.3) that
/// is `slow` ([`args_slow`]).
pub fn size_warning_for(name: &str, slow: bool, hosts: &[String]) -> Option<String> {
    let n = address_count(hosts);
    if n <= LARGE_SCAN {
        return None;
    }
    let blocks: Vec<&str> = hosts
        .iter()
        .filter(|h| h.contains('/'))
        .map(String::as_str)
        .collect();
    let count = if n == u128::MAX {
        "every IPv6 address".to_owned()
    } else {
        format!("{} addresses", grouped(n))
    };
    let mut line = format!("! Large scan: {} · {count}", blocks.join(", "));
    if slow {
        line.push_str(&format!(
            " · {name} probes many ports on each and takes very long"
        ));
    }
    Some(line)
}

/// Include rules that name one of `hosts` only for some ports or one
/// protocol, while no unlimited include names it (QA-313): the confirm
/// says the profile scans more than the scope covers. One line per host:
/// `10.0.0.1: the include is limited to port 443`.
pub fn include_limits(scope: &Scope, hosts: &[String]) -> Vec<String> {
    let names = |r: &crate::scope::ScopeRule, h: &str| -> bool {
        if r.host.to_string() == h {
            return true;
        }
        match crate::scope::NormHost::parse(h) {
            Ok(n) => !r.host.is_any() && r.host.matches(&n),
            Err(_) => false,
        }
    };
    let mut out = Vec::new();
    for h in hosts {
        let rules: Vec<&crate::scope::ScopeRule> = scope
            .include
            .iter()
            .filter(|r| r.enabled && names(r, h))
            .collect();
        if rules.is_empty()
            || rules
                .iter()
                .any(|r| r.port.is_any() && r.protocol == crate::scope::Protocol::Any)
        {
            continue;
        }
        let limits: Vec<String> = rules
            .iter()
            .map(|r| match r.port.is_any() {
                false => format!("port {}", r.port),
                true => format!("{} only", r.protocol.as_str()),
            })
            .collect();
        out.push(format!(
            "{h}: the include is limited to {}",
            limits.join(", ")
        ));
    }
    out
}

/// Whether hexe runs as root (nmap's UDP and SYN scans need it).
pub fn running_as_root() -> bool {
    #[cfg(unix)]
    {
        rustix::process::geteuid().is_root()
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Why an include rule gave no target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// A wildcard or regex host: nmap cannot expand it.
    Pattern,
    /// The scope excludes it: the gate would refuse the run.
    Excluded,
    /// A CIDR block with an excluded address in it: the gate refuses the
    /// whole block.
    PartlyExcluded,
    /// An IPv6 target next to IPv4 ones: nmap scans one family per run.
    OtherFamily,
    /// An exclude limited to a port or protocol meets it: the gate would
    /// only run it with a scope override (nmap would touch the excluded
    /// part), so it is not a default (QA-311).
    Limited,
}

impl SkipReason {
    /// A few words for the form.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pattern => "wildcard",
            Self::Excluded => "excluded",
            Self::PartlyExcluded => "has an excluded address",
            Self::OtherFamily => "IPv6, scan it on its own",
            Self::Limited => "an exclude limits its ports",
        }
    }
}

/// The targets the scope's include rules name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScopeTargets {
    /// Names, addresses and CIDR blocks, in rule order, without repeats.
    pub targets: Vec<String>,
    /// Rules that gave no target (their host spec), and why.
    pub skipped: Vec<(String, SkipReason)>,
    /// Enabled include rules (0: the form says to add scope first).
    pub includes: usize,
}

/// The targets of `scope`'s enabled include rules (see the module docs).
pub fn scope_targets(scope: &Scope) -> ScopeTargets {
    let mut out = ScopeTargets::default();
    let mut v6: Vec<String> = Vec::new();
    for rule in scope.include.iter().filter(|r| r.enabled) {
        out.includes += 1;
        let (text, is_v6) = match &rule.host {
            // Path-only (or port-only) rules name no host.
            HostMatcher::Any => continue,
            HostMatcher::Wildcard(_) | HostMatcher::Regex(_) => {
                out.skipped
                    .push((rule.host.to_string(), SkipReason::Pattern));
                continue;
            }
            HostMatcher::Exact(name) => (name.clone(), false),
            HostMatcher::Ip(ip) => (ip.to_string(), ip.is_ipv6()),
            HostMatcher::Cidr(net) => (net.to_string(), net.addr().is_ipv6()),
        };
        if out.targets.contains(&text) || v6.contains(&text) {
            continue;
        }
        let status = scope.target_status(&text);
        if status == ScopeStatus::OutOfScope {
            // Named by an include, yet not wholly in scope: an exclude
            // limited to a port or protocol meets it (QA-311).
            out.skipped.push((text, SkipReason::Limited));
            continue;
        }
        if status == ScopeStatus::Excluded {
            // A block excluded whole, or one with an excluded address in it.
            let whole = scope
                .exclude
                .iter()
                .any(|r| r.enabled && r.host == rule.host && r.is_host_wide());
            let why = match rule.host {
                HostMatcher::Cidr(_) if !whole => SkipReason::PartlyExcluded,
                _ => SkipReason::Excluded,
            };
            out.skipped.push((text, why));
            continue;
        }
        if is_v6 {
            v6.push(text);
        } else {
            out.targets.push(text);
        }
    }
    let any_v4 = out.targets.iter().any(|t| {
        t.split('/')
            .next()
            .is_some_and(|a| a.parse::<IpAddr>().is_ok())
    });
    if any_v4 {
        out.skipped
            .extend(v6.into_iter().map(|t| (t, SkipReason::OtherFamily)));
    } else {
        out.targets.extend(v6);
    }
    out
}

/// What "Rescan host" scans: `host`'s IPv4 addresses, else its IPv6 ones,
/// else the name tools target ([`super::target_name`]); empty when it has
/// none.
pub fn host_targets(host: &Host) -> Vec<String> {
    let v4: Vec<String> = host
        .addresses
        .iter()
        .filter(|a| a.is_ipv4())
        .map(ToString::to_string)
        .collect();
    if !v4.is_empty() {
        return v4;
    }
    let v6: Vec<String> = host.addresses.iter().map(ToString::to_string).collect();
    if !v6.is_empty() {
        return v6;
    }
    super::target_name(host).into_iter().collect()
}

/// A typed target list split into targets (spaces and commas separate).
pub fn split_targets(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .collect()
}

/// Why a scan cannot run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanBlocked {
    /// No target given.
    NoTarget,
    /// A target nmap cannot be given safely, or a mix it refuses (the
    /// adapter's reason).
    Invalid(String),
    /// The scope excludes these hosts: never runs.
    Excluded(Vec<String>),
}

impl std::fmt::Display for ScanBlocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoTarget => f.write_str("type a target"),
            Self::Invalid(why) => f.write_str(why),
            Self::Excluded(hosts) => {
                write!(
                    f,
                    "{} is excluded from scope · will not run",
                    hosts.join(", ")
                )
            }
        }
    }
}

/// A scan ready to confirm: the job to submit and the verdict on its
/// targets.
#[derive(Debug, Clone)]
pub struct PreparedScan {
    /// The job (its scope verdict set, no override yet).
    pub request: JobRequest,
    /// The combined verdict of the targets' hosts.
    pub decision: Decision,
    /// Hosts that are not in scope (the confirm names them).
    pub out_of_scope: Vec<String>,
}

/// Builds `profile`'s scan of `targets` (validated as the Tools form
/// does), with `program` the nmap binary found (else `nmap` on PATH), and
/// checks every host with `policy`. Nothing runs.
pub fn prepare_scan(
    profile: &ScanProfile,
    targets: &[String],
    program: Option<PathBuf>,
    policy: &dyn TargetPolicy,
) -> Result<PreparedScan, ScanBlocked> {
    prepare_scan_with(profile, None, targets, program, policy)
}

/// [`prepare_scan`] with `args` (literal nmap arguments, checked by the
/// nmap form's edit rules: [`super::FormRun::literal`]) instead of the
/// profile's (PT-G2.3, the typed Edit command of "Scan with nmap…").
pub fn prepare_scan_with(
    profile: &ScanProfile,
    args: Option<Vec<String>>,
    targets: &[String],
    program: Option<PathBuf>,
    policy: &dyn TargetPolicy,
) -> Result<PreparedScan, ScanBlocked> {
    if targets.is_empty() {
        return Err(ScanBlocked::NoTarget);
    }
    let target = ToolTarget::many(targets).map_err(|e| ScanBlocked::Invalid(e.to_string()))?;
    let opts = ToolOptions {
        binary_path: program,
        args: Some(args.unwrap_or_else(|| profile.args_vec())),
        output_file: Some(crate::jobs::OUTPUT_FILE.into()),
        ..ToolOptions::default()
    };
    let prepared = ToolRunner::default()
        .prepare(&Nmap, &target, &opts, policy)
        .map_err(|e| ScanBlocked::Invalid(e.to_string()))?;
    let denied: Vec<String> = prepared
        .host_decisions()
        .iter()
        .filter(|(_, d)| *d == Decision::Denied)
        .map(|(h, _)| h.clone())
        .collect();
    if prepared.decision() == Decision::Denied {
        return Err(ScanBlocked::Excluded(if denied.is_empty() {
            target.hosts().to_vec()
        } else {
            denied
        }));
    }
    let out_of_scope = prepared
        .host_decisions()
        .iter()
        .filter(|(_, d)| *d != Decision::Allowed)
        .map(|(h, _)| h.clone())
        .collect();
    let hosts = target.hosts().to_vec();
    let mut meta = JobMeta::new(
        profile.id,
        profile.label(),
        target.values().join(" "),
        hosts,
        JobScope {
            decision: prepared.decision(),
            overridden: None,
        },
    );
    meta.parser = Some(Arc::new(Nmap) as Arc<dyn Tool>);
    Ok(PreparedScan {
        request: JobRequest::new(prepared.spec().clone(), meta),
        decision: prepared.decision(),
        out_of_scope,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;
    use crate::scope::ScopeRule;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|a| (*a).to_owned()).collect()
    }

    fn profile(id: &str) -> &'static ScanProfile {
        ScanProfile::by_id(id).unwrap()
    }

    fn rule(spec: &str) -> ScopeRule {
        ScopeRule::host(spec).unwrap()
    }

    #[test]
    fn profiles_have_the_documented_arguments() {
        let got: Vec<(&str, String, bool)> = SCAN_PROFILES
            .iter()
            .map(|p| (p.name, p.args_text().to_owned(), p.needs_root))
            .collect();
        assert_eq!(
            got,
            [
                (
                    "Quick (top 1000)",
                    "-sV -T4 --top-ports 1000".to_owned(),
                    false
                ),
                ("All TCP ports", "-p- -sV -T4".to_owned(), false),
                ("Scripts + versions", "-sC -sV".to_owned(), false),
                ("UDP top 100 (root)", "-sU --top-ports 100".to_owned(), true),
            ]
        );
        assert!(SCAN_PROFILES
            .iter()
            .all(|p| p.class != ActionClass::Intrusive));
        assert!(SCAN_PROFILES.iter().all(|p| p.shown == p.args.join(" ")));
        // Quick is the Tools form's nmap default.
        assert_eq!(
            profile("nmap.scan.quick").args,
            crate::tools::NMAP_DEFAULT_ARGS
        );
    }

    #[test]
    fn profile_argv_is_args_then_xml_to_the_file_then_targets() {
        let scan = prepare_scan(
            profile("nmap.scan.all_tcp"),
            &s(&["10.0.0.0/24", "app.test"]),
            Some(PathBuf::from("/usr/bin/nmap")),
            &crate::tools::AlwaysAllow,
        )
        .unwrap();
        let spec = &scan.request.spec;
        assert_eq!(spec.program, PathBuf::from("/usr/bin/nmap"));
        assert_eq!(
            spec.args,
            s(&[
                "-p-",
                "-sV",
                "-T4",
                "--stats-every",
                "2s",
                "-oX",
                "{output_file}",
                "10.0.0.0/24",
                "app.test"
            ])
        );
        assert_eq!(scan.decision, Decision::Allowed);
        assert_eq!(scan.request.meta.action_id, "nmap.scan.all_tcp");
        assert_eq!(scan.request.meta.label, "nmap: All TCP ports");
        assert_eq!(scan.request.meta.target, "10.0.0.0/24 app.test");
        // The parser is the nmap adapter: the job manager imports it (L1).
        assert_eq!(scan.request.tool_id(), "nmap");
        for p in &SCAN_PROFILES {
            let scan =
                prepare_scan(p, &s(&["192.0.2.1"]), None, &crate::tools::AlwaysAllow).unwrap();
            let mut want = p.args_vec();
            want.extend(s(&[
                "-v",
                "--stats-every",
                "2s",
                "-oX",
                "{output_file}",
                "192.0.2.1",
            ]));
            assert_eq!(scan.request.spec.args, want, "{}", p.name);
            assert_eq!(scan.request.spec.program, PathBuf::from("nmap"));
        }
        // IPv6 gets nmap's -6 first.
        let scan = prepare_scan(
            profile("nmap.scan.quick"),
            &s(&["2001:db8::1"]),
            None,
            &crate::tools::AlwaysAllow,
        )
        .unwrap();
        assert_eq!(
            scan.request.spec.args.first().map(String::as_str),
            Some("-6")
        );
    }

    #[test]
    fn targets_are_validated_and_gated_by_scope() {
        let quick = profile("nmap.scan.quick");
        assert_eq!(
            prepare_scan(quick, &[], None, &crate::tools::AlwaysAllow).unwrap_err(),
            ScanBlocked::NoTarget
        );
        for bad in ["-iL", "10.0.0.1-5", "a.test,b.test", "127.1"] {
            assert!(
                matches!(
                    prepare_scan(quick, &s(&[bad]), None, &crate::tools::AlwaysAllow),
                    Err(ScanBlocked::Invalid(_))
                ),
                "{bad}"
            );
        }
        let mixed = prepare_scan(
            quick,
            &s(&["10.0.0.1", "2001:db8::1"]),
            None,
            &crate::tools::AlwaysAllow,
        );
        assert!(
            matches!(&mixed, Err(ScanBlocked::Invalid(w)) if w.contains("separate runs")),
            "{mixed:?}"
        );
        let scope = Scope::new()
            .include(rule("10.0.0.0/24"))
            .exclude(rule("10.0.0.5"));
        let ok = prepare_scan(quick, &s(&["10.0.0.7"]), None, &scope).unwrap();
        assert_eq!(ok.decision, Decision::Allowed);
        assert!(ok.out_of_scope.is_empty());
        let out = prepare_scan(quick, &s(&["10.0.0.7", "198.51.100.1"]), None, &scope).unwrap();
        assert_eq!(out.decision, Decision::NeedsConfirmation);
        assert_eq!(out.out_of_scope, s(&["198.51.100.1"]));
        assert_eq!(out.request.meta.scope.decision, Decision::NeedsConfirmation);
        let denied = prepare_scan(quick, &s(&["10.0.0.0/24"]), None, &scope).unwrap_err();
        assert_eq!(denied, ScanBlocked::Excluded(s(&["10.0.0.0/24"])));
        assert_eq!(
            denied.to_string(),
            "10.0.0.0/24 is excluded from scope · will not run"
        );
    }

    #[test]
    fn scope_targets_take_hosts_and_cidrs_never_patterns_or_path_rules() {
        let path_only = ScopeRule {
            path: "/app".parse().unwrap(),
            ..ScopeRule::default()
        };
        let mut disabled = rule("203.0.113.9");
        disabled.enabled = false;
        let scope = Scope::new()
            .include(rule("10.0.0.0/24"))
            .include(rule("app.test"))
            .include(rule("*.corp.test"))
            .include(rule("re:^db[0-9]+\\.test$"))
            .include(path_only)
            .include(disabled)
            .include(rule("192.0.2.10"))
            .include(rule("192.0.2.10"))
            .include(rule("198.51.100.0/24"))
            .exclude(rule("198.51.100.7"));
        let t = scope_targets(&scope);
        assert_eq!(t.targets, s(&["10.0.0.0/24", "app.test", "192.0.2.10"]));
        assert_eq!(
            t.skipped,
            vec![
                ("*.corp.test".to_owned(), SkipReason::Pattern),
                ("re:^db[0-9]+\\.test$".to_owned(), SkipReason::Pattern),
                ("198.51.100.0/24".to_owned(), SkipReason::PartlyExcluded),
            ]
        );
        assert_eq!(t.includes, 8, "the disabled rule does not count");
        let whole = scope_targets(
            &Scope::new()
                .include(rule("10.1.0.0/16"))
                .exclude(rule("10.1.0.0/16")),
        );
        assert_eq!(
            whole.skipped,
            vec![("10.1.0.0/16".to_owned(), SkipReason::Excluded)]
        );
        // Every target passes the scope gate as it is.
        let scan = prepare_scan(profile("nmap.scan.quick"), &t.targets, None, &scope).unwrap();
        assert_eq!(scan.decision, Decision::Allowed);
    }

    #[test]
    fn scope_targets_empty_and_ipv6_cases() {
        let none = scope_targets(&Scope::new());
        assert_eq!(none, ScopeTargets::default());
        // Excludes alone add no target.
        let only_ex = scope_targets(&Scope::new().exclude(rule("10.0.0.1")));
        assert!(only_ex.targets.is_empty() && only_ex.includes == 0);
        // Patterns only: rules exist, but no target.
        let pats = scope_targets(&Scope::new().include(rule("*.a.test")));
        assert!(pats.targets.is_empty());
        assert_eq!(pats.includes, 1);
        // IPv6 next to IPv4: skipped; on its own: the target.
        let mixed = scope_targets(
            &Scope::new()
                .include(rule("2001:db8::/64"))
                .include(rule("10.0.0.1")),
        );
        assert_eq!(mixed.targets, s(&["10.0.0.1"]));
        assert_eq!(
            mixed.skipped,
            vec![("2001:db8::/64".to_owned(), SkipReason::OtherFamily)]
        );
        let v6 = scope_targets(
            &Scope::new()
                .include(rule("2001:db8::/64"))
                .include(rule("v6.test")),
        );
        assert_eq!(v6.targets, s(&["v6.test", "2001:db8::/64"]));
    }

    #[test]
    fn host_targets_prefer_ipv4_then_ipv6_then_the_name() {
        use crate::assets::{HostId, Hostname, HostnameSource};
        let mut h = Host {
            id: HostId(1),
            addresses: vec![
                "2001:db8::1".parse().unwrap(),
                "192.0.2.1".parse().unwrap(),
                "192.0.2.2".parse().unwrap(),
            ],
            mac: None,
            hostnames: vec![Hostname {
                name: "web.test".to_owned(),
                source: HostnameSource::User,
                validated: true,
            }],
            os: None,
            os_accuracy: None,
            os_cpe: Vec::new(),
            state: "up".to_owned(),
            scripts: Vec::new(),
            first_seen: std::time::UNIX_EPOCH,
            last_seen: std::time::UNIX_EPOCH,
            last_import: None,
            notes: String::new(),
        };
        assert_eq!(host_targets(&h), s(&["192.0.2.1", "192.0.2.2"]));
        h.addresses.retain(IpAddr::is_ipv6);
        assert_eq!(host_targets(&h), s(&["2001:db8::1"]));
        h.addresses.clear();
        assert_eq!(host_targets(&h), s(&["web.test"]));
        h.hostnames.clear();
        assert!(host_targets(&h).is_empty());
    }

    #[test]
    fn typed_targets_split_on_spaces_and_commas() {
        assert_eq!(
            split_targets(" 10.0.0.1, app.test\t10.0.0.0/30 ,,"),
            s(&["10.0.0.1", "app.test", "10.0.0.0/30"])
        );
        assert!(split_targets("  ").is_empty());
    }

    /// PT-G2.3: an edited scan's warnings follow its arguments, and its
    /// command is the adapter's with those arguments.
    #[test]
    fn edited_scans_warn_by_their_arguments() {
        assert!(args_slow(&["-sV", "-p-"]) && args_slow(&["-sU"]));
        assert!(!args_slow(&["-sV", "--top-ports", "1000"]));
        assert!(args_need_root(&["-O"]) && args_need_root(&["-sS", "-T4"]));
        assert!(!args_need_root(&["-sV", "-sT"]));
        for p in SCAN_PROFILES.iter() {
            assert_eq!(args_slow(p.args), p.is_slow(), "{}", p.name);
            assert_eq!(args_need_root(p.args), p.needs_root, "{}", p.name);
        }
        let quick = &SCAN_PROFILES[0];
        let args: Vec<String> = ["-sV", "-O", "-T4"].map(str::to_owned).to_vec();
        let s = prepare_scan_with(
            quick,
            Some(args),
            &["192.0.2.1".to_owned()],
            None,
            &crate::tools::AlwaysAllow,
        )
        .unwrap();
        assert_eq!(
            s.request.spec.args,
            [
                "-sV",
                "-O",
                "-T4",
                "-v",
                "--stats-every",
                "2s",
                "-oX",
                "{output_file}",
                "192.0.2.1"
            ]
        );
        assert!(size_warning_for("x", true, &["10.0.0.0/8".to_owned()])
            .is_some_and(|l| l.contains("x probes many ports")));
    }

    /// `-sC` runs in the built-in `Scripts + versions` profile, and stays
    /// refused in an edit of anything that does not name it.
    #[test]
    fn default_scripts_are_allowed_for_the_built_in_profile_only() {
        let scripts = profile("nmap.scan.default_scripts");
        assert_eq!(scripts.edit_refused(&scripts.args_vec()), None);
        // An edit of that profile keeping -sC (and adding a timing flag).
        assert_eq!(scripts.edit_refused(&s(&["-sC", "-sV", "-T4"])), None);
        // -sC (or -sCV, or --script default) added to another profile.
        let quick = profile("nmap.scan.quick");
        for edit in [
            s(&["-sC", "-sV", "-T4", "--top-ports", "1000"]),
            s(&["-sCV", "-T4", "--top-ports", "1000"]),
            s(&["-sV", "--script", "default", "--top-ports", "1000"]),
        ] {
            let why = quick.edit_refused(&edit).unwrap_or_default();
            assert!(
                why.contains("not allowed") || why.contains("category"),
                "{edit:?}: {why}"
            );
        }
        // An edit of a service action adding -sC is refused; a definition
        // naming it keeps it.
        let reg = super::super::ActionRegistry::builtin().unwrap();
        let ssh = reg.get("ssh.nmap.enum").unwrap();
        let mut args = ssh.args_text();
        args.insert(0, "-sC".to_owned());
        let err = ssh.with_args(&args).unwrap_err();
        assert!(err.message.contains("default scripts"), "{}", err.message);
        let defs = super::super::parse_actions(
            r#"
            [[actions]]
            id = "my.nmap.default"
            label = "nmap: default scripts"
            tool = "nmap"
            class = "active"
            match = { any = true }
            args = ["-sC", "-sV", "-p", "{port}", "-oX", "-", "{ip}"]
            output = "nmap-xml"
            "#,
            super::super::ActionOrigin::User,
        )
        .unwrap();
        let def = defs.first().unwrap();
        let mut kept = def.args_text();
        kept.insert(0, "-T4".to_owned());
        assert!(def.with_args(&kept).is_ok());
    }

    /// Even the built-in `Scripts + versions` profile's edits keep the edit
    /// rules: no script pattern or category, no output file, no target list, no data
    /// directory (review of L9).
    #[test]
    fn profile_edits_still_refuse_files_and_other_scripts() {
        for p in &SCAN_PROFILES {
            for extra in [
                &["--script", "http-*"][..],
                &["--script=vuln"],
                &["--script", "default,vuln"],
                &["-oN", "/tmp/x"],
                &["-oA", "/tmp/x"],
                &["-iL", "/etc/hosts"],
                &["--datadir", "/tmp"],
                &["--resume", "/tmp/x"],
            ] {
                let mut args = p.args_vec();
                args.extend(extra.iter().map(|a| (*a).to_owned()));
                assert!(p.edit_refused(&args).is_some(), "{}: {extra:?}", p.name);
            }
        }
    }

    /// QA-311: an exclude limited to a port (or protocol) inside an
    /// include made the default target need a scope override; such a
    /// target is skipped and named, and what is left passes the gate.
    #[test]
    fn scope_targets_skip_targets_a_port_limited_exclude_meets() {
        let ssh = |spec: &str| {
            let mut r = rule(spec);
            r.port = "22".parse().unwrap();
            r
        };
        let scope = Scope::new()
            .include(rule("10.0.0.0/24"))
            .include(rule("app.test"))
            .include(rule("192.0.2.1"))
            .exclude(ssh("10.0.0.5"))
            .exclude(ssh("app.test"));
        let t = scope_targets(&scope);
        assert_eq!(t.targets, s(&["192.0.2.1"]));
        assert_eq!(
            t.skipped,
            vec![
                ("10.0.0.0/24".to_owned(), SkipReason::Limited),
                ("app.test".to_owned(), SkipReason::Limited),
            ]
        );
        assert_eq!(SkipReason::Limited.as_str(), "an exclude limits its ports");
        let scan = prepare_scan(profile("nmap.scan.quick"), &t.targets, None, &scope).unwrap();
        assert_eq!(scan.decision, Decision::Allowed);
        assert!(scan.out_of_scope.is_empty());
    }

    /// The typed-target edge cases of the review (QA L9): argv injection,
    /// nmap ranges and short forms, scoped IPv6, `-iL`-like file names
    /// and lists never reach nmap as anything but plain targets; supersets
    /// of an include and huge blocks need the recorded override.
    #[test]
    fn typed_targets_cannot_widen_the_scan_silently() {
        let quick = profile("nmap.scan.quick");
        let scope = Scope::new().include(rule("10.0.0.0/24"));
        for bad in [
            "-oN /tmp/x",
            "--script=http-title",
            "-iL",
            "10.0.0.1-255",
            "10.0.0.*",
            "10.0.0.1,2",
            "fe80::1%eth0",
            "[fe80::1%25eth0]",
            "0x0a.0.0.1",
            "10.1",
            "@targets.txt",
            "file:///etc/passwd",
        ] {
            assert!(
                matches!(
                    prepare_scan(quick, &split_targets(bad), None, &scope),
                    Err(ScanBlocked::Invalid(_))
                ),
                "{bad}"
            );
        }
        for wide in [
            "0.0.0.0/0",
            "::/0",
            "10.0.0.0/23",
            "10.0.0.0/8",
            "app.test/24",
        ] {
            let scan = prepare_scan(quick, &s(&[wide]), None, &scope).unwrap();
            assert_eq!(scan.decision, Decision::NeedsConfirmation, "{wide}");
            assert_eq!(scan.out_of_scope.len(), 1, "{wide}");
            assert_eq!(
                scan.request.spec.args.last().map(String::as_str),
                Some(wide)
            );
        }
        // A superset of an excluded address is refused outright.
        let ex = scope.clone().exclude(rule("10.0.0.5"));
        assert!(matches!(
            prepare_scan(quick, &s(&["10.0.0.0/16"]), None, &ex),
            Err(ScanBlocked::Excluded(_))
        ));
    }

    /// QA-310: an include rule with a path, port or protocol limit and no
    /// host names no host: `0.0.0.0/0`, `::/0`, any address or name stay
    /// out of scope for a scan; a bare `*` include still means everything.
    #[test]
    fn a_host_less_limited_include_puts_no_host_in_scope() {
        let quick = profile("nmap.scan.quick");
        let mut limited = Vec::new();
        for spec in ["path", "port", "protocol"] {
            let mut r = ScopeRule::default();
            match spec {
                "path" => r.path = "/app".parse().unwrap(),
                "port" => r.port = "443".parse().unwrap(),
                _ => r.protocol = crate::scope::Protocol::Https,
            }
            limited.push(r);
        }
        for r in limited {
            let scope = Scope::new().include(rule("app.test")).include(r.clone());
            for t in ["0.0.0.0/0", "::/0", "8.8.8.8", "evil.example", "10.0.0.0/8"] {
                let scan = prepare_scan(quick, &s(&[t]), None, &scope).unwrap();
                assert_eq!(scan.decision, Decision::NeedsConfirmation, "{r:?} {t}");
                assert_eq!(scan.out_of_scope, s(&[t]));
            }
            let named = prepare_scan(quick, &s(&["app.test"]), None, &scope).unwrap();
            assert_eq!(named.decision, Decision::Allowed);
        }
        // A bare `*` include: everything not excluded.
        let all = Scope::new().include(ScopeRule::default());
        let scan = prepare_scan(quick, &s(&["8.8.8.8", "10.0.0.0/8"]), None, &all).unwrap();
        assert_eq!(scan.decision, Decision::Allowed);
    }

    #[test]
    fn large_ranges_are_counted_and_warned_about() {
        assert_eq!(
            address_count(&s(&["10.0.0.0/8", "a.test", "10.0.0.1"])),
            16_777_218
        );
        assert_eq!(address_count(&s(&["::/0"])), u128::MAX);
        assert_eq!(address_count(&s(&["2001:db8::/120"])), 256);
        assert_eq!(grouped(16_777_216), "16 777 216");
        assert_eq!(grouped(4096), "4 096");
        let quick = profile("nmap.scan.quick");
        let all = profile("nmap.scan.all_tcp");
        assert_eq!(
            size_warning(quick, &s(&["10.0.0.0/20"])),
            None,
            "4096 is fine"
        );
        assert_eq!(
            size_warning(quick, &s(&["10.0.0.0/8"])).unwrap(),
            "! Large scan: 10.0.0.0/8 · 16 777 216 addresses"
        );
        let slow = size_warning(all, &s(&["10.0.0.0/19"])).unwrap();
        assert!(
            slow.contains("8 192 addresses · All TCP ports probes many ports"),
            "{slow}"
        );
        assert!(size_warning(quick, &s(&["::/0"]))
            .unwrap()
            .contains("every IPv6 address"));
        assert!(all.is_slow() && profile("nmap.scan.udp_top100").is_slow() && !quick.is_slow());
    }

    /// QA-313: a port- or protocol-limited include is named in the confirm.
    #[test]
    fn limited_includes_are_named() {
        let mut port = rule("10.0.0.1");
        port.port = "443".parse().unwrap();
        let mut https = rule("app.test");
        https.protocol = crate::scope::Protocol::Https;
        let scope = Scope::new()
            .include(port)
            .include(https)
            .include(rule("10.0.0.2"));
        assert_eq!(
            include_limits(&scope, &s(&["10.0.0.1", "app.test", "10.0.0.2", "x.test"])),
            s(&[
                "10.0.0.1: the include is limited to port 443",
                "app.test: the include is limited to https only",
            ])
        );
        // An unlimited include for the same host: nothing to say.
        let both = scope.clone().include(rule("10.0.0.1"));
        assert!(include_limits(&both, &s(&["10.0.0.1"])).is_empty());
    }
}
