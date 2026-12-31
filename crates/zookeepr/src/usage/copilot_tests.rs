use super::super::time::parse_iso_ms;
use super::*;
use std::sync::Mutex;
use zookeepr_proto::model::EnvId;
use zookeepr_proto::msg::UsageSwitches;
use zookeepr_proto::usage::{AccountKey, WinKind};

const NOW: i64 = 1_800_000_000_000;
const FRESH: &str = "2027-01-14T00:00:00Z";
const CONFIG: &str = r#"{"lastLoggedInUser":{"host":"https://github.com","login":"Octo"}}"#;

struct Fake {
    config: Option<String>,
    cache: Option<String>,
    copilot: Result<String, RunError>,
    gh: Result<Output, RunError>,
    calls: Mutex<Vec<GhCall>>,
    /// The other accounts it was asked for.
    asked: Mutex<Vec<String>>,
}

impl System for Fake {
    fn config(&self, _: bool) -> Option<String> {
        self.config.clone()
    }

    fn caches(&self) -> Vec<String> {
        self.cache.clone().into_iter().collect()
    }

    fn copilot(&self, others: &[Login]) -> Result<String, RunError> {
        self.asked
            .lock()
            .unwrap()
            .extend(others.iter().map(|who| who.login.clone()));
        self.copilot.clone()
    }

    fn gh(&self, call: &GhCall) -> Result<Output, RunError> {
        self.calls.lock().unwrap().push(call.clone());
        self.gh.clone()
    }
}

/// Signed in, with nothing else there.
fn alone() -> Fake {
    Fake {
        config: Some(CONFIG.into()),
        cache: None,
        copilot: Err(RunError::NotFound),
        gh: Err(RunError::NotFound),
        calls: Mutex::new(Vec::new()),
        asked: Mutex::new(Vec::new()),
    }
}

fn answer(code: i32, stdout: &str, stderr: &str) -> Result<Output, RunError> {
    Ok(Output {
        code: Some(code),
        stdout: stdout.into(),
        stderr: stderr.into(),
    })
}

/// GitHub's answer for `login`, whose premium requests are used by `used` %.
fn user(login: &str, used: u32) -> String {
    format!(
        r#"{{"login":"{login}","copilot_plan":"individual","quota_reset_date_utc":"2027-06-01T00:00:00.000Z","quota_snapshots":{{
          "premium_interactions":{{"entitlement":300,"percent_remaining":{},"unlimited":false}},
          "chat":{{"entitlement":0,"remaining":0,"percent_remaining":100,"unlimited":true}},
          "completions":{{"entitlement":0,"remaining":0,"percent_remaining":0,"unlimited":false}}}}}}"#,
        100 - used
    )
}

fn said(result: &str) -> Result<String, RunError> {
    Ok(format!(
        "Content-Length: 1\r\n\r\n{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{result}}}"
    ))
}

fn account(user: &str) -> Result<String, RunError> {
    said(&format!(
        r#"{{"authInfo":{{"type":"user","host":"https://github.com","copilotUser":{user}}}}}"#
    ))
}

fn refused(error: &str) -> Result<String, RunError> {
    said(&format!(r#"{{"authErrors":["{error}"]}}"#))
}

fn cache(login: &str, used: u32) -> String {
    let user = user(login, used);
    format!(r#"{{"copilotUserCache":{{"v1:a":{{"retrievedAt":"{FRESH}","response":{user}}}}}}}"#)
}

fn fetch(fake: Fake) -> (Result<Reading, FetchError>, Vec<GhCall>) {
    let provider = Copilot::new(fake);
    let result = provider.fetch(&FetchCtx {
        env: &EnvId::Native,
        now_ms: NOW,
        switches: &UsageSwitches::default(),
        manual: false,
    });
    (result, provider.system.calls.into_inner().unwrap())
}

/// The premium requests and where they are from.
fn premium(fake: Fake) -> (f32, Source) {
    let reading = fetch(fake).0.unwrap();
    assert_eq!(reading.windows[0].kind, WinKind::Bucket("AIC".into()));
    (reading.windows[0].used_pct, reading.source)
}

fn why(fake: Fake) -> (Failure, Option<String>) {
    let err = fetch(fake).0.unwrap_err();
    (err.failure, err.message.map(String::from))
}

/// The user's computer (2026-12-30): no `gh`, and whatever sign-in Copilot has is its own business.
#[test]
fn copilot_itself_is_asked_first_and_needs_nothing_else() {
    for config in [None, Some(CONFIG.to_owned())] {
        let (reading, calls) = fetch(Fake {
            config,
            cache: Some(cache("octo", 99)),
            copilot: account(&user("Mona_acme", 75)),
            ..alone()
        });
        let reading = reading.unwrap();
        assert!(calls.is_empty());
        assert_eq!(reading.source, Source::CopilotCli);
        assert_eq!(reading.account, Some(AccountKey("github.com:mona_acme".into())));
        assert_eq!(reading.account_label.as_deref(), Some("Mona_acme"));
        assert_eq!(reading.plan.as_deref(), Some("individual"));
        assert_eq!((reading.observed_at_ms, reading.checked_at_ms), (NOW, NOW));
        // Neither Chat, which has no limit, nor Completions, with no allowance.
        let used: Vec<f32> = reading.windows.iter().map(|w| w.used_pct).collect();
        assert_eq!(used, [75.0]);
        assert_eq!(reading.windows[0].resets_at_ms, parse_iso_ms("2027-06-01T00:00:00Z"));
    }
}

/// A window whose reset is past is dropped by the merge, and an answer without one would show nothing and say nothing.
#[test]
fn a_reset_in_the_past_does_not_hide_the_numbers_of_now() {
    let user = user("octo", 40).replace("2027-06-01", "2020-06-01");
    let reading = fetch(Fake {
        copilot: account(&user),
        ..alone()
    });
    let window = &reading.0.unwrap().windows[0];
    assert_eq!((window.used_pct, window.resets_at_ms), (40.0, None));
}

#[test]
fn gh_api_path() {
    const LIMITED: &str = "gh: API rate limit exceeded for user ID 1. (HTTP 403)";
    let fake = || Fake {
        copilot: Err(RunError::Timeout),
        cache: Some(cache("octo", 99)),
        ..alone()
    };
    let (reading, calls) = fetch(Fake {
        gh: answer(0, &format!("Welcome!\n{}\n", user("octo", 75)), ""),
        ..fake()
    });
    assert_eq!(
        calls,
        [GhCall {
            argv: ["gh", "api", "--hostname", "github.com", "/copilot_internal/user"]
                .map(String::from)
                .to_vec(),
            timeout: Duration::from_secs(8),
            unset_env: &["GH_HOST"],
        }]
    );
    let reading = reading.unwrap();
    assert_eq!(reading.source, Source::CopilotGh);
    assert_eq!(reading.account, Some(AccountKey("github.com:octo".into())));
    assert_eq!(reading.windows[0].used_pct, 75.0);
    // Whatever it cannot tell, or tells of someone else, leaves the cache.
    for gh in [
        Err(RunError::NotFound),
        Err(RunError::Timeout),
        answer(0, &user("someone-else", 1), ""),
        answer(0, "not json", ""),
        answer(1, "", "gh: Bad credentials (HTTP 401)"),
        answer(1, "", "boom"),
        answer(1, "", LIMITED),
    ] {
        assert_eq!(premium(Fake { gh, ..fake() }), (99.0, Source::CopilotCache));
    }
    // Without a cache its limit is why there are no numbers, not that Copilot itself told none.
    let limited = Fake {
        gh: answer(1, "", LIMITED),
        cache: None,
        ..fake()
    };
    assert_eq!(why(limited), (Failure::RateLimited, None));
    // What GitHub says for good stands.
    let gone = answer(1, "", "gh: Not Found (HTTP 404)");
    assert_eq!(why(Fake { gh: gone, ..fake() }).0, Failure::NoSubscription);
    let limitless = answer(0, r#"{"login":"octo","token_based_billing":true}"#, "");
    assert_eq!(
        why(Fake {
            gh: limitless,
            ..fake()
        })
        .1
        .as_deref(),
        Some("GitHub names no usage limit for this account")
    );
}

#[test]
fn cache_fallback_rules() {
    let from = |config: &str, cache: String| Fake {
        config: Some(config.into()),
        cache: Some(cache),
        ..alone()
    };
    assert_eq!(premium(from(CONFIG, cache("OCTO", 60))), (60.0, Source::CopilotCache));
    let read = fetch(from(CONFIG, cache("octo", 60))).0.unwrap();
    assert_eq!(
        (Some(read.observed_at_ms), read.checked_at_ms),
        (parse_iso_ms(FRESH), NOW)
    );
    let fresh = cache("octo", 60);
    for rejected in [
        cache("other", 60),
        fresh.replace(FRESH, "2027-01-08T08:00:00Z"),
        fresh.replace("2027-06-01", "2027-01-14"),
        fresh.replace("quota_snapshots", "other"),
        "{}".to_owned(),
        "not json".to_owned(),
    ] {
        let err = fetch(from(CONFIG, rejected.clone())).0.unwrap_err();
        assert_eq!(err.failure, Failure::CliUnavailable, "{rejected}");
        assert_eq!(err.account, Some(AccountKey("github.com:octo".into())));
    }
    // An account nobody names is not guessed from what is left in the cache.
    for config in ["{}", r#"{"lastLoggedInUser":{"login":""}}"#, "not json"] {
        let (result, calls) = fetch(from(config, cache("octo", 60)));
        assert_eq!(result.unwrap_err().failure, Failure::Unavailable);
        assert!(calls.is_empty());
    }
}

/// Every state of a Copilot that is there ends in numbers or in a sentence.
#[test]
fn what_is_missing_is_said() {
    let status = |code: u16| refused(&format!("Failed to fetch OAuth user login ({code}): x"));
    let told = |failure, text: &str| (failure, Some(text.to_owned()));
    for (copilot, want) in [
        (
            Err(RunError::NotFound),
            told(Failure::CliUnavailable, "the program copilot was not found here"),
        ),
        (
            Err(RunError::TooOld),
            told(
                Failure::CliUnavailable,
                "this Copilot CLI is too old to tell its usage; update it",
            ),
        ),
        (
            Err(RunError::Failed),
            told(Failure::CliUnavailable, "Copilot CLI gave no answer"),
        ),
        (
            Ok("Segmentation fault".into()),
            told(Failure::CliUnavailable, "Copilot CLI gave no answer"),
        ),
        (
            said("{}"),
            told(Failure::MissingCredentials, "not signed in here; run copilot login"),
        ),
        (
            refused("Saved sign-in could not be read from credential storage."),
            told(
                Failure::MissingCredentials,
                "Copilot CLI cannot read its saved sign-in here",
            ),
        ),
        (
            status(401),
            told(
                Failure::MissingCredentials,
                "GitHub no longer accepts the sign-in; run copilot login",
            ),
        ),
        (
            status(403),
            told(Failure::NoSubscription, "this account has no Copilot subscription"),
        ),
        (
            account(r#"{"login":"o","quota_snapshots":{"chat":{"unlimited":true}}}"#),
            told(Failure::NoSubscription, "GitHub names no usage limit for this account"),
        ),
        (
            account(r#"{"login":"o"}"#),
            told(Failure::NoSubscription, "GitHub names no usage limit for this account"),
        ),
        // The app has words for these.
        (status(429), (Failure::RateLimited, None)),
        (status(503), (Failure::Server, None)),
        (refused("network fetch failed"), (Failure::Network, None)),
    ] {
        let told = why(Fake {
            copilot: copilot.clone(),
            ..alone()
        });
        assert_eq!(told, want, "{copilot:?}");
    }
    // None stops the polling: the same account signed in again looks like the one before.
    for copilot in [status(401), status(403), said("{}")] {
        assert!(!fetch(Fake { copilot, ..alone() }).0.unwrap_err().auth);
    }
    // Signed out, with no account named either.
    let (result, _) = fetch(Fake {
        config: None,
        copilot: said("{}"),
        ..alone()
    });
    assert_eq!(result.unwrap_err().failure, Failure::MissingCredentials);
}

/// GitHub that does not answer is not asked again through `gh`; its last answer stands meanwhile.
#[test]
fn an_unreachable_github_is_asked_once() {
    for (copilot, asks) in [
        (refused("network fetch failed"), 0),
        (refused("Failed (429): x"), 0),
        (refused("Failed (502): x"), 0),
        (refused("Saved sign-in could not be read from credential storage."), 1),
    ] {
        let (reading, calls) = fetch(Fake {
            copilot,
            cache: Some(cache("octo", 60)),
            ..alone()
        });
        assert_eq!(reading.unwrap().source, Source::CopilotCache);
        assert_eq!(calls.len(), asks);
    }
}

/// Numbers of a sign-in that is gone would hide that it is gone, and `gh` has a sign-in of its own.
#[test]
fn a_sign_in_that_is_gone_is_said_and_not_hidden() {
    for copilot in [refused("Failed (401): x"), said("{}")] {
        let (reading, calls) = fetch(Fake {
            copilot,
            cache: Some(cache("octo", 60)),
            gh: answer(0, &user("octo", 75), ""),
            ..alone()
        });
        assert_eq!(reading.unwrap_err().failure, Failure::MissingCredentials);
        assert!(calls.is_empty());
    }
}

/// Copilot answers from a copy it keeps for an hour, and can say the old numbers although it has just got new ones.
#[test]
fn numbers_have_the_age_they_really_have() {
    let read = |answer: u32, kept: u32, at: &str| {
        let kept = cache("octo", kept).replace(FRESH, at);
        let reading = fetch(Fake {
            copilot: account(&user("octo", answer)),
            cache: Some(kept),
            ..alone()
        });
        let reading = reading.0.unwrap();
        assert_eq!((reading.source, reading.checked_at_ms), (Source::CopilotCli, NOW));
        (reading.windows[0].used_pct, reading.observed_at_ms)
    };
    let old = "2027-01-15T07:40:00Z";
    let then = NOW - 20 * 60_000;
    assert_eq!(read(40, 40, old), (40.0, then), "its copy, which it did not renew");
    let renewed = "it renewed its copy and still says the last";
    assert_eq!(read(40, 90, "2027-01-15T07:59:00Z"), (90.0, NOW - 60_000), "{renewed}");
    assert_eq!(read(40, 90, "2027-01-15T08:00:09Z"), (90.0, NOW), "{renewed}");
    assert_eq!(read(40, 90, old), (40.0, NOW), "it could not write its copy");
}

/// GitHub says of these that no more requests go through until the reset.
#[test]
fn an_account_that_is_blocked_is_used_up() {
    let used = |more: &str| {
        let user = user("octo", 40).replacen("\"percent_remaining\"", &format!("{more}\"percent_remaining\""), 1);
        fetch(Fake {
            copilot: account(&user),
            ..alone()
        })
        .0
        .unwrap()
        .windows[0]
            .used_pct
    };
    for (more, want) in [
        ("\"has_quota\":false,", 100.0),
        ("\"has_quota\":true,", 40.0),
        ("\"has_quota\":false,\"overage_permitted\":true,", 40.0),
    ] {
        assert_eq!(used(more), want, "{more}");
    }
}

/// Copilot keeps a company's account beside the user's own (his computer, 2026-12-30): both are read, each under its name, and
/// none that is not signed in.
#[test]
fn every_account_copilot_is_signed_in_to_is_read() {
    let config = r#"{"loggedInUsers":[{"login":"mona"},{"login":"octo"},{"login":"mona","host":"https://acme.ghe.com"}],
        "lastLoggedInUser":{"login":"octo"}}"#;
    let entry = |n: u32, login: &str, used: u32| {
        format!(
            r#""v1:{n}":{{"retrievedAt":"{FRESH}","response":{}}}"#,
            user(login, used)
        )
    };
    let cache = format!(
        r#"{{"copilotUserCache":{{{},{},{}}}}}"#,
        entry(1, "octo", 99),
        entry(2, "Mona", 5),
        entry(3, "gone", 7)
    )
    .replacen(
        r#""login":"Mona""#,
        r#""login":"Mona","endpoints":{"api":"https://api.githubcopilot.com"}"#,
        1,
    );
    let two = |copilot| Fake {
        config: Some(config.into()),
        cache: Some(cache.clone()),
        copilot,
        ..alone()
    };
    let shown = |others: &[OtherAccount]| -> Vec<(String, f32, i64)> {
        let of = |other: &OtherAccount| {
            (
                other.account.0.to_string(),
                other.windows[0].used_pct,
                other.observed_at_ms,
            )
        };
        others.iter().map(of).collect()
    };
    let fresh = parse_iso_ms(FRESH).unwrap();
    let mona = ("github.com:mona".to_owned(), 5.0, fresh);
    let provider = Copilot::new(two(account(&user("octo", 36))));
    let ctx = FetchCtx {
        env: &EnvId::Native,
        now_ms: NOW,
        switches: &UsageSwitches::default(),
        manual: false,
    };
    let reading = provider.fetch(&ctx).unwrap();
    assert_eq!(reading.windows[0].used_pct, 36.0);
    assert_eq!(shown(&reading.others), std::slice::from_ref(&mona));
    assert_eq!(&*reading.others[0].account_label, "Mona");
    assert_eq!(
        *provider.system.asked.lock().unwrap(),
        ["mona", "mona"],
        "of both hosts"
    );
    // Signed in by a variable as the other one: that is in use, and the config's is beside it.
    let switched = fetch(two(account(&user("mona", 1)))).0.unwrap();
    assert_eq!(shown(&switched.others), [("github.com:octo".to_owned(), 99.0, fresh)]);
    // What the account in use lacks says nothing of the others.
    let err = fetch(two(account(r#"{"login":"octo"}"#))).0.unwrap_err();
    assert_eq!(err.account, Some(AccountKey("github.com:octo".into())));
    assert_eq!(shown(&err.others), [mona]);
}

/// Copilot writes its `config.json` anew at each start: only another account is a change, or every reading would be
/// dropped by the next look.
#[test]
fn only_another_sign_in_is_a_credential_change() {
    let of = |config: Option<&str>| {
        let fake = Fake {
            config: config.map(str::to_owned),
            ..alone()
        };
        Copilot::new(fake).signatures(&|_| panic!("the file's own changes say nothing"))
    };
    let octo = of(Some(CONFIG));
    assert!(octo[0].is_some());
    assert_eq!(octo, of(Some(&format!("// again\n{CONFIG}"))));
    assert_ne!(octo, of(Some(&CONFIG.replace("Octo", "mona"))));
    assert_ne!(octo, of(Some(&CONFIG.replace("github.com", "acme.ghe.com"))));
    let both = r#"{"lastLoggedInUser":{"login":"Octo"},"loggedInUsers":[{"login":"mona"}]}"#;
    assert_ne!(octo, of(Some(both)));
    assert_eq!(of(None), [None]);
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
        ("gh: API rate limit exceeded for user ID 1. (HTTP 403)", RateLimited),
        ("gh: Bad Gateway (HTTP 502)", Server),
        ("gh: id 14012 is odd", Other),
        ("", Other),
    ] {
        assert_eq!(classify_stderr(stderr), want, "{stderr}");
    }
}
