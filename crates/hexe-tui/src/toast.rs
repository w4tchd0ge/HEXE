//! Transient status-bar messages ("toasts").
//!
//! A toast replaces the quick-action hints in the status bar until it
//! expires. Only the newest toast is shown. Expiry drives the redraw timer:
//! the event loop sleeps until [`Toast::expires`] and no longer.

use std::time::{Duration, Instant};

/// How a toast is coloured, its glyph, and how long it stays. Ordered by
/// weight: a background toast never replaces a weightier one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ToastLevel {
    /// Neutral information.
    Info,
    /// Something worked.
    Success,
    /// Something needs attention.
    Warn,
    /// Something failed.
    Error,
}

impl ToastLevel {
    /// How long a toast of this level stays visible (shell spec §5:
    /// 4/4/6/8 s).
    pub fn duration(self) -> Duration {
        match self {
            ToastLevel::Info | ToastLevel::Success => Duration::from_secs(4),
            ToastLevel::Warn => Duration::from_secs(6),
            ToastLevel::Error => Duration::from_secs(8),
        }
    }

    /// The level glyph and its trailing space, drawn before the text so
    /// the level reads without colour (theme.md §5); Info has none.
    pub fn glyph(self) -> &'static str {
        match self {
            ToastLevel::Info => "",
            ToastLevel::Success => "✓ ",
            ToastLevel::Warn => "! ",
            ToastLevel::Error => "✗ ",
        }
    }
}

/// Most cells a toast takes, its level glyph included (shell.md §5).
pub const BUDGET: usize = 44;

/// How long a toast the user caused is left alone by a background one
/// (a job end, an import) of the same or a higher level (L2 UX 5).
pub const BACKGROUND_HOLD: Duration = Duration::from_millis(1500);

/// Whether a background toast of `level` may show at `now` over
/// `current` (`current_background`: that one is a background toast too).
///
/// It may when nothing shows; over another background toast when it is
/// not of a lower level (bursts coalesce: the newer summary replaces the
/// older); over any other toast only when that one is not of a higher
/// level and has shown for [`BACKGROUND_HOLD`]. Otherwise it waits.
pub fn background_may_show(
    current: Option<&Toast>,
    current_background: bool,
    level: ToastLevel,
    now: Instant,
) -> bool {
    match current.filter(|t| !t.is_expired(now)) {
        None => true,
        Some(t) if level < t.level => false,
        Some(_) if current_background => true,
        Some(t) => now >= t.shown_at() + BACKGROUND_HOLD,
    }
}

/// When a background toast of `level` that waits over `current` may
/// show ([`background_may_show`]); `None` when nothing is in its way.
pub fn background_due(
    current: Option<&Toast>,
    current_background: bool,
    level: ToastLevel,
) -> Option<Instant> {
    let t = current?;
    if level < t.level {
        Some(t.expires)
    } else if current_background {
        None
    } else {
        Some((t.shown_at() + BACKGROUND_HOLD).min(t.expires))
    }
}

/// `text`, then ` · {key} {verb}` (`In scope · shop.test · u undoes`)
/// when a key is given and the whole toast, glyph included, still fits
/// [`BUDGET`] cells; else `text` alone.
pub fn with_key(text: &str, level: ToastLevel, key: Option<&str>, verb: &str) -> String {
    use unicode_width::UnicodeWidthStr;
    let Some(key) = key else {
        return text.to_owned();
    };
    let full = format!("{text} · {key} {verb}");
    if level.glyph().width() + full.width() <= BUDGET {
        full
    } else {
        text.to_owned()
    }
}

/// The first of `texts` that fits [`BUDGET`] with ` · {key} {verb}`, else
/// the first that fits alone, else the last cut to fit with `…`. Empty
/// `texts`: an empty toast.
pub fn first_fit(texts: &[String], level: ToastLevel, key: Option<&str>, verb: &str) -> String {
    use unicode_width::UnicodeWidthStr;
    let room = BUDGET.saturating_sub(level.glyph().width());
    if let Some(key) = key {
        for t in texts {
            let full = format!("{t} · {key} {verb}");
            if full.width() <= room {
                return full;
            }
        }
    }
    if let Some(t) = texts.iter().find(|t| t.width() <= room) {
        return t.clone();
    }
    let Some(last) = texts.last() else {
        return String::new();
    };
    cut(last, room)
}

/// `text` cut to `room` cells, ending in `…`.
fn cut(text: &str, room: usize) -> String {
    use unicode_width::UnicodeWidthChar;
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = c.width().unwrap_or(0);
        if used + w + 1 > room {
            break;
        }
        used += w;
        out.push(c);
    }
    out.push('…');
    out
}

/// One status-bar message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    /// Text, one line.
    pub text: String,
    /// Severity.
    pub level: ToastLevel,
    /// When it disappears.
    pub expires: Instant,
    /// A toast that names where to go runs that action on a click
    /// (UX-02-03 #4: `Created F-1 · Alt+Shift+F goes there`).
    pub link: Option<crate::action::Action>,
}

/// The action a toast's text names a place by (`{findings.show} goes
/// there`, `{recast.switch_to} shows it`): the first placeholder followed
/// by one of the "go there" verbs (UX-02-03 #4).
pub fn link_of(text: &str) -> Option<crate::action::Action> {
    const VERBS: [&str; 3] = ["} goes there", "} shows it", "} watches results"];
    let end = VERBS.iter().filter_map(|v| text.find(v)).min()?;
    let start = text.get(..end)?.rfind('{')?;
    let id = text.get(start + 1..end)?;
    crate::action::Action::from_id(id)
}

impl Toast {
    /// A toast shown from `now` for its level's duration. Newlines are
    /// flattened so the status bar stays one row.
    pub fn new(text: impl Into<String>, level: ToastLevel, now: Instant) -> Self {
        let text: String = text.into();
        let text = if text.contains(['\n', '\r']) {
            text.replace(['\n', '\r'], " ")
        } else {
            text
        };
        Self {
            text,
            level,
            expires: now + level.duration(),
            link: None,
        }
    }

    /// When it was shown.
    pub fn shown_at(&self) -> Instant {
        self.expires
            .checked_sub(self.level.duration())
            .unwrap_or(self.expires)
    }

    /// True once `now` is at or past the expiry time.
    pub fn is_expired(&self, now: Instant) -> bool {
        now >= self.expires
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_toasts_wait_for_weightier_or_fresh_ones() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let info = Toast::new("copied", ToastLevel::Info, t0);
        let warn = Toast::new("careful", ToastLevel::Warn, t0);
        // Nothing showing: at once.
        assert!(background_may_show(None, false, ToastLevel::Info, t0));
        // A fresh toast the user caused: wait out the hold.
        assert!(!background_may_show(
            Some(&info),
            false,
            ToastLevel::Success,
            t0 + ms(1000)
        ));
        assert!(background_may_show(
            Some(&info),
            false,
            ToastLevel::Success,
            t0 + ms(1500)
        ));
        assert_eq!(
            background_due(Some(&info), false, ToastLevel::Success),
            Some(t0 + ms(1500))
        );
        // A weightier one: until it expires.
        assert!(!background_may_show(
            Some(&warn),
            false,
            ToastLevel::Success,
            t0 + ms(5000)
        ));
        assert!(background_may_show(
            Some(&warn),
            false,
            ToastLevel::Success,
            t0 + ms(6000)
        ));
        assert_eq!(
            background_due(Some(&warn), false, ToastLevel::Success),
            Some(warn.expires)
        );
        // Another background toast: replaced at once unless weightier.
        assert!(background_may_show(Some(&info), true, ToastLevel::Info, t0));
        assert!(background_may_show(Some(&warn), true, ToastLevel::Warn, t0));
        assert!(!background_may_show(
            Some(&warn),
            true,
            ToastLevel::Success,
            t0
        ));
        assert_eq!(background_due(Some(&info), true, ToastLevel::Info), None);
    }

    #[test]
    fn toasts_expire_after_their_level_duration() {
        let now = Instant::now();
        let t = Toast::new("hi", ToastLevel::Info, now);
        assert!(!t.is_expired(now));
        assert!(!t.is_expired(now + Duration::from_millis(3999)));
        assert!(t.is_expired(now + Duration::from_secs(4)));
        let w = Toast::new("hm", ToastLevel::Warn, now);
        assert_eq!(w.expires, now + Duration::from_secs(6));
        let e = Toast::new("bad", ToastLevel::Error, now);
        assert_eq!(e.expires, now + Duration::from_secs(8));
    }

    #[test]
    fn levels_have_distinct_glyphs_except_info() {
        assert_eq!(ToastLevel::Info.glyph(), "");
        assert_eq!(ToastLevel::Success.glyph(), "✓ ");
        assert_eq!(ToastLevel::Warn.glyph(), "! ");
        assert_eq!(ToastLevel::Error.glyph(), "✗ ");
    }

    #[test]
    fn a_key_suffix_is_added_only_when_it_fits() {
        let ok = ToastLevel::Success;
        assert_eq!(
            with_key("In scope · a", ok, Some("u"), "undoes"),
            "In scope · a · u undoes"
        );
        assert_eq!(with_key("In scope · a", ok, None, "undoes"), "In scope · a");
        let long = "x".repeat(BUDGET - 2 - 11);
        assert_eq!(
            with_key(&long, ok, Some("u"), "undoes"),
            format!("{long} · u undoes"),
            "exactly 44 cells with the glyph"
        );
        let longer = format!("{long}x");
        assert_eq!(with_key(&longer, ok, Some("u"), "undoes"), longer);
    }

    #[test]
    fn first_fit_prefers_a_shorter_name_with_the_key() {
        let ok = ToastLevel::Success;
        let texts = [
            "ffuf: common paths done · 37 URLs".to_owned(),
            "ffuf done · 37 URLs".to_owned(),
        ];
        assert_eq!(
            first_fit(&texts, ok, Some("M-Sh-J"), "shows it"),
            "ffuf done · 37 URLs · M-Sh-J shows it"
        );
        // No key (unbound, or already there): the full name.
        assert_eq!(first_fit(&texts, ok, None, "shows it"), texts[0]);
        // A key too long for either: the first that fits alone.
        assert_eq!(
            first_fit(&texts, ok, Some(&"k".repeat(30)), "shows it"),
            texts[0]
        );
        // Nothing fits: the last, cut within the budget.
        let long = ["x".repeat(60), "y".repeat(50)];
        let t = first_fit(&long, ToastLevel::Warn, None, "shows it");
        assert_eq!(t, format!("{}…", "y".repeat(41)));
        assert_eq!(first_fit(&[], ok, None, "x"), "");
    }

    #[test]
    fn toasts_are_one_line() {
        let t = Toast::new("a\nb\r\nc", ToastLevel::Warn, Instant::now());
        assert_eq!(t.text, "a b  c");
    }
}
