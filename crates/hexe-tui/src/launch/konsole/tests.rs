//! The generated files stay in step with the default keymap and theme, and
//! a launched Konsole gets the right paths.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crossterm::event::Event;

use super::*;
use crate::keymap::chord::{Key, KeyChord};
use crate::keymap::{Context, Keymap};
use crate::launch::Os;
use crate::terminal::decode::Decoder;
use crate::terminal::profile::konsole_grabs;

/// One parsed `key` line.
struct Entry {
    key: String,
    /// `(condition, wanted)`.
    conditions: Vec<(String, bool)>,
    text: String,
}

fn entries() -> Vec<Entry> {
    keytab()
        .lines()
        .filter_map(|l| l.strip_prefix("key "))
        .map(|l| {
            let (left, text) = l.split_once(" : \"").expect("a key line");
            // The key may itself be `+` or `-`.
            let cut = left[1..].find(['+', '-']).map_or(left.len(), |i| i + 1);
            let mut conditions = Vec::new();
            let mut rest = &left[cut..];
            while let Some(sign) = rest.chars().next() {
                let end = rest[1..].find(['+', '-']).map_or(rest.len(), |i| i + 1);
                conditions.push((rest[1..end].to_owned(), sign == '+'));
                rest = &rest[end..];
            }
            Entry {
                key: left[..cut].to_owned(),
                conditions,
                text: text.strip_suffix('"').expect("a closing quote").to_owned(),
            }
        })
        .collect()
}

/// The entries that match `chord` on the alternate (or main) screen.
fn matching<'a>(all: &'a [Entry], chord: &KeyChord, alternate: bool) -> Vec<&'a Entry> {
    let (name, shift) = match chord.key {
        Key::Enter => ("Return".to_owned(), chord.mods.shift),
        Key::Tab => ("Tab".to_owned(), false),
        Key::BackTab => ("Backtab".to_owned(), true),
        Key::Backspace => ("Backspace".to_owned(), chord.mods.shift),
        Key::Delete => ("Delete".to_owned(), chord.mods.shift),
        Key::Insert => ("Insert".to_owned(), chord.mods.shift),
        Key::Esc => ("Escape".to_owned(), chord.mods.shift),
        Key::Up => ("Up".to_owned(), chord.mods.shift),
        Key::Down => ("Down".to_owned(), chord.mods.shift),
        Key::Left => ("Left".to_owned(), chord.mods.shift),
        Key::Right => ("Right".to_owned(), chord.mods.shift),
        Key::Home => ("Home".to_owned(), chord.mods.shift),
        Key::End => ("End".to_owned(), chord.mods.shift),
        Key::PageUp => ("PgUp".to_owned(), chord.mods.shift),
        Key::PageDown => ("PgDown".to_owned(), chord.mods.shift),
        Key::Menu => ("Menu".to_owned(), chord.mods.shift),
        Key::F(n) => (format!("F{n}"), chord.mods.shift),
        Key::Char(' ') => ("Space".to_owned(), chord.mods.shift),
        Key::Char(c) => (c.to_ascii_uppercase().to_string(), chord.mods.shift),
    };
    let m = chord.mods;
    all.iter()
        .filter(|e| e.key == name)
        .filter(|e| {
            e.conditions.iter().all(|(c, want)| {
                let is = match c.as_str() {
                    "Ctrl" => m.ctrl,
                    "Shift" => shift,
                    "Alt" => m.alt,
                    "AnyMod" => m.ctrl || shift || m.alt,
                    "AppScreen" => alternate,
                    "AppCursorKeys" | "NewLine" => false,
                    other => panic!("unknown condition {other}"),
                };
                is == *want
            })
        })
        .collect()
}

/// What Konsole sends for the entry's text.
fn bytes(text: &str, chord: &KeyChord) -> Vec<u8> {
    let m = chord.mods;
    let shift = m.shift || chord.key == Key::BackTab;
    let n = 1 + u8::from(shift) + 2 * u8::from(m.alt) + 4 * u8::from(m.ctrl);
    text.replace("\\E", "\x1b")
        .replace("\\r", "\r")
        .replace("\\n", "\n")
        .replace("\\t", "\t")
        .replace("\\x7f", "\x7f")
        .replace("\\x08", "\x08")
        .replace('*', &n.to_string())
        .into_bytes()
}

fn decoded(b: &[u8]) -> Option<KeyChord> {
    let mut d = Decoder::default();
    match d.feed(b, false).as_slice() {
        [Event::Key(k)] => KeyChord::from_key_event(k),
        _ => None,
    }
}

/// Every chord of the default keymap, once.
fn all_chords() -> Vec<KeyChord> {
    let keymap = Keymap::defaults().expect("the default keymap");
    let mut all: Vec<KeyChord> = Context::ALL
        .iter()
        .flat_map(|c| keymap.declared_in(*c))
        .flat_map(|(_, chords)| chords.to_vec())
        .collect();
    all.sort_unstable();
    all.dedup();
    all
}

/// Every default chord a legacy terminal cannot send is in the key table
/// and reads back as itself.
#[test]
fn every_default_chord_that_needs_kitty_is_in_the_key_table() {
    let all = entries();
    let mut seen = 0;
    for chord in all_chords() {
        if !chord.needs_enhanced_keyboard() || chord.key == Key::Menu {
            continue; // Konsole keeps the Menu key for itself.
        }
        seen += 1;
        let found = matching(&all, &chord, true);
        assert_eq!(found.len(), 1, "{chord}: exactly one entry");
        assert_eq!(
            decoded(&bytes(&found[0].text, &chord)),
            Some(chord),
            "{chord}: {}",
            found[0].text
        );
        // A shell prompt gets nothing new.
        for e in matching(&all, &chord, false) {
            assert!(!e.text.ends_with('u'), "{chord} at a prompt: {}", e.text);
        }
    }
    assert!(seen > 25, "only {seen} chords checked");
}

/// Two entries never match the same key: which one wins is not specified.
#[test]
fn key_table_entries_never_overlap() {
    use crate::keymap::chord::Mods;
    let all = entries();
    let mut keys = vec![
        Key::Enter,
        Key::Tab,
        Key::BackTab,
        Key::Backspace,
        Key::Delete,
        Key::Insert,
        Key::Esc,
        Key::Up,
        Key::Home,
        Key::PageDown,
        Key::F(1),
        Key::F(12),
        Key::Char(' '),
    ];
    keys.extend(
        ('!'..='~')
            .filter(|c| !c.is_ascii_uppercase())
            .map(Key::Char),
    );
    for key in keys {
        for bits in 0..16u8 {
            let chord = KeyChord {
                mods: Mods {
                    ctrl: bits & 1 != 0,
                    alt: bits & 2 != 0,
                    shift: bits & 4 != 0,
                    super_: false,
                },
                key,
            };
            let n = matching(&all, &chord, bits & 8 != 0).len();
            assert!(n <= 1, "{chord:?} (screen bit {}): {n} entries", bits & 8);
        }
    }
}

/// What Konsole keeps in a launched window is not a default HEXE key.
#[test]
fn kept_shortcuts_are_not_hexe_keys() {
    let bound: Vec<KeyChord> = all_chords();
    for (action, keys) in KEPT_SHORTCUTS {
        for k in keys.split("; ") {
            let chord: KeyChord = k
                .to_lowercase()
                .replace("ins", "insert")
                .parse()
                .unwrap_or_else(|e| panic!("{k}: {e}"));
            assert!(!bound.contains(&chord), "{action} takes {k}");
        }
        assert!(shortcuts().contains(&format!("name=\"{action}\"")));
    }
}

#[test]
fn konsoles_default_shortcuts_are_known() {
    let c = |s: &str| s.parse::<KeyChord>().expect("a chord");
    for s in [
        "ctrl+shift+p",
        "ctrl+shift+t",
        "ctrl+shift+,",
        "ctrl+shift+.",
        "shift+f10",
        "menu",
        "f11",
    ] {
        assert!(konsole_grabs(&c(s)), "{s}");
    }
    for s in [
        "ctrl+shift+r",
        "ctrl+i",
        "ctrl+,",
        "ctrl+t",
        "alt+t",
        "shift+f11",
    ] {
        assert!(!konsole_grabs(&c(s)), "{s}");
    }
}

#[test]
fn colours_are_the_default_theme() {
    use ratatui::style::Color;
    let text = color_scheme();
    let t = crate::theme::Theme::dark();
    let section = |name: &str| {
        let at = text.find(&format!("[{name}]\nColor=")).expect(name);
        text[at..].lines().nth(1).expect("a colour").to_owned()
    };
    for (name, color) in [
        ("Background", t.bg),
        ("Foreground", t.text),
        ("Color0", t.surface),
        ("Color1", t.danger),
        ("Color2", t.ok),
        ("Color3", t.warn),
        ("Color4", t.info),
        ("Color0Intense", t.text_muted),
    ] {
        let Color::Rgb(r, g, b) = color else {
            panic!("{name}: not truecolor")
        };
        assert_eq!(section(name), format!("Color={r},{g},{b}"), "{name}");
    }
    // Every palette name used exists: only the fallback is black.
    assert!(!text.contains("Color=0,0,0\n"), "{text}");
}

#[test]
fn the_profile_names_its_parts_and_escapes_values() {
    let p = profile(Some("\"/opt/a b/hexe\""), &[("X".into(), "/a,b\\c".into())]);
    for line in [
        "Name=HEXE",
        "Command=\"/opt/a b/hexe\"",
        "ColorScheme=HEXE",
        "KeyBindings=HEXE",
        "Environment=TERM=xterm-256color,COLORTERM=truecolor,X=/a\\\\,b\\\\\\\\c,HEXE_KEYS=csi-u",
    ] {
        assert!(p.lines().any(|l| l == line), "{line}\n{p}");
    }
    assert!(!profile(None, &[]).contains("Command="));
}

type Test = Result<(), Box<dyn std::error::Error>>;

#[test]
fn a_launch_writes_its_files_and_gives_the_paths_back() -> Test {
    let tmp = tempfile::tempdir()?;
    let term = tmp.path().join("term");
    let local = tmp.path().join("konsole.local.profile");
    std::fs::write(&local, "[Appearance]\nFont=Mine,12\n")?;
    let env = |k: &str| (k == "XDG_DATA_DIRS").then(|| OsString::from("/x:/y"));
    let file = write(&term, &local, env)?;
    let text = std::fs::read_to_string(&file)?;
    assert!(text.contains("XDG_CONFIG_DIRS=,XDG_DATA_DIRS=/x:/y,XDG_STATE_HOME=,"));
    assert!(text.ends_with("Font=Mine,12\n"), "the override is last");

    let plan = Plan {
        exe: "/usr/bin/hexe".into(),
        args: vec!["--example".into()],
        config_file: file.clone(),
        user_style: true,
        os: Os::Linux,
    };
    let c = command(PathBuf::from("/usr/bin/konsole"), &plan, env);
    let args: Vec<_> = c.args.iter().map(|a| a.to_string_lossy()).collect();
    assert_eq!(args[args.len() - 3..], ["-e", "/usr/bin/hexe", "--example"]);
    assert_eq!(args[args.len() - 4], file.to_string_lossy());
    let var = |k: &str| {
        let v = c.env.iter().find(|(n, _)| n == k).expect(k);
        v.1.to_string_lossy().into_owned()
    };
    let root = term.join("konsole");
    let root = root.display();
    assert_eq!(var("XDG_CONFIG_DIRS"), format!("{root}/config:/etc/xdg"));
    assert_eq!(var("XDG_DATA_DIRS"), format!("{root}/data:/x:/y"));
    assert_eq!(var("XDG_STATE_HOME"), format!("{root}/state"));
    assert_eq!(var("HEXE_LAUNCHED"), "1");
    assert!(term.join("konsole/config/konsolerc").is_file());
    assert!(term.join("konsole/data/konsole/shortcuts/HEXE").is_file());

    // Konsole's window state is its own after the first launch.
    let state = term.join("konsole/state/konsolestaterc");
    std::fs::write(&state, "size\n")?;
    write(&term, &local, env)?;
    assert_eq!(std::fs::read_to_string(&state)?, "size\n");
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_launch_never_writes_through_a_symlink() -> Test {
    let tmp = tempfile::tempdir()?;
    let term = tmp.path().join("term");
    let elsewhere = tmp.path().join("elsewhere");
    std::fs::create_dir_all(&term)?;
    std::fs::create_dir_all(&elsewhere)?;
    std::os::unix::fs::symlink(&elsewhere, term.join("konsole"))?;
    let e = write(&term, Path::new("/nonexistent"), |_| None);
    assert!(matches!(e, Err(LaunchError::NotOurs(_))), "{e:?}");
    assert_eq!(std::fs::read_dir(&elsewhere)?.count(), 0);
    let e = write(&tmp.path().join("a:b"), Path::new("/nonexistent"), |_| None);
    assert!(matches!(e, Err(LaunchError::UnsafePath(..))), "{e:?}");
    Ok(())
}
