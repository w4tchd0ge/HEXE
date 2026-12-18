//! The overflow window of a strip of tabs (Recast's tab strip on the
//! context line): which tabs fit, always containing the active one, and
//! whether the `‹` / `›` markers are drawn.

/// Cells reserved on each side for an overflow marker (`‹ ` / ` ›`).
const MARKER: u16 = 2;

/// Which tabs are visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Strip {
    /// First visible tab.
    pub first: usize,
    /// Last visible tab (inclusive).
    pub last: usize,
    /// True when the strip is scrolled (markers are drawn).
    pub overflow: bool,
}

/// Picks the visible window of tabs with `widths` (label cells, already
/// padded; no gap between tabs) in `avail` cells, always containing
/// `active`. Grows alternately left and right of the active tab.
pub fn strip(widths: &[u16], active: usize, avail: u16) -> Strip {
    let n = widths.len();
    if n == 0 {
        return Strip {
            first: 0,
            last: 0,
            overflow: false,
        };
    }
    let active = active.min(n - 1);
    let total: u32 = widths.iter().map(|w| u32::from(*w)).sum::<u32>();
    if total <= u32::from(avail) {
        return Strip {
            first: 0,
            last: n - 1,
            overflow: false,
        };
    }
    let room = u32::from(avail.saturating_sub(2 * MARKER));
    let (mut first, mut last) = (active, active);
    let mut used = u32::from(widths.get(active).copied().unwrap_or(0));
    loop {
        let mut grew = false;
        if first > 0 {
            let w = u32::from(widths.get(first - 1).copied().unwrap_or(0));
            if used + w <= room {
                first -= 1;
                used += w;
                grew = true;
            }
        }
        if last + 1 < n {
            let w = u32::from(widths.get(last + 1).copied().unwrap_or(0));
            if used + w <= room {
                last += 1;
                used += w;
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    Strip {
        first,
        last,
        overflow: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_fits_without_markers() {
        let s = strip(&[5, 5, 5], 1, 15);
        assert_eq!(
            s,
            Strip {
                first: 0,
                last: 2,
                overflow: false
            }
        );
    }

    #[test]
    fn overflow_keeps_the_active_tab_visible() {
        let widths = [10u16; 13];
        for active in 0..13 {
            let s = strip(&widths, active, 40);
            assert!(s.overflow);
            assert!(s.first <= active && active <= s.last, "{active}: {s:?}");
            let used: u16 = (s.first..=s.last).map(|i| widths[i]).sum::<u16>();
            assert!(used <= 40 - 2 * MARKER, "{active}: {s:?}");
        }
        // Grows on both sides of a middle tab.
        let s = strip(&widths, 6, 40);
        assert!(s.first < 6 && s.last > 6, "{s:?}");
    }

    #[test]
    fn one_cell_short_overflows() {
        assert!(!strip(&[5, 5, 5], 1, 15).overflow);
        assert!(strip(&[5, 5, 5], 1, 14).overflow);
    }

    #[test]
    fn degenerate_inputs_do_not_panic() {
        assert!(!strip(&[], 0, 10).overflow);
        let s = strip(&[50], 0, 10);
        assert_eq!((s.first, s.last), (0, 0));
        let s = strip(&[50, 50], 7, 0);
        assert_eq!((s.first, s.last), (1, 1));
        let _ = strip(&[u16::MAX; 20], 3, u16::MAX);
    }
}
