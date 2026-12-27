//! [`LinkRules`] on a `hexe-oracle` server: `GET health` for whether it
//! offers responses, `GET` and `PUT responses` for the list
//! (`docs/ORACLE.md`, "Custom responses").

use serde::Deserialize;
use serde_json::Value;

use super::{error_text, BoxFuture, Call, CallError, HexeOracleClient, Reply};
use crate::oast::responses::{LinkRules, Refusal, RuleList, RulesError, Support, FEATURE};

/// Longest server text shown as a reason (chars).
const MAX_TEXT: usize = 120;

impl HexeOracleClient {
    async fn ask(&self, call: Call<'_>) -> Result<Reply, RulesError> {
        let reply = self.backend.inner.send(call).await.map_err(|e| {
            let (CallError::Transport(why) | CallError::Protocol(why)) = e;
            tracing::debug!(target: "hexe::oast", %why, "oracle responses: no answer");
            RulesError::Passing("No answer from the Oracle server".to_owned())
        })?;
        if reply.status == 200 {
            return Ok(reply);
        }
        let has_token = self.backend.inner.token.is_some();
        Err(problem(reply.status, &reply.body, has_token))
    }

    /// `GET`, or `PUT` of `rules` in place of the list at `version`.
    async fn list(&self, put: Option<(u64, &[Value])>) -> Result<RuleList, RulesError> {
        let (method, lines, body) = match put {
            None => ("GET", String::new(), Vec::new()),
            Some((version, rules)) => (
                "PUT",
                format!("If-Match: \"{version}\"\r\nContent-Type: application/json\r\n"),
                serde_json::to_vec(&serde_json::json!({ "rules": rules })).unwrap_or_default(),
            ),
        };
        let reply = self
            .ask(Call {
                method,
                path_and_query: "responses",
                key: Some(&self.key),
                with_token: put.is_some(),
                lines: &lines,
                body: &body,
            })
            .await?;
        // Up to a few MiB of JSON.
        tokio::task::spawn_blocking(move || RuleList::parse(&reply.body))
            .await
            .ok()
            .flatten()
            .ok_or_else(unreadable)
    }
}

fn unreadable() -> RulesError {
    RulesError::Passing("The Oracle server's answer is not readable".to_owned())
}

impl LinkRules for HexeOracleClient {
    fn run(&self) -> String {
        let cursor = self.cursor.lock().unwrap_or_else(|p| p.into_inner());
        let boot = cursor.boot.as_deref().unwrap_or_default();
        format!("{boot}:{}", self.stats().reregistrations)
    }

    fn support(&self) -> BoxFuture<'_, Result<Support, RulesError>> {
        Box::pin(async move {
            let reply = self
                .ask(Call {
                    method: "GET",
                    path_and_query: "health",
                    key: None,
                    with_token: false,
                    lines: "",
                    body: b"",
                })
                .await?;
            support(&reply.body).ok_or_else(unreadable)
        })
    }

    fn read(&self) -> BoxFuture<'_, Result<RuleList, RulesError>> {
        Box::pin(self.list(None))
    }

    fn replace<'a>(
        &'a self,
        version: u64,
        rules: &'a [Value],
    ) -> BoxFuture<'a, Result<RuleList, RulesError>> {
        Box::pin(self.list(Some((version, rules))))
    }
}

/// What a `health` answer says. The feature list alone decides: the name
/// and the version of the server say nothing (another server gives the same
/// name).
fn support(body: &[u8]) -> Option<Support> {
    #[derive(Deserialize)]
    struct Health {
        #[serde(default)]
        features: Vec<Value>,
        #[serde(default)]
        oracle_responses: Value,
    }
    let health: Health = serde_json::from_slice(body).ok()?;
    if health.features.iter().any(|f| f == FEATURE) {
        return Some(Support::Yes);
    }
    Some(match health.oracle_responses["why"].as_str() {
        Some("switched_off") => Support::SwitchedOff,
        Some("no_access_token") => Support::NoAccessToken,
        _ => Support::Missing,
    })
}

/// What an answer other than 200 means.
fn problem(status: u16, body: &[u8], has_token: bool) -> RulesError {
    #[derive(Default, Deserialize)]
    struct Body {
        #[serde(default)]
        code: Value,
        #[serde(default)]
        details: Value,
    }
    let Body { code, details } = serde_json::from_slice(body).unwrap_or_default();
    let passing = |why: &str| RulesError::Passing(why.to_owned());
    let refusal = match (status, code.as_str().unwrap_or_default()) {
        (409, _) => return RulesError::Changed,
        // The next poll registers again.
        (404, _) => return passing("The Oracle server does not know this project yet"),
        (429, _) => return passing("The Oracle server limits how often HEXE may ask"),
        (_, "invalid_token") if has_token => Refusal::WrongToken,
        (_, "invalid_token") => Refusal::NoToken,
        (_, "responses_off") => Refusal::SwitchedOff,
        (_, "payload_too_large" | "quota_exceeded") => {
            let cap = details["cap"].as_u64().and_then(|n| n.try_into().ok());
            match (details["limit"].as_str(), cap) {
                (Some("max_per_client"), Some(n)) => Refusal::Links(n),
                (Some("max_body_bytes"), Some(n)) => Refusal::Body(n),
                (Some("max_client_bytes"), Some(n)) => Refusal::List(n),
                _ => Refusal::Full,
            }
        }
        (500.., _) => return passing("The Oracle server has an error"),
        _ => Refusal::Other(error_text(body).chars().take(MAX_TEXT).collect()),
    };
    RulesError::Refused(refusal)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn only_the_feature_list_says_yes() {
        let of = |json: &str| support(json.as_bytes());
        let yes = r#"{"service":"x","features":["a","oracle_responses"]}"#;
        assert_eq!(of(yes), Some(Support::Yes));
        // An older hexe-oracle, and another server that names itself so.
        for version in ["0.1.0", "0.4.2", "99.0.0"] {
            let json = format!(
                r#"{{"domain":"oast.example","service":"hexe-oracle","version":"{version}"}}"#
            );
            assert_eq!(of(&json), Some(Support::Missing));
        }
        let off = |why: &str| {
            format!(r#"{{"features":[],"oracle_responses":{{"enabled":false,"why":{why}}}}}"#)
        };
        assert_eq!(of(&off("\"switched_off\"")), Some(Support::SwitchedOff));
        assert_eq!(
            of(&off("\"no_access_token\"")),
            Some(Support::NoAccessToken)
        );
        assert_eq!(of(&off("null")), Some(Support::Missing));
        // Not an answer at all: nothing is known.
        assert_eq!(of("<html>"), None);
        assert_eq!(of(r#"{"features":"oracle_responses"}"#), None);
    }

    #[test]
    fn answers_are_told_apart() {
        let of = |status, body: &str| problem(status, body.as_bytes(), true);
        assert_eq!(of(409, "{}"), RulesError::Changed);
        for status in [404, 429, 500, 502, 503] {
            assert!(
                matches!(of(status, "x"), RulesError::Passing(_)),
                "{status}"
            );
        }
        let token = r#"{"error":"e","code":"invalid_token","details":null}"#;
        assert_eq!(of(401, token), RulesError::Refused(Refusal::WrongToken));
        assert_eq!(
            problem(401, token.as_bytes(), false),
            RulesError::Refused(Refusal::NoToken)
        );
        let limit = |status, code: &str, limit: &str| {
            let body = format!(r#"{{"code":"{code}","details":{{"limit":"{limit}","cap":7}}}}"#);
            of(status, &body)
        };
        for (status, code, name, want) in [
            (507, "quota_exceeded", "max_per_client", Refusal::Links(7)),
            (507, "quota_exceeded", "max_total", Refusal::Full),
            (507, "quota_exceeded", "max_total_bytes", Refusal::Full),
            (413, "payload_too_large", "max_body_bytes", Refusal::Body(7)),
            (
                413,
                "payload_too_large",
                "max_client_bytes",
                Refusal::List(7),
            ),
        ] {
            assert_eq!(limit(status, code, name), RulesError::Refused(want));
        }
        assert_eq!(
            of(403, r#"{"code":"responses_off"}"#),
            RulesError::Refused(Refusal::SwitchedOff)
        );
        // Server text is one line of bounded length.
        let long = format!(r#"{{"error":"a\nb\u001b{}"}}"#, "x".repeat(500));
        let RulesError::Refused(Refusal::Other(text)) = of(422, &long) else {
            panic!("not refused");
        };
        assert_eq!(text.chars().count(), MAX_TEXT);
        assert!(text.starts_with("a b x"));
    }

    proptest! {
        #[test]
        fn arbitrary_answers_never_panic(
            status in 100u16..600,
            body in proptest::collection::vec(any::<u8>(), 0..200),
        ) {
            let _ = (support(&body), problem(status, &body, false));
        }
    }
}
