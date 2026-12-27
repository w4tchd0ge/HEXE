//! Shared duration parse/label for form fields that hold a millisecond value
//! — Ritual and Scanner send pacing (RT1), timeouts, retry delays — so every
//! such field reads, renders and validates a duration the **same** way,
//! wherever it lives (CLAUDE.md rule 12: behaviour belongs to the kind of
//! field, not the feature). Ritual's options form and the Scanner's rerun form
//! both build their Delay/Jitter rows from here.

use std::time::Duration;

/// Parses a duration typed in milliseconds (`250`, `250 ms`, `2 s`).
pub fn parse_ms(text: &str) -> Result<Duration, String> {
    let t = text.trim().to_ascii_lowercase();
    let (num, mult) = if let Some(n) = t.strip_suffix("ms") {
        (n.trim(), 1)
    } else if let Some(n) = t.strip_suffix('s') {
        (n.trim(), 1000)
    } else {
        (t.as_str(), 1)
    };
    let n: u64 = num
        .parse()
        .map_err(|_| format!("Not a number of milliseconds: {}", text.trim()))?;
    n.checked_mul(mult)
        .map(Duration::from_millis)
        .ok_or_else(|| "Too long".to_owned())
}

/// A duration as `250 ms` or `30 s`.
pub fn ms_label(d: Duration) -> String {
    let ms = d.as_millis();
    if ms >= 1000 && ms.is_multiple_of(1000) {
        format!("{} s", ms / 1000)
    } else {
        format!("{ms} ms")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_label_round_trip() {
        assert_eq!(parse_ms("250"), Ok(Duration::from_millis(250)));
        assert_eq!(parse_ms("2 s"), Ok(Duration::from_secs(2)));
        assert_eq!(parse_ms(" 40ms "), Ok(Duration::from_millis(40)));
        assert!(parse_ms("soon").is_err());
        assert!(parse_ms(&format!("{}s", u64::MAX)).is_err());
        assert_eq!(ms_label(Duration::from_secs(30)), "30 s");
        assert_eq!(ms_label(Duration::from_millis(1500)), "1500 ms");
    }
}
