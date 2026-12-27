//! Intercept rules: which requests and responses park in the queue.
//!
//! A rule list is evaluated as an OR of AND-groups: every enabled rule whose
//! [`Join`] is [`Join::Or`] starts a new group, the others extend the
//! current one (so `a AND b OR c` means `(a AND b) OR c`). An empty list (or
//! one with every rule disabled) matches everything.
//!
//! Matching is ASCII case-insensitive for both [`MatchOp::Equals`] and
//! [`MatchOp::Regex`]; regexes search anywhere in the value (anchor with
//! `^`/`$` as needed). A field the message does not have (e.g. a status on a
//! request, a missing `Content-Type`) never matches, so a negated rule on it
//! does.

use std::fmt;
use std::sync::Arc;

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

use crate::http::{HttpMessage, Span};
use crate::net::Target;

/// Bound on a compiled rule regex (the `regex` crate is linear-time; this
/// only caps memory for pathological patterns).
const REGEX_SIZE_LIMIT: usize = 1 << 20;

/// Default: requests for static assets are not intercepted.
pub const STATIC_ASSET_PATTERN: &str = r"\.(gif|jpg|png|css|js|ico|svg|woff2?)$";

/// Decides whether a request is in the target scope (implemented by B6).
pub trait ScopeCheck: Send + Sync + 'static {
    /// True if `request` to `target` is in scope.
    fn in_scope(&self, target: &Target, request: &HttpMessage) -> bool;
}

/// Scope that contains everything (the default until B6 provides one).
#[derive(Debug, Clone, Copy, Default)]
pub struct AlwaysInScope;

impl ScopeCheck for AlwaysInScope {
    fn in_scope(&self, _target: &Target, _request: &HttpMessage) -> bool {
        true
    }
}

/// How a rule combines with the rules before it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Join {
    /// Must hold together with the preceding rules of its group.
    #[default]
    And,
    /// Starts a new group; any group matching is enough.
    Or,
}

/// The part of the exchange a [`Condition::Match`] looks at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Field {
    /// Host name or IP of the upstream target (no port).
    Host,
    /// Full URL: `scheme://authority/path?query`.
    Url,
    /// Path without the query string.
    Path,
    /// Request method.
    Method,
    /// `Content-Type` of the message being evaluated (request or response).
    ContentType,
    /// Response status code as decimal text (responses only).
    Status,
}

/// How a [`Condition::Match`] compares the field with its pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchOp {
    /// Whole-value equality, ASCII case-insensitive.
    Equals,
    /// Case-insensitive regex search anywhere in the value.
    Regex,
}

/// What a rule tests.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Condition {
    /// A field compared with a pattern.
    Match {
        /// The field.
        field: Field,
        /// Equality or regex.
        op: MatchOp,
        /// The value or regex.
        pattern: String,
    },
    /// The request is in the target scope ([`ScopeCheck`]).
    InScope,
    /// (Response rules) the request of this exchange was intercepted.
    RequestIntercepted,
}

/// One intercept rule.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct InterceptRule {
    /// Disabled rules are ignored.
    #[serde(default = "enabled_default")]
    pub enabled: bool,
    /// Combination with the preceding rules (ignored on the first one).
    #[serde(default)]
    pub join: Join,
    /// Inverts the condition ("does not match").
    #[serde(default)]
    pub negate: bool,
    /// What is tested.
    pub condition: Condition,
}

fn enabled_default() -> bool {
    true
}

impl InterceptRule {
    /// An enabled AND-rule.
    pub fn new(condition: Condition) -> Self {
        Self {
            enabled: true,
            join: Join::And,
            negate: false,
            condition,
        }
    }

    /// A field rule using `op` and `pattern`.
    pub fn field(field: Field, op: MatchOp, pattern: impl Into<String>) -> Self {
        Self::new(Condition::Match {
            field,
            op,
            pattern: pattern.into(),
        })
    }

    /// The same rule, joined with `join`.
    pub fn with_join(mut self, join: Join) -> Self {
        self.join = join;
        self
    }

    /// The same rule, negated.
    pub fn negated(mut self) -> Self {
        self.negate = !self.negate;
        self
    }

    /// The same rule, enabled or disabled.
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
}

/// The request and response rule lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterceptRules {
    /// Evaluated for each request.
    pub request: Vec<InterceptRule>,
    /// Evaluated for each response.
    pub response: Vec<InterceptRule>,
}

impl Default for InterceptRules {
    /// Defaults: skip static assets; only intercept responses whose
    /// request was intercepted.
    fn default() -> Self {
        Self {
            request: vec![
                InterceptRule::field(Field::Path, MatchOp::Regex, STATIC_ASSET_PATTERN).negated(),
            ],
            response: vec![InterceptRule::new(Condition::RequestIntercepted)],
        }
    }
}

impl InterceptRules {
    /// Rules that intercept everything.
    pub fn match_all() -> Self {
        Self {
            request: Vec::new(),
            response: Vec::new(),
        }
    }

    /// The default rule that lets static files pass, if it is in the list.
    fn static_rule(&self) -> Option<usize> {
        self.request.iter().position(|r| {
            r.negate
                && matches!(&r.condition, Condition::Match { field: Field::Path, op: MatchOp::Regex, pattern }
                    if pattern == STATIC_ASSET_PATTERN)
        })
    }

    /// Whether requests for static files pass ([`STATIC_ASSET_PATTERN`]).
    pub fn static_files_pass(&self) -> bool {
        self.static_rule()
            .and_then(|i| self.request.get(i))
            .is_some_and(|r| r.enabled)
    }

    /// These rules with static files passing or not; the other rules stay.
    pub fn with_static_files_passing(mut self, pass: bool) -> Self {
        match self.static_rule().and_then(|i| self.request.get_mut(i)) {
            Some(rule) => rule.enabled = pass,
            None if pass => self.request.push(
                InterceptRule::field(Field::Path, MatchOp::Regex, STATIC_ASSET_PATTERN).negated(),
            ),
            None => {}
        }
        self
    }

    /// Validates and compiles every rule.
    pub fn compile(&self) -> Result<CompiledRules, RuleError> {
        Ok(CompiledRules {
            request: compile_list(&self.request, RuleList::Request)?,
            response: compile_list(&self.response, RuleList::Response)?,
            source: self.clone(),
        })
    }
}

/// Which list a [`RuleError`] refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleList {
    /// [`InterceptRules::request`].
    Request,
    /// [`InterceptRules::response`].
    Response,
}

impl fmt::Display for RuleList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Request => "request",
            Self::Response => "response",
        })
    }
}

/// A rule that does not compile.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{list} intercept rule {index}: invalid regex: {source}")]
pub struct RuleError {
    /// The list.
    pub list: RuleList,
    /// Zero-based index in the list.
    pub index: usize,
    /// The regex error.
    #[source]
    pub source: regex::Error,
}

fn compile_list(rules: &[InterceptRule], list: RuleList) -> Result<Vec<Compiled>, RuleError> {
    let mut out = Vec::with_capacity(rules.len());
    for (index, rule) in rules.iter().enumerate() {
        if !rule.enabled {
            continue;
        }
        let test = match &rule.condition {
            Condition::Match { field, op, pattern } => {
                let matcher = match op {
                    MatchOp::Equals => Matcher::Equals(pattern.clone()),
                    MatchOp::Regex => Matcher::Regex(
                        RegexBuilder::new(pattern)
                            .case_insensitive(true)
                            .size_limit(REGEX_SIZE_LIMIT)
                            .build()
                            .map_err(|source| RuleError {
                                list,
                                index,
                                source,
                            })?,
                    ),
                };
                Test::Field(*field, matcher)
            }
            Condition::InScope => Test::InScope,
            Condition::RequestIntercepted => Test::RequestIntercepted,
        };
        out.push(Compiled {
            join: rule.join,
            negate: rule.negate,
            test,
        });
    }
    Ok(out)
}

#[derive(Debug)]
enum Matcher {
    Equals(String),
    Regex(Regex),
}

impl Matcher {
    fn matches(&self, value: &str) -> bool {
        match self {
            Self::Equals(p) => value.eq_ignore_ascii_case(p),
            Self::Regex(r) => r.is_match(value),
        }
    }
}

#[derive(Debug)]
enum Test {
    Field(Field, Matcher),
    InScope,
    RequestIntercepted,
}

#[derive(Debug)]
struct Compiled {
    join: Join,
    negate: bool,
    test: Test,
}

/// Validated, ready-to-evaluate rules.
#[derive(Debug)]
pub struct CompiledRules {
    request: Vec<Compiled>,
    response: Vec<Compiled>,
    source: InterceptRules,
}

impl CompiledRules {
    /// The rules these were compiled from.
    pub fn source(&self) -> &InterceptRules {
        &self.source
    }

    /// True if a request should be intercepted.
    pub fn intercept_request(&self, input: &RuleInput<'_>) -> bool {
        evaluate(&self.request, input)
    }

    /// True if a response should be intercepted.
    pub fn intercept_response(&self, input: &RuleInput<'_>) -> bool {
        evaluate(&self.response, input)
    }
}

/// What a rule is evaluated against.
#[derive(Clone, Copy)]
pub struct RuleInput<'a> {
    /// Upstream target.
    pub target: &'a Target,
    /// The request (also for response rules).
    pub request: &'a HttpMessage,
    /// The response, when evaluating response rules.
    pub response: Option<&'a HttpMessage>,
    /// Whether this exchange's request was intercepted.
    pub request_intercepted: bool,
    /// Scope oracle for [`Condition::InScope`].
    pub scope: &'a Arc<dyn ScopeCheck>,
}

impl fmt::Debug for RuleInput<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuleInput")
            .field("target", self.target)
            .field("request_len", &self.request.len())
            .field("response_len", &self.response.map(HttpMessage::len))
            .field("request_intercepted", &self.request_intercepted)
            .finish_non_exhaustive()
    }
}

impl RuleInput<'_> {
    fn field(&self, field: Field) -> Option<String> {
        match field {
            Field::Host => Some(self.target.host.clone()),
            Field::Url => Some(url(self.target, self.request)),
            Field::Path => self
                .request
                .path()
                .map(|p| String::from_utf8_lossy(p).into_owned()),
            Field::Method => self
                .request
                .method()
                .map(|m| String::from_utf8_lossy(m).into_owned()),
            Field::ContentType => self
                .response
                .unwrap_or(self.request)
                .header_value("content-type")
                .map(|v| String::from_utf8_lossy(v).into_owned()),
            Field::Status => self
                .response
                .and_then(HttpMessage::status_code)
                .map(|s| s.to_string()),
        }
    }
}

/// `scheme://authority` + the request-target from the path on (origin-form
/// requests); an absolute-form target is returned as is.
pub(crate) fn url(target: &Target, request: &HttpMessage) -> String {
    let Some(line) = request.request_line() else {
        return target.to_string();
    };
    let Some(t) = line.target else {
        return target.to_string();
    };
    if line.scheme.is_some() {
        return request.span_text(t).into_owned();
    }
    let rest = request.span_text(Span::new(line.path.start, t.end));
    let sep = if rest.starts_with('/') { "" } else { "/" };
    format!("{target}{sep}{rest}")
}

fn evaluate(rules: &[Compiled], input: &RuleInput<'_>) -> bool {
    if rules.is_empty() {
        return true;
    }
    let mut group = true;
    for (i, rule) in rules.iter().enumerate() {
        if i > 0 && rule.join == Join::Or {
            if group {
                return true;
            }
            group = true;
        }
        // Short-circuit within a group (skips scope checks and regexes).
        if group {
            group = test(rule, input);
        }
    }
    group
}

fn test(rule: &Compiled, input: &RuleInput<'_>) -> bool {
    let hit = match &rule.test {
        Test::Field(field, m) => input.field(*field).is_some_and(|v| m.matches(&v)),
        Test::InScope => input.scope.in_scope(input.target, input.request),
        Test::RequestIntercepted => input.request_intercepted,
    };
    hit != rule.negate
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::net::Scheme;

    struct NeverInScope;
    impl ScopeCheck for NeverInScope {
        fn in_scope(&self, _: &Target, _: &HttpMessage) -> bool {
            false
        }
    }

    fn target() -> Target {
        Target::new(Scheme::Https, "Example.com", 8443)
    }

    fn req(raw: &str) -> HttpMessage {
        HttpMessage::request(raw.as_bytes().to_vec())
    }

    fn check_req(rules: &[InterceptRule], request: &HttpMessage) -> bool {
        check(rules, request, None, false, Arc::new(AlwaysInScope))
    }

    fn check(
        rules: &[InterceptRule],
        request: &HttpMessage,
        response: Option<&HttpMessage>,
        request_intercepted: bool,
        scope: Arc<dyn ScopeCheck>,
    ) -> bool {
        let compiled = InterceptRules {
            request: rules.to_vec(),
            response: rules.to_vec(),
        }
        .compile()
        .unwrap();
        let input = RuleInput {
            target: &target(),
            request,
            response,
            request_intercepted,
            scope: &scope,
        };
        if response.is_some() {
            compiled.intercept_response(&input)
        } else {
            compiled.intercept_request(&input)
        }
    }

    #[test]
    fn default_request_rules_skip_static_assets() {
        let rules = InterceptRules::default().request;
        assert!(check_req(&rules, &req("GET /index.html HTTP/1.1\r\n\r\n")));
        assert!(check_req(&rules, &req("GET /api?x=a.js HTTP/1.1\r\n\r\n")));
        for path in ["/a.js", "/s/app.CSS", "/f.woff2", "/f.woff?v=3", "/i.svg"] {
            let r = req(&format!("GET {path} HTTP/1.1\r\n\r\n"));
            assert!(!check_req(&rules, &r), "{path}");
        }
    }

    #[test]
    fn default_response_rules_need_an_intercepted_request() {
        let rules = InterceptRules::default().response;
        let r = req("GET / HTTP/1.1\r\n\r\n");
        let resp = HttpMessage::response(b"HTTP/1.1 200 OK\r\n\r\n".to_vec());
        let scope: Arc<dyn ScopeCheck> = Arc::new(AlwaysInScope);
        assert!(!check(&rules, &r, Some(&resp), false, scope.clone()));
        assert!(check(&rules, &r, Some(&resp), true, scope));
    }

    #[test]
    fn method_equality_is_case_insensitive() {
        let rules = [InterceptRule::field(Field::Method, MatchOp::Equals, "post")];
        assert!(check_req(&rules, &req("POST / HTTP/1.1\r\n\r\n")));
        assert!(!check_req(&rules, &req("GET / HTTP/1.1\r\n\r\n")));
        assert!(!check_req(&rules, &req("POSTX / HTTP/1.1\r\n\r\n")));
    }

    #[test]
    fn url_regex_sees_scheme_authority_and_query() {
        let rules = [InterceptRule::field(
            Field::Url,
            MatchOp::Regex,
            r"^https://example\.com:8443/api/.*\?debug=1",
        )];
        assert!(check_req(
            &rules,
            &req("GET /api/v1?debug=1 HTTP/1.1\r\n\r\n")
        ));
        assert!(!check_req(&rules, &req("GET /api/v1 HTTP/1.1\r\n\r\n")));
        let t = target();
        assert_eq!(
            url(&t, &req("GET * HTTP/1.1\r\n\r\n")),
            "https://Example.com:8443/*"
        );
        assert_eq!(
            url(&t, &req("GET http://other/x?y HTTP/1.1\r\n\r\n")),
            "http://other/x?y"
        );
    }

    #[test]
    fn and_binds_tighter_than_or() {
        // (method = POST AND host = example.com) OR path ~ /admin
        let rules = [
            InterceptRule::field(Field::Method, MatchOp::Equals, "POST"),
            InterceptRule::field(Field::Host, MatchOp::Equals, "example.com"),
            InterceptRule::field(Field::Path, MatchOp::Regex, "^/admin").with_join(Join::Or),
        ];
        assert!(check_req(&rules, &req("POST /x HTTP/1.1\r\n\r\n")));
        assert!(check_req(&rules, &req("GET /admin/x HTTP/1.1\r\n\r\n")));
        assert!(!check_req(&rules, &req("GET /x HTTP/1.1\r\n\r\n")));
    }

    #[test]
    fn disabled_rules_are_ignored_and_empty_matches_all() {
        let rules =
            [InterceptRule::field(Field::Method, MatchOp::Equals, "POST").with_enabled(false)];
        assert!(check_req(&rules, &req("GET / HTTP/1.1\r\n\r\n")));
        assert!(check_req(&[], &req("GET / HTTP/1.1\r\n\r\n")));
    }

    #[test]
    fn oversized_regex_is_rejected_not_built() {
        // Compiles to far more than the size limit; must fail fast instead
        // of allocating it.
        let rules = InterceptRules {
            request: vec![InterceptRule::field(
                Field::Url,
                MatchOp::Regex,
                r"(?:\w{100}){100}",
            )],
            response: vec![],
        };
        let err = rules.compile().unwrap_err();
        assert_eq!((err.list, err.index), (RuleList::Request, 0));
    }

    #[test]
    fn static_asset_rule_ignores_query_and_case_and_absolute_form() {
        let rules = InterceptRules::default().request;
        for raw in [
            "GET /app.js?v=1 HTTP/1.1\r\n\r\n",
            "GET /LOGO.PNG HTTP/1.1\r\n\r\n",
            "GET http://example.com/a/b.css?x#y HTTP/1.1\r\n\r\n",
            "GET /i.png#frag HTTP/1.1\r\n\r\n",
        ] {
            assert!(!check_req(&rules, &req(raw)), "{raw:?}");
        }
        // Only the extension counts, not a lookalike segment.
        assert!(check_req(&rules, &req("GET /js/app HTTP/1.1\r\n\r\n")));
        assert!(check_req(&rules, &req("GET /a.json HTTP/1.1\r\n\r\n")));
    }

    #[test]
    fn missing_fields_never_match() {
        let status = [InterceptRule::field(Field::Status, MatchOp::Regex, ".")];
        assert!(!check_req(&status, &req("GET / HTTP/1.1\r\n\r\n")));
        let negated = [InterceptRule::field(Field::ContentType, MatchOp::Regex, "json").negated()];
        assert!(check_req(&negated, &req("GET / HTTP/1.1\r\n\r\n")));
    }

    #[test]
    fn response_fields_status_and_content_type() {
        let rules = [
            InterceptRule::field(Field::Status, MatchOp::Regex, "^5"),
            InterceptRule::field(Field::ContentType, MatchOp::Regex, "^text/"),
        ];
        let r = req("GET / HTTP/1.1\r\nContent-Type: application/json\r\n\r\n");
        let ok =
            HttpMessage::response(b"HTTP/1.1 503 X\r\nContent-Type: text/html\r\n\r\n".to_vec());
        let other =
            HttpMessage::response(b"HTTP/1.1 200 X\r\nContent-Type: text/html\r\n\r\n".to_vec());
        let scope: Arc<dyn ScopeCheck> = Arc::new(AlwaysInScope);
        assert!(check(&rules, &r, Some(&ok), false, scope.clone()));
        assert!(!check(&rules, &r, Some(&other), false, scope));
    }

    #[test]
    fn in_scope_rule_consults_the_scope_check() {
        let rules = [InterceptRule::new(Condition::InScope)];
        let r = req("GET / HTTP/1.1\r\n\r\n");
        assert!(check(&rules, &r, None, false, Arc::new(AlwaysInScope)));
        assert!(!check(&rules, &r, None, false, Arc::new(NeverInScope)));
    }

    #[test]
    fn bad_regex_reports_list_and_index() {
        let rules = InterceptRules {
            request: vec![],
            response: vec![
                InterceptRule::field(Field::Method, MatchOp::Regex, "(").with_enabled(false),
                InterceptRule::field(Field::Url, MatchOp::Regex, "("),
            ],
        };
        let err = rules.compile().unwrap_err();
        assert_eq!((err.list, err.index), (RuleList::Response, 1));
        assert!(err.to_string().starts_with("response intercept rule 1"));
    }

    #[test]
    fn rules_round_trip_through_json() {
        let rules = InterceptRules::default();
        let text = serde_json::to_string(&rules).unwrap();
        assert_eq!(
            serde_json::from_str::<InterceptRules>(&text).unwrap(),
            rules
        );
        let minimal: InterceptRule =
            serde_json::from_str(r#"{"condition":{"type":"in_scope"}}"#).unwrap();
        assert_eq!(minimal, InterceptRule::new(Condition::InScope));
    }
}
