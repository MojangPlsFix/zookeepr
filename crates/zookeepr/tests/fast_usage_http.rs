//! M4.Q7 pure rules of the usage transport: endpoints, limits, `Retry-After`, isolation gate, the fixture transport.

use std::time::Duration;
use zookeepr::usage::http::{
    Endpoint, Fixture, MAX_BODY, MAX_REDIRECTS, RETRY_AFTER_CAP, Request, Response, TIMEOUT, Transport, TransportError,
    network_allowed, parse_retry_after, user_agent,
};

const NOW: i64 = 784_111_777_000; // Sun, 06 Nov 1994 08:49:37 GMT

fn secs(s: u64) -> Option<Duration> {
    Some(Duration::from_secs(s))
}

#[test]
fn limits_and_hosts_are_the_decided_ones() {
    assert_eq!(TIMEOUT, Duration::from_secs(10));
    assert_eq!(MAX_BODY, 262_144);
    assert_eq!(MAX_REDIRECTS, 0);
    assert_eq!(RETRY_AFTER_CAP, Duration::from_secs(86_400));
    assert_eq!(Endpoint::ClaudeUsage.url(), "https://api.anthropic.com/api/oauth/usage");
    assert_eq!(Endpoint::CodexUsage.url(), "https://chatgpt.com/backend-api/wham/usage");
    assert_eq!(user_agent(), format!("zookeepr/{}", env!("CARGO_PKG_VERSION")));
}

#[test]
fn retry_after_delta() {
    assert_eq!(parse_retry_after("120", NOW), secs(120));
    assert_eq!(parse_retry_after(" 0 ", NOW), secs(0));
    assert_eq!(parse_retry_after("86400", NOW), secs(86_400));
    assert_eq!(parse_retry_after("86401", NOW), secs(86_400));
    assert_eq!(parse_retry_after("99999999999999999999999", NOW), secs(86_400));
    for bad in ["", "  ", "-5", "1.5", "5s", "abc", "+5"] {
        assert_eq!(parse_retry_after(bad, NOW), None, "{bad:?}");
    }
}

#[test]
fn retry_after_http_date_formats() {
    let imf = "Sun, 06 Nov 1994 08:50:37 GMT";
    assert_eq!(parse_retry_after(imf, NOW), secs(60));
    assert_eq!(parse_retry_after("Sunday, 06-Nov-94 08:50:37 GMT", NOW), secs(60));
    assert_eq!(parse_retry_after("Sun Nov  6 08:50:37 1994", NOW), secs(60));
    assert_eq!(parse_retry_after("Sun Nov 6 08:50:37 1994", NOW), secs(60));
    // sub-second `now` keeps the fraction
    assert_eq!(parse_retry_after(imf, NOW + 500), Some(Duration::from_millis(59_500)));
    // past dates are zero, far dates are capped
    assert_eq!(parse_retry_after("Sun, 06 Nov 1994 08:48:37 GMT", NOW), secs(0));
    assert_eq!(parse_retry_after("Sun, 06 Nov 1994 08:49:37 GMT", NOW), secs(0));
    assert_eq!(parse_retry_after("Sun, 06 Nov 1994 08:49:38 GMT", NOW), secs(1));
    assert_eq!(parse_retry_after("Mon, 07 Nov 1994 08:49:37 GMT", NOW), secs(86_400));
    assert_eq!(parse_retry_after("Tue, 08 Nov 1994 08:49:37 GMT", NOW), secs(86_400));
}

#[test]
fn http_date_epoch_leap_and_century_pivots() {
    let at = |s: &str| parse_retry_after(s, 0).map(|d| d.as_secs());
    // dates past the cap clamp, so measure with `now` just before each instant
    let from = |s: &str, unix: i64| parse_retry_after(s, unix * 1000 - 5_000);
    assert_eq!(from("Thu, 01 Jan 1970 00:00:01 GMT", 1), secs(5));
    assert_eq!(from("Thu, 29 Feb 2024 00:00:00 GMT", 1_709_164_800), secs(5));
    assert_eq!(from("Sat, 01 Jan 2000 00:00:00 GMT", 946_684_800), secs(5));
    assert_eq!(from("Wednesday, 31-Dec-69 23:59:59 GMT", 3_155_759_999), secs(5));
    assert_eq!(from("Thursday, 01-Jan-70 00:00:00 GMT", 0), secs(5));
    assert_eq!(from("Friday, 01-Jan-99 00:00:00 GMT", 915_148_800), secs(5));
    assert_eq!(from("Thu, 01 Jan 1970 00:00:00 GMT", 0), secs(5));
    assert_eq!(at("Thu, 01 Jan 1970 00:00:00 GMT"), Some(0));
    // March after a leap February (day count across the leap day)
    assert_eq!(from("Fri, 01 Mar 2024 00:00:00 GMT", 1_709_251_200), secs(5));
    // Jan/Feb belong to the previous civil year in the algorithm
    assert_eq!(from("Wed, 01 Feb 2023 00:00:00 GMT", 1_675_209_600), secs(5));
    assert_eq!(from("Sun, 31 Dec 2023 23:59:59 GMT", 1_704_067_199), secs(5));
}

#[test]
fn http_date_rejects_malformed() {
    for bad in [
        "Sun, 06 Nov 1994 08:49:37 UTC",
        "Sun, 06 Nov 1994 08:49:37",
        "06 Nov 1994 08:49:37 GMT",
        "Sun 06 Nov 1994 08:49:37 GMT",
        "Sun, 6 Nov 1994 08:49:37 GMT",
        "Sun, 06 Nov 94 08:49:37 GMT",
        "Sun, 06 Nov 19944 08:49:37 GMT",
        "Sun, 06 Foo 1994 08:49:37 GMT",
        "Sun, 06 nov 1994 08:49:37 GMT",
        "Sun, 31 Apr 1994 08:49:37 GMT",
        "Sun, 29 Feb 1995 08:49:37 GMT",
        "Sun, 00 Nov 1994 08:49:37 GMT",
        "Sun, 32 Nov 1994 08:49:37 GMT",
        "Sun, 06 Nov 1994 24:49:37 GMT",
        "Sun, 06 Nov 1994 08:60:37 GMT",
        "Sun, 06 Nov 1994 08:49:61 GMT",
        "Sun, 06 Nov 1994 8:49:37 GMT",
        "Sun, 06 Nov 1994 08:49 GMT",
        "Sun, 06 Nov 1994 08:49:37:00 GMT",
        "Sun, 06 Nov 1994 0a:49:37 GMT",
        "Sunday, 06-Nov-94-1 08:49:37 GMT",
        "Sunday, 06-Nov-1994 08:49:37 GMT",
        "Sunday, 06-Nov 08:49:37 GMT",
        "Sunday 06-Nov-94 08:49:37 GMT",
        "Sun 06 Nov 1994 08:49:37 GMT",
        "Sun Nov  6 08:49:37",
        "Sun Nov 123 08:49:37 1994",
        "Sun Nov x 08:49:37 1994",
        "garbage here",
    ] {
        assert_eq!(parse_retry_after(bad, NOW), None, "{bad:?}");
    }
    // leap day of a century leap year and 60-second leap second are accepted
    assert!(parse_retry_after("Tue, 29 Feb 2000 08:49:37 GMT", NOW).is_some());
    assert!(parse_retry_after("Sun, 06 Nov 1994 08:49:60 GMT", NOW).is_some());
    assert_eq!(parse_retry_after("Mon, 29 Feb 1900 08:49:37 GMT", NOW), None);
}

#[test]
fn response_accessors() {
    assert!(Response::new(200, "x").is_success());
    assert!(Response::new(299, "").is_success());
    assert!(!Response::new(199, "").is_success());
    assert!(!Response::new(300, "").is_success());
    assert!(!Response::new(401, "").is_success());
    assert_eq!(Response::new(429, "").retry_after(NOW), None);
    assert_eq!(Response::new(429, "").with_retry_after("30").retry_after(NOW), secs(30));
    assert_eq!(Response::new(429, "").with_retry_after("junk").retry_after(NOW), None);
}

#[test]
fn isolated_mode_blocks_the_network_unless_enabled() {
    assert!(network_allowed(false, None));
    assert!(network_allowed(false, Some("0")));
    assert!(!network_allowed(true, None));
    assert!(!network_allowed(true, Some("0")));
    assert!(!network_allowed(true, Some("")));
    assert!(!network_allowed(true, Some("true")));
    assert!(network_allowed(true, Some("1")));
}

#[test]
fn headers_never_print_their_value() {
    let req = Request::new(Endpoint::ClaudeUsage).header("Authorization", "Bearer sk-secret");
    let dbg = format!("{req:?}");
    assert!(!dbg.contains("sk-secret"), "{dbg}");
    assert!(dbg.contains("Authorization"));
    assert_eq!(req.headers[0].value.as_str(), "Bearer sk-secret");
}

#[test]
fn fixture_answers_in_order_and_records_requests() {
    let fx = Fixture::new()
        .reply(Ok(Response::new(200, "a")))
        .reply(Err(TransportError::Timeout))
        .reply(Ok(Response::new(429, "").with_retry_after("5")));
    let req = Request::new(Endpoint::CodexUsage).header("X-A", "1");
    assert_eq!(fx.get(&req).unwrap().body, b"a");
    assert_eq!(fx.get(&req), Err(TransportError::Timeout));
    assert_eq!(fx.get(&req).unwrap().status, 429);
    assert_eq!(fx.get(&req), Err(TransportError::Network), "exhausted script");
    let seen = fx.requests();
    assert_eq!(seen.len(), 4);
    assert_eq!(seen[0].endpoint, Endpoint::CodexUsage);
    assert_eq!(seen[0].headers[0].name, "X-A");
}

#[test]
fn transport_error_text_is_plain() {
    assert_eq!(TransportError::Timeout.to_string(), "request timed out");
    assert_eq!(TransportError::Network.to_string(), "network error");
    assert_eq!(TransportError::TooLarge.to_string(), "response too large");
}
