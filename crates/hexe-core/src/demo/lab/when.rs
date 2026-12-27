//! Fixed dates for the made-up data: civil time to the epoch and to the
//! forms the tools print. All UTC.

use std::time::{Duration, SystemTime};

/// A minute of the example's calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];

impl Stamp {
    /// `2026-11-16` and `09:30`.
    pub fn parse(date: &str, time: &str) -> Option<Self> {
        let mut d = date.split('-').map(|n| n.parse::<i64>().ok());
        let (h, m) = time.split_once(':')?;
        let out = Self {
            year: d.next()??,
            month: d.next()??,
            day: d.next()??,
            hour: h.parse().ok()?,
            minute: m.parse().ok()?,
        };
        let ok = (1970..=2100).contains(&out.year)
            && (1..=12).contains(&out.month)
            && (1..=31).contains(&out.day)
            && (0..24).contains(&out.hour)
            && (0..60).contains(&out.minute);
        ok.then_some(out)
    }

    /// Days since 1970-01-01.
    fn days(self) -> i64 {
        let y = if self.month <= 2 {
            self.year - 1
        } else {
            self.year
        };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let doy = (153 * ((self.month + 9) % 12) + 2) / 5 + self.day - 1;
        era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
    }

    /// Seconds since the epoch.
    pub fn unix(self) -> i64 {
        self.days() * 86_400 + self.hour * 3_600 + self.minute * 60
    }

    /// As a [`SystemTime`].
    pub fn time(self) -> SystemTime {
        SystemTime::UNIX_EPOCH + Duration::from_secs(self.unix().unsigned_abs())
    }

    fn month_name(self) -> &'static str {
        usize::try_from(self.month - 1)
            .ok()
            .and_then(|m| MONTHS.get(m))
            .copied()
            .unwrap_or("Jan")
    }

    /// C's `ctime`: `Mon Nov 16 09:30:00 2026`.
    pub fn ctime(self) -> String {
        let day = usize::try_from(self.days().rem_euclid(7)).unwrap_or(0);
        format!(
            "{} {} {:>2} {:02}:{:02}:00 {}",
            DAYS.get(day).copied().unwrap_or("Thu"),
            self.month_name(),
            self.day,
            self.hour,
            self.minute,
            self.year
        )
    }

    /// `ls -l`'s: `Nov 16  2026`.
    pub fn ls(self) -> String {
        format!("{} {:>2}  {}", self.month_name(), self.day, self.year)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn dates_match_the_calendar() {
        let s = Stamp::parse("2026-11-16", "09:30").unwrap();
        assert_eq!(s.unix(), 1_794_821_400);
        assert_eq!(s.ctime(), "Mon Nov 16 09:30:00 2026");
        assert_eq!(s.ls(), "Nov 16  2026");
        assert_eq!(Stamp::parse("1970-01-01", "00:00").unwrap().unix(), 0);
        assert!(Stamp::parse("2026-13-01", "00:00").is_none());
    }
}
