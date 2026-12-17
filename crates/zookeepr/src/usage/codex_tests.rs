use std::path::Path;

use serde_json::json;
use zookeepr_proto::model::EnvId;
use zookeepr_proto::msg::UsageSwitches;

use super::super::cred_fs::MemFs;
use super::super::http::Fixture;
use super::*;

const NOW: i64 = 1_700_000_000_000;
const SENTINEL: &str = "zk-sentinel-7f3a9c0d";
const HOME: &str = "/h/providers/codex";

fn b64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0_u32, |n, (i, b)| n | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..=chunk.len() {
            out.push(char::from(T[((n >> (18 - 6 * i)) & 63) as usize]));
        }
    }
    out
}

/// A JWT whose signature segment is the base64url sentinel.
fn jwt(claims: &Value) -> String {
    format!(
        "{}.{}.{}",
        b64(b"{\"alg\":\"none\"}"),
        b64(claims.to_string().as_bytes()),
        b64(SENTINEL.as_bytes())
    )
}

fn auth_json(exp_secs: i64) -> String {
    let id = jwt(&json!({"email": "c@example.com", "https://api.openai.com/auth": {"chatgpt_plan_type": "plus"}}));
    json!({
        "auth_mode": "chatgpt", "OPENAI_API_KEY": null, "last_refresh": "2023-11-14T00:00:00Z",
        "tokens": {"access_token": jwt(&json!({"exp": exp_secs})), "refresh_token": "r",
                   "id_token": id, "account_id": "acct-9"}
    })
    .to_string()
}

fn access_token(exp_secs: i64) -> String {
    jwt(&json!({"exp": exp_secs}))
}

type Files = Vec<(&'static str, String)>;

fn setup(files: &[(&str, String)], reply: Result<Response, TransportError>) -> (Codex, Arc<Fixture>) {
    let mut fs = MemFs::default();
    for (name, text) in files {
        fs = fs.with(format!("{HOME}/{name}"), text);
    }
    let fixture = Arc::new(Fixture::new().reply(reply));
    (
        Codex::new(HOME.into(), Vec::new(), Arc::new(fs), fixture.clone()),
        fixture,
    )
}

fn good_auth() -> Vec<(&'static str, String)> {
    vec![("auth.json", auth_json(NOW / 1000 + 3600))]
}

fn body(primary: Value, secondary: Value) -> Response {
    Response::new(
        200,
        json!({"plan_type": "pro", "rate_limit": {"primary_window": primary, "secondary_window": secondary}})
            .to_string(),
    )
}

fn win(pct: f64, secs: i64, reset: i64) -> Value {
    json!({"used_percent": pct, "limit_window_seconds": secs, "reset_at": reset})
}

fn run(codex: &Codex) -> Result<Reading, FetchError> {
    let switches = UsageSwitches::default();
    codex.fetch(&FetchCtx {
        env: &EnvId::Native,
        now_ms: NOW,
        switches: &switches,
        manual: false,
    })
}

fn header<'a>(req: &'a Request, name: &str) -> Option<&'a str> {
    req.headers.iter().find(|h| h.name == name).map(|h| h.value.as_str())
}

#[test]
fn wham_request_and_duration_mapping() {
    let reply = body(win(12.0, 18_000, 1_700_003_600), win(40.0, 604_800, 1_700_100_000));
    let (codex, fixture) = setup(&good_auth(), Ok(reply));
    let reading = run(&codex).unwrap();
    let reqs = fixture.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].endpoint, Endpoint::CodexUsage);
    let token = access_token(NOW / 1000 + 3600);
    assert_eq!(
        header(&reqs[0], "Authorization"),
        Some(format!("Bearer {token}").as_str())
    );
    assert_eq!(header(&reqs[0], "ChatGPT-Account-Id"), Some("acct-9"));
    assert_eq!(header(&reqs[0], "OpenAI-Beta"), Some("codex-1"));
    assert_eq!(header(&reqs[0], "originator"), Some("zookeepr"));
    assert_eq!(header(&reqs[0], "User-Agent"), Some(user_agent().as_str()));
    assert_eq!(reqs[0].headers.len(), 5);

    let w = &reading.windows;
    assert_eq!(w.len(), 2);
    assert_eq!(
        (&w[0].kind, w[0].used_pct, w[0].window_min),
        (&WinKind::FiveHour, 12.0, 300)
    );
    assert_eq!(w[0].resets_at_ms, Some(1_700_003_600_000));
    assert_eq!(
        (&w[1].kind, w[1].used_pct, w[1].window_min),
        (&WinKind::Weekly, 40.0, 10_080)
    );
    assert_eq!(reading.plan.as_deref(), Some("pro"), "the answer's plan wins");
    assert_eq!(reading.account, Some(AccountKey("acct-9".into())));
    assert_eq!(reading.account_label.as_deref(), Some("c@example.com"));
    assert_eq!(
        (reading.provider, reading.status, reading.source),
        (Provider::Codex, Status::Ok, Source::CodexHttp)
    );
    assert_eq!((reading.observed_at_ms, reading.checked_at_ms), (NOW, NOW));
}

#[test]
fn slots_swapped_and_single_window_classify_by_duration() {
    let swapped = body(win(40.0, 604_800, 1_700_100_000), win(12.0, 18_000, 1_700_003_600));
    let (codex, _) = setup(&good_auth(), Ok(swapped));
    let w = run(&codex).unwrap().windows;
    assert_eq!((&w[0].kind, w[0].used_pct), (&WinKind::FiveHour, 12.0));
    assert_eq!((&w[1].kind, w[1].used_pct), (&WinKind::Weekly, 40.0));

    let weekly_only = body(win(40.0, 604_800, 1_700_100_000), Value::Null);
    let (codex, _) = setup(&good_auth(), Ok(weekly_only));
    let w = run(&codex).unwrap().windows;
    assert_eq!(w.len(), 1, "a weekly window in the primary slot is not the session");
    assert_eq!(w[0].kind, WinKind::Weekly);
}

#[test]
fn durations_tolerate_one_minute_and_keep_legacy_slots_otherwise() {
    let drift = body(win(1.0, 17_940, 1), win(2.0, 604_860, 1));
    let (codex, _) = setup(&good_auth(), Ok(drift));
    let w = run(&codex).unwrap().windows;
    assert_eq!(
        (&w[0].kind, w[0].window_min, &w[1].kind, w[1].window_min),
        (&WinKind::FiveHour, 300, &WinKind::Weekly, 10_080)
    );

    let off = body(win(1.0, 17_820, 1), win(2.0, 604_980, 1));
    let (codex, _) = setup(&good_auth(), Ok(off));
    let w = run(&codex).unwrap().windows;
    assert_eq!(
        (&w[0].kind, w[0].window_min),
        (&WinKind::FiveHour, 297),
        "unknown length: legacy primary slot"
    );
    assert_eq!(
        (&w[1].kind, w[1].window_min),
        (&WinKind::Weekly, 10_083),
        "unknown length: legacy secondary slot"
    );

    let bare = body(json!({"used_percent": 5}), json!({"used_percent": 6}));
    let (codex, _) = setup(&good_auth(), Ok(bare));
    let w = run(&codex).unwrap().windows;
    assert_eq!(
        (w[0].window_min, w[0].resets_at_ms, w[1].window_min),
        (300, None, 10_080)
    );

    let two_sessions = body(win(1.0, 18_000, 1), win(2.0, 18_000, 1));
    let (codex, _) = setup(&good_auth(), Ok(two_sessions));
    assert_eq!(run(&codex).unwrap().windows.len(), 1);
}

#[test]
fn zero_resets_and_lengths_count_as_absent() {
    let zero = body(
        json!({"used_percent": 5, "limit_window_seconds": 0, "reset_at": 0}),
        json!({"used_percent": 6, "limit_window_seconds": 604_800, "reset_at": 0.5}),
    );
    let (codex, _) = setup(&good_auth(), Ok(zero));
    let w = run(&codex).unwrap().windows;
    assert_eq!((w[0].window_min, w[0].resets_at_ms), (300, None));
    assert_eq!(w[1].resets_at_ms, Some(500), "a positive fraction of a second is kept");
}

#[test]
fn individual_limit_is_monthly_only_without_plan_windows() {
    let monthly = json!({"plan_type": "team", "spend_control": {"individual_limit": {"remaining_percent": 30, "reset_at": 1_700_500_000}}});
    let (codex, _) = setup(&good_auth(), Ok(Response::new(200, monthly.to_string())));
    let reading = run(&codex).unwrap();
    let w = &reading.windows;
    assert_eq!(w.len(), 1);
    assert_eq!(
        (&w[0].kind, w[0].used_pct, w[0].window_min),
        (&WinKind::Monthly, 70.0, 43_200)
    );
    assert_eq!(w[0].resets_at_ms, Some(1_700_500_000_000));

    let both = json!({"rate_limit": {"primary_window": win(1.0, 18_000, 1)},
                      "spend_control": {"individual_limit": {"remaining_percent": 30}}});
    let (codex, _) = setup(&good_auth(), Ok(Response::new(200, both.to_string())));
    assert_eq!(run(&codex).unwrap().windows.len(), 1);
}

#[test]
fn plan_falls_back_to_the_id_token() {
    let reply = json!({"rate_limit": {"primary_window": win(1.0, 18_000, 1)}});
    let (codex, _) = setup(&good_auth(), Ok(Response::new(200, reply.to_string())));
    assert_eq!(run(&codex).unwrap().plan.as_deref(), Some("plus"));
}

#[test]
fn unusable_credentials_not_sent() {
    let soon = NOW / 1000 + 60;
    let key_mode = json!({"auth_mode": "apikey", "OPENAI_API_KEY": "sk-x", "tokens": null}).to_string();
    let key_only = json!({"OPENAI_API_KEY": "sk-x"}).to_string();
    let keyring = json!({"auth_mode": "chatgpt", "tokens": null}).to_string();
    let empty = "{}".to_owned();
    let stale_cases: Vec<(Files, Failure, &str)> = vec![
        (
            vec![("auth.json", auth_json(soon))],
            Failure::StaleToken,
            "next time Codex runs",
        ),
        (
            vec![("auth.json", auth_json(soon - 100))],
            Failure::StaleToken,
            "next time Codex runs",
        ),
        (vec![("auth.json", key_mode)], Failure::Unavailable, "API key"),
        (vec![("auth.json", key_only)], Failure::Unavailable, "API key"),
        (vec![("auth.json", keyring)], Failure::Unavailable, "auth.json"),
        (vec![("auth.json", empty)], Failure::Unavailable, "auth.json"),
        (
            vec![("auth.json", "nonsense".into())],
            Failure::MissingCredentials,
            "No Codex",
        ),
        (vec![], Failure::MissingCredentials, "No Codex"),
        (
            vec![
                ("auth.json", auth_json(NOW / 1000 + 3600)),
                ("config.toml", "profile = \"work\"\n".into()),
            ],
            Failure::Unavailable,
            "profile",
        ),
        (
            vec![
                ("auth.json", auth_json(NOW / 1000 + 3600)),
                (
                    "config.toml",
                    "chatgpt_base_url = \"https://proxy.example/backend-api/\"\n".into(),
                ),
            ],
            Failure::Unavailable,
            "chatgpt_base_url",
        ),
    ];
    for (files, failure, needle) in stale_cases {
        let (codex, fixture) = setup(&files, Ok(body(win(1.0, 18_000, 1), Value::Null)));
        let err = run(&codex).unwrap_err();
        assert_eq!(err.failure, failure, "{needle}");
        assert!(err.message.as_deref().unwrap().contains(needle), "{:?}", err.message);
        assert!(fixture.requests().is_empty());
        assert_eq!(err.source, Source::CodexHttp);
        assert!(!err.auth);
    }
    let (codex, fixture) = setup(
        &[("auth.json", auth_json(soon + 1))],
        Ok(body(win(1.0, 18_000, 1), Value::Null)),
    );
    run(&codex).unwrap();
    assert_eq!(fixture.requests().len(), 1, "exp > now + 60 s is sent");
}

#[test]
fn stale_and_incomplete_logins_keep_the_account() {
    let (codex, _) = setup(&[("auth.json", auth_json(NOW / 1000))], Ok(Response::new(200, "{}")));
    assert_eq!(run(&codex).unwrap_err().account, Some(AccountKey("acct-9".into())));
    let no_account = json!({"tokens": {"access_token": access_token(NOW / 1000 + 3600)}}).to_string();
    let (codex, fixture) = setup(&[("auth.json", no_account)], Ok(Response::new(200, "{}")));
    let err = run(&codex).unwrap_err();
    assert_eq!((err.failure, err.account), (Failure::MissingCredentials, None));
    assert!(fixture.requests().is_empty());
}

#[test]
fn config_overrides_are_read_from_system_files_too() {
    let fs = MemFs::default()
        .with(format!("{HOME}/auth.json"), &auth_json(NOW / 1000 + 3600))
        .with(format!("{HOME}/config.toml"), "model = \"x\"\n")
        .with("/etc/codex/config.toml", "profile = \"p\"");
    let fixture = Arc::new(Fixture::new());
    let codex = Codex::new(
        HOME.into(),
        vec!["/etc/codex/config.toml".into()],
        Arc::new(fs),
        fixture.clone(),
    );
    assert_eq!(run(&codex).unwrap_err().failure, Failure::Unavailable);
    assert!(fixture.requests().is_empty());
}

#[test]
fn config_scan_reads_top_level_keys_only() {
    assert!(config_reroutes("profile = \"work\""));
    assert!(config_reroutes("model = \"x\"\n  profile = 'work' # c\n"));
    assert!(config_reroutes("profile=work"));
    assert!(!config_reroutes("profile = \"\""));
    assert!(!config_reroutes("# profile = \"work\""));
    assert!(!config_reroutes(
        "[profiles.work]\nprofile = \"x\"\nchatgpt_base_url = \"https://x\""
    ));
    assert!(!config_reroutes("sandbox_profile = \"x\""));
    assert!(!config_reroutes(
        "chatgpt_base_url = \"https://chatgpt.com/backend-api\""
    ));
    assert!(!config_reroutes(
        "chatgpt_base_url = \"https://CHATGPT.com/backend-api/\""
    ));
    assert!(!config_reroutes("chatgpt_base_url = \"\""));
    assert!(config_reroutes("chatgpt_base_url = \"https://chatgpt.com/other\""));
    assert!(config_reroutes("chatgpt_base_url = https://x.example # note"));
    assert!(!config_reroutes(""));
    assert_eq!(toml_value(" \"a#b\" # c"), "a#b");
    assert_eq!(toml_value("'q'"), "q");
    assert_eq!(toml_value("bare # c"), "bare");
}

#[test]
fn http_errors_are_classified_without_retry() {
    let case = |resp: Result<Response, TransportError>| {
        let (codex, fixture) = setup(&good_auth(), resp);
        let err = run(&codex).unwrap_err();
        assert_eq!(fixture.requests().len(), 1, "no inner retry");
        assert_eq!(err.account, Some(AccountKey("acct-9".into())));
        err
    };
    let e = case(Ok(Response::new(429, "").with_retry_after("90")));
    assert_eq!(
        (e.failure, e.retry_after_ms, e.auth),
        (Failure::RateLimited, Some(90_000), false)
    );
    assert_eq!(
        case(Ok(Response::new(429, ""))).retry_after_ms,
        Some(DEFAULT_RETRY_AFTER_MS)
    );
    for status in [401, 403] {
        let e = case(Ok(Response::new(status, "")));
        assert_eq!((e.failure, e.auth), (Failure::StaleToken, true), "{status}");
        assert!(e.message.as_deref().unwrap().contains("next time Codex runs"));
    }
    for status in [500, 502, 404] {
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
        case(Ok(Response::new(
            200,
            r#"{"rate_limit":{"primary_window":{"used_percent":"x"}}}"#
        )))
        .failure,
        Failure::Parse
    );
    assert_eq!(case(Err(TransportError::Network)).failure, Failure::Network);
    assert_eq!(case(Err(TransportError::Timeout)).failure, Failure::Network);
    assert_eq!(case(Err(TransportError::TooLarge)).failure, Failure::Parse);
}

#[test]
fn never_spawns_codex_app_server() {
    // The provider holds no runner: the only thing it can reach besides credential files is the one endpoint.
    for resp in [
        Ok(body(win(1.0, 18_000, 1), Value::Null)),
        Ok(Response::new(401, "")),
        Ok(Response::new(429, "")),
        Ok(Response::new(500, "")),
        Ok(Response::new(200, "x")),
    ] {
        let (codex, fixture) = setup(&good_auth(), resp);
        let _ = run(&codex);
        assert!(fixture.requests().iter().all(|r| r.endpoint == Endpoint::CodexUsage));
    }
}

#[test]
fn errors_never_carry_a_token() {
    for resp in [
        Response::new(401, SENTINEL),
        Response::new(500, SENTINEL),
        Response::new(200, SENTINEL),
    ] {
        let (codex, _) = setup(&good_auth(), Ok(resp));
        let rendered = format!("{:?}", run(&codex).unwrap_err());
        assert!(!rendered.contains(SENTINEL) && !rendered.contains(&access_token(NOW / 1000 + 3600)));
    }
}

#[test]
fn base64url_decodes_padded_and_unpadded() {
    assert_eq!(b64url("aGk").unwrap(), b"hi");
    assert_eq!(b64url("aGk=").unwrap(), b"hi");
    assert_eq!(b64url("aGVsbG8").unwrap(), b"hello");
    assert_eq!(b64url("-_8").unwrap(), [0xfb, 0xff]);
    assert_eq!(b64url("").unwrap(), b"");
    assert_eq!(b64url("a"), None);
    assert_eq!(b64url("a+b/"), None);
    assert_eq!(b64(b"hello"), "aGVsbG8");
    assert_eq!(jwt_claims(&jwt(&json!({"exp": 5}))).unwrap()["exp"], 5);
    assert!(jwt_claims("nodots").is_none());
    assert!(jwt_claims("a.!!.c").is_none());
}

#[test]
fn unreadable_jwt_expiry_is_left_to_the_server() {
    let auth = json!({"tokens": {"access_token": "opaque", "account_id": "a"}}).to_string();
    let (codex, fixture) = setup(&[("auth.json", auth)], Ok(body(win(1.0, 18_000, 1), Value::Null)));
    assert!(run(&codex).is_ok());
    assert_eq!(fixture.requests().len(), 1);
}

#[test]
fn credential_file_is_auth_json() {
    let (codex, _) = setup(&[], Ok(Response::new(200, "{}")));
    assert_eq!(codex.provider(), Provider::Codex);
    assert_eq!(codex.credential_files(), vec![Path::new(HOME).join("auth.json")]);
}
