use super::*;
use std::collections::HashMap;
use std::sync::Mutex;
use zookeepr_proto::model::EnvId;
use zookeepr_proto::msg::UsageSwitches;

const NOW: i64 = 1_800_000_000_000;
const DAY: i64 = 86_400_000;

struct MapFiles(HashMap<PathBuf, String>);

impl Files for MapFiles {
    fn read(&self, path: &Path) -> Option<String> {
        self.0.get(path).cloned()
    }
}

struct FakeGh {
    answer: Result<GhOutput, GhError>,
    calls: std::sync::Arc<Mutex<Vec<GhCall>>>,
}

impl GhRunner for FakeGh {
    fn run(&self, call: &GhCall) -> Result<GhOutput, GhError> {
        self.calls.lock().unwrap().push(call.clone());
        self.answer.clone()
    }
}

fn ok(stdout: &str) -> Result<GhOutput, GhError> {
    Ok(GhOutput {
        code: Some(0),
        stdout: stdout.into(),
        stderr: String::new(),
    })
}

fn fail(stderr: &str) -> Result<GhOutput, GhError> {
    Ok(GhOutput {
        code: Some(1),
        stdout: String::new(),
        stderr: stderr.into(),
    })
}

const CONFIG: &str = r#"// User settings
{
  /* who */
  "lastLoggedInUser": { "host": "https://github.com", "login": "Octo", },
  "banner": "never // not a comment",
}"#;

fn user(login: &str) -> String {
    format!(
        r#"{{"login":"{login}","copilot_plan":"individual","quota_reset_date_utc":"2027-06-01T00:00:00.000Z",
        "quota_snapshots":{{
          "premium_interactions":{{"entitlement":300,"remaining":75,"percent_remaining":25.0,"unlimited":false}},
          "chat":{{"entitlement":0,"remaining":0,"percent_remaining":100,"unlimited":true}},
          "completions":{{"entitlement":0,"remaining":0,"percent_remaining":0,"unlimited":false}}}}}}"#
    )
}

fn cache_file(login: &str, host: Option<&str>, retrieved: &str, reset: &str) -> String {
    let host = host.map(|h| format!(r#""host":"{h}","#)).unwrap_or_default();
    format!(
        r#"// cache
{{ "copilotUserCache.v1:abc": {{ {host} "retrievedAt": "{retrieved}",
  "response": {{ "login": "{login}", "copilot_plan": "pro", "quota_reset_date_utc": "{reset}",
    "quota_snapshots": {{ "premium_interactions": {{ "entitlement": 100, "remaining": 40, "percent_remaining": 40 }} }} }} }} }}"#
    )
}

struct Rig {
    provider: Copilot,
    calls: std::sync::Arc<Mutex<Vec<GhCall>>>,
}

fn rig(config: Option<&str>, cache: Option<String>, answer: Result<GhOutput, GhError>) -> Rig {
    let mut files = HashMap::new();
    if let Some(c) = config {
        files.insert(PathBuf::from("/h/config.json"), c.to_string());
    }
    if let Some(c) = cache {
        files.insert(PathBuf::from("/h/cache.json"), c);
    }
    let calls = std::sync::Arc::new(Mutex::new(Vec::new()));
    let paths = Paths {
        config: vec![PathBuf::from("/h/missing.json"), PathBuf::from("/h/config.json")],
        cache: vec![PathBuf::from("/h/cache.json")],
    };
    let gh = FakeGh {
        answer,
        calls: calls.clone(),
    };
    Rig {
        provider: Copilot::new(paths, Box::new(MapFiles(files)), Box::new(gh)),
        calls,
    }
}

fn fetch(r: &Rig) -> Result<Reading, FetchError> {
    let sw = UsageSwitches::default();
    let env = EnvId::Native;
    r.provider.fetch(&FetchCtx {
        env: &env,
        now_ms: NOW,
        switches: &sw,
        manual: false,
    })
}

fn iso(ms: i64) -> String {
    // The test clock is a whole number of days after 1970: render it through the parser's own inverse.
    let days = ms.div_euclid(DAY);
    let (y, m, d) = civil(days);
    format!("{y:04}-{m:02}-{d:02}T00:00:00Z")
}

fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn bucket_pcts(r: &Reading) -> Vec<(String, f32)> {
    r.windows
        .iter()
        .map(|w| match &w.kind {
            WinKind::Bucket(n) => (n.to_string(), w.used_pct),
            other => panic!("not a bucket: {other:?}"),
        })
        .collect()
}

#[test]
fn gh_api_path() {
    let r = rig(Some(CONFIG), None, ok(&user("octo")));
    let reading = fetch(&r).unwrap();
    let calls = r.calls.lock().unwrap();
    assert_eq!(
        calls.as_slice(),
        [GhCall {
            argv: ["gh", "api", "--hostname", "github.com", "/copilot_internal/user"]
                .map(String::from)
                .to_vec(),
            timeout: Duration::from_secs(8),
            unset_env: &["GH_HOST"],
        }]
    );
    assert_eq!(reading.source, Source::CopilotGh);
    assert_eq!(reading.account, Some(AccountKey("github.com:octo".into())));
    assert_eq!(reading.plan.as_deref(), Some("individual"));
    assert_eq!(reading.env, EnvId::Native);
    assert_eq!((reading.observed_at_ms, reading.checked_at_ms), (NOW, NOW));
    // Premium 75 %, Chat unlimited 0 %, Completions entitlement 0 omitted.
    assert_eq!(bucket_pcts(&reading), [("AIC".into(), 75.0), ("Chat".into(), 0.0)]);
    assert!(reading.windows.iter().all(|w| w.window_min == 43_200));
    assert_eq!(reading.windows[0].resets_at_ms, parse_iso_ms("2027-06-01T00:00:00Z"));
}

#[test]
fn cache_fallback_rules() {
    let fresh = iso(NOW - DAY);
    let reset = "2027-06-01T00:00:00Z";
    let good = cache_file("OCTO", Some("github.com"), &fresh, reset);
    let enoent = Err(GhError::NotFound);

    // ENOENT, a different login and 401 all fall back to the cache.
    for answer in [
        enoent.clone(),
        ok(&user("someone-else")),
        fail("gh: Bad credentials (HTTP 401)"),
    ] {
        let r = rig(Some(CONFIG), Some(good.clone()), answer);
        let reading = fetch(&r).unwrap();
        assert_eq!(reading.source, Source::CopilotCache);
        assert_eq!(bucket_pcts(&reading), [("AIC".into(), 60.0)]);
        assert_eq!(reading.observed_at_ms, parse_iso_ms(&fresh).unwrap());
        assert_eq!(reading.plan.as_deref(), Some("pro"));
    }

    // Rejected entries give `unavailable`.
    let rejected = [
        cache_file("other", Some("github.com"), &fresh, reset),
        cache_file("octo", Some("ghe.example.com"), &fresh, reset),
        cache_file("octo", Some("github.com"), &iso(NOW - 7 * DAY), reset),
        cache_file("octo", Some("github.com"), &fresh, &iso(NOW - DAY)),
        r#"{"k":{"retrievedAt":"2027-01-14T00:00:00Z","response":{"login":"octo","quota_snapshots":{}}}}"#.to_string(),
        "{}".to_string(),
    ];
    let why = [
        "another account",
        "another account",
        "7 days old or older",
        "past its reset",
        "no quota buckets",
        "no Copilot CLI cache",
    ];
    for (bad, why) in rejected.into_iter().zip(why) {
        let err = fetch(&rig(Some(CONFIG), Some(bad), enoent.clone())).unwrap_err();
        assert_eq!((err.failure, err.source), (Failure::Unavailable, Source::CopilotCache));
        assert!(err.message.unwrap().contains(why), "{why}");
    }
    let err = fetch(&rig(Some(CONFIG), None, enoent.clone())).unwrap_err();
    assert_eq!(err.failure, Failure::Unavailable);
    assert_eq!(
        err.message.as_deref(),
        Some("gh is not installed; no Copilot CLI cache")
    );
    // Just inside the age limit is still good; an entry without a host field counts.
    let edge = cache_file("octo", None, &iso(NOW - 6 * DAY), reset);
    assert!(fetch(&rig(Some(CONFIG), Some(edge), enoent)).is_ok());

    // No login: unavailable and `gh` is never run.
    for config in [
        None,
        Some("{}"),
        Some(r#"{"lastLoggedInUser":{"login":""}}"#),
        Some("not json"),
    ] {
        let r = rig(config, Some(good.clone()), ok(&user("octo")));
        assert_eq!(fetch(&r).unwrap_err().failure, Failure::Unavailable);
        assert!(r.calls.lock().unwrap().is_empty());
    }
    // A host `gh` must not be given never reaches it.
    let r = rig(
        Some(r#"{"lastLoggedInUser":{"login":"o","host":"--paginate"}}"#),
        None,
        ok("{}"),
    );
    assert_eq!(fetch(&r).unwrap_err().failure, Failure::Unavailable);
    assert!(r.calls.lock().unwrap().is_empty());
}

#[test]
fn freshest_matching_entry_wins() {
    let who = Login {
        login: "octo".into(),
        host: "github.com".into(),
    };
    let entry = |at: &str, left: u32| {
        format!(
            r#""e{left}":{{"retrievedAt":"{at}","response":{{"login":"octo","quota_reset_date":"2027-06-01",
            "quota_snapshots":{{"chat":{{"entitlement":10,"percent_remaining":{left}}}}}}}}}"#
        )
    };
    let text = format!("{{{},{}}}", entry(&iso(NOW - 2 * DAY), 90), entry(&iso(NOW - DAY), 30));
    let (quota, at) = pick_cache(&text, &who, NOW).unwrap();
    assert_eq!(at, parse_iso_ms(&iso(NOW - DAY)).unwrap());
    assert_eq!(quota.windows[0].used_pct, 70.0);
    // A numeric `retrievedAt` in seconds works too.
    let secs = format!(
        r#"{{"x":{{"retrievedAt":{},"response":{{"login":"octo","quota_snapshots":{{"chat":{{"entitlement":10,"percent_remaining":50}}}}}}}}}}"#,
        (NOW - DAY) / 1000
    );
    assert_eq!(pick_cache(&secs, &who, NOW).unwrap().1, (NOW - DAY) / 1000 * 1000);
}

#[test]
fn gh_stderr_is_classified() {
    use GhVerdict::*;
    for (stderr, want) in [
        ("gh: Bad credentials (HTTP 401)", Auth),
        ("To get started with GitHub CLI, please run:  gh auth login", Auth),
        ("Bad credentials", Auth),
        ("gh: Not Found (HTTP 404)", NoSubscription),
        ("gh: Forbidden (HTTP 403)", NoSubscription),
        ("gh: API rate limit exceeded (HTTP 429)", RateLimited),
        ("API rate limit exceeded", RateLimited),
        ("gh: Bad Gateway (HTTP 502)", Server),
        ("gh: id 14012 is odd", Other),
        ("", Other),
    ] {
        assert_eq!(classify_stderr(stderr), want, "{stderr}");
    }
    let cases = [
        (fail("gh: Not Found (HTTP 404)"), Failure::NoSubscription),
        (fail("gh: API rate limit exceeded (HTTP 429)"), Failure::RateLimited),
        (fail("gh: Bad Gateway (HTTP 502)"), Failure::Server),
        (fail("boom"), Failure::CliUnavailable),
        (Err(GhError::Timeout), Failure::Network),
        (Err(GhError::Other("io".into())), Failure::CliUnavailable),
        (ok("not json"), Failure::Parse),
        (ok(r#"{"login":"octo"}"#), Failure::NoSubscription),
    ];
    for (answer, failure) in cases {
        let err = fetch(&rig(Some(CONFIG), Some(String::new()), answer)).unwrap_err();
        assert_eq!((err.failure, err.source), (failure, Source::CopilotGh));
        assert_eq!(err.account, Some(AccountKey("github.com:octo".into())));
    }
}

#[test]
fn bucket_math() {
    let snap = |s: &str| serde_json::from_str::<Value>(s).unwrap();
    let pct = |s: &str| bucket("AIC", &snap(s), None).map(|w| w.used_pct);
    assert_eq!(pct(r#"{"entitlement":100,"percent_remaining":30}"#), Some(70.0));
    assert_eq!(pct(r#"{"entitlement":200,"remaining":50}"#), Some(75.0));
    assert_eq!(pct(r#"{"entitlement":10,"remaining":-5}"#), Some(100.0));
    assert_eq!(pct(r#"{"entitlement":10,"percent_remaining":130}"#), Some(0.0));
    assert_eq!(pct(r#"{"entitlement":0,"percent_remaining":0}"#), None);
    assert_eq!(pct(r#"{"entitlement":0,"unlimited":true}"#), Some(0.0));
    assert_eq!(pct(r#"{"unlimited":true,"percent_remaining":5}"#), Some(0.0));
    assert_eq!(pct(r#"{"entitlement":5}"#), None);
    assert_eq!(pct(r#"{"remaining":5}"#), None);
    assert_eq!(pct(r#"{"percent_remaining":40}"#), Some(60.0));
    let all = parse_quota(&snap(&user("o"))).unwrap();
    assert_eq!(all.login, "o");
    assert!(parse_quota(&snap(r#"{"quota_snapshots":{}}"#)).is_none());
}

#[test]
fn jsonc_and_logins() {
    let v: Value =
        serde_json::from_str(&strip_jsonc("\u{feff}{\"a\":[1,2,],// x\n\"b\":\"q\\\",}\" /* y */,}")).unwrap();
    assert_eq!(v["b"], "q\",}");
    assert_eq!(v["a"], serde_json::json!([1, 2]));
    assert_eq!(strip_jsonc("[1,/* c */ ]"), "[1  ]");
    assert_eq!(strip_jsonc("/* open").trim(), "");
    assert_eq!(strip_jsonc("[1] // tail"), "[1] ");
    assert_eq!(strip_jsonc("a/*/b*/c"), "a c");
    assert_eq!(strip_jsonc("a/* x * y **/c"), "a c");
    assert_eq!(strip_jsonc("a/b"), "a/b");
    assert_eq!(strip_jsonc(r#"["a\"//", "/*",]"#), r#"["a\"//", "/*"]"#);
    assert_eq!(strip_jsonc(r#"["a,]", 1, ]"#), r#"["a,]", 1 ]"#);
    assert_eq!(strip_jsonc("[1,\n // c\n]"), "[1\n \n]");
    assert_eq!(strip_jsonc("[1,2]"), "[1,2]");
    let want = Login {
        login: "Octo".into(),
        host: "github.com".into(),
    };
    assert_eq!(parse_login(CONFIG), Some(want));
    let list = r#"{"loggedInUsers":[{"login":"a","host":"GHE.example.com/"},{"login":"b"}]}"#;
    assert_eq!(parse_login(list).unwrap().host, "ghe.example.com");
    assert_eq!(
        parse_login(r#"{"lastLoggedInUser":{"login":"z"}}"#).unwrap().host,
        "github.com"
    );
    for bad in ["", "-x", ".x", "a b", "a/b", "https://"] {
        assert_eq!(normalize_host(bad), None, "{bad}");
    }
    assert_eq!(normalize_host("http://Host:8443/"), Some("host:8443".into()));
}

#[test]
fn credential_files_are_the_config_candidates() {
    let r = rig(None, None, Err(GhError::NotFound));
    assert_eq!(
        r.provider.credential_files(),
        [PathBuf::from("/h/missing.json"), PathBuf::from("/h/config.json")]
    );
    assert_eq!(r.provider.provider(), Provider::Copilot);
}
