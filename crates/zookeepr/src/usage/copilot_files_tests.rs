use super::*;

const NOW: i64 = 1_800_000_000_000;
const DAY: i64 = 86_400_000;

const CONFIG: &str = r#"// User settings
{
  /* who */
  "lastLoggedInUser": { "host": "https://github.com", "login": "Octo", },
  "banner": "never // not a comment",
}"#;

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

/// What 1.0.129 writes, for made-up accounts: a company one read three times and a private one (the user's report of
/// 2026-12-30, whose file had this shape).
const CACHE: &str = include_str!("../../tests/fixtures/copilot/user-cache-1.0.129.json");
const REAL_CONFIG: &str = include_str!("../../tests/fixtures/copilot/config-1.0.129.json");

/// Signed in inside WSL without `gh`, all of the usage is in these two files, and nothing showed.
#[test]
fn what_the_real_program_writes_is_read() {
    let at = parse_iso_ms("2026-12-30T14:40:00Z").unwrap();
    let shown = |who: &Login| {
        let (quota, retrieved) = pick_cache(CACHE, who, at).unwrap();
        assert_eq!(quota.login, who.login);
        assert_eq!(quota.resets_at_ms, parse_iso_ms("2027-01-01T00:00:00Z"));
        let windows = quota.windows.iter().map(|w| match &w.kind {
            WinKind::Bucket(name) => format!("{name} {:.1}", w.used_pct),
            other => panic!("{other:?}"),
        });
        (quota.plan.clone().unwrap(), windows.collect::<Vec<_>>(), retrieved)
    };
    let mut who = parse_logins(REAL_CONFIG).remove(0);
    assert_eq!((who.login.as_str(), who.host.as_str()), ("octo-made-up", "github.com"));
    // The newest of its three; what has no limit has no share.
    let newest = parse_iso_ms("2026-12-30T14:26:48.333Z").unwrap();
    assert_eq!(shown(&who), ("enterprise".into(), vec!["AIC 36.1".into()], newest));
    // The other account's, once that is signed in: no premium requests are not used up ones.
    who.login = "mona-made-up".into();
    let (plan, windows, _) = shown(&who);
    assert_eq!(
        (&*plan, windows),
        ("individual", vec!["Chat 0.0".into(), "Completions 0.0".into()])
    );
}

/// A company's own GitHub has the same names as github.com for other people; an entry tells by the address of its API.
#[test]
fn an_entry_of_the_same_name_on_another_github_is_not_taken() {
    let entry = |api: &str| {
        format!(
            r#"{{"copilotUserCache":{{"v1:x":{{"retrievedAt":"{}","response":{{"login":"octo_acme","endpoints":{{"api":"{api}"}},
            "quota_snapshots":{{"premium_interactions":{{"entitlement":10,"percent_remaining":50}}}}}}}}}}}}"#,
            iso(NOW - DAY)
        )
    };
    let shared = "https://api.business.githubcopilot.com";
    let own = "https://copilot-api.acme.ghe.com";
    for (host, api, taken) in [
        ("github.com", shared, true),
        ("github.com", own, false),
        ("acme.ghe.com", own, true),
        ("acme.ghe.com", "https://acme.ghe.com", true),
        ("acme.ghe.com", shared, false),
        ("acme.ghe.com", "https://copilot-api.other.ghe.com", false),
        ("acme.ghe.com", "https://notacme.ghe.com", false),
    ] {
        let who = Login {
            login: "Octo_acme".into(),
            host: host.into(),
        };
        let picked = pick_cache(&entry(api), &who, NOW).map(|_| ()).err();
        assert_eq!(picked, (!taken).then_some(CacheMiss::Account), "{host} {api}");
    }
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
fn bucket_math() {
    let snap = |s: &str| serde_json::from_str::<Value>(s).unwrap();
    let pct = |s: &str| bucket("AIC", &snap(s), None).map(|w| w.used_pct);
    assert_eq!(pct(r#"{"entitlement":100,"percent_remaining":30}"#), Some(70.0));
    assert_eq!(pct(r#"{"entitlement":200,"remaining":50}"#), Some(75.0));
    assert_eq!(pct(r#"{"entitlement":10,"remaining":-5}"#), Some(100.0));
    assert_eq!(pct(r#"{"entitlement":10,"percent_remaining":130}"#), Some(0.0));
    assert_eq!(pct(r#"{"entitlement":0,"percent_remaining":0}"#), None);
    assert_eq!(pct(r#"{"entitlement":0,"unlimited":true}"#), None);
    assert_eq!(pct(r#"{"unlimited":true,"percent_remaining":5}"#), None);
    assert_eq!(pct(r#"{"entitlement":5}"#), None);
    assert_eq!(pct(r#"{"remaining":5}"#), None);
    assert_eq!(pct(r#"{"percent_remaining":40}"#), Some(60.0));
    assert_eq!(pct(r#"{"entitlement":-1,"percent_remaining":100}"#), None);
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
    assert_eq!(parse_logins(CONFIG), [want]);
    // The one in use first, each once; one name on two hosts is two accounts.
    let list = r#"{"loggedInUsers":[{"login":"a","host":"GHE.example.com/"},{"login":"b"},{"login":"A"},{"login":""},
        {"login":"x","host":"--paginate"},{}],"lastLoggedInUser":{"login":"B","host":"https://github.com"}}"#;
    let accounts = |config: &str| -> Vec<String> {
        parse_logins(config)
            .iter()
            .map(|who| who.account().0.to_string())
            .collect()
    };
    assert_eq!(accounts(list), ["github.com:b", "ghe.example.com:a", "github.com:a"]);
    assert_eq!(accounts(r#"{"loggedInUsers":[{"login":"z"}]}"#), ["github.com:z"]);
    for none in ["{}", "not json", r#"{"loggedInUsers":{}}"#] {
        assert!(accounts(none).is_empty(), "{none}");
    }
    for bad in ["", "-x", ".x", "a b", "a/b", "https://"] {
        assert_eq!(normalize_host(bad), None, "{bad}");
    }
    assert_eq!(normalize_host("http://Host:8443/"), Some("host:8443".into()));
}
