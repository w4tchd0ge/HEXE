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
mod csv_formula_cell;
mod debug_page;
mod form_without_csrf_token;
mod graphql_surface;
mod hsts_weak;
mod http_no_https_redirect;
mod internal_address_disclosure;
mod jwt;
mod markup;
mod mixed_content_observed;
mod password_in_get;
mod password_over_http;
mod private_jwk_in_response;
mod referer_leakage;
mod reflection_inventory;
mod secret_in_response;
mod serialized_object_observed;
mod viewstate_without_mac;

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
    /// How it judges a row the scope does not cover, for the one check that
    /// declares it ([`Native::reads_third_party`]); `None`: it never sees one.
    third_party: Option<Judge>,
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
            third_party: None,
        }
    }

    /// Declares that the check also judges, with `judge`, a recorded request
    /// that a page **in** scope caused to a host **out of** scope (SR8.a,
    /// user decision 2026-12-23: `referer-leakage` only). The runner decides
    /// which rows those are; the plugin API has no such declaration.
    pub(crate) fn reads_third_party(
        mut self,
        judge: impl Fn(&PassiveInput<'_>) -> Vec<PassiveHit> + Send + Sync + 'static,
    ) -> Self {
        self.third_party = Some(Box::new(judge));
        self
    }

    /// Its hits on a third party's row, filed under its plan id (none for a
    /// check that does not declare it).
    pub(crate) fn observe_third_party(&self, input: &PassiveInput<'_>) -> Vec<PassiveHit> {
        self.third_party
            .iter()
            .flat_map(|judge| judge(input))
            .map(|h| h.check(self.id))
            .collect()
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
    serialized_object_observed::check,
    debug_page::check,
    viewstate_without_mac::check,
    referer_leakage::check,
    csv_formula_cell::check,
    private_jwk_in_response::check,
    password_over_http::check,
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

/// The native checks that declare [`Native::reads_third_party`].
pub(crate) fn third_party_checks() -> Vec<Native> {
    NATIVE
        .iter()
        .map(|make| make())
        .filter(|n| n.third_party.is_some())
        .collect()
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
        assert_eq!(ids.len(), 41, "{ids:?}");
        let mut sorted = ids.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), ids.len(), "duplicate ids: {ids:?}");
        for c in builtin_passive_checks().expect("load") {
            assert!(c.is_passive(), "{}", c.id());
        }
    }

    /// SR8.a: the exception to the scope rule is one check's, by decision.
    #[test]
    fn only_referer_leakage_reads_third_party_rows() {
        let ids: Vec<_> = third_party_checks().iter().map(|n| n.id).collect();
        assert_eq!(ids, ["referer-leakage"]);
    }

    /// What makes one SR8 check work: the raw exchange for a size in bytes.
    struct Load {
        check: &'static str,
        name: &'static str,
        /// The size is the head's (cut at 64 KiB), not the body's.
        head: bool,
        make: fn(usize) -> (String, String),
    }

    const GET: &str = "GET / HTTP/1.1\r\nHost: h.test\r\n\r\n";
    const OK: &str = "HTTP/1.1 200 OK\r\n\r\n";

    fn body(media: &str, start: &str, unit: &str, end: &str, size: usize) -> (String, String) {
        let fill = unit.repeat(size / unit.len());
        let r = format!("HTTP/1.1 500 E\r\nContent-Type: {media}\r\n\r\n{start}{fill}{end}");
        (GET.to_owned(), r)
    }

    fn post(media: &str, start: &str, unit: &str, end: &str, size: usize) -> (String, String) {
        let fill = unit.repeat(size / unit.len());
        let r = format!(
            "POST / HTTP/1.1\r\nHost: h.test\r\nContent-Type: {media}\r\n\r\n{start}{fill}{end}"
        );
        (r, OK.to_owned())
    }

    const HTML: &str = "text/html";
    const FORM: &str = "application/x-www-form-urlencoded";
    const JSON: &str = "application/json";
    /// An RSA key that is reported, and one tiny value after another.
    const JWK: &str = "{\"kty\":\"RSA\",\"n\":\"AQAB\",\"d\":\"q8Xz1LmN0pR4sT7vW2yA5bC9\"},";

    const LOADS: &[Load] = &[
        Load {
            check: "serialized-object-observed",
            name: "ordinary page",
            head: false,
            make: |n| {
                let unit = "<div class=\"a\"><a href=\"/x\">offer</a> text</div>\n";
                body(HTML, "", unit, "", n)
            },
        },
        Load {
            check: "serialized-object-observed",
            name: "256 hidden inputs of base64",
            head: false,
            make: |n| {
                let unit = format!(
                    "<input type=hidden name=a value={}>",
                    "gASV".repeat(n / 4 / 256)
                );
                body(HTML, "", &unit, "", n)
            },
        },
        Load {
            check: "serialized-object-observed",
            name: "256 parameters of base64",
            head: false,
            make: |n| {
                let unit = format!("a={}&", "gASV".repeat(n / 4 / 256));
                post(FORM, "", &unit, "", n)
            },
        },
        Load {
            check: "debug-page",
            name: "markers all the way",
            head: false,
            make: |n| body(HTML, "", "Django settings file EVALEX = ", "", n),
        },
        Load {
            check: "viewstate-without-mac",
            name: "nested state",
            head: false,
            make: |n| {
                let start = "<input type=hidden name=__VIEWSTATE value=/wEP";
                body(HTML, start, "Dw8P", "", n)
            },
        },
        Load {
            check: "referer-leakage",
            name: "random values",
            head: true,
            make: |n| {
                let fill = "a=1&token=q8Xz1LmN0pR4sT7vW2yA5bC9&".repeat(n / 35);
                let r = format!(
                    "GET / HTTP/1.1\r\nHost: h.test\r\nReferer: https://o.test/?{fill}\r\n\r\n"
                );
                (r, OK.to_owned())
            },
        },
        Load {
            check: "referer-leakage",
            name: "JWT look-alikes",
            head: true,
            make: |n| {
                let fill = "a=eyJhbGciOiJ9.eyJhbGciOiJ9.a&".repeat(n / 30);
                let r = format!(
                    "GET / HTTP/1.1\r\nHost: h.test\r\nReferer: https://o.test/?{fill}\r\n\r\n"
                );
                (r, OK.to_owned())
            },
        },
        Load {
            check: "csv-formula-cell",
            name: "near misses",
            head: false,
            make: |n| {
                body(
                    "text/csv",
                    "",
                    "-49-30,+A1,\"=\"\"1\"\"\",@d,-X(1)\n",
                    "",
                    n,
                )
            },
        },
        Load {
            check: "private-jwk-in-response",
            name: "keys",
            head: false,
            make: |n| body(JSON, "[", JWK, "0]", n),
        },
        Load {
            check: "private-jwk-in-response",
            name: "tiny values",
            head: false,
            make: |n| body(JSON, "[\"kty\",", "0,", "0]", n),
        },
        Load {
            // SCANNER-2: one tag, a long `rel` and many attributes that ask
            // what it says.
            check: "mixed-content-observed",
            name: "one link with a long rel and many hrefs",
            head: false,
            make: |n| {
                let start = format!("<link {}rel=\"", "href=a ".repeat(n / 64 / "href=a ".len()));
                body(HTML, &start, "x ", "\">", n)
            },
        },
        Load {
            check: "password-over-http",
            name: "one field again and again",
            head: false,
            make: |n| post(FORM, "", "pass=abcd&", "", n),
        },
        Load {
            check: "password-over-http",
            name: "fields that are none",
            head: false,
            make: |n| post(FORM, "", "a=1&", "", n),
        },
        Load {
            check: "password-over-http",
            name: "JSON (read up to 64 KiB)",
            head: false,
            make: |n| post(JSON, "[", "0,", "0]", n.min(60 << 10)),
        },
    ];

    /// Each SR8 check over input that makes it work hardest: prints the time
    /// per exchange and holds that twice the input takes no more than about
    /// twice the time. Reading the message itself is not counted (the
    /// runner does it once for all checks).
    #[test]
    fn sr8_cost_is_linear_in_the_input() {
        use crate::http::HttpMessage;
        use crate::net::{Scheme, Target};
        use crate::plugin::Source;
        use std::time::{Duration, Instant};

        let sr8 = &native_check_ids()[NATIVE.len() - 7..];
        for id in sr8 {
            assert!(LOADS.iter().any(|l| l.check == *id), "no load for {id}");
        }
        // Cleartext, so that `password-over-http` has something to do.
        let cleartext = Target::new(Scheme::Http, "h.test", 80);
        // A page only mixes content when it was served over TLS.
        let tls = Target::new(Scheme::Https, "h.test", 443);
        for load in LOADS {
            let target = if load.check == "mixed-content-observed" {
                &tls
            } else {
                &cleartext
            };
            let native = NATIVE
                .iter()
                .map(|make| make())
                .find(|n| n.id == load.check)
                .expect("a built-in check");
            let time = |size: usize| {
                let (request, response) = (load.make)(size);
                let request = HttpMessage::request(request.into_bytes());
                let response = HttpMessage::response(response.into_bytes());
                let input = PassiveInput {
                    request: &request,
                    response: Some(&response),
                    source: Source::Proxy,
                    target,
                    trusted_origins: &[],
                    scope: None,
                };
                let mut hits = 0;
                let _ = request.body_params();
                let best = (0..3)
                    .map(|_| {
                        let t = Instant::now();
                        hits = (native.judge)(&input).len();
                        t.elapsed()
                    })
                    .min()
                    .unwrap_or_default();
                (best, hits)
            };
            let (half, full) = if load.head {
                (30 << 10, 60 << 10)
            } else {
                (500 << 10, 1000 << 10)
            };
            let ((small, _), (half, _), (full, hits)) = (time(16 << 10), time(half), time(full));
            println!(
                "cost {} / {}: 16 KiB {small:?}, half {half:?}, {} KiB {full:?}, {hits} hits",
                load.check,
                load.name,
                if load.head { 60 } else { 1000 }
            );
            // The checks bound their own hits, by name or by field.
            assert!(hits <= 1024, "{} / {}: {hits} hits", load.check, load.name);
            assert!(
                full < half * 3 + Duration::from_millis(100),
                "{} / {}: not linear: {half:?}, then {full:?}",
                load.check,
                load.name
            );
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
            media in proptest::sample::select(vec!["text/html", "text/csv", "application/json"]),
        ) {
            use crate::http::HttpMessage;
            use crate::net::{Scheme, Target};
            use crate::plugin::Source;

            let mut req = b"POST / HTTP/1.1\r\nHost: h.test\r\nContent-Type: application/x-www-form-urlencoded\r\nCookie: ".to_vec();
            req.extend_from_slice(&cookie);
            req.extend_from_slice(b"\r\nReferer: ");
            req.extend_from_slice(&referer);
            req.extend_from_slice(b"\r\n\r\npassword=");
            req.extend_from_slice(&body);
            let mut resp = format!("HTTP/1.1 200 OK\r\nContent-Type: {media}\r\nSet-Cookie: ").into_bytes();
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
                scope: None,
            };
            for native in NATIVE {
                let _ = (native().judge)(&input);
                let _ = native().observe_third_party(&input);
            }
        }
    }
}
