//! The built-in passive checks (plan §5): the TOML ones (`kind =
//! "passive"`, shipped under `scanner/checks/passive/`) and the native ones
//! for the structured cases (cookies, CORS, JWT, secrets, CSP, …).
//!
//! The native checks register through the **existing** plugin
//! `passive_check` surface ([`Registrar::passive_check`]) as one built-in
//! plugin, [`PassiveBuiltins`], with surface ids `hexe.passive.<check-id>`;
//! the passive runner files their issues under the plan's check ids
//! (plan §17.11). Each one reads one exchange through
//! [`PassiveCheck::observe`] and never sends.

mod basic_auth_over_http;
mod cacheable_sensitive;
mod cookie_domain_broad;
mod cookie_flags;
mod cookie_prefix_violation;
mod cookie_sent_over_http;
mod cors;
mod credentials_in_url;
mod csp_weak;
mod form_without_csrf_token;
mod graphql_surface;
mod hsts_weak;
mod http_no_https_redirect;
mod internal_address_disclosure;
mod jwt;
mod mixed_content_observed;
mod password_in_get;
mod reflection_inventory;
mod secret_in_response;

use std::sync::Arc;

use crate::plugin::{
    ObservedExchange, PassiveCheck, PassiveHit, PassiveInput, Plugin, PluginContext, PluginError,
    PluginFinding, PluginMeta, Registrar, SurfaceMeta, API_VERSION,
};

use super::super::check::{Check, NoFileResolver};
use super::super::error::CheckLoadError;
use super::BUILTIN_PREFIX;

/// The judging function of one native check.
type Judge = Box<dyn Fn(&PassiveInput<'_>) -> Vec<PassiveHit> + Send + Sync>;

/// One native passive check on the plugin surface.
pub(crate) struct Native {
    meta: SurfaceMeta,
    id: &'static str,
    judge: Judge,
}

impl Native {
    /// A native check `id` named `name`, judged by `judge`.
    pub(crate) fn new(
        id: &'static str,
        name: &str,
        judge: impl Fn(&PassiveInput<'_>) -> Vec<PassiveHit> + Send + Sync + 'static,
    ) -> Self {
        Self {
            meta: SurfaceMeta::current(format!("{BUILTIN_PREFIX}{id}"), name),
            id,
            judge: Box::new(judge),
        }
    }
}

impl PassiveCheck for Native {
    fn meta(&self) -> &SurfaceMeta {
        &self.meta
    }

    /// The built-ins need the exchange's target, which an
    /// [`ObservedExchange`] does not carry: they report through
    /// [`observe`](PassiveCheck::observe) only.
    fn inspect(&self, _exchange: &ObservedExchange<'_>, _cx: &PluginContext) -> Vec<PluginFinding> {
        Vec::new()
    }

    fn observe(&self, input: &PassiveInput<'_>, _cx: &PluginContext) -> Vec<PassiveHit> {
        (self.judge)(input)
            .into_iter()
            .map(|h| h.check(self.id))
            .collect()
    }
}

/// The native checks, in plan §5 order.
const NATIVE: &[fn() -> Native] = &[
    csp_weak::check,
    http_no_https_redirect::check,
    cookie_flags::check,
    cookie_domain_broad::check,
    cookie_prefix_violation::check,
    cors::reflected_origin,
    cors::null_origin,
    cors::wildcard_credentials,
    cacheable_sensitive::check,
    internal_address_disclosure::check,
    secret_in_response::check,
    credentials_in_url::check,
    jwt::in_query,
    jwt::weak_claims,
    basic_auth_over_http::check,
    password_in_get::check,
    form_without_csrf_token::check,
    reflection_inventory::check,
    graphql_surface::check,
    cookie_sent_over_http::check,
    hsts_weak::check,
    mixed_content_observed::check,
];

/// The built-in plugin that registers the native passive checks.
#[derive(Debug, Clone, Copy, Default)]
pub struct PassiveBuiltins;

impl Plugin for PassiveBuiltins {
    fn meta(&self) -> PluginMeta {
        PluginMeta {
            id: "hexe.passive".to_owned(),
            name: "Passive checks".to_owned(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            api_version: API_VERSION,
            description: "The built-in passive scanner checks (zero requests).".to_owned(),
        }
    }

    fn register(&self, registrar: &Registrar<'_>) -> Result<(), PluginError> {
        for make in NATIVE {
            registrar.passive_check(Arc::new(make()))?;
        }
        Ok(())
    }
}

/// The ids of the native built-ins (plan ids), in order.
pub fn native_check_ids() -> Vec<&'static str> {
    NATIVE.iter().map(|make| make().id).collect()
}

/// The built-in TOML passive checks, by file name.
const TOML_CHECKS: &[(&str, &str)] = &[
    (
        "hsts-missing.toml",
        include_str!("../../checks/passive/hsts-missing.toml"),
    ),
    (
        "csp-missing.toml",
        include_str!("../../checks/passive/csp-missing.toml"),
    ),
    (
        "framing-missing.toml",
        include_str!("../../checks/passive/framing-missing.toml"),
    ),
    (
        "referrer-policy-missing.toml",
        include_str!("../../checks/passive/referrer-policy-missing.toml"),
    ),
    (
        "content-sniffing-allowed.toml",
        include_str!("../../checks/passive/content-sniffing-allowed.toml"),
    ),
    (
        "permissions-policy-missing.toml",
        include_str!("../../checks/passive/permissions-policy-missing.toml"),
    ),
    (
        "version-banner.toml",
        include_str!("../../checks/passive/version-banner.toml"),
    ),
    (
        "error-text-in-traffic.toml",
        include_str!("../../checks/passive/error-text-in-traffic.toml"),
    ),
    (
        "source-map-reference.toml",
        include_str!("../../checks/passive/source-map-reference.toml"),
    ),
    (
        "directory-listing.toml",
        include_str!("../../checks/passive/directory-listing.toml"),
    ),
    (
        "api-description-exposed.toml",
        include_str!("../../checks/passive/api-description-exposed.toml"),
    ),
    (
        "broad-allow.toml",
        include_str!("../../checks/passive/broad-allow.toml"),
    ),
];

/// The built-in TOML passive checks paired with their file names.
pub fn builtin_passive_files() -> &'static [(&'static str, &'static str)] {
    TOML_CHECKS
}

/// Loads the built-in TOML passive checks. `Err` only if a shipped file is
/// malformed (a build-time invariant the tests exercise).
pub fn builtin_passive_checks() -> Result<Vec<Check>, CheckLoadError> {
    TOML_CHECKS
        .iter()
        .map(|(_, src)| Check::from_toml(src.as_bytes(), &NoFileResolver))
        .collect()
}

/// Every built-in passive check id: the TOML ones, then the native ones.
pub fn builtin_passive_ids() -> Result<Vec<String>, CheckLoadError> {
    let mut ids: Vec<String> = builtin_passive_checks()?
        .iter()
        .map(|c| c.id().to_owned())
        .collect();
    ids.extend(native_check_ids().into_iter().map(str::to_owned));
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_builtin_loads_and_ids_are_unique() {
        let ids = builtin_passive_ids().expect("built-ins load");
        assert_eq!(ids.len(), 34, "{ids:?}");
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len(), "duplicate ids: {ids:?}");
        for c in builtin_passive_checks().expect("load") {
            assert!(c.is_passive(), "{}", c.id());
        }
    }

    fn bytes() -> impl proptest::strategy::Strategy<Value = Vec<u8>> {
        proptest::collection::vec(proptest::num::u8::ANY, 0..96)
    }

    proptest::proptest! {
        /// Every native check judges hostile bytes without panicking:
        /// arbitrary (non-UTF-8, unterminated, oversized) Cookie, Referer,
        /// Set-Cookie and Strict-Transport-Security values and HTML bodies,
        /// over both schemes (SR5's new parsers especially).
        #[test]
        fn natives_are_panic_free_over_arbitrary_bytes(
            cookie in bytes(),
            referer in bytes(),
            set_cookie in bytes(),
            sts in bytes(),
            body in bytes(),
            https in proptest::bool::ANY,
        ) {
            use crate::http::HttpMessage;
            use crate::net::{Scheme, Target};
            use crate::plugin::Source;

            let mut req = b"GET / HTTP/1.1\r\nHost: h.test\r\nCookie: ".to_vec();
            req.extend_from_slice(&cookie);
            req.extend_from_slice(b"\r\nReferer: ");
            req.extend_from_slice(&referer);
            req.extend_from_slice(b"\r\n\r\n");
            let mut resp = b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nSet-Cookie: ".to_vec();
            resp.extend_from_slice(&set_cookie);
            resp.extend_from_slice(b"\r\nStrict-Transport-Security: ");
            resp.extend_from_slice(&sts);
            resp.extend_from_slice(b"\r\n\r\n<a src=http://<script src='http://x/");
            resp.extend_from_slice(&body);
            let request = HttpMessage::request(req);
            let response = HttpMessage::response(resp);
            let scheme = if https { Scheme::Https } else { Scheme::Http };
            let target = Target::new(scheme, "h.test", 443);
            let input = PassiveInput {
                request: &request,
                response: Some(&response),
                source: Source::Proxy,
                target: &target,
                trusted_origins: &[],
            };
            for native in NATIVE {
                let _ = (native().judge)(&input);
            }
        }
    }
}
