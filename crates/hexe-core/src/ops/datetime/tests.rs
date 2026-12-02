//! Known-answer tests for the date and time operations.
//!
//! External vectors: the RFC 3339 §5.8 examples, the POSIX epoch and the
//! signed 32-bit rollover (2038-01-19T03:14:07Z = 2^31 - 1 s), the Windows
//! FILETIME epoch (1601-01-01T00:00:00Z = 0 ticks; the UNIX epoch is
//! 116444736000000000 ticks, Microsoft's "Converting a time_t value to a
//! FILETIME"), and the first day of year 1 (-62135596800 s). Values were
//! cross-checked with GNU `date -u`. CyberChef's own pairs are in
//! `testdata/cyberchef/datetime.toml`, run by one test below.

use proptest::prelude::*;
use serde_json::{json, Value};

use crate::ops::{lookup, OpError, Operation};

fn built(id: &str, args: Value) -> Box<dyn Operation> {
    (lookup(id).expect("registered").build)(&args).expect("arguments build")
}

fn try_text(id: &str, args: Value, input: &str) -> Result<String, OpError> {
    built(id, args)
        .apply(input.as_bytes())
        .map(|out| String::from_utf8(out).expect("text out"))
}

fn text(id: &str, args: Value, input: &str) -> String {
    try_text(id, args, input).expect("applies")
}

fn build_error(id: &str, args: Value) -> String {
    match (lookup(id).expect("registered").build)(&args) {
        Ok(_) => panic!("{id} {args} should not build"),
        Err(e) => e.to_string(),
    }
}

fn any_bytes() -> impl Strategy<Value = Vec<u8>> {
    prop::collection::vec(any::<u8>(), 0..64)
}

/// Text that looks like a number or a date some of the time.
fn datey_text() -> impl Strategy<Value = String> {
    prop::string::string_regex(r"[-+ 0-9.:eETZWSMTFadhnortuy/]{0,40}").expect("regex")
}

// ---- CyberChef's own pairs --------------------------------------------------

#[test]
fn cyberchef_datetime_test_pairs_give_the_same_output() {
    let data: toml::Table =
        toml::from_str(include_str!("../testdata/cyberchef/datetime.toml")).expect("valid TOML");
    let cases = data["case"].as_array().expect("cases");
    assert!(!cases.is_empty());
    for case in cases {
        let name = case["name"].as_str().expect("name");
        if case.get("cyberchef").is_some() {
            assert!(case.get("why").is_some(), "{name}: say why");
        }
        let mut data = case["input"].as_str().expect("input").as_bytes().to_vec();
        let mut error = None;
        for step in case["steps"].as_array().expect("steps") {
            let mut args = step.as_table().expect("a table").clone();
            let op = args.remove("op").expect("op");
            let args = serde_json::to_value(&args).expect("JSON arguments");
            match built(op.as_str().expect("id"), args).apply(&data) {
                Ok(out) => data = out,
                Err(e) => {
                    error = Some(e.to_string());
                    break;
                }
            }
        }
        match case.get("error") {
            Some(want) => assert_eq!(error.as_deref(), want.as_str(), "{name}"),
            None => {
                assert_eq!(error, None, "{name}");
                assert_eq!(
                    String::from_utf8_lossy(&data),
                    case["expected"].as_str().expect("expected"),
                    "{name}"
                );
            }
        }
    }
}

// ---- unix-to-datetime -------------------------------------------------------

#[test]
fn unix_to_datetime_rfc3339_examples() {
    // RFC 3339 §5.8: 1985-04-12T23:20:50.52Z and 1996-12-19T16:39:57-08:00.
    let rfc = |input: &str, offset: &str| {
        text(
            "unix-to-datetime",
            json!({"format": "rfc3339", "offset": offset}),
            input,
        )
    };
    assert_eq!(rfc("482196050.52", "UTC"), "1985-04-12T23:20:50.52Z");
    assert_eq!(rfc("851042397", "-08:00"), "1996-12-19T16:39:57-08:00");
    assert_eq!(
        text(
            "unix-to-datetime",
            json!({"format": "rfc3339", "units": "ms"}),
            "482196050520"
        ),
        "1985-04-12T23:20:50.52Z"
    );
}

#[test]
fn unix_to_datetime_epochs_and_y2038() {
    let iso = |input: &str| text("unix-to-datetime", json!({"format": "iso8601"}), input);
    assert_eq!(iso("0"), "1970-01-01T00:00:00.000000000Z");
    assert_eq!(iso("2147483647"), "2038-01-19T03:14:07.000000000Z");
    assert_eq!(iso("2147483648"), "2038-01-19T03:14:08.000000000Z");
    assert_eq!(iso("-1"), "1969-12-31T23:59:59.000000000Z");
    assert_eq!(iso("-62135596800"), "0001-01-01T00:00:00.000000000Z");
    let cc = |input: &str| text("unix-to-datetime", json!({}), input);
    assert_eq!(cc("2147483647"), "Tue 19 January 2038 03:14:07 UTC");
    assert_eq!(cc("0"), "Thu 1 January 1970 00:00:00 UTC");
}

#[test]
fn unix_to_datetime_units() {
    let at = |units: &str, input: &str| {
        text(
            "unix-to-datetime",
            json!({"units": units, "format": "iso8601"}),
            input,
        )
    };
    let want = "2001-01-01T11:00:00.123456789Z";
    assert_eq!(at("s", "978346800.123456789"), want);
    assert_eq!(at("ms", "978346800123.456789"), want);
    assert_eq!(at("us", "978346800123456.789"), want);
    assert_eq!(at("ns", "978346800123456789"), want);
    // Sub-nanosecond digits are cut toward zero.
    assert_eq!(at("ns", "978346800123456789.9"), want);
}

#[test]
fn unix_to_datetime_cyberchef_layout_keeps_milliseconds_like_a_js_date() {
    // CyberChef: moment(x) on a Date, which holds whole milliseconds cut
    // toward zero, then formats with or without `.SSS`.
    let cc = |units: &str, input: &str| text("unix-to-datetime", json!({"units": units}), input);
    assert_eq!(cc("s", "978346800.9999"), "Mon 1 January 2001 11:00:00 UTC");
    assert_eq!(
        cc("ms", "978346800123.9"),
        "Mon 1 January 2001 11:00:00.123 UTC"
    );
    assert_eq!(
        cc("us", "978346800123456"),
        "Mon 1 January 2001 11:00:00.123 UTC"
    );
    assert_eq!(
        cc("ns", "978346800123456789"),
        "Mon 1 January 2001 11:00:00.123 UTC"
    );
    // -1.5 s is 23:59:58.500; -1 µs cuts to 0 ms (toward zero), as Date.
    assert_eq!(cc("s", "-1.5"), "Wed 31 December 1969 23:59:58 UTC");
    assert_eq!(cc("us", "-1"), "Thu 1 January 1970 00:00:00.000 UTC");
    assert_eq!(cc("ms", "-1"), "Wed 31 December 1969 23:59:59.999 UTC");
}

#[test]
fn unix_to_datetime_reads_like_parse_float() {
    let cc = |input: &str| text("unix-to-datetime", json!({}), input);
    let want = "Mon 1 January 2001 11:00:00 UTC";
    assert_eq!(cc("978346800"), want);
    assert_eq!(cc("  978346800\n"), want);
    assert_eq!(cc("978346800 (a comment)"), want);
    assert_eq!(cc("9.783468e8"), want);
    assert_eq!(cc("+978346800"), want);
    for bad in ["", "abc", "-", ".", "Infinity", "NaN"] {
        assert!(
            try_text("unix-to-datetime", json!({}), bad).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn unix_to_datetime_layouts_and_offsets() {
    let at = |format: &str, offset: &str| {
        text(
            "unix-to-datetime",
            json!({"format": format, "offset": offset}),
            "978346800",
        )
    };
    assert_eq!(
        at("cyberchef", "+01:00"),
        "Mon 1 January 2001 12:00:00 +01:00"
    );
    assert_eq!(at("standard", "UTC"), "01/01/2001 11:00:00");
    assert_eq!(at("american", "-05:00"), "01/01/2001 06:00:00");
    assert_eq!(at("international", "+05:30"), "2001-01-01 16:30:00");
    assert_eq!(
        at("verbose", "UTC"),
        "Monday 1st January 2001 11:00:00 +00:00 UTC"
    );
    assert_eq!(
        at("verbose", "-05:00"),
        "Monday 1st January 2001 06:00:00 -05:00"
    );
    assert_eq!(at("unix_s", "+01:00"), "978346800");
    assert_eq!(at("unix_ms", "UTC"), "978346800000");
    assert_eq!(at("rfc2822", "UTC"), "Mon, 01 Jan 2001 11:00:00 +0000");
    assert_eq!(
        at("iso8601", "+01:00"),
        "2001-01-01T12:00:00.000000000+01:00"
    );
}

#[test]
fn unix_to_datetime_bounds() {
    // -9999-01-01T00:00:00Z and 9999-12-31T23:59:59Z are the ends.
    let iso = |input: &str| try_text("unix-to-datetime", json!({"format": "iso8601"}), input);
    assert_eq!(
        try_text("unix-to-datetime", json!({}), "253402300799").expect("last second"),
        "Fri 31 December 9999 23:59:59 UTC"
    );
    assert_eq!(
        try_text("unix-to-datetime", json!({}), "-377705116800").expect("first second"),
        "Mon 1 January -9999 00:00:00 UTC"
    );
    for out in [
        "253402300800",
        "-377705116801",
        "1e30",
        "-1e300",
        &"9".repeat(38),
    ] {
        assert_eq!(
            iso(out),
            Err(OpError::Refused(
                "the date is outside the years -9999 to 9999".into()
            )),
            "{out}"
        );
    }
    // The offset can push an in-range instant out of range.
    assert!(try_text(
        "unix-to-datetime",
        json!({"offset": "+01:00"}),
        "253402300799"
    )
    .is_err());
    // A layout that cannot write the year says so.
    assert!(try_text("unix-to-datetime", json!({"format": "rfc2822"}), "-1e10").is_err());
    assert!(try_text("unix-to-datetime", json!({"format": "rfc3339"}), "-1e11").is_err());
}

#[test]
fn unix_to_datetime_refusals() {
    assert_eq!(
        build_error("unix-to-datetime", json!({"offset": "Europe/London"})),
        "offset: an offset is UTC or a sign and hours, optionally minutes (+02:00)"
    );
    assert!(build_error("unix-to-datetime", json!({"units": "minutes"})).starts_with("units"));
    assert!(build_error("unix-to-datetime", json!({"format": "auto"})).starts_with("format"));
    assert_eq!(
        built("unix-to-datetime", json!({})).apply(b"\xff1"),
        Err(OpError::NotUtf8 { offset: 0 })
    );
    let big = vec![b' '; 64 * 1024 + 1];
    assert!(built("unix-to-datetime", json!({})).apply(&big).is_err());
    let at_cap = [vec![b' '; 64 * 1024 - 1], b"0".to_vec()].concat();
    assert!(built("unix-to-datetime", json!({})).apply(&at_cap).is_ok());
    assert_eq!(
        built("unix-to-datetime", json!({})).apply_within(b"0", 10),
        Err(OpError::OutputTooLarge { limit: 10 })
    );
}

proptest! {
    #[test]
    fn unix_to_datetime_never_panics(input in any_bytes(), words in datey_text(), units in 0usize..4, format in 0usize..10, limit in 0usize..64) {
        let units = ["s", "ms", "us", "ns"][units];
        let format = super::common::OUTPUT_LAYOUTS[format].value;
        let op = built("unix-to-datetime", json!({"units": units, "format": format}));
        for input in [input, words.into_bytes()] {
            let _ = op.apply(&input);
            if let Ok(out) = op.apply_within(&input, limit) {
                prop_assert!(out.len() <= limit);
            }
        }
    }

    #[test]
    fn unix_to_datetime_reads_every_in_range_second(secs in -377_705_116_800i64..=253_402_300_799) {
        let out = text("unix-to-datetime", json!({"format": "unix_s"}), &secs.to_string());
        prop_assert_eq!(out, secs.to_string());
    }
}

// ---- datetime-to-unix -------------------------------------------------------

fn to_unix(args: Value, input: &str) -> Result<String, OpError> {
    let mut args = args;
    if let Some(map) = args.as_object_mut() {
        map.entry("show_datetime").or_insert(json!(false));
    }
    try_text("datetime-to-unix", args, input)
}

#[test]
fn datetime_to_unix_rfc3339_examples() {
    // RFC 3339 §5.8, all read by the automatic layout and by `rfc3339`.
    for format in ["auto", "rfc3339"] {
        let at = |units: &str, input: &str| {
            to_unix(json!({"format": format, "units": units}), input).expect(input)
        };
        assert_eq!(at("s", "1985-04-12T23:20:50.52Z"), "482196050");
        assert_eq!(at("ms", "1985-04-12T23:20:50.52Z"), "482196050520");
        assert_eq!(at("ns", "1985-04-12T23:20:50.52Z"), "482196050520000000");
        assert_eq!(at("s", "1996-12-19T16:39:57-08:00"), "851042397");
        // Before the epoch, rounded down: 11:40:27Z is -1041337173 s (GNU
        // `date`), so .87 later is -1041337172.13 s.
        assert_eq!(at("s", "1937-01-01T12:00:27.87+00:20"), "-1041337173");
        assert_eq!(at("ms", "1937-01-01T12:00:27.87+00:20"), "-1041337172130");
        // A leap second (RFC 3339 allows it; UNIX time has none): `time`
        // reads 23:59:60 as the last nanosecond of 23:59:59. CyberChef
        // (Moment.js) calls it an invalid date.
        assert_eq!(at("s", "1990-12-31T23:59:60Z"), "662687999");
        assert_eq!(at("s", "1990-12-31T15:59:60-08:00"), "662687999");
        assert_eq!(at("ns", "1990-12-31T23:59:60Z"), "662687999999999999");
    }
    // A leap second anywhere but the end of a UTC month is not one.
    assert!(to_unix(json!({"format": "rfc3339"}), "1990-12-30T23:59:60Z").is_err());
}

#[test]
fn datetime_to_unix_y2038_and_epoch() {
    let s = |input: &str| to_unix(json!({}), input).expect(input);
    assert_eq!(s("2038-01-19T03:14:07Z"), "2147483647");
    assert_eq!(s("2038-01-19T03:14:08Z"), "2147483648");
    assert_eq!(s("1970-01-01T00:00:00Z"), "0");
    assert_eq!(s("1969-12-31T23:59:59.5Z"), "-1");
    assert_eq!(
        to_unix(json!({"units": "ms"}), "1969-12-31T23:59:59.5Z").expect("reads"),
        "-500"
    );
    assert_eq!(s("0001-01-01T00:00:00Z"), "-62135596800");
}

#[test]
fn datetime_to_unix_rfc2822_example() {
    // RFC 2822 Appendix A.1.1.
    let input = "Fri, 21 Nov 1997 09:55:06 -0600";
    assert_eq!(to_unix(json!({}), input).expect("auto"), "880127706");
    assert_eq!(
        to_unix(json!({"format": "rfc2822"}), input).expect("rfc2822"),
        "880127706"
    );
}

#[test]
fn rfc2822_zone_minus_zero_hours_keeps_its_sign() {
    // Regression: `time` 0.3.55 reads `-0030` as +00:30 (found by the
    // round-trip proptest). 23:30 at -00:30 is midnight UTC.
    for (input, want) in [
        ("Wed, 31 Dec 1969 23:30:00 -0030", "0"),
        ("Thu, 01 Jan 1970 00:30:00 +0030", "0"),
        ("Wed, 31 Dec 1969 23:59:00 -0001", "0"),
        ("Wed, 31 Dec 1969 22:30:00 -0130", "0"),
        ("Thu, 01 Jan 1970 00:00:00 -0000", "0"),
    ] {
        assert_eq!(
            to_unix(json!({"format": "rfc2822"}), input).expect(input),
            want,
            "{input}"
        );
    }
}

#[test]
fn datetime_to_unix_shows_the_date_in_utc() {
    assert_eq!(
        text("datetime-to-unix", json!({}), "1996-12-19T16:39:57-08:00"),
        "851042397 (Fri 20 December 1996 00:39:57 UTC)"
    );
}

#[test]
fn datetime_to_unix_layouts_and_offsets() {
    let at = |format: &str, offset: &str, input: &str| {
        to_unix(json!({"format": format, "offset": offset}), input).expect(input)
    };
    assert_eq!(at("standard", "UTC", "01/04/1999 22:33:01"), "923005981");
    assert_eq!(at("standard", "+01:00", "01/04/1999 22:33:01"), "923002381");
    assert_eq!(at("standard", "UTC", "1/4/1999 22:33:01"), "923005981");
    assert_eq!(at("american", "UTC", "04/01/1999 22:33:01"), "923005981");
    assert_eq!(
        at("international", "UTC", "1999-04-01 22:33:01"),
        "923005981"
    );
    assert_eq!(at("auto", "+01:00", "1999-04-01 22:33:01"), "923002381");
    assert_eq!(at("auto", "+01:00", "1999-04-01"), "922921200");
    // A date's own offset wins over the argument.
    assert_eq!(at("iso8601", "+01:00", "1999-04-01T22:33:01Z"), "923005981");
    assert_eq!(at("iso8601", "UTC", "1999-04-01T22:33:01"), "923005981");
    assert_eq!(at("iso8601", "UTC", "19990401T223301Z"), "923005981");
    for input in [
        "Thu 1 April 1999 22:33:01 UTC",
        "thu 1 april 1999 22:33:01",
        "Thu 1 April 1999 23:33:01 +01:00",
        "Thu 1 April 1999 22:33:01.999",
    ] {
        assert_eq!(at("cyberchef", "UTC", input), "923005981", "{input}");
        assert_eq!(at("auto", "UTC", input), "923005981", "{input}");
    }
    for input in [
        "Thursday 1st April 1999 22:33:01 +00:00 UTC",
        "Thursday 1st April 1999 23:33:01 +01:00",
        "thursday 1ST april 1999 23:33:01 +01:00 BST",
    ] {
        assert_eq!(at("verbose", "UTC", input), "923005981", "{input}");
        assert_eq!(at("auto", "UTC", input), "923005981", "{input}");
    }
    assert_eq!(at("unix_s", "UTC", "923005981.5"), "923005981");
    assert_eq!(at("unix_ms", "UTC", "923005981500"), "923005981");
}

#[test]
fn datetime_to_unix_refusals() {
    let err = |format: &str, input: &str| {
        to_unix(json!({"format": format}), input)
            .expect_err(input)
            .to_string()
    };
    // The weekday must be the date's (1 April 1999 was a Thursday).
    assert_eq!(
        err("cyberchef", "Fri 1 April 1999 22:33:01 UTC"),
        "not a date as ddd D MMMM YYYY HH:mm:ss: the weekday is not the date's"
    );
    assert!(err("auto", "Fri 1 April 1999 22:33:01 UTC").starts_with("not a date in a known"));
    assert_eq!(
        err("standard", "31/02/1999 10:00:00"),
        "not a date as DD/MM/YYYY HH:mm:ss: no such date or time"
    );
    assert_eq!(
        err("standard", "01/04/1999 22:33:01 trailing"),
        "not a date as DD/MM/YYYY HH:mm:ss: text follows the date"
    );
    assert_eq!(err("auto", ""), "no date in the input");
    assert!(err("standard", "01/04/1999 22:33:60").starts_with("not a date as DD/MM/YYYY"));
    assert!(err("rfc2822", "1999-04-01").starts_with("not a date as RFC 2822"));
    assert!(err("unix_s", "1e20").contains("outside the years"));
    assert!(err("auto", "Europe/London").starts_with("not a date"));
    assert_eq!(
        build_error("datetime-to-unix", json!({"offset": "US/Eastern"})),
        "offset: an offset is UTC or a sign and hours, optionally minutes (+02:00)"
    );
    assert_eq!(
        built("datetime-to-unix", json!({})).apply(b"2001-01-01\xc3"),
        Err(OpError::NotUtf8 { offset: 10 })
    );
    assert!(built("datetime-to-unix", json!({}))
        .apply(&vec![b' '; 64 * 1024 + 1])
        .is_err());
}

proptest! {
    #[test]
    fn datetime_to_unix_never_panics(input in any_bytes(), words in datey_text(), units in 0usize..4, format in 0usize..11, show: bool, limit in 0usize..64) {
        let units = ["s", "ms", "us", "ns"][units];
        let format = super::common::INPUT_LAYOUTS[format].value;
        let op = built("datetime-to-unix", json!({"units": units, "format": format, "show_datetime": show}));
        for input in [input, words.into_bytes()] {
            let _ = op.apply(&input);
            if let Ok(out) = op.apply_within(&input, limit) {
                prop_assert!(out.len() <= limit);
            }
        }
    }

    /// Every layout reads back what `unix-to-datetime` writes in it.
    #[test]
    fn layouts_round_trip(secs in -62_135_596_800i64..=253_402_300_799, nanos in 0u32..1_000_000_000, format in 0usize..10, offset in -1439i32..=1439) {
        let format = super::common::OUTPUT_LAYOUTS[format].value;
        let sign = if offset < 0 { '-' } else { '+' };
        let offset = format!("{sign}{:02}:{:02}", offset.unsigned_abs() / 60, offset.unsigned_abs() % 60);
        let exact = i128::from(secs) * 1_000_000_000 + i128::from(nanos);
        let input = exact.to_string();
        let written = try_text("unix-to-datetime", json!({"format": format, "offset": offset, "units": "ns"}), &input);
        // Only an offset past year 9999 or a layout's own year limits refuse.
        let Ok(written) = written else { return Ok(()); };
        let back = to_unix(json!({"format": format, "units": "ns", "offset": offset}), &written).expect(&written);
        let back: i128 = back.parse().expect("a number");
        let kept = match format {
            // Nanoseconds kept.
            "rfc3339" | "iso8601" => exact,
            // Milliseconds, floored.
            "unix_ms" => super::common::floor_div(exact, 1_000_000) * 1_000_000,
            // Milliseconds cut toward zero, as a JS Date.
            "cyberchef" => exact / 1_000_000 * 1_000_000,
            // Whole seconds.
            _ => super::common::floor_div(exact, 1_000_000_000) * 1_000_000_000,
        };
        prop_assert_eq!(back, kept, "{} {} -> {}", format, input, written);
    }
}

// ---- translate-datetime -----------------------------------------------------

fn translate(args: Value, input: &str) -> Result<String, OpError> {
    try_text("translate-datetime", args, input)
}

#[test]
fn translate_rfc_examples() {
    // RFC 3339 §5.8 to RFC 2822 at the date's own offset, and RFC 2822
    // Appendix A.1.1 to RFC 3339 in UTC.
    assert_eq!(
        translate(
            json!({"input_format": "rfc3339", "output_format": "rfc2822", "output_offset": "-08:00"}),
            "1996-12-19T16:39:57-08:00"
        )
        .expect("translates"),
        "Thu, 19 Dec 1996 16:39:57 -0800"
    );
    assert_eq!(
        translate(
            json!({"input_format": "rfc2822", "output_format": "rfc3339"}),
            "Fri, 21 Nov 1997 09:55:06 -0600"
        )
        .expect("translates"),
        "1997-11-21T15:55:06Z"
    );
    assert_eq!(
        translate(
            json!({"input_format": "auto", "output_format": "unix_s"}),
            "2038-01-19T03:14:07Z"
        )
        .expect("translates"),
        "2147483647"
    );
    assert_eq!(
        translate(
            json!({"input_format": "unix_s", "output_format": "iso8601", "output_offset": "+05:30"}),
            "0"
        )
        .expect("translates"),
        "1970-01-01T05:30:00.000000000+05:30"
    );
}

#[test]
fn translate_defaults_are_cyberchefs() {
    // Standard in, verbose out, both UTC.
    let verbose = |input: &str| translate(json!({}), input).expect(input);
    assert_eq!(
        verbose("01/04/1999 22:33:01"),
        "Thursday 1st April 1999 22:33:01 +00:00 UTC"
    );
    assert_eq!(
        verbose("02/04/1999 00:00:00"),
        "Friday 2nd April 1999 00:00:00 +00:00 UTC"
    );
    assert_eq!(
        verbose("03/04/1999 00:00:00"),
        "Saturday 3rd April 1999 00:00:00 +00:00 UTC"
    );
    assert_eq!(
        verbose("11/04/1999 00:00:00"),
        "Sunday 11th April 1999 00:00:00 +00:00 UTC"
    );
    assert_eq!(
        verbose("1/4/-0001 00:00:00"),
        "Thursday 1st April -0001 00:00:00 +00:00 UTC"
    );
}

#[test]
fn translate_offsets_move_the_wall_clock() {
    let at = |input_offset: &str, output_offset: &str| {
        translate(
            json!({
                "input_offset": input_offset,
                "output_format": "international",
                "output_offset": output_offset,
            }),
            "01/04/1999 22:33:01",
        )
        .expect("translates")
    };
    assert_eq!(at("UTC", "UTC"), "1999-04-01 22:33:01");
    assert_eq!(at("UTC", "+02:00"), "1999-04-02 00:33:01");
    assert_eq!(at("+02:00", "UTC"), "1999-04-01 20:33:01");
    assert_eq!(at("-09:30", "+09:30"), "1999-04-02 17:33:01");
}

#[test]
fn translate_refusals() {
    assert_eq!(
        translate(json!({}), "1234567890")
            .expect_err("not standard")
            .to_string(),
        "not a date as DD/MM/YYYY HH:mm:ss: it does not fit the layout"
    );
    assert_eq!(
        translate(json!({"output_offset": "+01:00"}), "31/12/9999 23:30:00")
            .expect_err("year 10000")
            .to_string(),
        "the date is outside the years -9999 to 9999"
    );
    assert!(
        translate(json!({"output_format": "rfc2822"}), "01/01/1899 00:00:00")
            .expect_err("RFC 2822 starts in 1900")
            .to_string()
            .starts_with("cannot write the date as RFC 2822")
    );
    assert!(
        build_error("translate-datetime", json!({"output_format": "auto"}))
            .starts_with("output_format")
    );
    assert!(
        build_error("translate-datetime", json!({"input_offset": "EST"}))
            .starts_with("input_offset")
    );
    assert!(
        build_error("translate-datetime", json!({"output_offset": "+25:00"}))
            .starts_with("output_offset")
    );
    assert_eq!(
        built("translate-datetime", json!({})).apply_within(b"01/04/1999 22:33:01", 20),
        Err(OpError::OutputTooLarge { limit: 20 })
    );
}

proptest! {
    #[test]
    fn translate_never_panics(input in any_bytes(), words in datey_text(), from in 0usize..11, to in 0usize..10, limit in 0usize..64) {
        let from = super::common::INPUT_LAYOUTS[from].value;
        let to = super::common::OUTPUT_LAYOUTS[to].value;
        let op = built("translate-datetime", json!({"input_format": from, "output_format": to, "output_offset": "-23:59"}));
        for input in [input, words.into_bytes()] {
            let _ = op.apply(&input);
            if let Ok(out) = op.apply_within(&input, limit) {
                prop_assert!(out.len() <= limit);
            }
        }
    }

    /// Translating into a layout and back to RFC 3339 keeps the instant
    /// (to the layout's precision: whole seconds here).
    #[test]
    fn translate_round_trips(secs in -62_135_596_800i64..=253_402_300_799, to in 0usize..10) {
        let to = super::common::OUTPUT_LAYOUTS[to].value;
        let start = text("unix-to-datetime", json!({"format": "rfc3339"}), &secs.to_string());
        let Ok(mid) = translate(json!({"input_format": "rfc3339", "output_format": to}), &start) else {
            // RFC 2822 cannot write years before 1900.
            prop_assert!(to == "rfc2822");
            return Ok(());
        };
        let back = translate(json!({"input_format": to, "output_format": "rfc3339"}), &mid).expect(&mid);
        prop_assert_eq!(back, start);
    }
}

// ---- filetime-to-unix -------------------------------------------------------

fn from_filetime(units: &str, format: &str, input: &str) -> Result<String, OpError> {
    try_text(
        "filetime-to-unix",
        json!({"units": units, "input_format": format}),
        input,
    )
}

#[test]
fn filetime_to_unix_epochs() {
    // 0 ticks is 1601-01-01T00:00:00Z, -11644473600 s; 116444736000000000
    // ticks is the UNIX epoch (Microsoft, "Converting a time_t value to a
    // FILETIME"); 0x019DB1DED53E8000 is the same, big and little endian.
    let s = |format: &str, input: &str| from_filetime("s", format, input).expect(input);
    assert_eq!(s("decimal", "0"), "-11644473600");
    assert_eq!(s("decimal", "116444736000000000"), "0");
    assert_eq!(s("hex_be", "019DB1DED53E8000"), "0");
    assert_eq!(s("hex_be", "19db1ded53e8000"), "0");
    assert_eq!(s("hex_le", "00803ed5deb19d01"), "0");
    // Y2038: 2^31 - 1 s.
    assert_eq!(s("decimal", "137919572470000000"), "2147483647");
    assert_eq!(
        from_filetime("ns", "decimal", "0").expect("0"),
        "-11644473600000000000"
    );
}

#[test]
fn filetime_to_unix_units_are_exact() {
    let at = |units: &str| from_filetime(units, "decimal", "129207366395297693").expect(units);
    assert_eq!(at("s"), "1276263039.5297693");
    assert_eq!(at("ms"), "1276263039529.7693");
    assert_eq!(at("us"), "1276263039529769.3");
    assert_eq!(at("ns"), "1276263039529769300");
    // Before the epoch.
    assert_eq!(
        from_filetime("s", "decimal", "116444735999999999").expect("one tick early"),
        "-0.0000001"
    );
}

#[test]
fn filetime_to_unix_reads_odd_little_endian_as_cyberchef() {
    // CyberChef: with an odd number of digits the last digit comes first,
    // then the pairs from the end: `abc` reads as 0xcab.
    assert_eq!(
        from_filetime("ns", "hex_le", "abc").expect("odd"),
        from_filetime("ns", "hex_be", "cab").expect("swapped")
    );
}

#[test]
fn filetime_to_unix_refusals() {
    assert_eq!(from_filetime("s", "decimal", "").expect("empty"), "");
    for (format, bad) in [
        ("decimal", "abc"),
        ("decimal", "   "),
        ("decimal", "12 34"),
        ("hex_be", "0x01"),
        ("hex_be", "xyz"),
        ("hex_be", "-1"),
        ("hex_le", "0g"),
        ("hex_be", "   "),
    ] {
        assert!(from_filetime("s", format, bad).is_err(), "{format} {bad}");
    }
    assert_eq!(
        from_filetime("s", "hex_be", &"f".repeat(33)).expect_err("too large"),
        OpError::Refused("the number is too large".into())
    );
    assert_eq!(
        from_filetime("ns", "decimal", &"9".repeat(38)).expect_err("too large"),
        OpError::Refused("the number is too large".into())
    );
    assert!(
        build_error("filetime-to-unix", json!({"input_format": "octal"}))
            .starts_with("input_format")
    );
    assert_eq!(
        built("filetime-to-unix", json!({})).apply(b"1\x80"),
        Err(OpError::NotUtf8 { offset: 1 })
    );
}

proptest! {
    #[test]
    fn filetime_to_unix_never_panics(input in any_bytes(), words in "[-+ 0-9a-fA-FxX.e]{0,48}", units in 0usize..4, format in 0usize..3, limit in 0usize..32) {
        let units = ["s", "ms", "us", "ns"][units];
        let format = ["decimal", "hex_be", "hex_le"][format];
        let op = built("filetime-to-unix", json!({"units": units, "input_format": format}));
        for input in [input, words.into_bytes()] {
            let _ = op.apply(&input);
            if let Ok(out) = op.apply_within(&input, limit) {
                prop_assert!(out.len() <= limit);
            }
        }
    }

    /// Every u64 FILETIME reads the same in all three forms.
    #[test]
    fn filetime_forms_agree(ticks: u64) {
        let dec = from_filetime("ns", "decimal", &ticks.to_string()).expect("decimal");
        let be = from_filetime("ns", "hex_be", &format!("{ticks:016x}")).expect("hex");
        let le_bytes: String = ticks.to_le_bytes().iter().map(|b| format!("{b:02x}")).collect();
        let le = from_filetime("ns", "hex_le", &le_bytes).expect("hex le");
        prop_assert_eq!(&dec, &be);
        prop_assert_eq!(&dec, &le);
        let ns = (i128::from(ticks) - 116_444_736_000_000_000) * 100;
        prop_assert_eq!(dec, ns.to_string());
    }
}

// ---- unix-to-filetime -------------------------------------------------------

fn to_filetime(units: &str, format: &str, input: &str) -> Result<String, OpError> {
    try_text(
        "unix-to-filetime",
        json!({"units": units, "output_format": format}),
        input,
    )
}

#[test]
fn unix_to_filetime_epochs() {
    // The UNIX epoch is 116444736000000000 ticks = 0x019DB1DED53E8000
    // (Microsoft); 1601-01-01 is 0; Y2038 (2^31 - 1 s) is
    // 137919572470000000.
    let s = |format: &str, input: &str| to_filetime("s", format, input).expect(input);
    assert_eq!(s("decimal", "0"), "116444736000000000");
    assert_eq!(s("decimal", "-11644473600"), "0");
    assert_eq!(s("decimal", "2147483647"), "137919572470000000");
    // BigNumber's toString(16): no leading zero.
    assert_eq!(s("hex_be", "0"), "19db1ded53e8000");
    // CyberChef's odd-digit rule: the first digit goes last as `01`, which
    // is the true little-endian byte order here.
    assert_eq!(s("hex_le", "0"), "00803ed5deb19d01");
    assert_eq!(s("hex_be", "-11644473600"), "0");
    assert_eq!(s("hex_le", "-11644473600"), "00");
}

#[test]
fn unix_to_filetime_units_are_exact() {
    let at = |units: &str, input: &str| to_filetime(units, "decimal", input).expect(input);
    assert_eq!(at("s", "1276263039.5297693"), "129207366395297693");
    assert_eq!(at("ms", "1276263039529.7693"), "129207366395297693");
    assert_eq!(at("us", "1276263039529769.3"), "129207366395297693");
    assert_eq!(at("ns", "1276263039529769300"), "129207366395297693");
    // Nanoseconds that are not whole ticks keep a fraction, as BigNumber.
    assert_eq!(at("ns", "1276263039529769350"), "129207366395297693.5");
    assert_eq!(at("s", "1e3"), "116444746000000000");
    assert!(to_filetime("ns", "hex_be", "1276263039529769350").is_err());
    assert!(to_filetime("s", "hex_le", "-11644473601").is_err());
}

#[test]
fn unix_to_filetime_refusals() {
    assert_eq!(to_filetime("s", "decimal", "").expect("empty"), "");
    for bad in ["abc", " ", "1 2", "0x10", "1e", "--1"] {
        assert!(to_filetime("s", "decimal", bad).is_err(), "{bad}");
    }
    assert_eq!(
        to_filetime("s", "decimal", "1e40").expect_err("too large"),
        OpError::Refused("the number is too large".into())
    );
    assert!(
        build_error("unix-to-filetime", json!({"output_format": "octal"}))
            .starts_with("output_format")
    );
    assert_eq!(
        built("unix-to-filetime", json!({})).apply_within(b"0", 17),
        Err(OpError::OutputTooLarge { limit: 17 })
    );
}

proptest! {
    #[test]
    fn unix_to_filetime_never_panics(input in any_bytes(), words in "[-+ 0-9.eE]{0,48}", units in 0usize..4, format in 0usize..3, limit in 0usize..32) {
        let units = ["s", "ms", "us", "ns"][units];
        let format = ["decimal", "hex_be", "hex_le"][format];
        let op = built("unix-to-filetime", json!({"units": units, "output_format": format}));
        for input in [input, words.into_bytes()] {
            let _ = op.apply(&input);
            if let Ok(out) = op.apply_within(&input, limit) {
                prop_assert!(out.len() <= limit);
            }
        }
    }

    /// UNIX → FILETIME → UNIX gives the number back, in every unit and form.
    #[test]
    fn filetime_round_trips(ns in -11_644_473_600_000_000_000i128..=1_000_000_000_000_000_000_000, units in 0usize..4, format in 0usize..3) {
        let units = ["s", "ms", "us", "ns"][units];
        let format = ["decimal", "hex_be", "hex_le"][format];
        // Whole ticks, so hex can hold them.
        let ns = ns / 100 * 100;
        let unix = text("filetime-to-unix", json!({"units": units}), &(ns / 100 + 116_444_736_000_000_000).to_string());
        let filetime = to_filetime(units, format, &unix).expect(&unix);
        let back = from_filetime(units, format, &filetime).expect(&filetime);
        prop_assert_eq!(back, unix);
    }
}
