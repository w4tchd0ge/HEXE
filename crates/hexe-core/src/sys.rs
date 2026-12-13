//! Facts about the hexe process itself (the lens shell's stats bar).
//!
//! [`resident_bytes`] reads `/proc/self/statm`: a small file read, so call
//! it off the UI thread (the engine samples it on a background task).

/// hexe's resident memory in bytes: resident pages times the page size.
/// `None` off Linux or when the file cannot be read or parsed. Never
/// panics.
pub fn resident_bytes() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        let text = std::fs::read_to_string("/proc/self/statm").ok()?;
        let page = u64::try_from(rustix::param::page_size()).ok()?;
        parse_statm(&text, page)
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// The resident bytes of a `statm` line (`size resident shared …`, in
/// pages of `page` bytes).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parse_statm(text: &str, page: u64) -> Option<u64> {
    let resident: u64 = text.split_ascii_whitespace().nth(1)?.parse().ok()?;
    resident.checked_mul(page)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statm_reads_the_resident_pages() {
        assert_eq!(
            parse_statm("1000 250 30 1 0 400 0\n", 4096),
            Some(1_024_000)
        );
        assert_eq!(parse_statm("1000", 4096), None);
        assert_eq!(parse_statm("a b c", 4096), None);
        assert_eq!(parse_statm("1 18446744073709551615", 4096), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn this_process_has_resident_memory() {
        assert!(resident_bytes().is_some_and(|b| b > 0));
    }
}
