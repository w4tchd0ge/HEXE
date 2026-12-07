//! [`RenderService`]: the render pipeline (design §4.1).
//!
//! ```text
//! response (full bytes) → SHA-256 → cache hit? → R1 decode (capped)
//!   → classify → resolve (quick switch → [render.renderer] → auto)
//!   → body cap check → renderer with hard timeout → cache → Rendered
//! ```
//!
//! Hashing, decoding and classifying run on tokio's blocking pool; the
//! renderer runs its own work off the caller's thread too. A render is
//! dropped (and its renderer told to stop) at [`Limits::timeout`] or when
//! the caller's cancellation token fires. Failures are not cached.
//!
//! Settings arrive through [`RenderService::configure`], which clamps
//! them to the hard maxima ([`RenderSettings::sanitized`]) and clears the
//! cache whenever they or the environment change. A render that started
//! under older settings still answers its caller but is not cached.

use std::sync::{Arc, Mutex, PoisonError, RwLock};

use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use super::{
    classify_with_charset, hinted_category, known, Availability, CacheKey, Category, Choice,
    RenderCache, RenderEnv, RenderError, RenderInput, RenderOutput, RenderRegistry, RenderSettings,
    Why, TEXT_ID,
};
use crate::http::body::ContentCoding;
use crate::http::decode::{decode_body, DecodeLimits, DecodeStatus};
use crate::http::display::is_hidden_char;
use crate::http::HttpMessage;

/// Longest note, in characters.
const NOTE_CHARS: usize = 120;

/// Longest `Content-Type` quoted in a note, in characters.
const CT_CHARS: usize = 60;

/// What to render.
#[derive(Debug, Clone)]
pub struct RenderRequest {
    /// The response, full (never an editor's cut view).
    pub message: HttpMessage,
    /// A quick-switch renderer id for this response only (`None`: the
    /// configured choice).
    pub choice: Option<String>,
    /// Renderer parameters that change the output; 0 for none. R4: the
    /// pane's text width in cells, which reflowing renderers
    /// ([`Renderer::reflows`](super::Renderer::reflows)) lay out for
    /// (clamped into [`TEXT_WIDTH`](super::TEXT_WIDTH); 0: the default).
    pub params: u64,
    /// The absolute URL the response answered, when the caller knows it
    /// ([`document_url`](super::document_url)); page renderers resolve
    /// relative URLs against it. Not a clean `http(s)` URL: ignored.
    pub url: Option<String>,
}

/// A finished render.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendered {
    /// The body's category.
    pub category: Category,
    /// Id of the renderer that ran.
    pub renderer: &'static str,
    /// Its display name.
    pub renderer_name: &'static str,
    /// What it produced.
    pub output: RenderOutput,
    /// One-line notices about the response (cut decode, body over a cap,
    /// Content-Type mismatch), safe to draw; shown as warnings.
    pub notes: Vec<String>,
    /// One-line notices about this build (a renderer that is not compiled
    /// in or unavailable, so another one showed the body), safe to draw;
    /// shown muted.
    pub build_notes: Vec<String>,
    /// Renderers available for this category, priority order, `(id,
    /// name)`: what the quick switch cycles through.
    pub alternatives: Vec<(&'static str, &'static str)>,
    /// Decoded body length, bytes (at most the decode budget).
    pub decoded_len: usize,
    /// The text width (cells) the output was laid out for, when the
    /// renderer reflows: the front end asks again at another pane width.
    pub width: Option<u16>,
}

/// A render that did not produce output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderFailure {
    /// The body's category, when it got that far.
    pub category: Option<Category>,
    /// Why, one line, safe to draw.
    pub message: String,
    /// Renderers available for the category (the quick switch still works
    /// from a failure, e.g. when the category is `off`).
    pub alternatives: Vec<(&'static str, &'static str)>,
    /// The renderer that failed, when one ran far enough to be named
    /// (R5 QA-542: the Failed header shows `HTML · Chromium`).
    pub renderer: Option<&'static str>,
}

impl RenderFailure {
    fn plain(message: impl Into<String>) -> Self {
        Self {
            category: None,
            message: message.into(),
            alternatives: Vec::new(),
            renderer: None,
        }
    }
}

/// A [`Why`] worth a visible warning (something is wrong here), not just a
/// muted build note (`not compiled in`, `no terminal graphics`: expected
/// facts about the build or terminal). R5 QA-540/541.
fn why_is_fault(why: &Why) -> bool {
    matches!(
        why,
        Why::BinaryMissing { .. } | Why::SandboxUnavailable { .. } | Why::StartFailed { .. }
    )
}

#[derive(Debug)]
struct Config {
    settings: RenderSettings,
    env: RenderEnv,
    generation: u64,
}

/// The engine-side render pipeline. See the [module docs](self).
#[derive(Debug)]
pub struct RenderService {
    registry: RenderRegistry,
    config: RwLock<Config>,
    cache: Mutex<RenderCache<Rendered>>,
}

impl Default for RenderService {
    fn default() -> Self {
        Self::new(RenderRegistry::compiled())
    }
}

/// The decoded, classified body.
struct Prepared {
    body: Arc<[u8]>,
    category: Category,
    complete: bool,
    over_budget: bool,
    content_type: Option<String>,
    charset: Option<String>,
    notes: Vec<String>,
}

impl RenderService {
    /// A service over `registry` with the default settings.
    pub fn new(registry: RenderRegistry) -> Self {
        let settings = RenderSettings::default();
        let budget = usize::try_from(settings.cache_bytes).unwrap_or(usize::MAX);
        for r in registry.all() {
            r.configure(&settings, &RenderEnv::default());
        }
        Self {
            registry,
            config: RwLock::new(Config {
                settings,
                env: RenderEnv::default(),
                generation: 0,
            }),
            cache: Mutex::new(RenderCache::new(budget)),
        }
    }

    /// The renderers.
    pub fn registry(&self) -> &RenderRegistry {
        &self.registry
    }

    /// Applies new settings and environment (clamped to the hard maxima).
    /// When anything changed the cache is emptied and the generation moves
    /// on; returns whether it did.
    pub fn configure(&self, settings: RenderSettings, env: RenderEnv) -> bool {
        let settings = settings.sanitized();
        let budget = usize::try_from(settings.cache_bytes).unwrap_or(usize::MAX);
        let mut c = self.config.write().unwrap_or_else(PoisonError::into_inner);
        if c.settings == settings && c.env == env {
            return false;
        }
        for r in self.registry.all() {
            r.configure(&settings, &env);
        }
        c.settings = settings;
        c.env = env;
        c.generation += 1;
        // Under the config lock, so no render of the old generation can
        // insert after the clear (see `store`).
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .reset(budget);
        true
    }

    /// Attaches the [`ImageSource`](super::ImageSource) every renderer that
    /// loads images (Chromium) resolves paused image requests through (R6).
    /// Called once when the engine has the project history and scope.
    pub fn set_image_source(&self, source: std::sync::Arc<dyn super::ImageSource>) {
        for r in self.registry.all() {
            r.set_image_source(source.clone());
        }
    }

    /// Empties the cache without changing settings.
    pub fn invalidate(&self) {
        let mut c = self.config.write().unwrap_or_else(PoisonError::into_inner);
        c.generation += 1;
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// The settings in effect (clamped).
    pub fn settings(&self) -> RenderSettings {
        self.read().settings.clone()
    }

    /// The environment in effect.
    pub fn env(&self) -> RenderEnv {
        self.read().env
    }

    /// Bumped by every change that emptied the cache.
    pub fn generation(&self) -> u64 {
        self.read().generation
    }

    /// `(entries, bytes)` in the cache.
    pub fn cache_usage(&self) -> (usize, usize) {
        let c = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        (c.len(), c.bytes())
    }

    fn read(&self) -> std::sync::RwLockReadGuard<'_, Config> {
        self.config.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// The highest-priority renderer for `category` that is compiled in
    /// but faulted here (binary missing, sandbox failed), stopping at the
    /// one that was chosen (`chosen_id`). R5 QA-541.
    fn first_fault_before(
        &self,
        category: Category,
        env: &RenderEnv,
        chosen_id: &str,
    ) -> Option<(&'static str, Why)> {
        for r in self.registry.all() {
            if r.id() == chosen_id {
                break;
            }
            if !r.categories().contains(&category) {
                continue;
            }
            // Not one `auto` would have taken here anyway (CQ-13).
            if r.needs_graphics() && !env.has_pixels() {
                continue;
            }
            if let Availability::Unavailable(why) = r.availability(env) {
                if why_is_fault(&why) {
                    return Some((r.name(), why));
                }
            }
        }
        None
    }

    /// Renders `req`. Stops with "cancelled" soon after `cancel` fires.
    pub async fn render(
        &self,
        req: RenderRequest,
        cancel: CancellationToken,
    ) -> Result<Arc<Rendered>, RenderFailure> {
        if cancel.is_cancelled() {
            return Err(RenderFailure::plain(RenderError::Cancelled.to_string()));
        }
        let (settings, env, generation) = {
            let c = self.read();
            (c.settings.clone(), c.env, c.generation)
        };
        let limits = settings.limits;
        let RenderRequest {
            message,
            choice: quick,
            params,
            url,
        } = req;
        let url = url.as_deref().and_then(super::clean_document_url);

        let msg = message.clone();
        let digest = blocking(move || sha256(msg.as_bytes())).await?;
        let key = CacheKey {
            digest,
            choice: quick.clone(),
            params,
            url: url.clone(),
        };
        if let Some(hit) = self
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
        {
            return Ok(hit);
        }
        if cancel.is_cancelled() {
            return Err(RenderFailure::plain(RenderError::Cancelled.to_string()));
        }

        let budget = limits.decode_budget();
        let p = blocking(move || prepare(&message, budget)).await?;
        let category = p.category;
        let alternatives: Vec<(&'static str, &'static str)> = self
            .registry
            .available_for(category, &env)
            .iter()
            .map(|r| (r.id(), r.name()))
            .collect();
        let fail = |message: String, renderer: Option<&'static str>| RenderFailure {
            category: Some(category),
            message: clean_note(&message),
            alternatives: alternatives.clone(),
            renderer,
        };

        let choice = match &quick {
            Some(id) => Choice::Renderer(id.clone()),
            None => settings.renderer.get(category),
        };
        let Some(res) = self.registry.resolve(category, &choice, &env) else {
            return Err(fail(
                if choice == Choice::Off {
                    format!(
                        "Rendering {category} is off · [render.renderer] {} = \"off\"",
                        category.key()
                    )
                } else {
                    format!("No renderer can show {category} here")
                },
                None,
            ));
        };
        let mut notes = p.notes;
        let mut build_notes = Vec::new();
        let mut renderer = res.renderer;
        if let Some((id, why)) = res.fell_back_from {
            let name = known(&id).map_or("That renderer", |k| k.name);
            let line = format!("{name} unavailable ({why}) · showing {}", renderer.name());
            // A fault (binary missing, sandbox failed) is a warning the
            // user should see; `not compiled in` / `no terminal graphics`
            // stay muted build facts (R5 QA-541).
            if why_is_fault(&why) {
                notes.push(line);
            } else {
                build_notes.push(line);
            }
        } else if choice == Choice::Auto && category != Category::Other && renderer.id() == TEXT_ID
        {
            // `auto` found nothing better compiled in: say so, or the
            // source view looks like a broken render (UX R2 decision 4).
            build_notes.push(format!(
                "{} preview isn't in this build · showing the decoded body",
                kind_title(category)
            ));
        }
        // R5 QA-541: under `auto`, `resolve` silently picks the first
        // available renderer, so a Chromium whose binary is missing or
        // whose sandbox failed is never mentioned. Name the highest-
        // priority renderer that is faulted here, so the fallback is not
        // silent.
        if choice == Choice::Auto && category != Category::Other {
            if let Some((name, why)) = self.first_fault_before(category, &env, renderer.id()) {
                notes.push(format!(
                    "{name} unavailable ({why}) · showing {}",
                    renderer.name()
                ));
            }
        }
        if renderer.id() != TEXT_ID {
            let len = u64::try_from(p.body.len()).unwrap_or(u64::MAX);
            let over = limits
                .max_body(category)
                .filter(|max| p.over_budget || len > *max);
            if let Some(max) = over {
                if let Some(text) = self.registry.get(TEXT_ID) {
                    notes.push(format!(
                        "Body is over the {} {category} render limit · showing {}",
                        mib(max),
                        text.name()
                    ));
                    renderer = Arc::clone(text);
                } else {
                    return Err(fail(
                        RenderError::TooLarge {
                            category,
                            limit: max,
                        }
                        .to_string(),
                        None,
                    ));
                }
            }
        }

        let input = RenderInput {
            body: Arc::clone(&p.body),
            category,
            content_type: p.content_type,
            complete: p.complete,
            charset: p.charset,
            width: u16::try_from(params).unwrap_or(u16::MAX),
            url,
        };
        let mut tried: Vec<&'static str> = Vec::new();
        let output = loop {
            match run_one(&*renderer, input.clone(), &limits, &cancel).await {
                Ok(o) => break o,
                // R3/R5: under `auto`, a renderer that fails on this input
                // (a corrupt image, an SVG over its caps) or times out
                // (a heavy page) hands over to the next one in `auto`
                // order, with a visible warning row. A pinned renderer
                // keeps its failure (named, so the header reads
                // `HTML · Chromium`, R5 QA-542).
                Err(e @ (RenderError::Failed(_) | RenderError::TimedOut(_))) => {
                    let name = renderer.name();
                    if choice != Choice::Auto {
                        return Err(fail(e.to_string(), Some(name)));
                    }
                    tried.push(renderer.id());
                    let next = self
                        .registry
                        .available_for(category, &env)
                        .into_iter()
                        .find(|r| !tried.contains(&r.id()));
                    let Some(next) = next else {
                        return Err(fail(e.to_string(), Some(name)));
                    };
                    notes.push(match &e {
                        RenderError::Failed(why) => {
                            format!("{name} failed: {why} · showing {}", next.name())
                        }
                        _ => format!("{name}: {e} · showing {}", next.name()),
                    });
                    renderer = next;
                }
                // R5: a renderer that turns out unavailable when it runs
                // (Chromium's sandbox did not start) is skipped like one
                // that was unavailable up front, whatever was chosen. A
                // fault is a visible warning; expected facts stay muted.
                Err(RenderError::Unavailable(why)) => {
                    let name = renderer.name();
                    tried.push(renderer.id());
                    let next = self
                        .registry
                        .available_for(category, &env)
                        .into_iter()
                        .find(|r| !tried.contains(&r.id()));
                    let Some(next) = next else {
                        return Err(fail(RenderError::Unavailable(why).to_string(), Some(name)));
                    };
                    let line = format!("{name} unavailable ({why}) · showing {}", next.name());
                    if why_is_fault(&why) {
                        notes.push(line);
                    } else {
                        build_notes.push(line);
                    }
                    renderer = next;
                }
                Err(e) => return Err(fail(e.to_string(), Some(renderer.name()))),
            }
        };

        let rendered = Arc::new(Rendered {
            category,
            renderer: renderer.id(),
            renderer_name: renderer.name(),
            output,
            notes: notes.iter().map(|n| clean_note(n)).collect(),
            build_notes: build_notes.iter().map(|n| clean_note(n)).collect(),
            alternatives,
            decoded_len: p.body.len(),
            width: renderer.reflows().then(|| input.text_width()),
        });
        self.store(generation, key, &rendered);
        Ok(rendered)
    }

    /// Caches `value` unless the settings changed since the render began.
    fn store(&self, generation: u64, key: CacheKey, value: &Arc<Rendered>) {
        let c = self.read();
        if c.generation != generation {
            return;
        }
        let cost = value.output.cost()
            + value
                .notes
                .iter()
                .chain(&value.build_notes)
                .map(String::len)
                .sum::<usize>()
            + std::mem::size_of::<Rendered>();
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, Arc::clone(value), cost);
    }
}

/// Runs `renderer` on `input` with the hard timeout; stops on `cancel`.
async fn run_one(
    renderer: &dyn super::Renderer,
    input: RenderInput,
    limits: &super::Limits,
    cancel: &CancellationToken,
) -> Result<RenderOutput, RenderError> {
    let token = cancel.child_token();
    let run = tokio::time::timeout(
        limits.timeout,
        renderer.render(input, limits, token.clone()),
    );
    let result = tokio::select! {
        r = run => match r {
            Ok(r) => r,
            Err(_) => Err(RenderError::TimedOut(limits.timeout)),
        },
        () = cancel.cancelled() => Err(RenderError::Cancelled),
    };
    // Whatever happened, the renderer may stop now.
    token.cancel();
    result
}

/// Runs `f` on the blocking pool.
async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, RenderFailure> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| RenderFailure::plain(format!("render job failed: {e}")))
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    let d = Sha256::digest(bytes);
    // SHA-256 output is always 32 bytes.
    d.as_slice().try_into().unwrap_or([0; 32])
}

/// Decodes and classifies `msg`'s body (blocking pool).
fn prepare(msg: &HttpMessage, budget: u64) -> Prepared {
    // One byte over the budget tells "exactly at the cap" from "over it".
    let limits = DecodeLimits {
        max_output: budget.saturating_add(1),
    };
    let decoded = decode_body(msg, &limits);
    let mut notes = Vec::new();
    let mut over_budget = false;
    let mut bytes = decoded.bytes;
    match &decoded.status {
        DecodeStatus::Complete => {}
        DecodeStatus::Truncated { .. } => {
            over_budget = true;
            notes.push(format!("Decoded body is over {}; cut there", mib(budget)));
        }
        DecodeStatus::Unsupported(c) => notes.push(format!(
            "Content-Encoding {} is not supported · body still encoded",
            coding_name(c)
        )),
        DecodeStatus::Failed(e) => notes.push(format!("Decoding stopped: {e}")),
    }
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > budget {
        over_budget = true;
        bytes.truncate(usize::try_from(budget).unwrap_or(usize::MAX));
    }
    let raw_ct = msg.header_value("content-type");
    // From the whole header: the shown `content_type` is cut at 60 chars.
    let charset = raw_ct.and_then(super::charset::content_type_charset);
    // The declared charset lets UTF-16 markup be recognised (QA-160,
    // QA-390); magic bytes still win, so a raster image cannot be relabelled.
    let category = classify_with_charset(&bytes, charset.as_deref());
    let content_type = raw_ct.map(|v| clip(&String::from_utf8_lossy(v), CT_CHARS));
    if let Some(ct) = &content_type {
        if let Some(hint) = hinted_category(ct) {
            if hint != category {
                notes.push(format!(
                    "Content-Type says {ct}; the bytes look like {}",
                    describe(category)
                ));
            }
        }
    }
    Prepared {
        body: Arc::from(bytes),
        category,
        complete: decoded.status == DecodeStatus::Complete,
        over_budget,
        content_type,
        charset,
        notes,
    }
}

fn coding_name(c: &ContentCoding) -> String {
    match c {
        ContentCoding::Gzip => "gzip".into(),
        ContentCoding::Deflate => "deflate".into(),
        ContentCoding::Brotli => "br".into(),
        ContentCoding::Zstd => "zstd".into(),
        ContentCoding::Compress => "compress".into(),
        ContentCoding::Other(s) => clip(s, 24),
    }
}

/// `HTML`, `Image`: a category at the start of a sentence.
fn kind_title(c: Category) -> &'static str {
    match c {
        Category::RasterImage => "Image",
        Category::Svg => "SVG",
        Category::Html => "HTML",
        Category::Pdf => "PDF",
        Category::Other => "Other",
    }
}

fn describe(c: Category) -> &'static str {
    match c {
        Category::RasterImage => "an image",
        Category::Svg => "SVG",
        Category::Html => "HTML",
        Category::Pdf => "a PDF",
        Category::Other => "something else",
    }
}

/// `n` bytes as `5 MiB` (or KiB below one MiB).
fn mib(n: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    if n < 1024 {
        format!("{n} B")
    } else if n >= MIB && n.is_multiple_of(MIB) {
        format!("{} MiB", n / MIB)
    } else if n >= MIB {
        format!("{:.1} MiB", n as f64 / MIB as f64)
    } else {
        format!("{} KiB", n.div_ceil(1024))
    }
}

/// `s` with hidden characters replaced by `·`, cut to `max` characters.
fn clip(s: &str, max: usize) -> String {
    let mut out: String = s
        .chars()
        .map(|c| if is_hidden_char(c) { '·' } else { c })
        .take(max)
        .collect();
    if s.chars().count() > max {
        out.push('…');
    }
    out
}

fn clean_note(s: &str) -> String {
    clip(s, NOTE_CHARS)
}

#[cfg(test)]
mod tests;
