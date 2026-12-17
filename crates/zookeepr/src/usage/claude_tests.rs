use std::path::Path;

use serde_json::json;
use zookeepr_proto::model::EnvId;
use zookeepr_proto::msg::UsageSwitches;

use super::super::cred_fs::MemFs;
use super::super::http::Fixture;
use super::*;

const NOW: i64 = 1_700_000_000_000;
const TOKEN: &str = "zk-sentinel-7f3a9c0d";
const ROOT: &str = "/h/providers/claude";

fn creds_json(expires_at: i64) -> String {
    json!({"claudeAiOauth": {
        "accessToken": TOKEN, "refreshToken": "r", "expiresAt": expires_at,
        "subscriptionType": "max", "rateLimitTier": "default_claude_max_20x"
    }})
    .to_string()
}

fn identity_json() -> String {
    json!({"oauthAccount": {"accountUuid": "acc-1", "emailAddress": "a@example.com"}}).to_string()
}

fn setup(creds: Option<String>, reply: Result<Response, TransportError>) -> (Claude, Arc<Fixture>) {
    let mut fs = MemFs::default().with(format!("{ROOT}/.claude.json"), &identity_json());
    if let Some(c) = creds {
        fs = fs.with(format!("{ROOT}/.credentials.json"), &c);
    }
    let fixture = Arc::new(Fixture::new().reply(reply));
    let claude = Claude::new(
        ROOT.into(),
        format!("{ROOT}/.claude.json").into(),
        Arc::new(fs),
        fixture.clone(),
    );
    (claude, fixture)
}

fn ok_body() -> Response {
    Response::new(
        200,
        json!({
            "five_hour": {"utilization": 42.5, "resets_at": "2023-11-14T22:13:20Z"},
            "seven_day": {"used_percentage": 18, "resets_at": 1_700_100_000},
            "limits": [
                {"kind": "weekly_scoped", "percent": 7.0, "resets_at": 1_700_100_000_000_i64,
                 "scope": {"model": {"display_name": "Fable"}}},
                {"kind": "weekly_scoped", "percent": null, "scope": {"model": {"display_name": "Nan"}}},
                {"kind": "monthly", "percent": 90, "scope": {"model": {"display_name": "Other"}}}
            ],
            "spend": {"used": 3}
        })
        .to_string(),
    )
}

fn run(claude: &Claude, manual: bool) -> Result<Reading, FetchError> {
    let switches = UsageSwitches::default();
    claude.fetch(&FetchCtx {
        env: &EnvId::Native,
        now_ms: NOW,
        switches: &switches,
        manual,
    })
}

fn header<'a>(req: &'a Request, name: &str) -> Option<&'a str> {
    req.headers.iter().find(|h| h.name == name).map(|h| h.value.as_str())
}

#[test]
fn oauth_request_and_mapping() {
    let (claude, fixture) = setup(Some(creds_json(NOW + 3_600_000)), Ok(ok_body()));
    let reading = run(&claude, false).unwrap();
    let reqs = fixture.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].endpoint, Endpoint::ClaudeUsage);
    assert_eq!(
        header(&reqs[0], "Authorization"),
        Some(format!("Bearer {TOKEN}").as_str())
    );
    assert_eq!(header(&reqs[0], "anthropic-beta"), Some("oauth-2025-04-20"));
    assert_eq!(header(&reqs[0], "User-Agent"), Some(user_agent().as_str()));
    assert_eq!(reqs[0].headers.len(), 3);

    assert_eq!(reading.windows.len(), 3);
    let five = &reading.windows[0];
    assert_eq!(
        (&five.kind, five.used_pct, five.window_min),
        (&WinKind::FiveHour, 42.5, 300)
    );
    assert_eq!(five.resets_at_ms, Some(1_700_000_000_000), "ISO reset");
    let week = &reading.windows[1];
    assert_eq!(
        (&week.kind, week.used_pct, week.window_min),
        (&WinKind::Weekly, 18.0, 10_080)
    );
    assert_eq!(week.resets_at_ms, Some(1_700_100_000_000), "epoch seconds reset");
    let scoped = &reading.windows[2];
    assert_eq!(scoped.kind, WinKind::ModelWeekly("Fable".into()));
    assert_eq!((scoped.used_pct, scoped.window_min), (7.0, 10_080));
    assert_eq!(scoped.resets_at_ms, Some(1_700_100_000_000), "epoch ms reset");

    assert_eq!(reading.plan.as_deref(), Some("max_20x"));
    assert_eq!(reading.account, Some(AccountKey("acc-1".into())));
    assert_eq!(reading.account_label.as_deref(), Some("a@example.com"));
    assert_eq!(
        (reading.provider, reading.status, reading.source),
        (Provider::Claude, Status::Ok, Source::ClaudeOauth)
    );
    assert_eq!(
        (reading.observed_at_ms, reading.checked_at_ms, reading.failure),
        (NOW, NOW, None)
    );
    assert_eq!(reading.env, EnvId::Native);
}

#[test]
fn error_classification() {
    let case = |resp: Result<Response, TransportError>| {
        let (claude, fixture) = setup(Some(creds_json(NOW + 1)), resp);
        let err = run(&claude, true).unwrap_err();
        assert_eq!(fixture.requests().len(), 1, "no inner retry");
        assert_eq!(err.source, Source::ClaudeOauth);
        assert_eq!(err.account, Some(AccountKey("acc-1".into())));
        err
    };
    let e = case(Ok(Response::new(429, "").with_retry_after("120")));
    assert_eq!(
        (e.failure, e.retry_after_ms, e.auth),
        (Failure::RateLimited, Some(120_000), false)
    );
    let e = case(Ok(Response::new(429, "")));
    assert_eq!(e.retry_after_ms, Some(DEFAULT_RETRY_AFTER_MS), "a bare 429 still waits");
    let e = case(Ok(Response::new(401, "")));
    assert_eq!((e.failure, e.auth), (Failure::StaleToken, true));
    let e = case(Ok(Response::new(403, r#"{"error":"requires scope user:profile"}"#)));
    assert_eq!((e.failure, e.auth), (Failure::MissingScope, true));
    let e = case(Ok(Response::new(403, "forbidden")));
    assert_eq!((e.failure, e.auth), (Failure::StaleToken, true));
    for status in [500, 503, 404] {
        let e = case(Ok(Response::new(status, "")));
        assert_eq!(
            (e.failure, e.auth, e.retry_after_ms),
            (Failure::Server, false, None),
            "{status}"
        );
    }
    assert_eq!(case(Ok(Response::new(200, "not json"))).failure, Failure::Parse);
    assert_eq!(case(Ok(Response::new(200, "{}"))).failure, Failure::Parse);
    assert_eq!(
        case(Ok(Response::new(200, r#"{"five_hour":{"utilization":"x"}}"#))).failure,
        Failure::Parse
    );
    assert_eq!(case(Err(TransportError::Network)).failure, Failure::Network);
    assert_eq!(case(Err(TransportError::Timeout)).failure, Failure::Network);
    assert_eq!(case(Err(TransportError::TooLarge)).failure, Failure::Parse);
}

#[test]
fn error_messages_never_carry_the_token() {
    for resp in [
        Response::new(401, TOKEN),
        Response::new(403, TOKEN),
        Response::new(500, TOKEN),
    ] {
        let (claude, _) = setup(Some(creds_json(NOW + 1)), Ok(resp));
        let err = run(&claude, false).unwrap_err();
        assert!(!format!("{err:?}").contains(TOKEN));
    }
}

#[test]
fn expired_token_not_sent() {
    for expires in [NOW - 1, NOW] {
        for manual in [false, true] {
            let (claude, fixture) = setup(Some(creds_json(expires)), Ok(ok_body()));
            let err = run(&claude, manual).unwrap_err();
            assert!(fixture.requests().is_empty());
            assert_eq!(err.failure, Failure::StaleToken);
            assert!(err.message.as_deref().unwrap().contains("next time Claude runs"));
            assert!(!err.auth, "no request was rejected");
            assert_eq!(err.account, Some(AccountKey("acc-1".into())));
        }
    }
    let (claude, fixture) = setup(Some(creds_json(NOW + 1)), Ok(ok_body()));
    run(&claude, false).unwrap();
    assert_eq!(fixture.requests().len(), 1, "a token valid for 1 ms is sent");
}

#[test]
fn unknown_expiry_is_sent_and_plan_is_optional() {
    let creds = json!({"claudeAiOauth": {"accessToken": TOKEN}}).to_string();
    let (claude, fixture) = setup(Some(creds), Ok(ok_body()));
    let reading = run(&claude, false).unwrap();
    assert_eq!((fixture.requests().len(), reading.plan), (1, None));
}

#[test]
fn missing_or_unusable_credentials_make_no_call() {
    let blank = json!({"claudeAiOauth": {"accessToken": "  "}}).to_string();
    for creds in [None, Some("garbage".to_owned()), Some("{}".to_owned()), Some(blank)] {
        let (claude, fixture) = setup(creds, Ok(ok_body()));
        let err = run(&claude, true).unwrap_err();
        assert_eq!(err.failure, Failure::MissingCredentials);
        assert!(fixture.requests().is_empty());
    }
}

#[test]
fn polling_switch_off_makes_no_call() {
    let (claude, fixture) = setup(Some(creds_json(NOW + 1)), Ok(ok_body()));
    let mut switches = UsageSwitches::default();
    switches.claude.poll = false;
    let ctx = FetchCtx {
        env: &EnvId::Native,
        now_ms: NOW,
        switches: &switches,
        manual: true,
    };
    let err = claude.fetch(&ctx).unwrap_err();
    assert_eq!(err.failure, Failure::Unavailable);
    assert!(fixture.requests().is_empty());
}

#[test]
fn account_file_is_optional() {
    let fixture = Arc::new(Fixture::new().reply(Ok(ok_body())));
    let fs = MemFs::default()
        .with(format!("{ROOT}/.credentials.json"), &creds_json(NOW + 1))
        .with(format!("{ROOT}/.claude.json"), "{broken");
    let claude = Claude::new(
        ROOT.into(),
        format!("{ROOT}/.claude.json").into(),
        Arc::new(fs),
        fixture,
    );
    let reading = run(&claude, false).unwrap();
    assert_eq!((reading.account, reading.account_label), (None, None));
}

#[test]
fn plan_follows_subscription_and_tier() {
    assert_eq!(
        plan_of(Some("max"), Some("default_claude_max_5x")).as_deref(),
        Some("max_5x")
    );
    assert_eq!(plan_of(Some("Max"), Some("max_20x")).as_deref(), Some("max_20x"));
    assert_eq!(plan_of(Some("max"), Some("default_claude_max")).as_deref(), Some("max"));
    assert_eq!(plan_of(Some("max"), Some("max_x")).as_deref(), Some("max"));
    assert_eq!(plan_of(Some("max"), Some("max_5y")).as_deref(), Some("max"));
    assert_eq!(plan_of(Some("max"), None).as_deref(), Some("max"));
    assert_eq!(
        plan_of(Some("pro"), Some("default_claude_max_5x")).as_deref(),
        Some("pro")
    );
    assert_eq!(plan_of(None, Some("max_5x")), None);
}

#[test]
fn percentages_clamp_and_resets_parse_every_shape() {
    let body = json!({
        "five_hour": {"utilization": 140, "resets_at": "1700000000"},
        "seven_day": {"utilization": -5, "resets_at": 0},
        "limits": [{"kind": "weekly_scoped", "percent": 1, "resets_at": "garbage",
                    "scope": {"model": {"display_name": " Opus "}}},
                   {"kind": "weekly_scoped", "percent": 1, "scope": {"model": {}}}]
    })
    .to_string();
    let w = map_windows(body.as_bytes()).unwrap();
    assert_eq!(w.len(), 3);
    assert_eq!((w[0].used_pct, w[0].resets_at_ms), (100.0, Some(1_700_000_000_000)));
    assert_eq!((w[1].used_pct, w[1].resets_at_ms), (0.0, None));
    assert_eq!(w[2].kind, WinKind::ModelWeekly("Opus".into()));
    assert_eq!(w[2].resets_at_ms, None);
    assert_eq!(reset_ms(Some(&json!(true))), None);
    assert_eq!(reset_ms(Some(&json!(1_700_000_000.4))), Some(1_700_000_000_000));
    assert_eq!(reset_ms(None), None);
    assert_eq!(reset_ms(Some(&json!("NaN"))), None);
    assert_eq!(reset_ms(Some(&json!("inf"))), None);
}

#[test]
fn credential_file_is_the_watched_one() {
    let (claude, _) = setup(None, Ok(ok_body()));
    assert_eq!(claude.provider(), Provider::Claude);
    assert_eq!(
        claude.credential_files(),
        vec![Path::new(ROOT).join(".credentials.json")]
    );
}
