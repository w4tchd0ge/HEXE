//! Building blocks for fixture apps: the common pages and the trap wrappers
//! of plan §2 (`random-500`, `waf-block`, `jitter`, `dynamic`, …).

use std::sync::Arc;

use crate::fixture::AppFactory;
use crate::req::{Req, Src};
use crate::server::{App, Ctx, Reply};

/// The same 500 page for every input.
pub const GENERIC_500: &str =
    "<html><body><h1>Internal Server Error</h1><p>Something went wrong. Please try again later.</p></body></html>";

/// A plain results page.
pub const RESULTS: &str =
    "<html><body><h2>Results</h2><p>No results for your search.</p></body></html>";

/// A WAF block page.
pub const BLOCKED: &str =
    "<html><body><h1>403 Forbidden</h1><p>Request blocked by the web application firewall.</p></body></html>";

/// Wraps every app `factory` builds.
pub fn map(factory: AppFactory, wrap: impl Fn(App) -> App + Send + Sync + 'static) -> AppFactory {
    Arc::new(move || wrap(factory()))
}

/// A page with a fresh timestamp, nonce and CSRF token on every response,
/// of varying length, plus `extra`.
pub fn dynamic_page(ctx: &Ctx, extra: &str) -> String {
    let n = ctx.seq.load(std::sync::atomic::Ordering::SeqCst);
    let pad = ".".repeat(16 + (ctx.token().len() * n) % 40);
    format!(
        "<html><head><meta name=\"csrf-token\" content=\"{}\"></head><body>\
         <p>Generated at 2026-12-02T10:{:02}:{:02}Z · nonce {}</p>{extra}<!--{pad}--></body></html>",
        ctx.token(),
        n % 60,
        (n * 7) % 60,
        ctx.token()
    )
}

/// `random-500`: a generic 500 with seeded probability 0.3 in front of
/// `inner`.
pub fn random_500(inner: AppFactory) -> AppFactory {
    map(inner, |app| {
        Arc::new(move |req: &Req, ctx: &Ctx| {
            if ctx.chance(0.3) {
                Reply::new(500, GENERIC_500)
            } else {
                app(req, ctx)
            }
        })
    })
}

/// `waf-block`: a 403 block page for any input from `src` that is not
/// ASCII alphanumeric, in front of `inner`.
pub fn waf(inner: AppFactory, src: Src) -> AppFactory {
    map(inner, move |app| {
        let src = src.clone();
        Arc::new(move |req: &Req, ctx: &Ctx| {
            let v = src.get(req).unwrap_or_default();
            if v.chars().any(|c| !c.is_ascii_alphanumeric()) {
                Reply::new(403, BLOCKED)
            } else {
                app(req, ctx)
            }
        })
    })
}

/// `waf-block` for one character only.
pub fn waf_char(inner: AppFactory, src: Src, ch: char) -> AppFactory {
    map(inner, move |app| {
        let src = src.clone();
        Arc::new(move |req: &Req, ctx: &Ctx| {
            if src.get(req).unwrap_or_default().contains(ch) {
                Reply::new(403, BLOCKED)
            } else {
                app(req, ctx)
            }
        })
    })
}

/// An app that echoes the input from `src` through `render`.
pub fn echo(src: Src, render: impl Fn(&str) -> String + Send + Sync + 'static) -> AppFactory {
    crate::fixture::app(move |req, _ctx| Reply::ok(render(&src.get(req).unwrap_or_default())))
}

/// An app returning `body` for every request.
pub fn fixed(body: &'static str) -> AppFactory {
    crate::fixture::app(move |_req, _ctx| Reply::ok(body))
}

/// `jitter` in real milliseconds (not scaled): `base ± amp`, seeded.
pub fn jitter_real(inner: AppFactory, base_ms: f64, amp_ms: f64) -> AppFactory {
    map(inner, move |app| {
        Arc::new(move |req: &Req, ctx: &Ctx| {
            let ms = (base_ms + amp_ms * ctx.signed_unit()).max(0.0);
            app(req, ctx).delayed(std::time::Duration::from_secs_f64(ms / 1000.0))
        })
    })
}
