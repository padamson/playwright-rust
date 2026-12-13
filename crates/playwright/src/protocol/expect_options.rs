//! The options of a frame's `expect` call, in the shape playwright-python
//! sends them.

use crate::error::{Error, Result};
use crate::protocol::serialize_argument;
use serde::Serialize;
use serde_json::Value;
use std::time::Duration;

/// The parameters of a frame's `expect` call.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExpectParams<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    selector: Option<&'a str>,
    expression: &'a str,
    is_not: bool,
    timeout: f64,
    #[serde(flatten)]
    options: FrameExpectOptions,
}

impl<'a> ExpectParams<'a> {
    pub(crate) fn new(
        subject: ExpectSubject<'a>,
        expression: &'a str,
        options: FrameExpectOptions,
        is_not: bool,
        timeout: Duration,
    ) -> Self {
        Self {
            selector: subject.selector(),
            expression,
            is_not,
            timeout: wire_timeout(timeout),
            options,
        }
    }
}

/// Past this many milliseconds Node's `setTimeout`, which arms the driver's
/// deadline, fires at once instead.
const MAX_TIMER_MS: f64 = 2_147_483_647.0;

/// `timeout` in milliseconds as the driver reads it: exact for whole
/// milliseconds, and 0, meaning no timeout, past what the driver can wait.
fn wire_timeout(timeout: Duration) -> f64 {
    let ms = timeout.as_nanos() as f64 / 1e6;
    if ms > MAX_TIMER_MS { 0.0 } else { ms }
}

/// What an assertion checks: the elements a locator's selector matches,
/// or the page.
#[derive(Clone, Copy, Debug)]
pub(crate) enum ExpectSubject<'a> {
    Locator(&'a str),
    Page,
}

impl<'a> ExpectSubject<'a> {
    fn selector(self) -> Option<&'a str> {
        match self {
            Self::Locator(selector) => Some(selector),
            Self::Page => None,
        }
    }
}

impl std::fmt::Display for ExpectSubject<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Locator(selector) => write!(f, "Locator '{selector}'"),
            Self::Page => f.write_str("Page"),
        }
    }
}

/// `error`, if it is an assertion's, opened with a line naming its
/// subject and what it was expected to do, as playwright-python opens its
/// message.
pub(crate) fn with_expectation(
    error: Error,
    subject: ExpectSubject<'_>,
    is_not: bool,
    expected: &str,
) -> Error {
    let not = if is_not { "not " } else { "" };
    let message = |found: String| {
        let header = format!("{subject} expected {not}{expected}");
        if found.is_empty() {
            header
        } else {
            format!("{header}\n{found}")
        }
    };
    match error {
        Error::AssertionTimeout(found) => Error::AssertionTimeout(message(found)),
        Error::AssertionFailed(found) => Error::AssertionFailed(message(found)),
        other => other,
    }
}

/// What an assertion asks the driver to check, besides the selector, the
/// expression, `isNot`, and the timeout.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FrameExpectOptions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) expression_arg: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) expected_text: Option<Vec<ExpectedText>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) expected_value: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) expected_number: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) pseudo: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) use_inner_text: Option<bool>,
}

impl FrameExpectOptions {
    /// Options comparing against one expected text.
    pub(crate) fn expected_text(text: ExpectedText) -> Self {
        Self {
            expected_text: Some(vec![text]),
            ..Self::default()
        }
    }

    /// Options comparing against `expected`, sent as a serialized argument.
    pub(crate) fn expected_value(expected: &Value) -> Self {
        Self {
            expected_value: Some(serialize_argument(expected)),
            ..Self::default()
        }
    }
}

/// One expected text: a string, or a JavaScript regular expression.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ExpectedText {
    #[serde(skip_serializing_if = "Option::is_none")]
    string: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    regex_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    regex_flags: Option<String>,
    match_substring: bool,
    normalize_white_space: bool,
}

impl ExpectedText {
    pub(crate) fn string(expected: &str) -> Self {
        Self {
            string: Some(expected.to_string()),
            ..Self::default()
        }
    }

    /// Matched anywhere in the received text rather than against all of it.
    pub(crate) fn substring(mut self) -> Self {
        self.match_substring = true;
        self
    }

    /// Matched with runs of whitespace collapsed and the ends trimmed, in
    /// the received text and in a string expected. The driver leaves the
    /// text a pattern runs against as it is.
    pub(crate) fn normalized(mut self) -> Self {
        self.normalize_white_space = true;
        self
    }

    /// A pattern, taken as a JavaScript regular expression whose flags
    /// may lead it as an inline group.
    pub(crate) fn pattern(pattern: &str) -> Result<Self> {
        let (source, flags) = js_regex(pattern)?;
        // The driver builds no RegExp from an empty source, and so matches
        // nothing where JavaScript's empty pattern matches everything.
        let source = if source.is_empty() { "(?:)" } else { source };
        Ok(Self {
            regex_source: Some(source.to_string()),
            regex_flags: Some(flags),
            ..Self::default()
        })
    }
}

/// The pseudo-element a CSS assertion reads, given bare (`before`) or
/// in CSS spelling (`::before`), in any case as CSS allows. The driver
/// reads only `before` and `after`.
pub(crate) fn css_pseudo(pseudo: &str) -> Result<&'static str> {
    let name = pseudo
        .strip_prefix("::")
        .or_else(|| pseudo.strip_prefix(':'))
        .unwrap_or(pseudo);
    if name.eq_ignore_ascii_case("before") {
        Ok("before")
    } else if name.eq_ignore_ascii_case("after") {
        Ok("after")
    } else {
        Err(Error::InvalidArgument(format!(
            "unsupported pseudo-element '{pseudo}': the CSS assertions read only 'before' and \
             'after'; read another with Locator::evaluate and getComputedStyle(el, '{pseudo}')"
        )))
    }
}

/// Splits the leading inline flag groups off `pattern`, as JavaScript
/// takes flags beside the source rather than inside it: `(?i)^a` becomes
/// `^a` with flags `i`. Only the flags playwright-python sends (`i`, `s`,
/// and `m`) are accepted.
fn js_regex(pattern: &str) -> Result<(&str, String)> {
    let mut source = pattern;
    let mut flags = String::new();
    while let Some(group) = source.strip_prefix("(?") {
        let Some((group, rest)) = flag_group(group) else {
            break;
        };
        for flag in group.chars() {
            if !matches!(flag, 'i' | 's' | 'm') {
                return Err(Error::InvalidArgument(format!(
                    "unsupported regex flag '{flag}' in '{pattern}': a leading flag group may hold only i, s, and m"
                )));
            }
            if !flags.contains(flag) {
                flags.push(flag);
            }
        }
        source = rest;
    }
    refuse_rust_only_syntax(source)?;
    Ok((source, flags))
}

/// The flags of `group`, the text after a `(?`, and what follows them,
/// when the group holds only flags, as `i)a` does; `None` for any other
/// group, such as `:a)` or `=a)`.
fn flag_group(group: &str) -> Option<(&str, &str)> {
    let (flags, rest) = group.split_once(')')?;
    let is_flags = !flags.is_empty() && flags.chars().all(|c| c.is_ascii_alphabetic() || c == '-');
    is_flags.then_some((flags, rest))
}

/// Refuses the Rust regex syntax that JavaScript, without the `u` flag
/// playwright-python never sends, reads as something else rather than as
/// an error: the escapes `\A`, `\z`, `\a`, `\p`, `\P`, `\U`, `\<`, and `\>`
/// (`\A` is `A`), the braced `\x{..}`, `\u{..}`, and `\b{..}` (`\x{41}` is
/// 41 `x`s), a class that opens with `]` (`[]a]` is a class matching
/// nothing, and `[^]]` any character then a `]`), and inside a class a
/// nested class or a set operator (`[[:alpha:]]` is a class and a `]`,
/// `&&`, `--`, or `~~` a pair of literals).
fn refuse_rust_only_syntax(pattern: &str) -> Result<()> {
    let refuse = |syntax: &str| {
        Err(Error::InvalidArgument(format!(
            "'{syntax}' in '{pattern}' is Rust regex syntax that JavaScript reads differently"
        )))
    };
    let mut chars = pattern.chars().peekable();
    let mut in_class = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some(escape @ ('A' | 'z' | 'a' | 'p' | 'P' | 'U' | '<' | '>')) => {
                    return refuse(&format!("\\{escape}"));
                }
                Some(escape @ ('x' | 'u' | 'b')) if chars.peek() == Some(&'{') => {
                    return refuse(&format!("\\{escape}{{"));
                }
                _ => {}
            },
            '[' if in_class => return refuse("["),
            '[' => {
                in_class = true;
                let negated = chars.next_if_eq(&'^').is_some();
                if chars.peek() == Some(&']') {
                    return refuse(if negated { "[^]" } else { "[]" });
                }
            }
            ']' => in_class = false,
            '&' | '-' | '~' if in_class && chars.peek() == Some(&c) => {
                return refuse(&format!("{c}{c}"));
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn leading_flag_groups_become_the_flags() {
        let cases = [
            ("(?i)^/path", ("^/path", "i")),
            ("(?ism)a.b", ("a.b", "ism")),
            ("(?i)(?s)a", ("a", "is")),
            ("(?ii)a", ("a", "i")),
            ("^/path", ("^/path", "")),
            ("a(?i)b", ("a(?i)b", "")),
        ];
        for (pattern, (source, flags)) in cases {
            let (got_source, got_flags) = js_regex(pattern).expect(pattern);

            assert_eq!(
                (got_source, got_flags.as_str()),
                (source, flags),
                "{pattern}"
            );
        }
    }

    #[test]
    fn a_group_that_is_not_only_flags_stays_in_the_source() {
        for pattern in [
            "(?:ab)+",
            "(?i:ab)c",
            "(?=a)b",
            "(?<name>a)",
            "(?)a",
            "()a",
            "(?",
        ] {
            let (source, flags) = js_regex(pattern).expect(pattern);

            assert_eq!((source, flags.as_str()), (pattern, ""), "{pattern}");
        }
    }

    #[test]
    fn a_flag_javascript_lacks_is_refused_by_name() {
        for (pattern, flag) in [
            ("(?x)a b", 'x'),
            ("(?iU)a", 'U'),
            ("(?-i)a", '-'),
            ("(?i)(?x)a", 'x'),
        ] {
            let refused = js_regex(pattern);

            assert!(
                matches!(&refused, Err(Error::InvalidArgument(message)) if message.contains(&format!("'{flag}'"))),
                "{pattern}: {refused:?}"
            );
        }
    }

    #[test]
    fn rust_only_syntax_is_refused_by_name() {
        for (pattern, escape) in [
            (r"\A/path", r"\A"),
            (r"/path\z", r"\z"),
            (r"\a", r"\a"),
            (r"(?i)\p{L}", r"\p"),
            (r"\P{Lu}", r"\P"),
            (r"^\x{41}$", r"\x{"),
            (r"\u{41}", r"\u{"),
            (r"\b{start}a", r"\b{"),
            ("^[[:alpha:]]+$", "["),
            ("[a-z&&[^aeiou]]", "&&"),
            ("[a-z&&b]", "&&"),
            ("[a-z--b]", "--"),
            ("[a-z~~b]", "~~"),
            ("[]a]", "[]"),
            (r"^\[[^]]+\]$", "[^]"),
            (r"\<a", r"\<"),
            (r"a\>", r"\>"),
            (r"\U00000041", r"\U"),
        ] {
            let refused = js_regex(pattern);

            assert!(
                matches!(&refused, Err(Error::InvalidArgument(message)) if message.contains(&format!("'{escape}'"))),
                "{pattern}: {refused:?}"
            );
        }
    }

    #[test]
    fn javascript_syntax_alike_in_both_is_kept() {
        for pattern in [
            r"\\A",
            r"a\\p",
            r"\d+\w*\b",
            r"\x41\u0041",
            r"[\[\]]",
            "[a-z]&&[b]--",
            "[a-]-",
            "[ab]]",
            r"[\]a]",
            r"[^\]]",
        ] {
            let (source, _) = js_regex(pattern).expect(pattern);

            assert_eq!(source, pattern);
        }
    }

    #[test]
    fn a_string_is_sent_as_python_sends_it() {
        let sent = serde_json::to_value(ExpectedText::string("link")).unwrap();

        assert_eq!(
            sent,
            json!({"string": "link", "matchSubstring": false, "normalizeWhiteSpace": false})
        );
    }

    #[test]
    fn a_pattern_is_sent_as_python_sends_it() {
        let sent = serde_json::to_value(ExpectedText::pattern("(?i)^/p").unwrap()).unwrap();

        assert_eq!(
            sent,
            json!({"regexSource": "^/p", "regexFlags": "i",
                   "matchSubstring": false, "normalizeWhiteSpace": false})
        );
    }

    #[test]
    fn text_matched_as_a_substring_with_whitespace_normalized_is_sent_as_python_sends_it() {
        let string = serde_json::to_value(ExpectedText::string("bo").substring().normalized());
        let pattern = serde_json::to_value(ExpectedText::pattern("o").unwrap().normalized());

        assert_eq!(
            (string.unwrap(), pattern.unwrap()),
            (
                json!({"string": "bo", "matchSubstring": true, "normalizeWhiteSpace": true}),
                json!({"regexSource": "o", "regexFlags": "",
                       "matchSubstring": false, "normalizeWhiteSpace": true})
            )
        );
    }

    #[test]
    fn a_pseudo_element_is_taken_bare_or_in_css_spelling() {
        for (pseudo, expected) in [
            ("before", "before"),
            ("::before", "before"),
            (":after", "after"),
            ("after", "after"),
            ("::Before", "before"),
            ("AFTER", "after"),
        ] {
            assert_eq!(css_pseudo(pseudo).expect(pseudo), expected, "{pseudo}");
        }
    }

    #[test]
    fn a_pseudo_element_the_driver_cannot_read_is_refused_by_name() {
        for pseudo in ["::marker", "first-line", "", "before::", ":::before"] {
            let refused = css_pseudo(pseudo);

            assert!(
                matches!(&refused, Err(Error::InvalidArgument(message)) if message.contains(&format!("'{pseudo}'"))),
                "{pseudo}: {refused:?}"
            );
        }
    }

    #[test]
    fn options_left_unset_are_not_sent() {
        let params = ExpectParams::new(
            ExpectSubject::Locator("#box"),
            "to.be.visible",
            FrameExpectOptions::default(),
            false,
            Duration::from_secs(5),
        );

        assert_eq!(
            serde_json::to_value(params).unwrap(),
            json!({"selector": "#box", "expression": "to.be.visible",
                   "isNot": false, "timeout": 5000.0})
        );
    }

    #[test]
    fn an_empty_source_is_sent_as_the_pattern_that_matches_everything() {
        for pattern in ["", "(?i)"] {
            let sent = serde_json::to_value(ExpectedText::pattern(pattern).unwrap()).unwrap();

            assert_eq!(sent["regexSource"], json!("(?:)"), "{pattern}");
        }
    }

    #[test]
    fn a_timeout_goes_as_milliseconds_the_driver_can_wait() {
        let cases = [
            (Duration::from_millis(70), 70.0),
            (Duration::from_micros(500), 0.5),
            (Duration::ZERO, 0.0),
            (Duration::from_millis(2_147_483_647), 2_147_483_647.0),
            (Duration::from_millis(2_147_483_648), 0.0),
            (Duration::MAX, 0.0),
        ];
        for (timeout, expected) in cases {
            assert_eq!(wire_timeout(timeout), expected, "{timeout:?}");
        }
    }

    #[test]
    fn an_assertion_error_opens_with_its_subject_and_the_expectation() {
        let cases = [
            (
                ExpectSubject::Locator("#a"),
                false,
                "Actual value: 1",
                "Locator '#a' expected to be 2\nActual value: 1",
            ),
            (ExpectSubject::Page, true, "", "Page expected not to be 2"),
        ];
        for (subject, is_not, found, expected) in cases {
            let timed_out = with_expectation(
                Error::AssertionTimeout(found.into()),
                subject,
                is_not,
                "to be 2",
            );
            let failed = with_expectation(
                Error::AssertionFailed(found.into()),
                subject,
                is_not,
                "to be 2",
            );

            assert!(
                matches!(&timed_out, Error::AssertionTimeout(m) if m == expected),
                "{timed_out:?}"
            );
            assert!(
                matches!(&failed, Error::AssertionFailed(m) if m == expected),
                "{failed:?}"
            );
        }
    }

    #[test]
    fn an_error_that_is_no_assertion_is_left_alone() {
        let error = with_expectation(
            Error::ProtocolError("closed".into()),
            ExpectSubject::Locator("#a"),
            false,
            "to be 2",
        );

        assert!(
            matches!(&error, Error::ProtocolError(m) if m == "closed"),
            "{error:?}"
        );
    }

    #[test]
    fn a_timeout_keeps_its_fraction_of_a_millisecond() {
        let params = ExpectParams::new(
            ExpectSubject::Locator("#box"),
            "to.be.visible",
            FrameExpectOptions::default(),
            true,
            Duration::from_micros(500),
        );

        assert_eq!(serde_json::to_value(params).unwrap()["timeout"], json!(0.5));
    }

    #[test]
    fn an_expected_text_is_sent_as_a_list_of_one() {
        let options = FrameExpectOptions::expected_text(ExpectedText::string("a"));

        assert_eq!(
            serde_json::to_value(options).unwrap(),
            json!({"expectedText": [
                {"string": "a", "matchSubstring": false, "normalizeWhiteSpace": false}
            ]})
        );
    }

    #[test]
    fn a_page_assertion_sends_no_selector() {
        let params = ExpectParams::new(
            ExpectSubject::Page,
            "to.have.title",
            FrameExpectOptions::default(),
            false,
            Duration::from_secs(5),
        );

        assert_eq!(
            serde_json::to_value(params).unwrap(),
            json!({"expression": "to.have.title", "isNot": false, "timeout": 5000.0})
        );
    }

    #[test]
    fn a_count_is_sent_as_the_expected_number() {
        let options = FrameExpectOptions {
            expected_number: Some(2.0),
            ..FrameExpectOptions::default()
        };

        assert_eq!(
            serde_json::to_value(options).unwrap(),
            json!({"expectedNumber": 2.0})
        );
    }

    #[test]
    fn an_expected_value_is_sent_serialized() {
        let options = FrameExpectOptions::expected_value(&json!("- heading"));

        assert_eq!(
            serde_json::to_value(options).unwrap(),
            json!({"expectedValue": serialize_argument(&json!("- heading"))})
        );
    }
}
