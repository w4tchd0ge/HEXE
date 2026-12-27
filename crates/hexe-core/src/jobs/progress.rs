//! A running job's live line and progress (L2).
//!
//! A tool that redraws one line in place (ffuf's `:: Progress: …`) never
//! ends it with `\n`, so it is not an output line yet. The runner hands
//! it over as it changes; the manager cleans it (CSI sequences out,
//! secrets masked, capped) and announces it as
//! [`JobEvent::Live`](super::JobEvent::Live), at most every
//! [`LIVE_INTERVAL`]. When the
//! line looks like ffuf's progress it is also parsed ([`parse_progress`]);
//! any other format is just the line, so a tool or a version that words
//! it differently still shows its last line. nmap (`--stats-every`) ends its
//! progress lines (`SYN Stealth Scan Timing: About 48.00% done; …`), so
//! output lines are read too; its percentage is of the phase it names, not
//! of the whole run ([`JobProgress::phase`]).

use std::time::Duration;

use super::model::Stream;

/// Most often a job's live line is announced.
pub const LIVE_INTERVAL: Duration = Duration::from_millis(250);
/// Most characters of a live line kept.
pub const LIVE_MAX_CHARS: usize = 512;

/// What part of an nmap run a percentage is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobPhase {
    /// Looking for hosts that answer.
    Hosts,
    /// Resolving names.
    Names,
    /// Probing ports.
    Ports,
    /// Asking open ports what they run.
    Services,
    /// Running scripts.
    Scripts,
    /// Anything else nmap names.
    Other,
}

impl JobPhase {
    /// The phase of nmap's name for it (`Service scan`, `NSE`).
    fn of(name: &str) -> Self {
        if name.contains("Ping Scan") {
            Self::Hosts
        } else if name.contains("DNS resolution") {
            Self::Names
        } else if name.eq_ignore_ascii_case("service scan") {
            Self::Services
        } else if name == "NSE" {
            Self::Scripts
        } else if name.ends_with("Scan") {
            Self::Ports
        } else {
            Self::Other
        }
    }

    /// In a few words, for the reader.
    pub fn label(self) -> &'static str {
        match self {
            Self::Hosts => "finding hosts",
            Self::Names => "host names",
            Self::Ports => "ports",
            Self::Services => "service versions",
            Self::Scripts => "scripts",
            Self::Other => "working",
        }
    }
}

/// How far a tool says it is (parsed from its progress line).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JobProgress {
    /// Requests (or items) done; with a [`Self::phase`], hundredths of a
    /// percent of that phase.
    pub done: u64,
    /// Of this many.
    pub total: u64,
    /// What the numbers are about, for a tool that counts each phase of its
    /// run on its own (nmap); `None` when they are the whole run's.
    pub phase: Option<JobPhase>,
    /// Time the tool itself says is left.
    pub left: Option<Duration>,
    /// Rate the tool reports, per second.
    pub rate: Option<u64>,
    /// Run time the tool reports.
    pub elapsed: Option<Duration>,
    /// Errors the tool counted.
    pub errors: Option<u64>,
}

impl JobProgress {
    /// Whole percent done, 0 to 100.
    pub fn percent(&self) -> u8 {
        let pct = u128::from(self.done) * 100 / u128::from(self.total.max(1));
        u8::try_from(pct.min(100)).unwrap_or(100)
    }

    /// Time left: what the tool says, else at the reported rate (`None`
    /// without either, or once done).
    pub fn eta(&self) -> Option<Duration> {
        if self.left.is_some() {
            return self.left;
        }
        let rate = self.rate.filter(|r| *r > 0)?;
        let left = self.total.checked_sub(self.done).filter(|l| *l > 0)?;
        Some(Duration::from_secs(left.div_ceil(rate)))
    }
}

/// A running job's line in progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobLive {
    /// The stream it is written on.
    pub stream: Stream,
    /// The line as it shows now (cleaned, capped); `None` once it ended
    /// (it is then an output line).
    pub line: Option<String>,
    /// The last progress parsed from it; kept after the line ends, until
    /// the job does.
    pub progress: Option<JobProgress>,
}

/// The digits at the start of `s` as a number, and the rest.
fn number(s: &str) -> Option<(u64, &str)> {
    let s = s.trim_start();
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let n = s.get(..end)?.parse().ok()?;
    Some((n, s.get(end..).unwrap_or_default()))
}

/// `h:mm:ss`, `m:ss` or `s` as a duration.
fn clock(s: &str) -> Option<Duration> {
    let mut secs: u64 = 0;
    let mut parts = 0;
    for p in s.trim().split(':') {
        parts += 1;
        if parts > 3 || p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        secs = secs.checked_mul(60)?.checked_add(p.parse().ok()?)?;
    }
    Some(Duration::from_secs(secs))
}

/// ffuf's progress line, `:: Progress: [412/4614] :: Job [1/1] :: 38
/// req/sec :: Duration: [0:00:12] :: Errors: 0 ::`. Only `Progress: [x/y]`
/// is required; each other field is read if it is there and parses.
/// nmap's timing line is read too ([`parse_nmap`]). Anything else: `None`.
pub fn parse_progress(line: &str) -> Option<JobProgress> {
    parse_nmap(line).or_else(|| parse_ffuf(line))
}

/// nmap's `Service scan Timing: About 48.00% done; ETC: 14:03 (0:00:48
/// remaining)`: the phase, its percentage and, when it says so, the time
/// left. The line has to start with the phase, so a script's output (`| …`)
/// is never read as one.
fn parse_nmap(line: &str) -> Option<JobProgress> {
    let (phase, rest) = line.split_once(" Timing: About ")?;
    if phase.len() > 80 || !phase.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return None;
    }
    let (pct, rest) = rest.split_once('%')?;
    let rest = rest.strip_prefix(" done")?;
    let (whole, part) = pct.split_once('.').unwrap_or((pct, "0"));
    let digits = |s: &str| !s.is_empty() && s.len() <= 3 && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole) || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let hundredths: u64 = format!("{:0<2}", part.get(..2).unwrap_or(part))
        .parse()
        .ok()?;
    let done = whole.parse::<u64>().ok()? * 100 + hundredths;
    if done > 10_000 {
        return None;
    }
    let left = rest
        .split_once('(')
        .and_then(|(_, r)| r.split_once(" remaining)"))
        .and_then(|(t, _)| clock(t));
    Some(JobProgress {
        done,
        total: 10_000,
        phase: Some(JobPhase::of(phase)),
        left,
        rate: None,
        elapsed: None,
        errors: None,
    })
}

/// Whether nmap says a phase is over (`Completed Service scan at 14:03, …`):
/// its percentage no longer says anything.
pub(crate) fn ends_phase(line: &str) -> bool {
    line.starts_with("Completed ") && line.contains(" at ") && line.contains(" elapsed")
}

fn parse_ffuf(line: &str) -> Option<JobProgress> {
    let at = line.find("Progress: [")?;
    let rest = line.get(at + "Progress: [".len()..)?;
    let (done, rest) = number(rest)?;
    let rest = rest.strip_prefix('/')?;
    let (total, rest) = number(rest)?;
    rest.strip_prefix(']')?;
    if done > total {
        return None;
    }
    let rate = line.find(" req/sec").and_then(|end| {
        let head = line.get(..end)?;
        let start = head
            .rfind(|c: char| !c.is_ascii_digit())
            .map_or(0, |i| i + 1);
        head.get(start..)?.parse().ok()
    });
    let elapsed = line.find("Duration: [").and_then(|i| {
        let rest = line.get(i + "Duration: [".len()..)?;
        clock(rest.get(..rest.find(']')?)?)
    });
    let errors = line
        .find("Errors: ")
        .and_then(|i| number(line.get(i + "Errors: ".len()..)?))
        .map(|(n, _)| n);
    Some(JobProgress {
        done,
        total,
        phase: None,
        left: None,
        rate,
        elapsed,
        errors,
    })
}

/// `line` cut to [`LIVE_MAX_CHARS`] characters.
pub(crate) fn cap_live(mut line: String) -> String {
    if let Some((i, _)) = line.char_indices().nth(LIVE_MAX_CHARS) {
        line.truncate(i);
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ffuf_progress_parses() {
        let p = parse_progress(
            ":: Progress: [412/4614] :: Job [1/1] :: 38 req/sec :: Duration: [0:00:12] :: Errors: 3 ::",
        )
        .unwrap();
        assert_eq!(
            p,
            JobProgress {
                done: 412,
                total: 4614,
                phase: None,
                left: None,
                rate: Some(38),
                elapsed: Some(Duration::from_secs(12)),
                errors: Some(3),
            }
        );
        // 4202 left at 38/s.
        assert_eq!(p.eta(), Some(Duration::from_secs(111)));
        let h = parse_progress(":: Progress: [1/2] :: Duration: [1:02:03] ::").unwrap();
        assert_eq!(h.elapsed, Some(Duration::from_secs(3723)));
        assert_eq!((h.rate, h.errors, h.eta()), (None, None, None));
    }

    /// nmap's timing lines, as its documentation shows them.
    #[test]
    fn nmap_timing_parses_with_its_phase() {
        let p = parse_progress(
            "Service scan Timing: About 48.00% done; ETC: 14:03 (0:00:48 remaining)",
        )
        .unwrap();
        assert_eq!((p.percent(), p.phase), (48, Some(JobPhase::Services)));
        assert_eq!(p.eta(), Some(Duration::from_secs(48)));
        let phase = |l: &str| parse_progress(l).and_then(|p| p.phase);
        for (line, want) in [
            ("SYN Stealth Scan Timing: About 9.5% done", JobPhase::Ports),
            ("UDP Scan Timing: About 0.10% done", JobPhase::Ports),
            ("ARP Ping Scan Timing: About 1.00% done", JobPhase::Hosts),
            (
                "NSE Timing: About 99.30% done; ETC: 1:2 (x remaining)",
                JobPhase::Scripts,
            ),
            (
                "Parallel DNS resolution of 1 host. Timing: About 0.00% done",
                JobPhase::Names,
            ),
        ] {
            assert_eq!(phase(line), Some(want), "{line}");
        }
        assert_eq!(
            parse_progress("UDP Scan Timing: About 9.5% done")
                .unwrap()
                .done,
            950
        );
        for bad in [
            "| Service scan Timing: About 48.00% done",
            "Service scan Timing: About 101% done",
            "Service scan Timing: About -1% done",
            "Service scan Timing: About 9999999999999999999999% done",
            "Service scan Timing: About é.é% done",
            "Service scan Timing: About 4.é% done",
            "Service scan Timing: About 48%",
        ] {
            assert_eq!(parse_progress(bad), None, "{bad}");
        }
        assert!(ends_phase(
            "Completed Service scan at 14:03, 6.02s elapsed (1 service on 1 host)"
        ));
        assert!(!ends_phase("Completed"));
    }

    #[test]
    fn other_formats_are_not_progress() {
        for s in [
            "",
            "Starting Nmap 7.94",
            ":: Progress: [",
            ":: Progress: [12/]",
            ":: Progress: [x/9]",
            ":: Progress: [10/9]",
            ":: Progress: [99999999999999999999999/1]",
            "Progress: [1/2",
        ] {
            assert_eq!(parse_progress(s), None, "{s:?}");
        }
        // Fields that drifted are dropped, the count stays.
        let p = parse_progress("Progress: [3/9] :: fast req/sec :: Duration: [soon]").unwrap();
        assert_eq!((p.done, p.total, p.rate, p.elapsed), (3, 9, None, None));
        let done = parse_progress("Progress: [9/9] :: 5 req/sec").unwrap();
        assert_eq!(done.eta(), None);
    }

    #[test]
    fn the_live_line_is_capped_on_a_char_boundary() {
        assert_eq!(cap_live("é".repeat(600)).chars().count(), LIVE_MAX_CHARS);
        assert_eq!(cap_live("ab".into()), "ab");
    }

    proptest::proptest! {
        #[test]
        fn hostile_progress_never_panics(
            n in proptest::array::uniform7(proptest::prelude::any::<u64>()),
            junk in "\\PC{0,40}",
        ) {
            let [done, total, rate, h, m, s, errors] = n;
            let line = format!(
                "{junk}:: Progress: [{done}/{total}] :: Job [1/1] :: {rate} req/sec :: \
                 Duration: [{h}:{m}:{s}] :: Errors: {errors} ::{junk}"
            );
            let p = parse_progress(&line);
            // Junk that itself holds a progress line would be read first.
            if !junk.contains("Progress: [") {
                proptest::prop_assert_eq!(p.is_some(), done <= total);
            }
            if let Some(p) = p {
                proptest::prop_assert!(p.done <= p.total);
                let _ = p.eta();
            }
            let _ = parse_progress(&junk);
            let _ = parse_progress(&format!("Progress: [{junk}"));
        }
    }
}
