//! `oob-interaction` (plan §4, uses the Oracle): the mock is
//! `MemoryBackend::simulate` driven by the fixture app when a probe carries
//! a minted label, with "late", "never", "other id" and "stale" modes. The
//! shipped 10 s wait is patched to 1 s.

use hexe_core::findings::Severity;
use hexe_core::oast::InteractionKind;

use crate::fixture::{
    app, get, grade, post_json, AppFactory, Band, Case, Evidence, Expect, Fixture,
};
use crate::server::{OastMode, Reply};

const OOB: &str = "oob-interaction";
const FETCH: &str = "/app/1/fetch?url=https://cdn.shop.test/a.png";
const BOTH: &[InteractionKind] = &[InteractionKind::Dns, InteractionKind::Http];

/// Fetches whatever it is handed (the mock decides whether that calls
/// back).
fn fetcher() -> AppFactory {
    app(|req, ctx| {
        ctx.oast_react(req);
        Reply::ok("<p>preview generated</p>")
    })
}

fn oob(slug: &'static str, case: Case, expect: Expect, mode: OastMode) -> Fixture {
    Fixture::new(OOB, slug, case, expect, get(FETCH, &[]), "url", fetcher())
        .oast(mode)
        .patch("oast_wait_secs = 10", "oast_wait_secs = 1")
}

/// The `oob-interaction` fixtures.
pub fn fixtures() -> Vec<Fixture> {
    vec![
        oob(
            "tp",
            Case::Tp,
            Expect::Fire(Some(grade(Severity::Medium, Band::Certain))),
            OastMode::Prompt(BOTH),
        )
        .evidence(Evidence::Oast),
        oob("twin", Case::Twin, Expect::Inconclusive, OastMode::Never),
        oob(
            "trap_other_payload_id",
            Case::Trap("other-id"),
            Expect::Inconclusive,
            OastMode::OtherId,
        ),
        oob(
            "trap_stale_label",
            Case::Trap("stale"),
            Expect::Inconclusive,
            OastMode::Stale,
        ),
        oob(
            "trap_late_callback",
            Case::Trap("late"),
            Expect::Inconclusive,
            OastMode::Late,
        ),
        oob(
            "trap_oracle_off",
            Case::Trap("oracle-off"),
            Expect::Inconclusive,
            OastMode::Off,
        ),
        oob(
            "var_dns_only",
            Case::Variant("dns-only"),
            // Plan §20.3: dns alone is low · firm (as `external-interaction`).
            Expect::Fire(Some(grade(Severity::Low, Band::Firm))),
            OastMode::Prompt(&[InteractionKind::Dns]),
        ),
        oob(
            "var_http_only",
            Case::Variant("http-only"),
            Expect::Fire(Some(grade(Severity::Medium, Band::Certain))),
            OastMode::Prompt(&[InteractionKind::Http]),
        ),
        Fixture::new(
            OOB,
            "var_nested_json",
            Case::Variant("nested-json"),
            Expect::Fire(None),
            post_json(
                "/app/1/hooks",
                r#"{"hook":{"target":{"url":"https://cdn.shop.test/a.png"}}}"#,
                &[],
            ),
            "url",
            fetcher(),
        )
        .oast(OastMode::Prompt(BOTH))
        .patch("oast_wait_secs = 10", "oast_wait_secs = 1"),
    ]
}

mod oob_interaction_tests {
    crate::fixture_tests!("oob-interaction"; tp, twin, trap_other_payload_id,
        trap_stale_label, trap_late_callback, trap_oracle_off, var_dns_only, var_http_only,
        var_nested_json, adv_var_callback_during_response, adv_var_callback_after_response,
        adv_var_oracle_clock_behind);
    crate::standard_tests!("oob-interaction");

    /// Oracle off: inconclusive with 0 probes sent.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn oracle_off_sends_nothing() {
        let f = crate::assert::fixture("oob-interaction", "trap_oracle_off");
        let run = crate::assert::run_or_panic(&f, Default::default()).await;
        let r = crate::assert::report_of(&f, &run);
        assert_eq!(
            r.requests_sent, 0,
            "{}: probes sent without an Oracle",
            f.id
        );
        assert_eq!(run.server.in_count(), 0, "{}: the app was contacted", f.id);
    }
}
