//! Errors for loading a check (parsing + compiling) and for running one.

use crate::matcher::MatcherBuildError;
use crate::send::SendError;

/// Why a TOML check could not be loaded (parsed, or compiled into a runnable
/// [`Check`](super::Check)). TOML syntax/unknown-key errors carry their
/// position in the message (via `toml`'s own span-aware `Display`).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum CheckLoadError {
    /// The check file was larger than the accepted cap.
    #[error("check file is too large ({len} bytes, at most {max})")]
    TooLarge {
        /// The offending size.
        len: usize,
        /// The cap.
        max: usize,
    },
    /// The TOML did not parse, or had an unknown/mistyped key. The message
    /// includes the line and column (`toml`'s span-aware report).
    #[error("TOML parse error: {0}")]
    Toml(String),
    /// A field held a value the schema rejects (e.g. an unknown `kind`, a bad
    /// matcher `type`, an out-of-range weight).
    #[error("invalid check `{id}`: {reason}")]
    Invalid {
        /// The check id (or `<unknown>` before it was read).
        id: String,
        /// What was wrong.
        reason: String,
    },
    /// A matcher could not be compiled from its args (e.g. a bad regex).
    #[error("in check `{id}`: {source}")]
    Matcher {
        /// The check id.
        id: String,
        /// The build error.
        #[source]
        source: MatcherBuildError,
    },
    /// A `capture` regex did not compile.
    #[error("in check `{id}`: capture `{name}` has an invalid regex: {message}")]
    CaptureRegex {
        /// The check id.
        id: String,
        /// The capture name.
        name: String,
        /// The compiler's message.
        message: String,
    },
    /// A payload `@file` reference could not be resolved.
    #[error("in check `{id}`: {message}")]
    Payloads {
        /// The check id.
        id: String,
        /// The resolver's message.
        message: String,
    },
    /// The recipe (transmutation chain) did not build.
    #[error("in check `{id}`: recipe did not build: {message}")]
    Recipe {
        /// The check id.
        id: String,
        /// Why.
        message: String,
    },
    /// A named `recipe = "…"` reference could not be resolved.
    #[error("in check `{id}`: recipe `{name}` could not be resolved: {message}")]
    RecipeResolve {
        /// The check id.
        id: String,
        /// The named reference.
        name: String,
        /// Why it could not be resolved.
        message: String,
    },
}

/// Why a check run could not complete. A run that *completes* reports its
/// outcome through [`RunReport`](super::RunReport) (matched / not-matched /
/// inconclusive); this error is for conditions that stop the run before a
/// verdict — out-of-scope targets and transport failures the caller must see.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ScanError {
    /// A probe target (host/port/scheme + path) was not in scope — refused
    /// before anything was sent.
    #[error("target {origin} is not in scope")]
    OutOfScope {
        /// The refused `scheme://authority` origin.
        origin: String,
    },
    /// Building a probe request failed (a stale insertion point, an overlapping
    /// rewrite, a bad template).
    #[error("building a probe request: {0}")]
    BuildRequest(String),
    /// The send engine failed in a way that is not a per-probe result (a plan
    /// or mode error — not a network timeout, which is recorded as a failed
    /// exchange).
    #[error(transparent)]
    Send(#[from] SendError),
    /// The upstream proxy refused the login, and nobody watches this run
    /// who could correct it ([`ScanRunner::with_login_pause`](super::ScanRunner::with_login_pause)):
    /// it stopped at the first refusal.
    #[error("{0}")]
    ProxyLogin(String),
    /// The run was cancelled.
    #[error("scan cancelled")]
    Cancelled,
    /// A required scan-time parameter (`[check.params]`, SC5.a) has no value
    /// and no default: refused before anything is sent.
    #[error("check {check} needs a value for {}", missing.join(", "))]
    MissingParams {
        /// The check id.
        check: String,
        /// The required parameters with no value, in declaration order.
        missing: Vec<String>,
    },
    /// A scan-time parameter value is refused (too long, not a URL, a URL
    /// on another origin): refused before anything is sent.
    #[error("check {check}: {name} {reason}")]
    ParamRefused {
        /// The check id.
        check: String,
        /// The parameter.
        name: String,
        /// Why (lowercase, the params form's words).
        reason: String,
    },
    /// An intrusive check (`class = "intrusive"`) asked to run where
    /// intrusive checks are never run (a profile run, SC6 defence in
    /// depth): refused before anything is sent.
    #[error("check {check} is intrusive · start it from the insertion dropdown with intrusive checks on")]
    Intrusive {
        /// The check id.
        check: String,
    },
    /// Active checks are off (`[scanner] active_checks = false`): no check
    /// that sends requests is started, whoever asks. Refused before
    /// anything is sent.
    #[error("active checks are off · check {check} was not run · turn them on in Your setup or Settings › Scanner")]
    ActiveOff {
        /// The check id.
        check: String,
    },
    /// Intrusive checks are off (`[scanner] intrusive_checks = false`):
    /// refused before anything is sent.
    #[error("intrusive checks are off · check {check} was not run · turn them on in Your setup or Settings › Scanner")]
    IntrusiveOff {
        /// The check id.
        check: String,
    },
}
