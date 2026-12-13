//! **Reserved** scanner registration surfaces (post-launch).
//!
//! The scanner engine is not built (Phase H). These surfaces are defined now so
//! the plugin boundary version ([`API_VERSION`](super::API_VERSION)) already
//! covers them and I1 freezes one contract. Only their **metadata** and marker
//! traits exist; there is no engine to drive them yet.
//!
//! Naming: the scanner's detection primitive is a **`matcher`** (the flat
//! 6-matcher model settled 2026-11-14; the 3-channel `Detector` design is
//! superseded). "Oracle" is reserved for the OAST tool ([`crate::oast`]). The
//! live matcher engine lives in [`crate::matcher`] ([`Matcher`], re-exported
//! here); it registers through [`PluginRegistry::register_matcher`](super::PluginRegistry::register_matcher),
//! the same `Registration`-handle boundary this module's [`InsertionDetector`]
//! uses.
//!
//! The one **live** surface here is the pluggable insertion-point detector
//! ([`InsertionDetector`], F3): it has a driving dispatcher today
//! ([`PluginRegistry::discover_insertion_points`](super::PluginRegistry::discover_insertion_points))
//! because insertion discovery, unlike scanning, already exists
//! ([`crate::insertion`]). The built-in discovery registers through it
//! ([`BuiltinInsertionDetector`]), so built-in and community detectors
//! (GraphQL/JWT/protobuf) load the same way.

use crate::findings::Severity;
use crate::http::{HttpMessage, Span};
use crate::insertion::{Context, DiscoverOptions, Encoding, InsertionError, InsertionPoint};

use super::ApiVersion;

/// How intrusive a check is. Intrusive checks are never enabled by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScanClass {
    /// Reads observed traffic; sends nothing.
    Passive,
    /// Sends modified probes.
    Active,
    /// Sends potentially dangerous probes (never default-enabled).
    Intrusive,
}

/// **Reserved.** Static description of a scanner check (passive or active).
///
/// Defined now so the boundary version covers it; the scanner engine that would
/// schedule a check is post-launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckMeta {
    /// Stable, namespaced id (`builtin.sqli`, `vendor.check`).
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// Intrusiveness class.
    pub class: ScanClass,
    /// Whether the check is on by default (forced false for `Intrusive`).
    pub default_enabled: bool,
    /// The boundary version the check was built against.
    pub api_version: ApiVersion,
}

impl CheckMeta {
    /// True once `Intrusive` can never be default-enabled — the invariant the
    /// scanner engine must uphold.
    pub fn effective_default_enabled(&self) -> bool {
        self.default_enabled && self.class != ScanClass::Intrusive
    }
}

pub use crate::matcher::{Matcher, MatcherKind, MatcherMeta};

/// Static description of a pluggable insertion-point detector.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertionDetectorMeta {
    /// Stable, namespaced id (`builtin.insertion`, `vendor.graphql`).
    pub id: String,
    /// Human-readable name.
    pub name: String,
    /// The boundary version the detector was built against.
    pub api_version: ApiVersion,
}

/// A point an [`InsertionDetector`] found, before it is validated against the
/// template. The dispatcher turns it into a checked [`InsertionPoint`]
/// ([`resolve`](Self::resolve)), so a detector cannot bypass the rule-7
/// invariants (bounds, boundaries, non-overlap).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedPoint {
    /// The byte range in the request template.
    pub span: Span,
    /// The hierarchical context label (spec §5 taxonomy).
    pub context: Context,
    /// Display name for the point list.
    pub name: String,
    /// Encoding override; `None` uses the context's default encoding.
    pub encoding: Option<Encoding>,
}

impl DetectedPoint {
    /// A detected point taking its context's default encoding.
    pub fn new(span: Span, context: Context, name: impl Into<String>) -> Self {
        Self {
            span,
            context,
            name: name.into(),
            encoding: None,
        }
    }

    /// Overrides the encoding (for a context whose default does not fit).
    #[must_use]
    pub fn with_encoding(mut self, encoding: Encoding) -> Self {
        self.encoding = Some(encoding);
        self
    }

    /// Validates this point against `template`, returning a checked
    /// [`InsertionPoint`] (bounds, boundaries and base value verified).
    pub fn resolve(&self, template: &HttpMessage) -> Result<InsertionPoint, InsertionError> {
        let encoding = self
            .encoding
            .clone()
            .unwrap_or_else(|| self.context.default_encoding());
        InsertionPoint::new(
            template,
            self.span,
            self.context.clone(),
            &self.name,
            encoding,
        )
    }
}

/// A pluggable insertion-point detector (spec §5: "insertion-point detectors
/// are pluggable, using the same interface as checks"). A detector parses a
/// request and emits points tagged with a [`Context`] label; the community
/// adds GraphQL-field, JWT-claim or protobuf-field detectors through it, and
/// the built-in discovery registers the same way
/// ([`BuiltinInsertionDetector`]).
///
/// Registered with [`Registrar::insertion_detector`](super::Registrar::insertion_detector);
/// the [`Registration`](super::Registration) handle deregisters on drop
/// (rule 8). A panicking detector is contained and disabled, never tripping the
/// terminal-restore hook.
pub trait InsertionDetector: Send + Sync {
    /// Detector metadata.
    fn meta(&self) -> &InsertionDetectorMeta;

    /// Emits the points this detector finds in `request`. `options` carries the
    /// same discovery switches as [`discover_with`](crate::insertion::discover_with)
    /// (header values opt-in). Points are validated by the dispatcher, so an
    /// out-of-bounds or overlapping point is dropped, not fatal.
    fn detect(&self, request: &HttpMessage, options: DiscoverOptions) -> Vec<DetectedPoint>;
}

/// The built-in insertion-point detector: hexe's own
/// [`discover_with`](crate::insertion::discover_with), exposed through the
/// detector boundary so built-ins and plugins register and run the same way.
#[derive(Debug, Clone)]
pub struct BuiltinInsertionDetector {
    meta: InsertionDetectorMeta,
}

impl BuiltinInsertionDetector {
    /// The built-in detector, built against the current boundary version.
    pub fn new() -> Self {
        Self {
            meta: InsertionDetectorMeta {
                id: "builtin.insertion".to_owned(),
                name: "Built-in insertion points".to_owned(),
                api_version: super::API_VERSION,
            },
        }
    }
}

impl Default for BuiltinInsertionDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl InsertionDetector for BuiltinInsertionDetector {
    fn meta(&self) -> &InsertionDetectorMeta {
        &self.meta
    }

    fn detect(&self, request: &HttpMessage, options: DiscoverOptions) -> Vec<DetectedPoint> {
        crate::insertion::discover_with(request, options)
            .points
            .into_iter()
            .map(|p| DetectedPoint {
                span: p.span,
                context: p.context,
                name: p.name,
                encoding: Some(p.encoding),
            })
            .collect()
    }
}

/// Most points one SC7 detector emits for one request (hostile input stays
/// bounded).
pub const MAX_DETECTED_POINTS: usize = 256;

/// The deepest nesting the nested-encoding detector decodes (plan §8:
/// "3-level nesting is capped").
pub const MAX_NESTED_DEPTH: usize = 3;

macro_rules! sc7_detector {
    ($(#[$doc:meta])* $ty:ident, $id:literal, $name:literal, $detect:path) => {
        $(#[$doc])*
        #[derive(Debug, Clone)]
        pub struct $ty {
            meta: InsertionDetectorMeta,
        }

        impl $ty {
            /// The detector, built against the current boundary version.
            pub fn new() -> Self {
                Self {
                    meta: InsertionDetectorMeta {
                        id: $id.to_owned(),
                        name: $name.to_owned(),
                        api_version: super::API_VERSION,
                    },
                }
            }
        }

        impl Default for $ty {
            fn default() -> Self {
                Self::new()
            }
        }

        impl InsertionDetector for $ty {
            fn meta(&self) -> &InsertionDetectorMeta {
                &self.meta
            }

            fn detect(&self, request: &HttpMessage, options: DiscoverOptions) -> Vec<DetectedPoint> {
                let mut found = $detect(request, options);
                found.truncate(MAX_DETECTED_POINTS);
                found
            }
        }
    };
}

sc7_detector!(
    /// SC7.c `nested-encoding`: a base64- or URL-encoded JSON or form blob in
    /// a value gets inner points (layered, [`Encoding::Chain`]), keeping the
    /// carrier's context, named `<carrier>><inner>`.
    NestedEncodingDetector,
    "builtin.nested-encoding",
    "Nested encodings",
    super::detectors::nested::detect
);
sc7_detector!(
    /// SC7.c `jwt`: `jwt.claim` points on the header and claims of a JWT in a
    /// cookie or `Authorization` (layered, [`Encoding::Chain`]).
    JwtDetector,
    "builtin.jwt",
    "JWT claims",
    super::detectors::jwt::detect
);
sc7_detector!(
    /// SC7.c `xml`: `body.xml.text`, `body.xml.attr` and one
    /// `body.xml.prolog` point on an XML body (via `quick-xml`).
    XmlDetector,
    "builtin.xml",
    "XML text and attributes",
    super::detectors::xml::detect
);
sc7_detector!(
    /// SC7.c `graphql`: `graphql.field` points on argument literals inside a
    /// GraphQL document (JSON `query`, `?query=`, `application/graphql`).
    GraphqlDetector,
    "builtin.graphql",
    "GraphQL arguments",
    super::detectors::graphql::detect
);
sc7_detector!(
    /// SC7.c `multipart-meta`: a part's filename (`body.multipart.filename`)
    /// and content type (`body.multipart.type`).
    MultipartMetaDetector,
    "builtin.multipart-meta",
    "Multipart file metadata",
    super::detectors::multipart::detect
);

/// The plugin id the built-in detectors register under.
pub const BUILTIN_DETECTOR_PLUGIN: &str = "builtin";

/// Registers hexe's own detectors on `registry` the way a plugin would
/// (SC7.a): [`BuiltinInsertionDetector`] first, then the SC7.c detectors.
/// Keep the handles; dropping one deregisters its detector (rule 8).
pub fn register_builtin_detectors(
    registry: &super::PluginRegistry,
) -> Result<Vec<super::Registration>, super::PluginError> {
    let detectors: Vec<std::sync::Arc<dyn InsertionDetector>> = vec![
        std::sync::Arc::new(BuiltinInsertionDetector::new()),
        std::sync::Arc::new(NestedEncodingDetector::new()),
        std::sync::Arc::new(JwtDetector::new()),
        std::sync::Arc::new(XmlDetector::new()),
        std::sync::Arc::new(GraphqlDetector::new()),
        std::sync::Arc::new(MultipartMetaDetector::new()),
    ];
    detectors
        .into_iter()
        .map(|d| registry.register_insertion_detector(BUILTIN_DETECTOR_PLUGIN, d))
        .collect()
}

/// A scanner issue's confidence (reserved; distinct from a detector verdict).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Confidence {
    /// High certainty.
    Certain,
    /// Present but could be noise.
    Firm,
    /// Weak signal.
    Tentative,
}

/// **Reserved.** The scanner's unit of output, promoted to a finding by a
/// tester (post-launch; shape fixed here only to version the boundary).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueMeta {
    /// Short title.
    pub title: String,
    /// Severity (reuses the findings model).
    pub severity: Severity,
    /// Confidence.
    pub confidence: Confidence,
}
