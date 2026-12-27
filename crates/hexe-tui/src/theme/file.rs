//! `theme.toml`: user overrides layered over a built-in theme
//! (`docs/ux/theme.md` §7).
//!
//! ```toml
//! inherits = "graphite"          # auto | graphite | graphite-light | nightshade
//!                                # | high-contrast | high-contrast-light | ansi
//!                                # (dark / light: aliases of graphite / graphite-light)
//!
//! [palette]                      # named colours (new, or built-in names)
//! orange = "#ff8c42"
//! ink    = { hex = "#16181d", c256 = 234 }
//!
//! [ui]                           # UI tokens
//! accent = "orange"              # a palette name,
//! danger = "#f47067"             # a hex value,
//! warn   = "accent"              # another token,
//! bg     = { hex = "#101216", c256 = 233, c16 = "reset" }
//!
//! [syntax]                       # syntax tokens and roles
//! "json.key"    = "#79c0ff"
//! "http.method" = { hex = "#dcbdfb", bold = true }
//! "role.string" = "mint"
//!
//! [severity]                     # critical, high, medium, low, info, certain, firm, tentative
//! high = "danger"
//!
//! [diff]                         # add, remove, change (backgrounds)
//! add = "#1f3a28"
//!
//! [highlight]                    # red, orange, … gray
//! pink = "#ff9ecb"
//! ```
//!
//! Policy (the A5 one): a value that is not a colour is an error with file,
//! line and column, and the file is not applied; an unknown token or key is
//! a warning and is ignored.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;
use toml::Spanned;

use super::color::{Ansi, Rgb};
use super::detect::{ThemeChoice, THEME_VALUES};
use super::palette::{Tok, PALETTE_NAMES};
use super::styles::{Sev, Syn};
use crate::config::{ConfigError, Location};

/// Where a token's colour comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColorRef {
    /// A literal `#rrggbb`.
    Hex(Rgb),
    /// A palette name (the user's `[palette]` first, then the built-in one).
    Palette(String),
    /// Another colour token's value.
    Token(Tok),
}

/// A colour override: any of the three depths may be set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ColorValue {
    /// The truecolor value (and, unless `c256` is given, the 256 one).
    pub color: Option<ColorRef>,
    /// Explicit xterm-256 index.
    pub c256: Option<u8>,
    /// Explicit 16-colour value.
    pub c16: Option<Ansi>,
}

/// A style override for a syntax or severity token.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StyleValue {
    /// Colour.
    pub color: ColorValue,
    /// Bold on or off; `None` keeps the default.
    pub bold: Option<bool>,
    /// Italic on or off.
    pub italic: Option<bool>,
    /// Underline on or off.
    pub underline: Option<bool>,
}

/// A `[palette]` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaletteValue {
    /// Colour.
    pub hex: Rgb,
    /// xterm-256 index; computed from `hex` when absent.
    pub c256: Option<u8>,
}

/// Everything a `theme.toml` changes, validated (see the module docs).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThemeOverrides {
    /// `inherits`: the base theme; `None` defers to `[ui] theme`.
    pub inherits: Option<ThemeChoice>,
    /// `[palette]`, in file order.
    pub palette: Vec<(String, PaletteValue)>,
    /// Colour tokens from `[ui]`, `[highlight]` and the `role.*` keys.
    pub colors: Vec<(Tok, ColorValue)>,
    /// `[syntax]` tokens.
    pub syntax: Vec<(Syn, StyleValue)>,
    /// `[severity]` tokens.
    pub severity: Vec<(Sev, StyleValue)>,
}

impl ThemeOverrides {
    /// True when the file changes nothing.
    pub fn is_empty(&self) -> bool {
        self.palette.is_empty()
            && self.colors.is_empty()
            && self.syntax.is_empty()
            && self.severity.is_empty()
    }
}

/// A table section with spans.
type Section = BTreeMap<Spanned<String>, Spanned<toml::Value>>;

#[derive(Debug, Deserialize)]
struct RawFile {
    inherits: Option<Spanned<String>>,
    #[serde(default)]
    palette: Section,
    #[serde(default)]
    ui: Section,
    #[serde(default)]
    syntax: Section,
    #[serde(default)]
    severity: Section,
    #[serde(default)]
    highlight: Section,
    #[serde(default)]
    diff: Section,
}

/// Top-level keys `theme.toml` knows.
const SECTIONS: [&str; 7] = [
    "inherits",
    "palette",
    "ui",
    "syntax",
    "severity",
    "highlight",
    "diff",
];

/// Parses `text` (the contents of `path`). Warnings are returned as
/// messages for [`crate::config::ConfigWarning`].
pub fn parse(path: &Path, text: &str) -> Result<(ThemeOverrides, Vec<String>), ConfigError> {
    let toml_err = |e: toml::de::Error| ConfigError::Parse {
        path: path.to_path_buf(),
        location: e.span().map(|s| Location::of(text, s.start)),
        message: crate::config::one_line(e.message()),
    };
    let table: toml::Table = toml::from_str(text).map_err(toml_err)?;
    let raw: RawFile = toml::from_str(text).map_err(toml_err)?;
    let mut p = Parser {
        path,
        text,
        warnings: Vec::new(),
        user_palette: Vec::new(),
    };
    for key in table.keys() {
        if !SECTIONS.contains(&key.as_str()) {
            p.warnings.push(format!("unknown key `{key}` ignored"));
        }
    }
    let mut out = ThemeOverrides::default();
    if let Some(inh) = &raw.inherits {
        out.inherits = Some(ThemeChoice::parse(inh.get_ref()).ok_or_else(|| {
            p.error(
                inh.span().start,
                format!("unknown theme `{}`, expected {THEME_VALUES}", inh.get_ref()),
            )
        })?);
    }

    // The palette first, so tokens may name new palette entries.
    for (name, value) in &raw.palette {
        let entry = p.palette_value(name.get_ref(), value)?;
        p.user_palette.push(name.get_ref().clone());
        out.palette.push((name.get_ref().clone(), entry));
    }
    for (key, value) in &raw.ui {
        let name = key.get_ref();
        match Tok::from_name(name).filter(|t| t.is_ui()) {
            Some(tok) => {
                if matches!(tok, Tok::Bg | Tok::Surface)
                    && value.get_ref().as_str() == Some("terminal")
                {
                    if out.inherits != Some(ThemeChoice::Ansi) {
                        p.warn(
                            key,
                            format!(
                                "[ui] {name} = \"terminal\" needs inherits = \"ansi\"; ignored"
                            ),
                        );
                    }
                    continue;
                }
                let v = p.style_value(name, value, false)?;
                out.colors.push((tok, v.color));
            }
            None => p.warn(key, format!("unknown token `{name}` in [ui] ignored")),
        }
    }
    for (key, value) in &raw.highlight {
        let name = key.get_ref();
        let full = if name.starts_with("highlight.") {
            name.clone()
        } else {
            format!("highlight.{name}")
        };
        match Tok::from_name(&full) {
            Some(tok) => {
                let v = p.style_value(name, value, false)?;
                out.colors.push((tok, v.color));
            }
            None => p.warn(key, format!("unknown highlight `{name}` ignored")),
        }
    }
    for (key, value) in &raw.diff {
        let name = key.get_ref();
        let full = if name.starts_with("diff.") {
            name.clone()
        } else {
            format!("diff.{name}")
        };
        match Tok::from_name(&full).filter(|t| t.name().starts_with("diff.")) {
            Some(tok) => {
                let v = p.style_value(name, value, false)?;
                out.colors.push((tok, v.color));
            }
            None => p.warn(key, format!("unknown token `{name}` in [diff] ignored")),
        }
    }
    for (key, value) in &raw.syntax {
        let name = key.get_ref();
        if let Some(tok) = Tok::from_name(name).filter(|t| t.name().starts_with("role.")) {
            let v = p.style_value(name, value, false)?;
            out.colors.push((tok, v.color));
        } else if let Some(syn) = Syn::from_name(name) {
            out.syntax.push((syn, p.style_value(name, value, true)?));
        } else {
            p.warn(key, format!("unknown token `{name}` in [syntax] ignored"));
        }
    }
    for (key, value) in &raw.severity {
        let name = key.get_ref();
        let found = Sev::from_name(name).or_else(|| {
            Sev::ALL
                .iter()
                .copied()
                .find(|s| s.name().split('.').nth(1) == Some(name.as_str()))
        });
        match found {
            Some(sev) => out.severity.push((sev, p.style_value(name, value, true)?)),
            None => p.warn(key, format!("unknown token `{name}` in [severity] ignored")),
        }
    }
    Ok((out, p.warnings))
}

struct Parser<'a> {
    path: &'a Path,
    text: &'a str,
    warnings: Vec<String>,
    /// Names defined in this file's `[palette]`.
    user_palette: Vec<String>,
}

impl Parser<'_> {
    fn error(&self, offset: usize, message: String) -> ConfigError {
        ConfigError::Parse {
            path: self.path.to_path_buf(),
            location: Some(Location::of(self.text, offset)),
            message,
        }
    }

    fn warn(&mut self, key: &Spanned<String>, message: String) {
        let at = Location::of(self.text, key.span().start);
        self.warnings.push(format!("line {}: {message}", at.line));
    }

    fn palette_value(
        &mut self,
        name: &str,
        value: &Spanned<toml::Value>,
    ) -> Result<PaletteValue, ConfigError> {
        let at = value.span().start;
        match value.get_ref() {
            toml::Value::String(s) => Ok(PaletteValue {
                hex: self.hex(s, at)?,
                c256: None,
            }),
            toml::Value::Table(t) => {
                let mut hex = None;
                let mut c256 = None;
                for (k, v) in t {
                    match k.as_str() {
                        "hex" => match v.as_str() {
                            Some(s) => hex = Some(self.hex(s, at)?),
                            None => return Err(self.error(at, format!("{name}.hex must be a string"))),
                        },
                        "c256" => c256 = Some(self.c256(name, v, at)?),
                        other => self.warnings.push(format!(
                            "line {}: unknown key `{other}` in [palette] {name} ignored",
                            Location::of(self.text, at).line
                        )),
                    }
                }
                let hex = hex.ok_or_else(|| {
                    self.error(at, format!("palette colour `{name}` needs a hex value"))
                })?;
                Ok(PaletteValue { hex, c256 })
            }
            _ => Err(self.error(
                at,
                format!("palette colour `{name}` must be \"#rrggbb\" or {{ hex = \"#rrggbb\", c256 = N }}"),
            )),
        }
    }

    fn hex(&self, s: &str, at: usize) -> Result<Rgb, ConfigError> {
        Rgb::parse_hex(s)
            .ok_or_else(|| self.error(at, format!("bad colour `{s}`, expected \"#rrggbb\"")))
    }

    fn c256(&self, name: &str, v: &toml::Value, at: usize) -> Result<u8, ConfigError> {
        v.as_integer()
            .and_then(|n| u8::try_from(n).ok())
            .ok_or_else(|| self.error(at, format!("{name}.c256 must be an integer 0..=255")))
    }

    /// A colour reference: `#hex`, a palette name or a token name.
    fn color_ref(&self, s: &str, at: usize) -> Result<ColorRef, ConfigError> {
        if s.starts_with('#') {
            return self.hex(s, at).map(ColorRef::Hex);
        }
        if PALETTE_NAMES.contains(&s) || self.user_palette.iter().any(|n| n == s) {
            return Ok(ColorRef::Palette(s.to_owned()));
        }
        if let Some(t) = Tok::from_name(s) {
            return Ok(ColorRef::Token(t));
        }
        Err(self.error(
            at,
            format!("unknown colour `{s}`: not \"#rrggbb\", a palette name or a colour token"),
        ))
    }

    /// A token value: a string (see [`Self::color_ref`]) or a table with
    /// `hex`, `c256`, `c16` and, when `styled`, `bold`/`italic`/`underline`.
    fn style_value(
        &mut self,
        name: &str,
        value: &Spanned<toml::Value>,
        styled: bool,
    ) -> Result<StyleValue, ConfigError> {
        let at = value.span().start;
        match value.get_ref() {
            toml::Value::String(s) => Ok(StyleValue {
                color: ColorValue {
                    color: Some(self.color_ref(s, at)?),
                    ..ColorValue::default()
                },
                ..StyleValue::default()
            }),
            toml::Value::Table(t) => {
                let mut out = StyleValue::default();
                for (k, v) in t {
                    let flag = |v: &toml::Value| {
                        v.as_bool().ok_or_else(|| {
                            self.error(at, format!("{name}.{k} must be true or false"))
                        })
                    };
                    match k.as_str() {
                        "hex" | "color" => match v.as_str() {
                            Some(s) => out.color.color = Some(self.color_ref(s, at)?),
                            None => {
                                return Err(self.error(at, format!("{name}.{k} must be a string")))
                            }
                        },
                        "c256" => out.color.c256 = Some(self.c256(name, v, at)?),
                        "c16" => {
                            let s = v.as_str().unwrap_or_default();
                            out.color.c16 = Some(s.parse().map_err(|()| {
                                self.error(
                                    at,
                                    format!("{name}.c16: unknown colour `{s}`, expected an ANSI name such as \"yellow\" or \"bright blue\""),
                                )
                            })?);
                        }
                        "bold" if styled => out.bold = Some(flag(v)?),
                        "italic" if styled => out.italic = Some(flag(v)?),
                        "underline" if styled => out.underline = Some(flag(v)?),
                        other => self.warnings.push(format!(
                            "line {}: unknown key `{other}` in {name} ignored",
                            Location::of(self.text, at).line
                        )),
                    }
                }
                Ok(out)
            }
            _ => Err(self.error(
                at,
                format!("`{name}` must be a colour string or an inline table"),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_ok(text: &str) -> (ThemeOverrides, Vec<String>) {
        match parse(Path::new("/cfg/theme.toml"), text) {
            Ok(v) => v,
            Err(e) => panic!("{e}"),
        }
    }

    fn parse_err(text: &str) -> ConfigError {
        match parse(Path::new("/cfg/theme.toml"), text) {
            Ok(v) => panic!("expected an error, got {v:?}"),
            Err(e) => e,
        }
    }

    #[test]
    fn empty_and_inherits_only() {
        let (o, w) = parse_ok("");
        assert!(o.is_empty() && o.inherits.is_none() && w.is_empty());
        let (o, _) = parse_ok("inherits = \"light\"\n");
        assert_eq!(
            o.inherits,
            Some(ThemeChoice::Palette(
                super::super::palette::PaletteId::GraphiteLight
            ))
        );
        assert!(o.is_empty());
    }

    #[test]
    fn the_spec_example_parses() {
        let text = r##"
inherits = "dark"

[palette]
orange = "#ff8c42"
ink    = "#16181d"

[ui]
accent       = "orange"
border_focus = "orange"
bg           = { hex = "#101216", c256 = 233, c16 = "reset" }

[syntax]
"json.key" = "#79c0ff"
"http.method" = { hex = "#dcbdfb", bold = true }

[severity]
high = "danger"
"##;
        let (o, w) = parse_ok(text);
        assert!(w.is_empty(), "{w:?}");
        assert_eq!(o.palette.len(), 2);
        assert!(o.colors.contains(&(
            Tok::Accent,
            ColorValue {
                color: Some(ColorRef::Palette("orange".to_owned())),
                ..ColorValue::default()
            }
        )));
        assert!(o.colors.contains(&(
            Tok::Bg,
            ColorValue {
                color: Some(ColorRef::Hex(Rgb(0x10, 0x12, 0x16))),
                c256: Some(233),
                c16: Some(Ansi::Reset),
            }
        )));
        let method = o.syntax.iter().find(|(s, _)| *s == Syn::HttpMethod);
        assert_eq!(method.and_then(|(_, v)| v.bold), Some(true));
        assert_eq!(
            o.severity,
            vec![(
                Sev::High,
                StyleValue {
                    color: ColorValue {
                        color: Some(ColorRef::Token(Tok::Danger)),
                        ..ColorValue::default()
                    },
                    ..StyleValue::default()
                }
            )]
        );
    }

    #[test]
    fn unknown_tokens_and_keys_warn_with_their_line() {
        let text = "colours = 1\n[ui]\nacent = \"#ffffff\"\n[syntax]\n\"json.kye\" = \"#ffffff\"\n[highlight]\npurple = \"#ffffff\"\n[severity]\nhuge = \"danger\"\n[ui.x]\n";
        let (o, w) = parse_ok(text);
        assert!(o.colors.is_empty(), "{o:?}");
        let joined = w.join("\n");
        assert!(joined.contains("unknown key `colours`"), "{joined}");
        assert!(
            joined.contains("line 3: unknown token `acent` in [ui]"),
            "{joined}"
        );
        assert!(
            joined.contains("line 5: unknown token `json.kye`"),
            "{joined}"
        );
        assert!(
            joined.contains("line 7: unknown highlight `purple`"),
            "{joined}"
        );
        assert!(joined.contains("line 9: unknown token `huge`"), "{joined}");
    }

    #[test]
    fn bad_colours_are_errors_with_file_line_and_column() {
        let e = parse_err("[ui]\naccent = \"#ff8c4\"\n");
        assert_eq!(e.path(), Some(Path::new("/cfg/theme.toml")));
        assert_eq!(
            e.location(),
            Some(Location {
                line: 2,
                column: 10
            })
        );
        assert!(e.to_string().contains("bad colour `#ff8c4`"), "{e}");
        assert!(e.to_string().starts_with("/cfg/theme.toml:2:10:"), "{e}");

        let e = parse_err("[ui]\naccent = \"chartreuse\"\n");
        assert!(e.to_string().contains("unknown colour `chartreuse`"), "{e}");
        let e = parse_err("[ui]\naccent = 7\n");
        assert_eq!(e.location().map(|l| l.line), Some(2));
        let e = parse_err("[ui]\n\naccent = { hex = \"#ffffff\", c256 = 300 }\n");
        assert_eq!(e.location().map(|l| l.line), Some(3));
        assert!(e.to_string().contains("c256"), "{e}");
        let e = parse_err("[ui]\naccent = { c16 = \"orange\" }\n");
        assert!(e.to_string().contains("c16"), "{e}");
        let e = parse_err("[syntax]\n\"json.key\" = { bold = \"yes\" }\n");
        assert!(e.to_string().contains("true or false"), "{e}");
        let e = parse_err("[palette]\nink = \"black\"\n");
        assert!(e.to_string().contains("bad colour `black`"), "{e}");
        let e = parse_err("inherits = \"solarized\"\n");
        assert_eq!(
            e.location(),
            Some(Location {
                line: 1,
                column: 12
            })
        );
        // TOML syntax and shape errors keep the A5 format.
        let e = parse_err("[ui\n");
        assert_eq!(e.location().map(|l| l.line), Some(1));
        let e = parse_err("ui = 3\n");
        assert!(e.location().is_some(), "{e}");
    }

    #[test]
    fn references_resolve_to_palette_then_token() {
        let (o, _) = parse_ok(
            "[palette]\nink = \"#000000\"\n[ui]\nbg = \"ink\"\nwarn = \"accent\"\ntext = \"muted\"\n[syntax]\n\"role.name\" = \"orange\"\n[highlight]\npink = { hex = \"#ff00ff\", c256 = 201, c16 = \"bright magenta\" }\n",
        );
        let get = |t: Tok| {
            o.colors
                .iter()
                .find(|(k, _)| *k == t)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(
            get(Tok::Bg).and_then(|v| v.color),
            Some(ColorRef::Palette("ink".to_owned()))
        );
        assert_eq!(
            get(Tok::Warn).and_then(|v| v.color),
            Some(ColorRef::Token(Tok::Accent))
        );
        // `muted` is a palette name before it would be anything else.
        assert_eq!(
            get(Tok::Text).and_then(|v| v.color),
            Some(ColorRef::Palette("muted".to_owned()))
        );
        assert_eq!(
            get(Tok::RoleName).and_then(|v| v.color),
            Some(ColorRef::Palette("orange".to_owned()))
        );
        assert_eq!(get(Tok::HighlightPink).and_then(|v| v.c256), Some(201));
    }

    /// WP-01: every new palette is a valid `inherits`, and the new tokens
    /// (`surface_raised`, `severity.critical`, `diff.add`) reach the theme.
    #[test]
    fn new_palettes_and_tokens_are_overridable() {
        use super::super::palette::PaletteId;
        use super::super::{Depth, Resolved};
        use ratatui::style::{Color, Modifier};
        for id in PaletteId::ALL {
            let (o, w) = parse_ok(&format!("inherits = \"{}\"\n", id.name()));
            assert_eq!(o.inherits, Some(ThemeChoice::Palette(id)), "{w:?}");
        }
        let e = parse_err("inherits = \"bogus\"\n");
        assert!(e.to_string().contains("nightshade"), "{e}");
        let (o, w) = parse_ok(
            "[ui]\nsurface_raised = \"#010203\"\n[severity]\ncritical = { hex = \"#a1a2a3\", underline = true }\n[diff]\nadd = \"#0a0b0c\"\n\"diff.remove\" = { hex = \"#0d0e0f\", c16 = \"magenta\" }\nbogus = \"#000000\"\n",
        );
        assert!(
            w.len() == 1 && w[0].contains("unknown token `bogus` in [diff]"),
            "{w:?}"
        );
        let t = Resolved::new(PaletteId::Nightshade, &o)
            .0
            .at(Depth::TrueColor);
        assert_eq!(t.surface_raised, Color::Rgb(1, 2, 3));
        assert_eq!(t.diff_add, Color::Rgb(10, 11, 12));
        assert_eq!(t.diff_remove, Color::Rgb(13, 14, 15));
        let crit = t.severity.get(super::super::Sev::Critical);
        assert_eq!(crit.fg, Some(Color::Rgb(0xa1, 0xa2, 0xa3)));
        assert!(crit
            .add_modifier
            .contains(Modifier::BOLD | Modifier::UNDERLINED));
        let c16 = Resolved::new(PaletteId::Nightshade, &o).0.at(Depth::C16);
        assert_eq!(c16.diff_remove, Color::Magenta);
    }

    #[test]
    fn terminal_background_only_with_ansi() {
        let (o, w) = parse_ok("inherits = \"ansi\"\n[ui]\nbg = \"terminal\"\n");
        assert!(o.colors.is_empty() && w.is_empty(), "{w:?}");
        let (o, w) = parse_ok("[ui]\nbg = \"terminal\"\n");
        assert!(o.colors.is_empty());
        assert!(w[0].contains("needs inherits = \"ansi\""), "{w:?}");
    }

    proptest::proptest! {
        /// Any text, and a real theme with a piece replaced: a theme or a
        /// located error, never a panic, and a theme resolves.
        #[test]
        fn any_theme_file_is_read_without_a_panic(
            junk in "\\PC{0,200}",
            at in 0usize..200,
            len in 0usize..40,
            with in "[ -~\n]{0,20}",
        ) {
            let path = Path::new("/cfg/theme.toml");
            let _ = parse(path, &junk);
            let mut text = "inherits = \"light\"\n[palette]\nmine = \"#010203\"\n\
                [ui]\naccent = \"mine\"\n[syntax]\nkeyword = { color = \"accent\", bold = true }\n\
                [severity]\ncritical = { hex = \"#a1a2a3\", c256 = 9, c16 = \"red\" }\n"
                .to_owned();
            let at = at.min(text.len());
            text.replace_range(at..(at + len).min(text.len()), &with);
            if let Ok((o, _)) = parse(path, &text) {
                let _ = super::super::Resolved::new(super::super::palette::PaletteId::Nightshade, &o);
            }
        }
    }
}
