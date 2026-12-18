//! `[render]` (R2, design `docs/design/render-tab.md` §5): the raw section
//! as written and its validation into core [`RenderSettings`].
//!
//! Unlike most sections, values are read leniently: a value of the right
//! type that is not allowed (an unknown renderer id, `graphics = "vt340"`)
//! falls back to its default and a number past a hard maximum is clamped
//! to it, each with a warning ([`RenderConfig::resolve`]). A value of the
//! wrong type is still a parse error with file, line and column (A5).
//!
//! Pictures (R3): `image_backend` (`builtin` | `ratatui-image`, the latter
//! only in builds with the `render-ratatui-image` feature), `protocol`
//! (`auto` | `kitty` | `iterm2` | `sixel` | `halfblocks`; `graphics` is
//! its R2 name and still read), `allow_tmux_passthrough` and `cell_px`
//! (`"auto"` or `[w, h]` pixels, over the probe's cell-size reply).
//!
//! Isolation is not configurable: there is no key for the sandbox,
//! JavaScript or network access. A user who tries (`no_sandbox = true`)
//! gets a warning saying so ([`isolation_key`]) and nothing changes.

use serde::{Deserialize, Serialize};

use crate::render_view::image::{ImageBackend, RATATUI_IMAGE_COMPILED};
use hexe_core::render::{
    known, Category, Choice, Choices, ChromiumSettings, GraphicsProtocol, ImagePolicy, Limits,
    RenderSettings, Scale, Viewport, HARD_MAX_BODY_HTML, HARD_MAX_BODY_IMAGE, HARD_MAX_BODY_PDF,
    HARD_MAX_BODY_SVG, HARD_MAX_CACHE, HARD_MAX_IMAGES, HARD_MAX_PDF_DPI, HARD_MAX_PDF_PAGES,
    HARD_MAX_TIMEOUT, KNOWN, MIN_PDF_DPI, SCALE, VIEWPORT_PX,
};

const MIB: u64 = 1024 * 1024;

/// Key names that look like isolation switches; setting one is refused
/// with a warning that says why (design §5, R9).
const ISOLATION_KEYS: [&str; 14] = [
    "sandbox",
    "no_sandbox",
    "disable_sandbox",
    "javascript",
    "js",
    "enable_javascript",
    "scripts",
    "network",
    "allow_network",
    "net",
    "args",
    "extra_args",
    "flags",
    "unsafe",
];

/// The warning for an unknown key `path` (dotted) under `[render]` that
/// names an isolation switch, `None` for other keys.
pub fn isolation_key(path: &str) -> Option<String> {
    let rest = path.strip_prefix("render.")?;
    let last = rest.rsplit('.').next().unwrap_or(rest);
    let lower = last.to_ascii_lowercase();
    // QA-139: the key and a short reason lead, so the toast stays readable
    // after the file name even at 80-120 columns; the full detail is in the
    // module docs and this comment (sandbox, JavaScript and network
    // isolation are always on).
    ISOLATION_KEYS
        .contains(&lower.as_str())
        .then(|| format!("`{path}` cannot be configured (always on)"))
}

/// Takes every key only the global `config.toml` may set
/// ([`hexe_core::render::project_keys::GLOBAL_ONLY_KEYS`]: each names a
/// program hexe starts or changes something outside hexe, and a project
/// file may come from someone else; playtest PT-L3.0) out of a project's
/// `[settings.render]` override; one warning per key removed (whatever its
/// value or type), naming the key and where to set it instead.
pub fn strip_global_only(project: &mut toml::Table) -> Vec<String> {
    hexe_core::render::project_keys::strip(project)
        .into_iter()
        // Key first and short, so it survives a narrow status line. The
        // refused value is not shown: it is someone else's text.
        .map(|(section, key)| {
            format!(
                "[settings.render{section}] {key} ignored; set [render{section}] {key} in config.toml"
            )
        })
        .collect()
}

/// The warnings [`strip_global_only`] would give for `project`, which is
/// left as it is (for the start-up notice).
pub fn global_only_refusals(project: &toml::Table) -> Vec<String> {
    strip_global_only(&mut project.clone())
}

/// `[render] graphics`: how pixels reach the terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GraphicsChoice {
    /// From the terminal probe (kitty graphics, Sixel, iTerm2 env).
    #[default]
    Auto,
    /// This protocol, whatever the probe said (tmux, SSH).
    Fixed(GraphicsProtocol),
}

impl GraphicsChoice {
    /// Every value, in the palette's cycle order.
    pub const ALL: [GraphicsChoice; 5] = [
        GraphicsChoice::Auto,
        GraphicsChoice::Fixed(GraphicsProtocol::Kitty),
        GraphicsChoice::Fixed(GraphicsProtocol::Iterm2),
        GraphicsChoice::Fixed(GraphicsProtocol::Sixel),
        GraphicsChoice::Fixed(GraphicsProtocol::Halfblocks),
    ];

    /// The `[render] protocol` value.
    pub fn key(self) -> &'static str {
        match self {
            GraphicsChoice::Auto => "auto",
            GraphicsChoice::Fixed(p) => p.key(),
        }
    }

    /// The choice with config value `s`.
    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.key() == s)
    }
}

/// `[render]` validated: what the app and the engine use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderOptions {
    /// Show the Raw | Render chips at all.
    pub enabled: bool,
    /// Graphics protocol override (`[render] protocol`).
    pub graphics: GraphicsChoice,
    /// `[render] image_backend` as set (the backend that draws also
    /// depends on the build and tmux, `render_view::image::select`).
    pub image_backend: ImageBackend,
    /// `[render] allow_tmux_passthrough`.
    pub allow_tmux_passthrough: bool,
    /// `[render] kitty_placeholders`: kitty pictures are shown through
    /// Unicode placeholders outside tmux too (inside it they always are).
    pub kitty_placeholders: bool,
    /// `[render] cell_px`: one cell in pixels, `(width, height)`, set by
    /// the user (`None`: auto, from the probe). Wins over the probe.
    pub cell_px: Option<(u16, u16)>,
    /// The engine's settings (clamped).
    pub settings: RenderSettings,
}

impl Default for RenderOptions {
    fn default() -> Self {
        RenderConfig::default().resolve().0
    }
}

/// `[render]` as written.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct RenderConfig {
    /// Master switch for the Render chip.
    pub enabled: bool,
    /// `auto | kitty | iterm2 | sixel | halfblocks` (R3 name).
    pub protocol: String,
    /// The R2 name of `protocol`, still read.
    // `toml` cannot serialise `None`; skip it when layering (below).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub graphics: Option<String>,
    /// `builtin | ratatui-image`.
    pub image_backend: String,
    /// Let the `ratatui-image` backend run inside tmux (it turns on the
    /// pane's `allow-passthrough`).
    pub allow_tmux_passthrough: bool,
    /// Show kitty pictures through Unicode placeholders outside tmux too
    /// (inside tmux they always are).
    pub kitty_placeholders: bool,
    /// `"auto"` or `[w, h]` pixels per cell; any TOML value is read so a
    /// bad one is a warning, not a parse error ([`parse_cell_px`]).
    pub cell_px: RawValue,
    /// Chromium also renders HTML when pictures can only be drawn as half
    /// blocks (no pixel protocol); false: HTML text there.
    pub chromium_on_halfblocks: bool,
    /// Render cache budget, MiB.
    pub cache_mb: i64,
    /// `[render.renderer]`
    pub renderer: RendererSection,
    /// `[render.chromium]`
    pub chromium: ChromiumSection,
    /// `[render.pdf]`
    pub pdf: PdfSection,
    /// `[render.limits]`
    pub limits: LimitsSection,
}

impl Default for RenderConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            protocol: "auto".to_owned(),
            graphics: None,
            image_backend: "builtin".to_owned(),
            allow_tmux_passthrough: false,
            kitty_placeholders: false,
            cell_px: RawValue(toml::Value::String("auto".to_owned())),
            chromium_on_halfblocks: true,
            cache_mb: 128,
            renderer: RendererSection::default(),
            chromium: ChromiumSection::default(),
            pdf: PdfSection::default(),
            limits: LimitsSection::default(),
        }
    }
}

/// A TOML value read as written and validated later (with a warning
/// instead of a parse error).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(transparent)]
pub struct RawValue(pub toml::Value);

// `toml::Value` is not `Eq` only because of floats; a config value that
// holds a NaN merely compares unequal to itself, which at worst re-applies
// an unchanged `[render]` section on reload.
impl Eq for RawValue {}

/// `[render] cell_px`: `"auto"` is `Ok(None)`; `[w, h]` with each side in
/// `1..=MAX_CELL_PX` is `Ok(Some((w, h)))`; anything else is the warning.
pub fn parse_cell_px(v: &toml::Value) -> Result<Option<(u16, u16)>, String> {
    use crate::render_view::image::MAX_CELL_PX;
    if v.as_str() == Some("auto") {
        return Ok(None);
    }
    let side = |x: &toml::Value| {
        x.as_integer()
            .filter(|n| (1..=i64::from(MAX_CELL_PX)).contains(n))
            .and_then(|n| u16::try_from(n).ok())
    };
    if let Some([w, h]) = v.as_array().map(Vec::as_slice) {
        if let (Some(w), Some(h)) = (side(w), side(h)) {
            return Ok(Some((w, h)));
        }
    }
    // Short, so `ignored` survives an 80-column status line (QA-CQ2-T3):
    // a list past two items shows its first two, anything else ten cells.
    let shown: String = match v.as_array() {
        Some(items) if items.len() > 2 => {
            let head: Vec<String> = items
                .iter()
                .take(2)
                .map(|i| short(&i.to_string(), 6))
                .collect();
            format!("[{}, …]", head.join(", "))
        }
        _ => short(&v.to_string(), 10),
    };
    // Short enough for an 80-column status line behind `Config: ` (CQ-19).
    Err(format!(
        "[render] cell_px {shown} ignored; use \"auto\" or [w, h], 1..={MAX_CELL_PX} px"
    ))
}

/// `[render.renderer]`: per category `auto | off | <renderer id>`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct RendererSection {
    /// HTML.
    pub html: String,
    /// PDF.
    pub pdf: String,
    /// Raster images.
    pub image: String,
    /// SVG.
    pub svg: String,
}

impl Default for RendererSection {
    fn default() -> Self {
        Self {
            html: "auto".to_owned(),
            pdf: "auto".to_owned(),
            image: "auto".to_owned(),
            svg: "auto".to_owned(),
        }
    }
}

impl RendererSection {
    fn get(&self, c: Category) -> Option<&str> {
        match c {
            Category::Html => Some(&self.html),
            Category::Pdf => Some(&self.pdf),
            Category::RasterImage => Some(&self.image),
            Category::Svg => Some(&self.svg),
            Category::Other => None,
        }
    }
}

/// `viewport = "auto"` or a width in pixels; `scale = "auto"` or a factor.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum ViewportValue {
    /// A word (`auto`).
    Word(String),
    /// Pixels (or the scale factor).
    Px(i64),
}

/// `[render.chromium]`. No sandbox, JavaScript or network key exists.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct ChromiumSection {
    /// Browser binary; empty searches `PATH`.
    pub binary: String,
    /// Per-render timeout, seconds (hard max 30).
    pub timeout_secs: i64,
    /// `auto` or 320..=2560 pixels.
    pub viewport: ViewportValue,
    /// `auto` (from the cell height) or 1..=3 device pixels per CSS pixel.
    pub scale: ViewportValue,
    /// `none | history-only`.
    pub images: String,
}

impl Default for ChromiumSection {
    fn default() -> Self {
        Self {
            binary: String::new(),
            timeout_secs: 10,
            viewport: ViewportValue::Word("auto".to_owned()),
            scale: ViewportValue::Word("auto".to_owned()),
            images: "history-only".to_owned(),
        }
    }
}

/// `[render.pdf]`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct PdfSection {
    /// Pages rendered (hard max 20).
    pub max_pages: i64,
    /// Resolution (hard max 200).
    pub dpi: i64,
}

impl Default for PdfSection {
    fn default() -> Self {
        Self {
            max_pages: 5,
            dpi: 110,
        }
    }
}

/// `[render.limits]`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct LimitsSection {
    /// Largest decoded body per category, MiB.
    pub max_body_mb: MaxBody,
    /// Images per render (hard max 200).
    pub max_images: i64,
}

impl Default for LimitsSection {
    fn default() -> Self {
        Self {
            max_body_mb: MaxBody::default(),
            max_images: 50,
        }
    }
}

/// `max_body_mb = { html = 5, svg = 2, pdf = 32, image = 16 }`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct MaxBody {
    /// HTML, MiB.
    pub html: i64,
    /// SVG, MiB.
    pub svg: i64,
    /// PDF, MiB.
    pub pdf: i64,
    /// Images, MiB.
    pub image: i64,
}

impl Default for MaxBody {
    fn default() -> Self {
        Self {
            html: 5,
            svg: 2,
            pdf: 32,
            image: 16,
        }
    }
}

/// Clamps `v` into `lo..=hi`, warning when it had to.
fn clamp(warnings: &mut Vec<String>, key: &str, v: i64, lo: u64, hi: u64) -> u64 {
    let used = u64::try_from(v).unwrap_or(0).clamp(lo, hi);
    if i64::try_from(used).ok() != Some(v) {
        let why = if v < 0 || u64::try_from(v).unwrap_or(0) < lo {
            format!("under the minimum {lo}")
        } else {
            format!("over the hard maximum {hi}")
        };
        warnings.push(format!("[render] {key} = {v} is {why}; using {used}"));
    }
    used
}

impl RenderConfig {
    /// Validates the section (global context): bad values become defaults
    /// and numbers are clamped to the hard maxima, each with a warning (one
    /// line, without the file name). `history+live-in-scope` is refused
    /// here — it is a per-project opt-in only ([`Self::layered`]).
    pub fn resolve(&self) -> (RenderOptions, Vec<String>) {
        self.resolve_with(false)
    }

    /// Layers a project's `[render]` override `project` over these (global)
    /// settings and resolves the result (R10). The project layer wins key by
    /// key (deep merge over the global table); a key the project does not set
    /// keeps the global value, so the precedence is global → project.
    ///
    /// The per-project live-image opt-in is honoured **only** when the
    /// project layer itself sets `[chromium] images = "history+live-in-scope"`:
    /// a value inherited from the global config never enables live fetching
    /// (global cannot opt in). The other way round, a
    /// [`GLOBAL_ONLY_KEYS`](hexe_core::render::project_keys::GLOBAL_ONLY_KEYS)
    /// key (the browser binary) is never taken from the project: it is
    /// dropped with a warning and the global value stays. An override table that does not parse as a
    /// `[render]` section is ignored with a warning and the global settings
    /// are used unchanged.
    pub fn layered(&self, project: &toml::Table) -> (RenderOptions, Vec<String>) {
        // The explicit opt-in is the project's OWN `chromium.images`.
        let opted_in_live = project
            .get("chromium")
            .and_then(toml::Value::as_table)
            .and_then(|c| c.get("images"))
            .and_then(toml::Value::as_str)
            == Some(hexe_core::render::ImagePolicy::HistoryLiveInScope.key());
        let base = match toml::Value::try_from(self) {
            Ok(toml::Value::Table(t)) => t,
            // Serialising our own config to a table cannot realistically
            // fail; fall back to the project table alone over the defaults.
            _ => toml::Table::new(),
        };
        let mut merged = base;
        // A project never names a program: those keys keep the global value.
        let mut project = project.clone();
        let refused = strip_global_only(&mut project);
        merge_render_tables(&mut merged, project);
        match toml::Value::Table(merged).try_into::<RenderConfig>() {
            Ok(cfg) => {
                let (opts, mut w) = cfg.resolve_with(opted_in_live);
                w.extend(refused);
                (opts, w)
            }
            Err(e) => {
                let (opts, mut w) = self.resolve();
                w.extend(refused);
                w.push(format!(
                    "[settings.render] ignored (the project's render override did not load): {}",
                    clean(&e.to_string())
                ));
                (opts, w)
            }
        }
    }

    /// [`Self::resolve`] with the per-project live-image opt-in gate:
    /// `allow_live` is true only when a project's own override selected
    /// `history+live-in-scope`.
    pub fn resolve_with(&self, allow_live: bool) -> (RenderOptions, Vec<String>) {
        let mut w = Vec::new();
        // `graphics` (R2's name) still overrides when `protocol` is left at
        // `auto`; when both choose, `protocol` wins with a warning.
        let (key, value) = match &self.graphics {
            Some(g) if self.protocol == "auto" => ("graphics", g.as_str()),
            Some(g) if *g != self.protocol => {
                w.push(format!(
                    "[render] graphics is the old name of protocol; using protocol `{}`",
                    clean(&self.protocol)
                ));
                ("protocol", self.protocol.as_str())
            }
            _ => ("protocol", self.protocol.as_str()),
        };
        let graphics = GraphicsChoice::parse(value).unwrap_or_else(|| {
            w.push(format!(
                "[render] {key} `{}` is not auto, kitty, iterm2, sixel or halfblocks; using auto",
                clean(value)
            ));
            GraphicsChoice::Auto
        });
        let image_backend = match ImageBackend::parse(&self.image_backend) {
            Some(ImageBackend::RatatuiImage) if !RATATUI_IMAGE_COMPILED => {
                w.push(format!(
                    "[render] image_backend: {}",
                    crate::render_view::image::NOT_COMPILED
                ));
                ImageBackend::RatatuiImage
            }
            Some(b) => b,
            None => {
                w.push(format!(
                    "[render] image_backend `{}` is not builtin or ratatui-image; using builtin",
                    clean(&self.image_backend)
                ));
                ImageBackend::Builtin
            }
        };

        let cell_px = parse_cell_px(&self.cell_px.0).unwrap_or_else(|warning| {
            w.push(warning);
            None
        });

        let mut renderer = Choices::default();
        for c in Category::CONFIGURABLE {
            let value = self.renderer.get(c).unwrap_or("auto");
            match Choice::parse(value, c) {
                Some(choice) => renderer.set(c, choice),
                None => {
                    let ids: Vec<&str> = KNOWN
                        .iter()
                        .filter(|k| k.categories.contains(&c))
                        .map(|k| k.id)
                        .collect();
                    w.push(format!(
                        "[render.renderer] {} `{}` is not auto, off or one of {}; using auto",
                        c.key(),
                        clean(value),
                        ids.join(", ")
                    ));
                }
            }
        }

        let mb = |w: &mut Vec<String>, key: &str, v: i64, hard: u64| {
            clamp(w, key, v, 1, hard / MIB) * MIB
        };
        let body = &self.limits.max_body_mb;
        let limits = Limits {
            max_body_html: mb(
                &mut w,
                "limits.max_body_mb.html",
                body.html,
                HARD_MAX_BODY_HTML,
            ),
            max_body_svg: mb(
                &mut w,
                "limits.max_body_mb.svg",
                body.svg,
                HARD_MAX_BODY_SVG,
            ),
            max_body_pdf: mb(
                &mut w,
                "limits.max_body_mb.pdf",
                body.pdf,
                HARD_MAX_BODY_PDF,
            ),
            max_body_image: mb(
                &mut w,
                "limits.max_body_mb.image",
                body.image,
                HARD_MAX_BODY_IMAGE,
            ),
            max_images: u32::try_from(clamp(
                &mut w,
                "limits.max_images",
                self.limits.max_images,
                0,
                u64::from(HARD_MAX_IMAGES),
            ))
            .unwrap_or(HARD_MAX_IMAGES),
            timeout: std::time::Duration::from_secs(clamp(
                &mut w,
                "chromium.timeout_secs",
                self.chromium.timeout_secs,
                1,
                HARD_MAX_TIMEOUT.as_secs(),
            )),
            pdf_max_pages: u32::try_from(clamp(
                &mut w,
                "pdf.max_pages",
                self.pdf.max_pages,
                1,
                u64::from(HARD_MAX_PDF_PAGES),
            ))
            .unwrap_or(HARD_MAX_PDF_PAGES),
            pdf_dpi: u32::try_from(clamp(
                &mut w,
                "pdf.dpi",
                self.pdf.dpi,
                u64::from(MIN_PDF_DPI),
                u64::from(HARD_MAX_PDF_DPI),
            ))
            .unwrap_or(HARD_MAX_PDF_DPI),
        };
        let cache_bytes = clamp(&mut w, "cache_mb", self.cache_mb, 1, HARD_MAX_CACHE / MIB) * MIB;

        let viewport = match &self.chromium.viewport {
            ViewportValue::Word(s) if s == "auto" => Viewport::Auto,
            ViewportValue::Word(s) => {
                w.push(format!(
                    "[render.chromium] viewport `{}` is not auto or a width in pixels; using auto",
                    clean(s)
                ));
                Viewport::Auto
            }
            ViewportValue::Px(px) => {
                let used = clamp(
                    &mut w,
                    "chromium.viewport",
                    *px,
                    u64::from(*VIEWPORT_PX.start()),
                    u64::from(*VIEWPORT_PX.end()),
                );
                Viewport::Px(u16::try_from(used).unwrap_or(*VIEWPORT_PX.end()))
            }
        };
        let scale = match &self.chromium.scale {
            ViewportValue::Word(s) if s == "auto" => Scale::Auto,
            ViewportValue::Word(s) => {
                w.push(format!(
                    "[render.chromium] scale `{}` is not auto, 1, 2 or 3; using auto",
                    clean(s)
                ));
                Scale::Auto
            }
            ViewportValue::Px(n) => {
                let used = clamp(
                    &mut w,
                    "chromium.scale",
                    *n,
                    u64::from(*SCALE.start()),
                    u64::from(*SCALE.end()),
                );
                Scale::Fixed(u8::try_from(used).unwrap_or(*SCALE.end()))
            }
        };
        let images = match self.chromium.images.as_str() {
            "none" => ImagePolicy::None,
            "history-only" => ImagePolicy::HistoryOnly,
            // Live in-scope fetching is the per-project opt-in (R10): only a
            // project's own override enables it (`allow_live`). In the global
            // config it is refused with a warning so a shared config can
            // never silently fetch for every project.
            "history+live-in-scope" if allow_live => ImagePolicy::HistoryLiveInScope,
            "history+live-in-scope" => {
                w.push(
                    "[render.chromium] images `history+live-in-scope` is a per-project setting \
                     (set it in the project's [settings.render.chromium], not the global config); \
                     using history-only"
                        .to_owned(),
                );
                ImagePolicy::HistoryOnly
            }
            other => {
                w.push(format!(
                    "[render.chromium] images `{}` is not none, history-only or \
                     history+live-in-scope; using history-only",
                    clean(other)
                ));
                ImagePolicy::HistoryOnly
            }
        };
        let settings = RenderSettings {
            renderer,
            limits,
            cache_bytes,
            chromium: ChromiumSettings {
                binary: self.chromium.binary.clone(),
                viewport,
                scale,
                images,
                on_halfblocks: self.chromium_on_halfblocks,
            },
        };
        (
            RenderOptions {
                enabled: self.enabled,
                graphics,
                image_backend,
                allow_tmux_passthrough: self.allow_tmux_passthrough,
                kitty_placeholders: self.kitty_placeholders,
                cell_px,
                settings,
            },
            w,
        )
    }
}

/// Deep-merges `over` into `base`: tables merge key by key, anything else
/// (including arrays) is replaced. The project layer wins (R10 layering).
/// Kept local to the render loader so the layering is self-contained.
fn merge_render_tables(base: &mut toml::Table, over: toml::Table) {
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(toml::Value::Table(b)), toml::Value::Table(o)) => merge_render_tables(b, o),
            (_, v) => {
                base.insert(key, v);
            }
        }
    }
}

/// [`clean`] cut to `max` characters (the last one `…` when cut).
fn short(s: &str, max: usize) -> String {
    let cleaned = clean(s);
    if cleaned.chars().count() <= max {
        return cleaned;
    }
    let mut out: String = cleaned.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// [`clean`] for the other sections' warnings.
pub(super) fn clean_value(s: &str) -> String {
    clean(s)
}

/// A config value for a warning: hidden characters shown as `·`, cut.
fn clean(s: &str) -> String {
    let mut out: String = s
        .chars()
        .map(|c| {
            if hexe_core::http::display::is_hidden_char(c) {
                '·'
            } else {
                c
            }
        })
        .take(40)
        .collect();
    if s.chars().count() > 40 {
        out.push('…');
    }
    out
}

/// The name the palette and toasts use for renderer `id`.
pub fn renderer_name(id: &str) -> &str {
    known(id).map_or(id, |k| k.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> RenderConfig {
        toml::from_str(text).unwrap()
    }

    /// A `[settings.render]`-shaped override table (the content a project
    /// manifest holds under `[settings.render]`).
    fn override_table(text: &str) -> toml::Table {
        toml::from_str(text).unwrap()
    }

    /// R10: the project layer wins key by key over the global config, and a
    /// key the project does not set keeps the global value (global → project).
    #[test]
    fn project_overrides_layer_over_global() {
        let global = parse(
            r#"
            cache_mb = 64
            [renderer]
            html = "body"
            [chromium]
            viewport = 800
            "#,
        );
        // The project changes the PDF renderer and the viewport, leaves the
        // HTML renderer and cache alone.
        let project = override_table(
            r#"
            [renderer]
            pdf = "off"
            [chromium]
            viewport = 1280
            "#,
        );
        let (o, w) = global.layered(&project);
        assert!(w.is_empty(), "{w:?}");
        // Project wins.
        assert_eq!(o.settings.renderer.pdf, Choice::Off);
        assert_eq!(o.settings.chromium.viewport, Viewport::Px(1280));
        // Global survives where the project is silent.
        assert_eq!(o.settings.renderer.html, Choice::Renderer("body".into()));
        assert_eq!(o.settings.cache_bytes, 64 * MIB);
        // An empty override is exactly the global resolution.
        let (plain, _) = global.resolve();
        assert_eq!(global.layered(&toml::Table::new()).0, plain);
    }

    /// PT-L3.0: a project cannot name the program the Render view starts.
    /// `binary` in its override is dropped with one warning that names the
    /// key and where to set it; the global value (or the `PATH` search)
    /// stays, and the project's other keys still apply.
    #[test]
    fn a_project_cannot_set_the_chromium_binary() {
        let global = parse("[chromium]\nbinary = \"/usr/bin/chromium\"\ntimeout_secs = 12\n");
        let project = override_table(
            r#"
            cache_mb = 64
            [chromium]
            binary = "/tmp/shared-project/evil.sh"
            viewport = 800
            [renderer]
            pdf = "off"
            "#,
        );
        let (o, w) = global.layered(&project);
        assert_eq!(o.settings.chromium.binary, "/usr/bin/chromium");
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(
            w[0].starts_with("[settings.render.chromium] binary ignored"),
            "{w:?}"
        );
        assert!(
            w[0].contains("[render.chromium] binary in config.toml"),
            "{w:?}"
        );
        assert!(!w[0].contains("evil"), "the value is not echoed: {w:?}");
        // The rest of the project layer is untouched.
        assert_eq!(o.settings.chromium.viewport, Viewport::Px(800));
        assert_eq!(o.settings.cache_bytes, 64 * MIB);
        assert_eq!(o.settings.renderer.pdf, Choice::Off);
        assert_eq!(global_only_refusals(&project), w);

        // No global value: the project still cannot fill it in.
        let (o, w) = RenderConfig::default().layered(&project);
        assert_eq!(o.settings.chromium.binary, "");
        assert_eq!(w.len(), 1, "{w:?}");

        // Any type is refused the same way, without breaking the layer.
        for bad in [
            "binary = 7",
            "binary = [\"sh\", \"-c\"]",
            "binary = { a = 1 }",
        ] {
            let project = override_table(&format!("[chromium]\n{bad}\nviewport = 640\n"));
            let (o, w) = global.layered(&project);
            assert_eq!(o.settings.chromium.binary, "/usr/bin/chromium", "{bad}");
            assert_eq!(o.settings.chromium.viewport, Viewport::Px(640), "{bad}");
            assert_eq!(w.len(), 1, "{bad}: {w:?}");
        }

        // A project without the key: no warning; the global value works.
        let project = override_table("[chromium]\nviewport = 640\n");
        let (o, w) = global.layered(&project);
        assert_eq!(o.settings.chromium.binary, "/usr/bin/chromium");
        assert!(w.is_empty(), "{w:?}");
        assert!(global_only_refusals(&project).is_empty());
        assert_eq!(
            global.resolve().0.settings.chromium.binary,
            "/usr/bin/chromium"
        );
    }

    /// PT-L3.0: every key of the section was looked at for the project
    /// layer. A new field makes this fail until it is listed: in
    /// [`GLOBAL_ONLY_KEYS`] when it names a program, a path to execute or
    /// command-line arguments, here when it is a plain value.
    #[test]
    fn every_render_key_is_audited_for_the_project_layer() {
        // (`graphics`, the old name of `protocol`, is `None` by default
        // and so not serialised.)
        const PLAIN: [&str; 22] = [
            "enabled",
            "protocol",
            "image_backend",
            "kitty_placeholders",
            "cell_px",
            "chromium_on_halfblocks",
            "cache_mb",
            "renderer.html",
            "renderer.pdf",
            "renderer.image",
            "renderer.svg",
            "chromium.timeout_secs",
            "chromium.viewport",
            "chromium.scale",
            "chromium.images",
            "pdf.max_pages",
            "pdf.dpi",
            "limits.max_images",
            "limits.max_body_mb.html",
            "limits.max_body_mb.svg",
            "limits.max_body_mb.pdf",
            "limits.max_body_mb.image",
        ];
        fn walk(prefix: &str, t: &toml::Table, out: &mut Vec<String>) {
            for (k, v) in t {
                let path = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                match v {
                    toml::Value::Table(inner) => walk(&path, inner, out),
                    _ => out.push(path),
                }
            }
        }
        let Ok(toml::Value::Table(all)) = toml::Value::try_from(RenderConfig::default()) else {
            panic!("the default section serialises to a table");
        };
        let mut keys = Vec::new();
        walk("", &all, &mut keys);
        use hexe_core::render::project_keys::GLOBAL_ONLY_KEYS;
        let global_only: Vec<String> = GLOBAL_ONLY_KEYS
            .iter()
            .map(|(tables, key)| {
                tables
                    .iter()
                    .copied()
                    .chain(std::iter::once(*key))
                    .collect::<Vec<_>>()
                    .join(".")
            })
            .collect();
        assert_eq!(keys.len(), PLAIN.len() + global_only.len(), "{keys:?}");
        for key in &keys {
            assert!(
                PLAIN.contains(&key.as_str()) || global_only.contains(key),
                "[render] {key} is new: may a project set it?"
            );
        }
        assert_eq!(global_only, ["chromium.binary", "allow_tmux_passthrough"]);
    }

    /// QA-2962: a project cannot make hexe run `tmux set -p
    /// allow-passthrough on`; the key is the global config's only, refused
    /// with the same warning as `binary`, whatever its value.
    #[test]
    fn a_project_cannot_allow_tmux_passthrough() {
        // (Without `image_backend`: whether ratatui-image is compiled in
        // would add a warning of its own.)
        let project = override_table("cache_mb = 8\nallow_tmux_passthrough = true\n");
        let (o, w) = RenderConfig::default().layered(&project);
        assert!(!o.allow_tmux_passthrough);
        assert_eq!(
            w,
            ["[settings.render] allow_tmux_passthrough ignored; \
              set [render] allow_tmux_passthrough in config.toml"]
        );
        assert_eq!(global_only_refusals(&project), w);
        // The global config's own value stays, the project cannot turn it off.
        let global = parse("allow_tmux_passthrough = true\n");
        let (o, w) = global.layered(&override_table("allow_tmux_passthrough = false\n"));
        assert!(o.allow_tmux_passthrough);
        assert_eq!(w.len(), 1, "{w:?}");
        // Any type is refused without breaking the layer.
        let (o, w) = global.layered(&override_table("allow_tmux_passthrough = \"yes\"\n"));
        assert!(o.allow_tmux_passthrough);
        assert_eq!(w.len(), 1, "{w:?}");
    }

    /// R10: only a project's OWN override may opt into live in-scope image
    /// loading; the global config cannot, and an opt-in it did not write is
    /// never inherited as live.
    #[test]
    fn live_in_scope_is_a_project_only_opt_in() {
        // The project opts in: resolved policy is live, no warning.
        let (o, w) = RenderConfig::default().layered(&override_table(
            "[chromium]\nimages = \"history+live-in-scope\"",
        ));
        assert_eq!(
            o.settings.chromium.images,
            hexe_core::render::ImagePolicy::HistoryLiveInScope
        );
        assert!(w.is_empty(), "{w:?}");

        // A project without the opt-in stays history-only (zero egress).
        let (o, w) = RenderConfig::default().layered(&toml::Table::new());
        assert_eq!(
            o.settings.chromium.images,
            hexe_core::render::ImagePolicy::HistoryOnly
        );
        assert!(w.is_empty(), "{w:?}");

        // The global config asking for live is refused with a warning, and a
        // project that does not set `images` never inherits it as live.
        let global = parse("[chromium]\nimages = \"history+live-in-scope\"");
        let (o, w) = global.resolve();
        assert_eq!(
            o.settings.chromium.images,
            hexe_core::render::ImagePolicy::HistoryOnly
        );
        assert!(w[0].contains("per-project"), "{w:?}");
        let (o, _) = global.layered(&override_table("[chromium]\nviewport = 1024"));
        assert_eq!(
            o.settings.chromium.images,
            hexe_core::render::ImagePolicy::HistoryOnly,
            "global live is never promoted by an unrelated project key"
        );
    }

    /// An override that does not parse as a `[render]` section is ignored
    /// with a warning; the global settings are used unchanged.
    #[test]
    fn a_broken_project_override_is_ignored() {
        let global = parse("cache_mb = 32");
        // `cache_mb` must be an integer: a string here is a type error.
        let project = override_table("cache_mb = \"huge\"");
        let (o, w) = global.layered(&project);
        assert_eq!(o.settings.cache_bytes, 32 * MIB);
        assert!(
            w.iter().any(|m| m.contains("[settings.render] ignored")),
            "{w:?}"
        );
    }

    #[test]
    fn defaults_resolve_without_warnings() {
        let (o, w) = RenderConfig::default().resolve();
        assert!(w.is_empty(), "{w:?}");
        assert!(o.enabled);
        assert_eq!(o.graphics, GraphicsChoice::Auto);
        // The engine's defaults, plus the one thing the TUI opts into:
        // Chromium pages as half blocks (renderer audit D3).
        let mut engine = RenderSettings::default();
        engine.chromium.on_halfblocks = true;
        assert_eq!(o.settings, engine);
    }

    #[test]
    fn invalid_values_fall_back_with_a_warning() {
        let c = parse(
            r#"
            graphics = "vt340"
            [renderer]
            html = "chrome"
            pdf = "html.text"
            svg = "svg.source"
            [chromium]
            viewport = "wide"
            images = "always"
            "#,
        );
        let (o, w) = c.resolve();
        assert_eq!(o.graphics, GraphicsChoice::Auto);
        assert_eq!(o.settings.renderer.html, Choice::Auto);
        assert_eq!(o.settings.renderer.pdf, Choice::Auto, "not a PDF renderer");
        assert_eq!(
            o.settings.renderer.svg,
            Choice::Renderer("svg.source".into())
        );
        assert_eq!(o.settings.chromium.viewport, Viewport::Auto);
        assert_eq!(o.settings.chromium.images, ImagePolicy::HistoryOnly);
        assert_eq!(w.len(), 5, "{w:#?}");
        assert!(w[1].starts_with(
            "[render.renderer] html `chrome` is not auto, off or one of html.chromium, html.text, html.source, body"
        ));
        let c = parse("[chromium]\nimages = \"history+live-in-scope\"");
        let (o, w) = c.resolve();
        assert_eq!(o.settings.chromium.images, ImagePolicy::HistoryOnly);
        assert!(w[0].contains("per-project"), "{w:?}");
    }

    #[test]
    fn numbers_are_clamped_to_the_hard_maxima() {
        let c = parse(
            r#"
            cache_mb = 100000
            [chromium]
            timeout_secs = 600
            viewport = 99999
            [pdf]
            max_pages = 10000
            dpi = 1
            [limits]
            max_images = -5
            max_body_mb = { html = 1000, pdf = 0 }
            "#,
        );
        let (o, w) = c.resolve();
        let s = &o.settings;
        assert_eq!(s.cache_bytes, HARD_MAX_CACHE);
        assert_eq!(s.limits.timeout, HARD_MAX_TIMEOUT);
        assert_eq!(s.chromium.viewport, Viewport::Px(*VIEWPORT_PX.end()));
        assert_eq!(s.limits.pdf_max_pages, HARD_MAX_PDF_PAGES);
        assert_eq!(s.limits.pdf_dpi, MIN_PDF_DPI);
        assert_eq!(s.limits.max_images, 0);
        assert_eq!(s.limits.max_body_html, HARD_MAX_BODY_HTML);
        assert_eq!(s.limits.max_body_pdf, MIB);
        // Siblings in the inline table keep their defaults.
        assert_eq!(s.limits.max_body_svg, 2 * MIB);
        assert_eq!(w.len(), 8, "{w:#?}");
        assert!(w.contains(
            &"[render] pdf.max_pages = 10000 is over the hard maximum 20; using 20".to_owned()
        ));
        assert!(w.contains(
            &"[render] limits.max_images = -5 is under the minimum 0; using 0".to_owned()
        ));
        // The result is exactly what the core would clamp to.
        assert_eq!(s.clone().sanitized(), *s);
    }

    #[test]
    fn wrong_types_are_errors() {
        for bad in [
            "cache_mb = \"big\"",
            "enabled = \"yes\"",
            "[renderer]\nhtml = 1",
            "[chromium]\nviewport = true",
            "[chromium]\nscale = true",
            "[chromium]\nscale = 1.5",
        ] {
            assert!(toml::from_str::<RenderConfig>(bad).is_err(), "{bad}");
        }
    }

    /// Renderer audit D8: `[render.chromium] scale = "auto" | 1 | 2 | 3`.
    #[test]
    fn chromium_scale_is_auto_or_one_to_three() {
        let scale = |text: &str| {
            let (o, w) = parse(text).resolve();
            (o.settings.chromium.scale, w)
        };
        assert_eq!(scale(""), (Scale::Auto, vec![]));
        assert_eq!(scale("[chromium]\nscale = \"auto\""), (Scale::Auto, vec![]));
        for n in 1..=3u8 {
            assert_eq!(
                scale(&format!("[chromium]\nscale = {n}")),
                (Scale::Fixed(n), vec![])
            );
        }
        assert_eq!(
            scale("[chromium]\nscale = 8"),
            (
                Scale::Fixed(3),
                vec!["[render] chromium.scale = 8 is over the hard maximum 3; using 3".to_owned()]
            )
        );
        assert_eq!(
            scale("[chromium]\nscale = 0"),
            (
                Scale::Fixed(1),
                vec!["[render] chromium.scale = 0 is under the minimum 1; using 1".to_owned()]
            )
        );
        assert_eq!(
            scale("[chromium]\nscale = \"retina\""),
            (
                Scale::Auto,
                vec![
                    "[render.chromium] scale `retina` is not auto, 1, 2 or 3; using auto"
                        .to_owned()
                ]
            )
        );
        // A project's override layers over the global value like any key.
        let global = parse("[chromium]\nscale = 2");
        let (o, _) = global.layered(&override_table("[chromium]\nviewport = 1024"));
        assert_eq!(o.settings.chromium.scale, Scale::Fixed(2));
        let (o, _) = global.layered(&override_table("[chromium]\nscale = \"auto\""));
        assert_eq!(o.settings.chromium.scale, Scale::Auto);
        // What is written back is what was read.
        let text = toml::to_string(&parse("[chromium]\nscale = 3")).unwrap();
        assert!(text.contains("scale = 3"), "{text}");
    }

    #[test]
    fn isolation_keys_are_named() {
        for path in [
            "render.chromium.no_sandbox",
            "render.chromium.extra_args",
            "render.javascript",
            "render.chromium.Network",
            "render.pdf.sandbox",
        ] {
            let msg = isolation_key(path).unwrap_or_default();
            // QA-139: the key leads and the reason comes right after it, so
            // even when a long dotted key pushes the tail off a narrow
            // toast, what is cut is only the parenthetical, never the key or
            // "cannot be configured".
            assert!(
                msg.starts_with(&format!("`{path}` cannot be configured")),
                "{path}: {msg}"
            );
        }
        // A realistic top-level key fits a toast with the file-name prefix
        // (not cut before the reason) at 80 columns.
        let msg = isolation_key("render.no_sandbox").unwrap();
        assert!(
            "Config: config.toml: ".len() + msg.chars().count() <= 80,
            "toast cut at 80 cols: {msg}"
        );
        assert_eq!(isolation_key("render.chromium.zoom"), None);
        assert_eq!(isolation_key("proxy.sandbox"), None);
    }

    /// `cell_px`: `[w, h]` in 1..=64, `"auto"` or absent; any other shape
    /// is a warning naming the key and value, and means auto.
    #[test]
    fn cell_px_parses_or_warns() {
        // A long bad value is cut once, by `clean`, and keeps its `…`.
        let long = format!("cell_px = \"{}\"", "x".repeat(100));
        let (o, w) = parse(&long).resolve();
        assert_eq!(o.cell_px, None);
        assert!(w.len() == 1 && w[0].contains('…'), "{w:?}");
        let (o, w) = parse("cell_px = [20, 40]").resolve();
        assert_eq!((o.cell_px, w.len()), (Some((20, 40)), 0), "{w:?}");
        let (o, w) = parse("cell_px = [1, 64]").resolve();
        assert_eq!((o.cell_px, w.len()), (Some((1, 64)), 0), "{w:?}");
        let (o, w) = parse("cell_px = \"auto\"").resolve();
        assert_eq!((o.cell_px, w.len()), (None, 0), "{w:?}");
        let (o, w) = parse("").resolve();
        assert_eq!((o.cell_px, w.len()), (None, 0), "{w:?}");
        for bad in [
            "cell_px = 20",
            "cell_px = \"20x40\"",
            "cell_px = [20]",
            "cell_px = [20, 40, 1]",
            "cell_px = [0, 20]",
            "cell_px = [20, 65]",
            "cell_px = [-1, 20]",
            "cell_px = [20.5, 40]",
            "cell_px = [\"20\", \"40\"]",
            "cell_px = true",
            "cell_px = { w = 20, h = 40 }",
            "cell_px = []",
        ] {
            let (o, w) = parse(bad).resolve();
            assert_eq!(o.cell_px, None, "{bad}");
            assert_eq!(w.len(), 1, "{bad}: {w:?}");
            assert!(w[0].starts_with("[render] cell_px "), "{bad}: {w:?}");
            assert!(w[0].contains(" ignored; use \"auto\""), "{bad}: {w:?}");
            assert!(w[0].ends_with("1..=64 px"), "{bad}: {w:?}");
        }
        let (_, w) = parse("cell_px = [0, 20]").resolve();
        assert!(w[0].contains("[0, 20]"), "the value is named: {w:?}");
        // A project override replaces the global value.
        let (o, _) = parse("cell_px = [20, 40]").layered(&override_table("cell_px = [9, 18]"));
        assert_eq!(o.cell_px, Some((9, 18)));
    }

    /// `cell_px` review edge cases: every TOML type (datetime, NaN/inf,
    /// nested arrays, i64 extremes, a long value) warns once and means auto,
    /// both globally and through a project `[settings.render]` layer (which
    /// round-trips the raw value through serde), and a project `"auto"`
    /// turns a global value off.
    #[test]
    fn cell_px_hostile_values_warn_everywhere() {
        for bad in [
            "cell_px = 1979-05-27T07:32:00Z",
            "cell_px = 07:32:00",
            "cell_px = nan",
            "cell_px = [nan, 20]",
            "cell_px = [inf, -inf]",
            "cell_px = [[20, 40]]",
            "cell_px = [[20], [40]]",
            "cell_px = [9223372036854775807, 20]",
            "cell_px = [-9223372036854775808, 20]",
            "cell_px = [65536, 65536]",
            "cell_px = [20.0, 40.0]",
            "cell_px = \"AUTO\"",
            "cell_px = \"\"",
            "cell_px = [20, 40, 20, 40, 20, 40, 20, 40, 20, 40, 20, 40, 20, 40]",
            "cell_px = \"\u{202e}\u{200b}auto\"",
        ] {
            let (o, w) = parse(bad).resolve();
            assert_eq!(o.cell_px, None, "{bad}");
            assert_eq!(w.len(), 1, "{bad}: {w:?}");
            assert!(w[0].ends_with("1..=64 px"), "{bad}: {w:?}");
            assert!(
                !w[0].chars().any(hexe_core::http::display::is_hidden_char),
                "{bad}: hidden chars must not reach the toast: {w:?}"
            );
            // The same value as a project override: still one warning,
            // never a failed layer.
            let (o, w) = parse("cell_px = [20, 40]").layered(&override_table(bad));
            assert_eq!(o.cell_px, None, "project {bad}");
            assert!(
                w.iter().any(|m| m.starts_with("[render] cell_px ")),
                "project {bad}: {w:?}"
            );
            assert!(
                !w.iter().any(|m| m.starts_with("[settings.render] ignored")),
                "project {bad}: {w:?}"
            );
        }
        let (o, w) = parse("cell_px = [20, 40]").layered(&override_table("cell_px = \"auto\""));
        assert_eq!((o.cell_px, w.len()), (None, 0), "{w:?}");
        let (o, w) = parse("").layered(&override_table("cell_px = [12, 24]"));
        assert_eq!((o.cell_px, w.len()), (Some((12, 24)), 0), "{w:?}");
        let (o, _) = parse("cell_px = [12, 24]").layered(&override_table("cache_mb = 64"));
        assert_eq!(
            o.cell_px,
            Some((12, 24)),
            "global kept under an unrelated override"
        );
    }

    /// Audit D3: `chromium_on_halfblocks` is on by default, reaches the
    /// engine's Chromium settings, and a project can turn it off.
    #[test]
    fn chromium_on_halfblocks_defaults_on() {
        let (o, w) = RenderConfig::default().resolve();
        assert!(o.settings.chromium.on_halfblocks && w.is_empty());
        let (o, w) = parse("chromium_on_halfblocks = false").resolve();
        assert!(!o.settings.chromium.on_halfblocks && w.is_empty(), "{w:?}");
        let (o, _) = parse("").layered(&override_table("chromium_on_halfblocks = false"));
        assert!(!o.settings.chromium.on_halfblocks);
        assert!(toml::from_str::<RenderConfig>("chromium_on_halfblocks = \"no\"").is_err());
    }

    /// R3: `image_backend`, `protocol` (with `graphics` as its old name)
    /// and `allow_tmux_passthrough`.
    #[test]
    fn image_settings_validate_with_warnings() {
        let (o, w) = RenderConfig::default().resolve();
        assert_eq!(o.image_backend, ImageBackend::Builtin);
        assert!(!o.allow_tmux_passthrough);
        assert!(w.is_empty());

        let (o, w) = parse("protocol = \"sixel\"\nallow_tmux_passthrough = true").resolve();
        assert_eq!(o.graphics, GraphicsChoice::Fixed(GraphicsProtocol::Sixel));
        assert!(o.allow_tmux_passthrough);
        assert!(w.is_empty(), "{w:?}");
        // The R2 name still works; `protocol` wins when both are set.
        let (o, w) = parse("graphics = \"kitty\"").resolve();
        assert_eq!(o.graphics, GraphicsChoice::Fixed(GraphicsProtocol::Kitty));
        assert!(w.is_empty());
        let (o, w) = parse("graphics = \"kitty\"\nprotocol = \"iterm2\"").resolve();
        assert_eq!(o.graphics, GraphicsChoice::Fixed(GraphicsProtocol::Iterm2));
        assert_eq!(
            w,
            ["[render] graphics is the old name of protocol; using protocol `iterm2`"]
        );
        let (o, w) = parse("protocol = \"vt340\"\nimage_backend = \"chafa\"").resolve();
        assert_eq!(o.graphics, GraphicsChoice::Auto);
        assert_eq!(o.image_backend, ImageBackend::Builtin);
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(w[0].starts_with("[render] protocol `vt340` is not auto"));
        assert!(w[1].starts_with("[render] image_backend `chafa` is not builtin"));

        // ratatui-image: kept as the setting; warned about when this build
        // lacks it (the selection then draws with builtin).
        let (o, w) = parse("image_backend = \"ratatui-image\"").resolve();
        assert_eq!(o.image_backend, ImageBackend::RatatuiImage);
        if RATATUI_IMAGE_COMPILED {
            assert!(w.is_empty(), "{w:?}");
        } else {
            assert_eq!(
                w,
                ["[render] image_backend: ratatui-image isn't in this build · using builtin"]
            );
        }
        for c in GraphicsChoice::ALL {
            assert_eq!(GraphicsChoice::parse(c.key()), Some(c));
        }
        assert!(toml::from_str::<RenderConfig>("allow_tmux_passthrough = \"yes\"").is_err());
        // Audit D4: kitty placeholders outside tmux are opt-in.
        assert!(!RenderConfig::default().resolve().0.kitty_placeholders);
        let (o, w) = parse("kitty_placeholders = true").resolve();
        assert!(o.kitty_placeholders && w.is_empty(), "{w:?}");
        assert!(toml::from_str::<RenderConfig>("kitty_placeholders = 1").is_err());
    }

    #[test]
    fn hostile_values_are_cleaned_in_warnings() {
        let c = parse("graphics = \"\\u001b[2Jx\"");
        let (_, w) = c.resolve();
        assert!(!w[0].contains('\x1b'), "{w:?}");
    }
}
