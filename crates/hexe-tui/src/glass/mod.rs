//! Hexglass on the TUI side (BX3, `docs/ux/hexglass.md` §3): the keys that
//! work in HEXE's browser, not in this window.
//!
//! - **`[browser]`** holds the four Chrome shortcuts ([`Shortcut`]), written
//!   into the extension's manifest at launch ([`shortcuts`]).
//! - **`[browser_menu]`** holds the HEXE menu's letters ([`Row`]), sent to
//!   the popup in `status.menu` ([`letters`]); the seven lens rows mirror
//!   `[go_menu]`.
//!
//! Both are **remote contexts**: no focus chain holds them, so the TUI never
//! resolves their keys, they cannot shadow `[global]` and `[global]` cannot
//! shadow them. Their actions ([`GlassCmd`]) are listed in help and the
//! palette but are not runnable here: running one says where it works
//! ([`not_here`]). The loader's lint ([`lint`]) keeps each key one Chrome or
//! the popup can take.

use serde_json::{json, Map, Value};

use crate::action::Category;
use crate::keymap::chord::Key;
use crate::keymap::{Context, KeyChord, Keymap, Mods};

#[cfg(test)]
mod tests;

/// A Chrome shortcut of Hexglass (`[browser]`, design §7.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shortcut {
    /// Open the HEXE menu (`_execute_action`).
    Menu,
    /// Intercept on/off (BX4: flips HEXE's one switch at once).
    Intercept,
    /// This page's request to Recast (BX5).
    Recast,
    /// Add this host to scope (BX4: the menu opens on its D9 choice).
    Scope,
}

impl Shortcut {
    /// Every shortcut, in manifest order (`extension::COMMANDS`).
    pub const ALL: [Shortcut; 4] = [
        Shortcut::Menu,
        Shortcut::Intercept,
        Shortcut::Recast,
        Shortcut::Scope,
    ];

    /// Keymap id, palette title, help title.
    fn meta(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Shortcut::Menu => ("glass.menu", "HEXE's browser › Menu", "Open the HEXE menu"),
            Shortcut::Intercept => (
                "glass.intercept",
                "HEXE's browser › Intercept on/off",
                "Intercept on/off",
            ),
            Shortcut::Recast => (
                "glass.recast",
                "HEXE's browser › Recast this page",
                "Recast this page",
            ),
            Shortcut::Scope => (
                "glass.scope",
                "HEXE's browser › Add host to scope",
                "Add this host to scope",
            ),
        }
    }

    /// The key in `status.menu.keys` (`menu`, `intercept`, …).
    pub fn wire(self) -> &'static str {
        match self {
            Shortcut::Menu => "menu",
            Shortcut::Intercept => "intercept",
            Shortcut::Recast => "recast",
            Shortcut::Scope => "scope",
        }
    }
}

/// A row of the HEXE menu (`[browser_menu]`, `docs/ux/hexglass.md` §1.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Row {
    /// Lenses › Traffic.
    Traffic,
    /// Lenses › Held.
    Held,
    /// Lenses › Map.
    Map,
    /// Lenses › Findings.
    Findings,
    /// Lenses › Signals.
    Signals,
    /// Lenses › Jobs.
    Jobs,
    /// Lenses › Apprentice.
    Apprentice,
    /// This page › Recast (BX5).
    Recast,
    /// This page › Ritual (BX5).
    Ritual,
    /// This page › Replay as… (BX9).
    Replay,
    /// This page › Save login as… (BX9).
    Login,
    /// This page › Tag… (BX9).
    Tag,
    /// This page › Intercept (BX4).
    Intercept,
    /// This page › Add to scope (BX4).
    Scope,
    /// This page › Capture state… (BX6).
    Capture,
    /// This page › Watch canaries (BX7).
    Watch,
    /// This page › Settings.
    Settings,
}

impl Row {
    /// Every row, in the popup's reading order (left column, then right).
    pub const ALL: [Row; 17] = [
        Row::Traffic,
        Row::Held,
        Row::Map,
        Row::Findings,
        Row::Signals,
        Row::Jobs,
        Row::Apprentice,
        Row::Recast,
        Row::Ritual,
        Row::Replay,
        Row::Login,
        Row::Tag,
        Row::Intercept,
        Row::Scope,
        Row::Capture,
        Row::Watch,
        Row::Settings,
    ];

    /// The id after `glass.row.` (also the key in `status.menu.letters`).
    pub fn wire(self) -> &'static str {
        match self {
            Row::Traffic => "traffic",
            Row::Held => "held",
            Row::Map => "map",
            Row::Findings => "findings",
            Row::Signals => "signals",
            Row::Jobs => "jobs",
            Row::Apprentice => "apprentice",
            Row::Recast => "recast",
            Row::Ritual => "ritual",
            Row::Replay => "replay",
            Row::Login => "login",
            Row::Tag => "tag",
            Row::Intercept => "intercept",
            Row::Scope => "scope",
            Row::Capture => "capture",
            Row::Watch => "watch",
            Row::Settings => "settings",
        }
    }

    /// The row's name in the popup (`Add to scope`).
    pub fn name(self) -> &'static str {
        match self {
            Row::Traffic => "Traffic",
            Row::Held => "Held",
            Row::Map => "Map",
            Row::Findings => "Findings",
            Row::Signals => "Signals",
            Row::Jobs => "Jobs",
            Row::Apprentice => "Apprentice",
            Row::Recast => "Recast",
            Row::Ritual => "Ritual",
            Row::Replay => "Replay as…",
            Row::Login => "Save login as…",
            Row::Tag => "Tag…",
            Row::Intercept => "Intercept",
            Row::Scope => "Add to scope",
            Row::Capture => "Capture state…",
            Row::Watch => "Watch canaries",
            Row::Settings => "Settings",
        }
    }

    /// Keymap id and palette title.
    fn meta(self) -> (&'static str, &'static str) {
        match self {
            Row::Traffic => ("glass.row.traffic", "HEXE's browser › Traffic"),
            Row::Held => ("glass.row.held", "HEXE's browser › Held"),
            Row::Map => ("glass.row.map", "HEXE's browser › Map"),
            Row::Findings => ("glass.row.findings", "HEXE's browser › Findings"),
            Row::Signals => ("glass.row.signals", "HEXE's browser › Signals"),
            Row::Jobs => ("glass.row.jobs", "HEXE's browser › Jobs"),
            Row::Apprentice => ("glass.row.apprentice", "HEXE's browser › Apprentice"),
            Row::Recast => ("glass.row.recast", "HEXE's browser › Recast"),
            Row::Ritual => ("glass.row.ritual", "HEXE's browser › Ritual"),
            Row::Replay => ("glass.row.replay", "HEXE's browser › Replay as…"),
            Row::Login => ("glass.row.login", "HEXE's browser › Save login as…"),
            Row::Tag => ("glass.row.tag", "HEXE's browser › Tag…"),
            Row::Intercept => ("glass.row.intercept", "HEXE's browser › Intercept"),
            Row::Scope => ("glass.row.scope", "HEXE's browser › Add to scope"),
            Row::Capture => ("glass.row.capture", "HEXE's browser › Capture state…"),
            Row::Watch => ("glass.row.watch", "HEXE's browser › Watch canaries"),
            Row::Settings => ("glass.row.settings", "HEXE's browser › Settings"),
        }
    }

    /// The lens a left-column row mirrors (its `[go_menu]` letter is the
    /// default here; the default table's test reads it).
    #[cfg(test)]
    pub fn lens(self) -> Option<crate::shell::lens::Lens> {
        use crate::shell::lens::Lens;
        Some(match self {
            Row::Traffic => Lens::Traffic,
            Row::Held => Lens::Held,
            Row::Map => Lens::Map,
            Row::Findings => Lens::Findings,
            Row::Signals => Lens::Signals,
            Row::Jobs => Lens::Jobs,
            Row::Apprentice => Lens::Apprentice,
            _ => return None,
        })
    }
}

/// A key of HEXE's browser, as an action so help, the palette and the
/// keymap list it with its live binding. Not runnable in the TUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GlassCmd {
    /// A Chrome shortcut (`[browser]`).
    Shortcut(Shortcut),
    /// A menu letter (`[browser_menu]`).
    Row(Row),
}

impl GlassCmd {
    /// Every command, in palette order.
    pub fn all() -> Vec<GlassCmd> {
        Shortcut::ALL
            .into_iter()
            .map(GlassCmd::Shortcut)
            .chain(Row::ALL.into_iter().map(GlassCmd::Row))
            .collect()
    }

    /// Keymap id, palette title and category (Proxy, as the other
    /// `browser.*` actions).
    pub fn meta(self) -> (&'static str, &'static str, Category) {
        let (id, title) = match self {
            GlassCmd::Shortcut(s) => {
                let (id, title, _) = s.meta();
                (id, title)
            }
            GlassCmd::Row(r) => r.meta(),
        };
        (id, title, Category::Proxy)
    }

    /// The context its key lives in.
    pub fn context(self) -> Context {
        match self {
            GlassCmd::Shortcut(_) => Context::Browser,
            GlassCmd::Row(_) => Context::BrowserMenu,
        }
    }
}

/// A shortcut's help title (`Open the HEXE menu`).
pub fn shortcut_title(s: Shortcut) -> &'static str {
    s.meta().2
}

/// The toast when a `glass.*` action is run in the TUI (§3.3): where its key
/// works. `{glass.menu@browser}` is filled by the caller.
pub fn not_here(menu_key: Option<&str>) -> String {
    match menu_key {
        Some(k) => format!("Press {k} inside HEXE's browser"),
        None => "Open the menu from HEXE's browser toolbar".to_owned(),
    }
}

/// The help section's note (§3.3).
pub const HELP_NOTE: &str =
    "These keys work in HEXE's browser, not in this window · everything is also a row of the menu";

/// `chord` in Chrome's suggested-key syntax (`Alt+G`), or why Chrome cannot
/// take it (`needs ctrl or alt`).
pub fn chrome_key(chord: &KeyChord) -> Result<String, &'static str> {
    let m = chord.mods;
    if m.super_ {
        return Err("Chrome takes no Super key");
    }
    if m.ctrl && m.alt {
        return Err("not both ctrl and alt");
    }
    if !m.ctrl && !m.alt {
        return Err("needs ctrl or alt");
    }
    let key = match chord.key {
        Key::Char(c) if c.is_ascii_lowercase() || c.is_ascii_digit() => {
            c.to_ascii_uppercase().to_string()
        }
        Key::Char(',') => "Comma".to_owned(),
        Key::Char('.') => "Period".to_owned(),
        Key::Char(' ') => "Space".to_owned(),
        Key::Home => "Home".to_owned(),
        Key::End => "End".to_owned(),
        Key::PageUp => "PageUp".to_owned(),
        Key::PageDown => "PageDown".to_owned(),
        Key::Insert => "Insert".to_owned(),
        Key::Delete => "Delete".to_owned(),
        Key::Up => "Up".to_owned(),
        Key::Down => "Down".to_owned(),
        Key::Left => "Left".to_owned(),
        Key::Right => "Right".to_owned(),
        _ => return Err("not a key Chrome takes (a letter, digit, comma, period or a named key)"),
    };
    let mut out = String::from(if m.ctrl { "Ctrl" } else { "Alt" });
    if m.shift {
        out.push_str("+Shift");
    }
    out.push('+');
    out.push_str(&key);
    debug_assert!(hexe_core::browser::extension::is_chrome_key(&out));
    Ok(out)
}

/// The menu letter of `chord`: one `[a-z0-9]` with no modifier.
pub fn menu_letter(chord: &KeyChord) -> Result<char, &'static str> {
    if chord.mods != Mods::NONE {
        return Err("a menu letter takes no modifier");
    }
    match chord.key {
        Key::Char(c) if c.is_ascii_lowercase() || c.is_ascii_digit() => Ok(c),
        _ => Err("a menu letter is one of a-z or 0-9"),
    }
}

/// The Chrome shortcuts the keymap says, for the manifest.
pub fn shortcuts(keymap: &Keymap) -> hexe_core::browser::extension::Shortcuts {
    hexe_core::browser::extension::Shortcuts(Shortcut::ALL.map(|s| {
        keymap
            .declared(Context::Browser, &GlassCmd::Shortcut(s).into())
            .first()
            .and_then(|c| chrome_key(c).ok())
    }))
}

/// `status.menu.letters`: each row's letter (`null`: none).
pub fn letters(keymap: &Keymap) -> Value {
    let mut out = Map::new();
    for r in Row::ALL {
        let letter = keymap
            .declared(Context::BrowserMenu, &GlassCmd::Row(r).into())
            .first()
            .and_then(|c| menu_letter(c).ok());
        out.insert(
            r.wire().to_owned(),
            letter.map_or(Value::Null, |c| Value::String(c.to_string())),
        );
    }
    Value::Object(out)
}

/// `status.menu.keys`: what `[browser]` says per shortcut (the popup's
/// footer compares it with Chrome's live keys).
pub fn keys(keymap: &Keymap) -> Value {
    let s = shortcuts(keymap);
    let mut out = Map::new();
    for (sc, key) in Shortcut::ALL.iter().zip(s.0) {
        out.insert(sc.wire().to_owned(), key.map_or(Value::Null, Value::String));
    }
    Value::Object(out)
}

/// The loader's lint over the two remote contexts (§3.2): a `[browser]`
/// chord Chrome cannot take, or a `[browser_menu]` key that is not one
/// letter or digit, is dropped with a notice and the default restored (or
/// left unbound when the default is taken by another entry). Duplicates
/// are the loader's conflict check (the user's entry loses).
pub fn lint(keymap: &mut Keymap, defaults: &Keymap) -> Vec<String> {
    let mut notices = Vec::new();
    for cmd in GlassCmd::all() {
        let ctx = cmd.context();
        let action: crate::action::Action = cmd.into();
        let chords = keymap.declared(ctx, &action).to_vec();
        let bad = chords.iter().find_map(|c| {
            let why = match cmd {
                GlassCmd::Shortcut(_) => chrome_key(c).err(),
                GlassCmd::Row(_) => menu_letter(c).err(),
            };
            why.map(|w| (*c, w))
        });
        let Some((chord, why)) = bad else {
            continue;
        };
        let default = defaults.declared(ctx, &action).to_vec();
        // The default, unless another entry of the context holds it now.
        let free: Vec<KeyChord> = default
            .iter()
            .filter(|d| keymap.bound(ctx, d).is_none_or(|a| *a == action))
            .copied()
            .collect();
        let what = match cmd {
            GlassCmd::Shortcut(_) => "is not a Chrome shortcut",
            GlassCmd::Row(_) => "is not a menu letter",
        };
        let using = free
            .first()
            .map_or_else(|| "no key".to_owned(), ToString::to_string);
        notices.push(format!(
            "[{}] {} \"{}\" {what} ({why}) · using {using}",
            ctx.name(),
            action.id(),
            crate::cli::safe_text(&chord.to_string()),
        ));
        keymap.replace_entry(ctx, &action, free);
    }
    notices
}

/// The theme tokens of `status.menu.theme` (§1.6): `#rrggbb` each, the
/// theme's own when it has true colours and they read (text and muted text
/// at least 4.5:1 on the surface, disabled text 3:1), else the built-in set.
pub fn theme_tokens(theme: &crate::theme::Theme) -> Value {
    let pairs = crate::theme::page::menu_tokens(theme);
    let mut out = Map::new();
    for (k, v) in pairs {
        out.insert(k.to_owned(), Value::String(v));
    }
    Value::Object(out)
}

/// The whole `status.menu` body for `keymap`, `theme` and `counts`.
pub fn menu_body(keymap: &Keymap, theme: &crate::theme::Theme, counts: Value) -> Value {
    json!({
        "letters": letters(keymap),
        "keys": keys(keymap),
        "theme": theme_tokens(theme),
        "counts": counts,
    })
}

/// The toast of a jump from the browser (§2.2): `From the browser ·
/// <place>[ › <host><suffix>]`, at most [`crate::toast::BUDGET`] cells. The
/// host (page-reported: escaped like traffic) is cut in the middle with `…`
/// (never under 12 cells); the fixed words never are.
pub fn jump_toast(place: &str, host: Option<&str>, suffix: &str) -> String {
    let head = format!("From the browser · {place}");
    let Some(host) = host else {
        return head;
    };
    let host = crate::tools::proxy::columns::clean(host);
    let fixed = crate::ui::width(&head)
        .saturating_add(crate::ui::width(" › "))
        .saturating_add(crate::ui::width(suffix));
    let budget = u16::try_from(crate::toast::BUDGET).unwrap_or(u16::MAX);
    // The host keeps 12 cells even when the words leave less (a toast a
    // little over budget beats a host no one can read).
    let room = budget.saturating_sub(fixed).max(12);
    format!(
        "{head} › {}{suffix}",
        crate::ui::kit::form::middle_cut(&host, room)
    )
}

/// What [`jump_toast`] adds after a host the Map does not have.
pub const NOT_MAPPED: &str = " not mapped yet";

/// `N word` with the plural `words` (`1 cookie`, `3 cookies`).
fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The toast of new canary sightings (BX7, `docs/ux/hexglass.md` §10.6),
/// one per burst: `From the browser · canary seen · innerHTML ·
/// shop.example`, or `From the browser · 12 canary sightings · latest
/// innerHTML · shop.example`. The host is page-derived: escaped and cut in
/// the middle.
pub fn sighted_toast(sink: &str, host: &str, count: u32) -> String {
    let head = if count > 1 {
        format!("From the browser · {count} canary sightings · latest {sink}")
    } else {
        format!("From the browser · canary seen · {sink}")
    };
    let host = crate::tools::proxy::columns::clean(host);
    let fixed = crate::ui::width(&head).saturating_add(crate::ui::width(" · "));
    let budget = u16::try_from(crate::toast::BUDGET).unwrap_or(u16::MAX);
    let room = budget.saturating_sub(fixed).max(12);
    format!("{head} · {}", crate::ui::kit::form::middle_cut(&host, room))
}

/// The toast after a login or a tag was kept (BX9, `docs/ux/hexglass.md`
/// §11): `From the browser · login admin · shop.example`, `From the browser ·
/// #12 tagged pdf generator`. The host is cut in the middle, the tags at
/// their end.
pub fn kept_toast(kept: &crate::engine::bridge::Kept) -> String {
    use crate::engine::bridge::Kept;
    use crate::tools::proxy::columns::clean;
    use crate::ui::kit::form::middle_cut;
    let budget = u16::try_from(crate::toast::BUDGET).unwrap_or(u16::MAX);
    let room = |head: &str| budget.saturating_sub(crate::ui::width(head)).max(12);
    match kept {
        Kept::Login { name, host } => {
            let head = format!("From the browser · login {} · ", clean(name));
            format!("{head}{}", middle_cut(&clean(host), room(&head)))
        }
        Kept::Tagged { id, tags } => {
            let head = format!("From the browser · {id} tagged ");
            let tags = clean(&tags.join(", "));
            format!("{head}{}", middle_cut(&tags, room(&head)))
        }
    }
}

/// The toast after a capture (BX6, `docs/ux/hexglass.md` §9.6):
/// `From the browser · captured · shop.example · 3 cookies · 4 keys · 12
/// endpoints`, then `· 2 out of scope` and `· values` when they apply. The
/// host is page-derived: escaped and cut in the middle so the counts stay.
pub fn capture_toast(host: &str, rec: &hexe_core::bridge::observations::Recorded) -> String {
    let head = "From the browser · captured";
    let mut tail = format!(
        " · {} · {} · {}",
        count(rec.cookies, "cookie", "cookies"),
        count(rec.storage_keys, "key", "keys"),
        count(rec.endpoints, "endpoint", "endpoints"),
    );
    if rec.dropped_out_of_scope > 0 {
        tail.push_str(&format!(" · {} out of scope", rec.dropped_out_of_scope));
    }
    if rec.values {
        tail.push_str(" · values");
    }
    let host = crate::tools::proxy::columns::clean(host);
    let fixed = crate::ui::width(head)
        .saturating_add(crate::ui::width(" · "))
        .saturating_add(crate::ui::width(&tail));
    let budget = u16::try_from(crate::toast::BUDGET).unwrap_or(u16::MAX);
    let room = budget.saturating_sub(fixed).max(12);
    format!(
        "{head} · {}{tail}",
        crate::ui::kit::form::middle_cut(&host, room)
    )
}
