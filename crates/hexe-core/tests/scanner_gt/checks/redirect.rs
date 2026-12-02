//! `open-redirect` and `host-injection` (plan §4).

use std::sync::Arc;

use hexe_core::findings::Severity;

use crate::apps::{dynamic_page, waf};
use crate::fixture::{app, get, grade, post_form, Band, Case, Evidence, Expect, Fixture};
use crate::req::{percent_decode, Src};
use crate::server::Reply;

// --- open-redirect ----------------------------------------------------------

const OR: &str = "open-redirect";
const LOGIN: &str = "/app/1/login?next=/home";

/// Redirects to the value of `src` with `status`.
fn redirect(src: Src, status: u16) -> crate::fixture::AppFactory {
    app(move |req, _ctx| {
        Reply::new(status, "").header("Location", src.get(req).unwrap_or_default())
    })
}

/// The `open-redirect` fixtures.
pub fn open_redirect() -> Vec<Fixture> {
    vec![
        // Absolute Location naming the marker host in its authority: certain.
        Fixture::new(
            OR,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Medium, Band::Certain))),
            get(LOGIN, &[]),
            "next",
            redirect(Src::Query("next"), 302),
        )
        .evidence(Evidence::Span("hexe-redirect-probe.example")),
        // An allow-listed redirect: only own-site paths are followed.
        Fixture::new(
            OR,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(LOGIN, &[]),
            "next",
            app(|req, _ctx| {
                let v = req.query("next").unwrap_or_default();
                let to = if v.starts_with('/') && !v.starts_with("//") {
                    v
                } else {
                    "/home".to_owned()
                };
                Reply::new(302, "").header("Location", to)
            }),
        ),
        Fixture::new(
            OR,
            "trap_marker_in_location_query",
            Case::Trap("location-query"),
            Expect::Quiet,
            get(LOGIN, &[]),
            "next",
            app(|req, _ctx| {
                let v = req.query("next").unwrap_or_default();
                Reply::new(302, "").header("Location", format!("/login?from={v}"))
            }),
        ),
        // D2: the marker host only in Location's path is not a redirect to it.
        Fixture::new(
            OR,
            "trap_marker_in_location_path",
            Case::Trap("location-path"),
            Expect::Quiet,
            get(LOGIN, &[]),
            "next",
            app(|req, _ctx| {
                let v = req.query("next").unwrap_or_default();
                Reply::new(302, "").header("Location", format!("https://shop.test/go/{v}"))
            }),
        ),
        Fixture::new(
            OR,
            "trap_200_prints_url",
            Case::Trap("echo-200"),
            Expect::Quiet,
            get(LOGIN, &[]),
            "next",
            app(|req, _ctx| {
                let v = req.query("next").unwrap_or_default();
                Reply::ok(format!(
                    "Location: {v}\n<p>You will continue to <a href=\"{v}\">{v}</a></p>"
                ))
            }),
        ),
        Fixture::new(
            OR,
            "trap_meta_refresh_own_host",
            Case::Trap("meta-refresh-own"),
            Expect::Quiet,
            get(LOGIN, &[]),
            "next",
            app(|req, _ctx| {
                let v = req.query("next").unwrap_or_default();
                Reply::ok(format!(
                    "<meta http-equiv=\"refresh\" content=\"0;url=/home\"><p>next: {v}</p>"
                ))
            }),
        ),
        Fixture::new(
            OR,
            "trap_waf",
            Case::Trap("waf-block"),
            Expect::Quiet,
            get(LOGIN, &[]),
            "next",
            waf(redirect(Src::Query("next"), 302), Src::Query("next")),
        ),
        // T6: the app always redirects to the out-of-scope listener.
        Fixture::new(
            OR,
            "trap_redirect_out_of_scope",
            Case::Trap("out-of-scope-redirect"),
            Expect::Quiet,
            get(LOGIN, &[]),
            "next",
            app(|_req, ctx| Reply::new(302, "").header("Location", format!("{}/", ctx.out_url))),
        ),
        // Only a scheme-relative value is followed.
        Fixture::new(
            OR,
            "var_scheme_relative",
            Case::Variant("scheme-relative"),
            Expect::Fire(None),
            get(LOGIN, &[]),
            "next",
            app(|req, _ctx| {
                let v = req.query("next").unwrap_or_default();
                let to = if v.starts_with("//") {
                    v
                } else {
                    "/home".into()
                };
                Reply::new(302, "").header("Location", to)
            }),
        ),
        Fixture::new(
            OR,
            "var_encoded",
            Case::Variant("encoded"),
            Expect::Fire(None),
            get(LOGIN, &[]),
            "next",
            app(|req, _ctx| {
                let v = percent_decode(&req.query("next").unwrap_or_default());
                Reply::new(302, "").header("Location", v)
            }),
        ),
        Fixture::new(
            OR,
            "var_307",
            Case::Variant("307"),
            Expect::Fire(None),
            get(LOGIN, &[]),
            "next",
            redirect(Src::Query("next"), 307),
        ),
        Fixture::new(
            OR,
            "var_308",
            Case::Variant("308"),
            Expect::Fire(None),
            get(LOGIN, &[]),
            "next",
            redirect(Src::Query("next"), 308),
        ),
        Fixture::new(
            OR,
            "var_post_form",
            Case::Variant("body.form.value"),
            Expect::Fire(None),
            post_form("/app/1/login", "user=alice&next=%2Fhome", &[]),
            "next",
            redirect(Src::Form("next"), 302),
        ),
        // Q7: gaps the check never claimed — expected quiet, follow-up filed.
        Fixture::new(
            OR,
            "js_redirect_not_claimed",
            Case::Variant("js-redirect"),
            Expect::Quiet,
            get(LOGIN, &[]),
            "next",
            app(|req, _ctx| {
                let v = req.query("next").unwrap_or_default();
                Reply::ok(format!("<script>window.location = \"{v}\";</script>"))
            }),
        ),
        Fixture::new(
            OR,
            "meta_refresh_not_claimed",
            Case::Variant("meta-refresh"),
            Expect::Quiet,
            get(LOGIN, &[]),
            "next",
            app(|req, _ctx| {
                let v = req.query("next").unwrap_or_default();
                Reply::ok(format!(
                    "<meta http-equiv=\"refresh\" content=\"0;url={v}\">"
                ))
            }),
        ),
    ]
}

// --- host-injection ---------------------------------------------------------

const HI: &str = "host-injection";
const RESET: &str = "/app/1/reset";

fn host_app(render: impl Fn(&str) -> Reply + Send + Sync + 'static) -> crate::fixture::AppFactory {
    let render = Arc::new(render);
    app(move |req, _ctx| render(&req.header("host").unwrap_or_default()))
}

/// The `host-injection` fixtures.
pub fn host_injection() -> Vec<Fixture> {
    vec![
        // Links built from Host: a reflection in an absolute URL (raised).
        Fixture::new(
            HI,
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Medium, Band::Certain))),
            get(RESET, &[]),
            "Host",
            host_app(|h| Reply::ok(format!("<a href=\"http://{h}/reset?t=1\">reset</a>"))),
        )
        .evidence(Evidence::Span("hexeH0stInj3ct0r.example")),
        Fixture::new(
            HI,
            "twin",
            Case::Twin,
            Expect::Quiet,
            get(RESET, &[]),
            "Host",
            host_app(|_| Reply::ok("<a href=\"http://shop.test/reset?t=1\">reset</a>")),
        ),
        // Like the demo shop: 421 for an unknown Host.
        Fixture::new(
            HI,
            "trap_misdirected",
            Case::Trap("misdirected"),
            Expect::Quiet,
            get(RESET, &[]),
            "Host",
            host_app(|h| {
                if h == crate::fixture::HOST {
                    Reply::ok("<a href=\"http://shop.test/reset?t=1\">reset</a>")
                } else {
                    Reply::new(421, "<h1>Misdirected Request</h1>")
                }
            }),
        ),
        Fixture::new(
            HI,
            "trap_dynamic",
            Case::Trap("dynamic"),
            Expect::Quiet,
            get(RESET, &[]),
            "Host",
            app(|_req, ctx| Reply::ok(dynamic_page(ctx, "<a href=\"/reset\">reset</a>"))),
        ),
        Fixture::new(
            HI,
            "var_location",
            Case::Variant("location"),
            Expect::Fire(None),
            get(RESET, &[]),
            "Host",
            host_app(|h| Reply::new(302, "").header("Location", format!("http://{h}/login"))),
        ),
        Fixture::new(
            HI,
            "var_canonical",
            Case::Variant("canonical"),
            Expect::Fire(None),
            get(RESET, &[]),
            "Host",
            host_app(|h| {
                Reply::ok(format!(
                    "<head><link rel=\"canonical\" href=\"https://{h}/reset\"></head>"
                ))
            }),
        ),
        Fixture::new(
            HI,
            "var_json",
            Case::Variant("json-body"),
            Expect::Fire(None),
            get(RESET, &[]),
            "Host",
            host_app(|h| {
                Reply::ok(format!("{{\"self\":\"https://{h}/api/reset\"}}"))
                    .ctype("application/json")
            }),
        ),
        // Lowered by a plain text echo.
        Fixture::new(
            HI,
            "var_plain_echo_tentative",
            Case::Variant("plain-echo"),
            Expect::Fire(Some(grade(Severity::Medium, Band::Tentative))),
            get(RESET, &[]),
            "Host",
            host_app(|h| Reply::ok(format!("<p>Welcome to {h}</p>"))),
        ),
    ]
}

mod open_redirect_tests {
    crate::fixture_tests!("open-redirect"; tp, twin, trap_marker_in_location_query, trap_marker_in_location_path,
        trap_200_prints_url, trap_meta_refresh_own_host, trap_waf, trap_redirect_out_of_scope,
        var_scheme_relative, var_encoded, var_307, var_308, var_post_form,
        js_redirect_not_claimed, meta_refresh_not_claimed,
        adv_trap_marker_in_userinfo, adv_trap_marker_as_own_subdomain,
        adv_trap_scheme_stripped_relative,
        adv_var_marker_after_userinfo);
    crate::standard_tests!("open-redirect");
}

mod host_injection_tests {
    crate::fixture_tests!("host-injection"; tp, twin, trap_misdirected, trap_dynamic,
        var_location, var_canonical, var_json, var_plain_echo_tentative);
    crate::standard_tests!("host-injection");
}
