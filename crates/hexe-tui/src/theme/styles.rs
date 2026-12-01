//! Style tokens: the syntax tokens of `docs/ux/theme.md` §3.2 ([`Syn`],
//! one [`Style`] each in [`SyntaxTheme`]) and the severity and confidence
//! tokens of §3.3 ([`Sev`], [`SeverityTheme`]).
//!
//! Every style token has a default [`StyleSpec`]: a colour token (a role
//! such as `role.name`, or a UI token such as `warn`) plus modifiers. The
//! palette decides the colour, so ~35 syntax tokens come from 7 colours.

use ratatui::style::{Modifier, Style};

use super::palette::Tok;

/// A style token's default: its colour token and modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StyleSpec {
    /// Where the foreground comes from.
    pub tok: Tok,
    /// Bold, italic, underline.
    pub mods: Modifier,
}

impl StyleSpec {
    /// `tok` without modifiers.
    pub const fn of(tok: Tok) -> Self {
        Self {
            tok,
            mods: Modifier::empty(),
        }
    }

    /// Adds bold.
    pub const fn bold(self) -> Self {
        Self {
            mods: self.mods.union(Modifier::BOLD),
            ..self
        }
    }

    /// Adds italic.
    pub const fn italic(self) -> Self {
        Self {
            mods: self.mods.union(Modifier::ITALIC),
            ..self
        }
    }

    /// Adds underline.
    pub const fn underline(self) -> Self {
        Self {
            mods: self.mods.union(Modifier::UNDERLINED),
            ..self
        }
    }
}

// Role shorthands (theme.md §3.2): `punct` and `plain` are `text_muted`
// and `text`, `comment` is `text_muted` italic.
const NAME: StyleSpec = StyleSpec::of(Tok::RoleName);
const KEYWORD: StyleSpec = StyleSpec::of(Tok::RoleKeyword);
const STRING: StyleSpec = StyleSpec::of(Tok::RoleString);
const LITERAL: StyleSpec = StyleSpec::of(Tok::RoleLiteral);
const PUNCT: StyleSpec = StyleSpec::of(Tok::TextMuted);
const PLAIN: StyleSpec = StyleSpec::of(Tok::Text);
const COMMENT: StyleSpec = StyleSpec::of(Tok::TextMuted).italic();

/// Defines a style-token enum and its theme struct from one table, so a
/// token can never lack a style, a name or a default.
macro_rules! style_tokens {
    (
        $(#[$edoc:meta])* enum $enum:ident;
        $(#[$sdoc:meta])* struct $theme:ident;
        $( $(#[$doc:meta])* $variant:ident => $field:ident, $name:literal, $spec:expr; )*
    ) => {
        $(#[$edoc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub enum $enum {
            $( $(#[$doc])* $variant, )*
        }

        impl $enum {
            /// Every token, in table order (the index of `t` is `t as usize`).
            pub const ALL: &'static [$enum] = &[$($enum::$variant),*];
            /// Number of tokens.
            #[allow(dead_code)] // tests
            pub const COUNT: usize = Self::ALL.len();

            /// Dotted theme name, e.g. `json.key`.
            pub const fn name(self) -> &'static str {
                match self {
                    $($enum::$variant => $name,)*
                }
            }

            /// The default colour token and modifiers.
            pub const fn spec(self) -> StyleSpec {
                match self {
                    $($enum::$variant => $spec,)*
                }
            }

            /// The token named `name`.
            pub fn from_name(name: &str) -> Option<Self> {
                Self::ALL.iter().copied().find(|t| t.name() == name)
            }
        }

        $(#[$sdoc])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub struct $theme {
            $( $(#[$doc])* pub $field: Style, )*
        }

        impl $theme {
            /// Builds every style with `f`.
            pub fn from_fn(f: impl Fn($enum) -> Style) -> Self {
                Self {
                    $( $field: f($enum::$variant), )*
                }
            }

            /// The style of `token`.
            #[allow(dead_code)] // severity badges are drawn by H1
            pub const fn get(&self, token: $enum) -> Style {
                match token {
                    $($enum::$variant => self.$field,)*
                }
            }

            /// The style of `token`, mutably (tests).
            #[allow(dead_code)] // tests remap styles to identify tokens
            pub fn get_mut(&mut self, token: $enum) -> &mut Style {
                match token {
                    $($enum::$variant => &mut self.$field,)*
                }
            }
        }
    };
}

style_tokens! {
    /// A syntax highlighting token (`docs/ux/theme.md` §3.2).
    enum Syn;
    /// One style per [`Syn`] token.
    struct SyntaxTheme;
    /// Unremarkable text: the rest of the start-line, untokenized bodies.
    Plain => plain, "plain", PLAIN;
    /// Decoration that is not content: hex-view offsets and `|` rails, the
    /// tab marker `»`, the wrap-off clip markers `‹ ›`.
    Control => control, "control", StyleSpec::of(Tok::Control);
    /// Escaped content in the text view: `\xNN` (invalid UTF-8, C0
    /// controls) and `\u{…}` (invisible, bidi, combining). `warn` and
    /// underlined, so it differs from literal `\x41` text without colour.
    Escape => escape, "escape", StyleSpec::of(Tok::Escape).underline();
    /// Request method.
    HttpMethod => http_method, "http.method", KEYWORD.bold();
    /// A request path segment.
    HttpPath => http_path, "http.path", PLAIN;
    /// `?`, `&` and `=` in the request target.
    HttpDelimiter => http_delimiter, "http.delimiter", PUNCT;
    /// Query parameter name.
    HttpQueryName => http_query_name, "http.query_name", NAME;
    /// Query parameter value.
    HttpQueryValue => http_query_value, "http.query_value", STRING;
    /// Protocol version.
    HttpVersion => http_version, "http.version", PUNCT;
    /// 1xx status code.
    HttpStatus1xx => http_status_1xx, "http.status_1xx", PUNCT.bold();
    /// 2xx status code.
    HttpStatus2xx => http_status_2xx, "http.status_2xx", StyleSpec::of(Tok::Ok).bold();
    /// 3xx status code.
    HttpStatus3xx => http_status_3xx, "http.status_3xx", StyleSpec::of(Tok::Info).bold();
    /// 4xx status code (and anything non-numeric).
    HttpStatus4xx => http_status_4xx, "http.status_4xx", StyleSpec::of(Tok::Warn).bold();
    /// 5xx status code.
    HttpStatus5xx => http_status_5xx, "http.status_5xx", StyleSpec::of(Tok::Danger).bold();
    /// Reason phrase.
    HttpReason => http_reason, "http.reason", PLAIN;
    /// Header field name.
    HttpHeaderName => http_header_name, "http.header_name", NAME;
    /// `:` and the whitespace around it.
    HttpHeaderSeparator => http_header_separator, "http.header_separator", PUNCT;
    /// Header value.
    HttpHeaderValue => http_header_value, "http.header_value", PLAIN;
    /// Cookie name.
    HttpCookieName => http_cookie_name, "http.cookie_name", NAME;
    /// Cookie value.
    HttpCookieValue => http_cookie_value, "http.cookie_value", STRING;
    /// Multipart `filename="…"` value.
    HttpMultipartFilename => http_multipart_filename, "http.multipart_filename",
        STRING.underline();
    /// The blank line between head and body.
    HttpBlankLine => http_blank_line, "http.blank_line", StyleSpec::of(Tok::Control);
    /// JSON object key.
    JsonKey => json_key, "json.key", NAME;
    /// JSON string value.
    JsonString => json_string, "json.string", STRING;
    /// JSON number.
    JsonNumber => json_number, "json.number", LITERAL;
    /// `true`, `false`, `null`.
    JsonLiteral => json_literal, "json.literal", LITERAL.bold();
    /// JSON punctuation.
    JsonPunctuation => json_punctuation, "json.punctuation", PUNCT;
    /// Bytes that are not valid JSON.
    JsonInvalid => json_invalid, "json.invalid", StyleSpec::of(Tok::Danger).underline();
    /// Markup punctuation.
    MarkupPunctuation => markup_punctuation, "markup.punctuation", PUNCT;
    /// Tag name.
    MarkupTagName => markup_tag_name, "markup.tag_name", KEYWORD;
    /// Attribute name.
    MarkupAttrName => markup_attr_name, "markup.attr_name", NAME;
    /// Attribute value.
    MarkupAttrValue => markup_attr_value, "markup.attr_value", STRING;
    /// Text between tags.
    MarkupText => markup_text, "markup.text", PLAIN;
    /// Comment.
    MarkupComment => markup_comment, "markup.comment", COMMENT;
    /// CDATA section.
    MarkupCData => markup_cdata, "markup.cdata", PLAIN.italic();
    /// Doctype and other declarations.
    MarkupDeclaration => markup_declaration, "markup.declaration", COMMENT;
    /// Form parameter name.
    FormName => form_name, "form.name", NAME;
    /// Form parameter value.
    FormValue => form_value, "form.value", STRING;
    /// `=` and `&` in a form body.
    FormDelimiter => form_delimiter, "form.delimiter", PUNCT;
    /// Multipart delimiter line.
    MultipartBoundary => multipart_boundary, "multipart.boundary", PUNCT.bold();
    /// Part header name.
    PartHeaderName => part_header_name, "part.header_name", NAME;
    /// Part header separator.
    PartHeaderSeparator => part_header_separator, "part.header_separator", PUNCT;
    /// Part header value.
    PartHeaderValue => part_header_value, "part.header_value", PLAIN;
    /// `name` / `filename` value in a part header.
    PartParamValue => part_param_value, "part.param_value", STRING;
    /// Part body.
    PartBody => part_body, "part.body", PLAIN;
}

style_tokens! {
    /// A severity or confidence token (`docs/ux/theme.md` §3.3, for H1).
    enum Sev;
    /// One style per [`Sev`] token (badge text; never a row background).
    #[allow(dead_code)] // drawn by the Scanner (H1)
    struct SeverityTheme;
    /// `CRIT` badge (WP-01): its own `critical` colour, bold; underlined
    /// too in 16 colours and no-colour mode ([`super::Theme::severity`]).
    Critical => critical, "severity.critical", StyleSpec::of(Tok::Critical).bold();
    /// `HIGH` badge.
    High => high, "severity.high", StyleSpec::of(Tok::Danger).bold();
    /// `MED ` badge (amber `warn`, not the orange accent).
    Medium => medium, "severity.medium", StyleSpec::of(Tok::Warn).bold();
    /// `LOW ` badge.
    Low => low, "severity.low", StyleSpec::of(Tok::Info);
    /// `INFO` badge.
    Info => info, "severity.info", StyleSpec::of(Tok::TextMuted);
    /// `Certain`.
    Certain => certain, "confidence.certain", StyleSpec::of(Tok::Text).bold();
    /// `Firm`.
    Firm => firm, "confidence.firm", StyleSpec::of(Tok::Text);
    /// `Tentative`.
    Tentative => tentative, "confidence.tentative", StyleSpec::of(Tok::TextMuted).italic();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn syntax_names_are_unique_and_dotted() {
        let names: HashSet<&str> = Syn::ALL.iter().map(|s| s.name()).collect();
        assert_eq!(names.len(), Syn::COUNT);
        for (i, s) in Syn::ALL.iter().enumerate() {
            assert_eq!(*s as usize, i);
            let n = s.name();
            assert!(
                matches!(n, "plain" | "control" | "escape") || n.contains('.'),
                "{n}"
            );
            assert_eq!(Syn::from_name(n), Some(*s));
        }
        let names: HashSet<&str> = Sev::ALL.iter().map(|s| s.name()).collect();
        assert_eq!(names.len(), Sev::COUNT);
    }

    #[test]
    fn spec_roles_follow_the_section_3_2_table() {
        assert_eq!(Syn::HttpMethod.spec(), KEYWORD.bold());
        assert_eq!(Syn::JsonInvalid.spec().tok, Tok::Danger);
        assert!(Syn::Escape.spec().mods.contains(Modifier::UNDERLINED));
        assert_eq!(Syn::MarkupComment.spec(), COMMENT);
        assert_eq!(Sev::Medium.spec().tok, Tok::Warn);
        assert_eq!(Sev::Critical.spec(), StyleSpec::of(Tok::Critical).bold());
    }
}
