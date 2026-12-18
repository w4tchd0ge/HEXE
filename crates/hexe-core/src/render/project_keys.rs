//! The `[render]` keys a project's `[settings.render]` may not set
//! (playtest PT-L3.0): each names a program hexe starts or changes
//! something outside hexe, and a project folder may come from someone
//! else. The TUI's config layer refuses them with a warning; the manifest
//! writer drops them at the next save, so the warning does not come back
//! at every start.

/// The keys, as (tables under `[render]`, key). Audited 2026-12-13:
/// `chromium.binary` is the only key of the section that names a program,
/// a path to execute or command-line arguments; `allow_tmux_passthrough`
/// makes hexe run `tmux set -p allow-passthrough on` on the user's pane
/// (QA-2962). A new key of either kind must be listed here.
pub const GLOBAL_ONLY_KEYS: [(&[&str], &str); 2] =
    [(&["chromium"], "binary"), (&[], "allow_tmux_passthrough")];

/// Takes every [`GLOBAL_ONLY_KEYS`] key out of `render` (a project's
/// `[settings.render]` table), whatever its value or type; gives the
/// removed ones as (`.chromium`-style section suffix, key).
pub fn strip(render: &mut toml::Table) -> Vec<(String, &'static str)> {
    let mut removed = Vec::new();
    for (tables, key) in GLOBAL_ONLY_KEYS {
        let mut at = Some(&mut *render);
        for name in tables {
            at = at
                .and_then(|t| t.get_mut(*name))
                .and_then(toml::Value::as_table_mut);
        }
        if at.and_then(|t| t.remove(key)).is_some() {
            removed.push((tables.iter().map(|t| format!(".{t}")).collect(), key));
        }
    }
    removed
}

/// [`strip`] on a manifest's `[settings]` (its `render` table, when there
/// is one); true when a key was removed.
pub fn strip_from_settings(settings: &mut toml::Table) -> bool {
    match settings.get_mut("render") {
        Some(toml::Value::Table(render)) => !strip(render).is_empty(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_refused_key_goes_whatever_its_type_and_the_rest_stays() {
        let mut settings: toml::Table = toml::from_str(
            "[render]\nallow_tmux_passthrough = \"yes\"\ncache_mb = 8\n\
             [render.chromium]\nbinary = [\"sh\"]\nviewport = 800\n",
        )
        .unwrap();
        assert!(strip_from_settings(&mut settings));
        let render = settings["render"].as_table().unwrap();
        assert!(!render.contains_key("allow_tmux_passthrough"));
        assert_eq!(render["cache_mb"].as_integer(), Some(8));
        let chromium = render["chromium"].as_table().unwrap();
        assert!(!chromium.contains_key("binary"));
        assert_eq!(chromium["viewport"].as_integer(), Some(800));
        assert!(!strip_from_settings(&mut settings), "nothing left");
        // No render table, or not a table: nothing to do.
        assert!(!strip_from_settings(&mut toml::Table::new()));
        let mut odd: toml::Table = toml::from_str("render = 3\n").unwrap();
        assert!(!strip_from_settings(&mut odd));
    }
}
