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
//! it differently still shows its last line.

use std::time::Duration;

use super::model::Stream;

/// Most often a job's live line is announced.
pub const LIVE_INTERVAL: Duration = Duration::from_millis(250);
/// Most characters of a live line kept.
pub const LIVE_MAX_CHARS: usize = 512;

/// How far a tool says it is (parsed from its progress line).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JobProgress {
    /// Requests (or items) done.
    pub done: u64,
    /// Of this many.
    pub total: u64,
    /// Rate the tool reports, per second.
    pub rate: Option<u64>,
    /// Run time the tool reports.
    pub elapsed: Option<Duration>,
    /// Errors the tool counted.
    pub errors: Option<u64>,
}

impl JobProgress {
    /// Time left at the reported rate (`None` without a rate, or once
    /// done).
    pub fn eta(&self) -> Option<Duration> {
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
/// Anything else: `None`.
pub fn parse_progress(line: &str) -> Option<JobProgress> {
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
}
