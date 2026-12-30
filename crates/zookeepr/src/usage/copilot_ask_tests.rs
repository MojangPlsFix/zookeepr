use super::*;
use crate::agent::update::version;

/// What 1.0.129 answered for a made-up account, behind a line of a startup file.
const ANSWER: &str = include_str!("../../tests/fixtures/copilot/answer-1.0.129.txt");

fn answered(result: &str) -> Option<Answer> {
    parse(&format!(
        "Content-Length: 9\r\n\r\n{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{result}}}"
    ))
}

fn error(text: &str) -> Option<Answer> {
    answered(&serde_json::json!({ "authErrors": [text] }).to_string())
}

#[test]
fn the_real_answer_names_the_account_and_its_numbers() {
    let Some(Answer::Account { who, user }) = parse(ANSWER) else {
        panic!("{:?}", parse(ANSWER));
    };
    assert_eq!((who.login.as_str(), who.host.as_str()), ("octo-made-up", "github.com"));
    assert_eq!(
        user["quota_snapshots"]["premium_interactions"]["percent_remaining"],
        63.9
    );
}

/// Each text is what 1.0.129 said in that state (docs/research/usage.md §6).
#[test]
fn every_other_answer_says_what_is_missing() {
    assert_eq!(answered("{}"), Some(Answer::SignedOut));
    assert_eq!(answered(r#"{"authErrors":[]}"#), Some(Answer::SignedOut));
    let refused = |code: &str| {
        error(&format!(
            "Failed to fetch OAuth user login ({code}): Failed to fetch Copilot user info: {code} (404) Error"
        ))
    };
    assert_eq!(refused("401"), Some(Answer::Refused(401)));
    assert_eq!(refused("500"), Some(Answer::Refused(500)));
    // GitHub's rate limit comes as 403 as well as 429.
    let limited = "Failed to fetch OAuth user login (403): GitHub returned: API rate limit exceeded for user ID 1.";
    assert_eq!(error(limited), Some(Answer::Refused(429)));
    assert_eq!(
        error(
            "Saved sign-in could not be read from credential storage. Once storage is accessible, retry /user switch or \
             restart Copilot."
        ),
        Some(Answer::Unreadable)
    );
    for text in [
        "Failed to fetch OAuth user login: network fetch failed: request failed: error sending request for url \
         (https://api.github.com/copilot_internal/user)",
        "something (7) (12345)",
        "open (",
    ] {
        assert_eq!(error(text), Some(Answer::Unreached), "{text}");
    }
}

#[test]
fn what_is_no_answer_is_none() {
    for text in [
        "",
        "Welcome\r\n\r\nback",
        "Content-Length: 80\r\n\r\n{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{\"code\":-32601,\"message\":\"Unhandled method\"}}",
        "Content-Length: 40\r\n\r\n{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{}}",
        "Content-Length: 40\r\n\r\n{\"jsonrpc\":\"2.0\",\"id\":1,\"res",
    ] {
        assert_eq!(parse(text), None, "{text}");
    }
    // An account Copilot knows nothing more of, as a key of the user's own model provider.
    assert_eq!(
        answered(r#"{"authInfo":{"type":"api-key","host":"https://github.com"}}"#),
        None
    );
    // A notice before the answer.
    let noticed = "Content-Length: 30\r\n\r\n{\"jsonrpc\":\"2.0\",\"method\":\"x\"}Content-Length: 36\r\n\r\n{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}";
    assert_eq!(parse(noticed), Some(Answer::SignedOut));
}

/// 1.0.80 put the token into its answer; 1.0.82 did not.
#[test]
fn a_copilot_that_would_show_its_token_is_not_asked() {
    for (text, may) in [
        ("GitHub Copilot CLI 1.0.80.", false),
        ("GitHub Copilot CLI 1.0.82.", true),
        (
            "GitHub Copilot CLI 1.0.129.\nRun 'copilot update' to check for updates.",
            true,
        ),
        ("1.1.0-3", true),
    ] {
        assert_eq!(may_ask(&version::find(text).unwrap()), may, "{text}");
    }
}

/// The method with the tokens in its answer is never among them.
#[test]
fn it_is_asked_of_every_account_without_a_token() {
    let who = |login: &str, host: &str| Login {
        login: login.into(),
        host: host.into(),
    };
    let mut asked = Vec::new();
    for (id, request) in requests(&[who("mona", "github.com"), who("mona", "acme.ghe.com")]) {
        let request = String::from_utf8(request).unwrap();
        let (head, body) = request.split_once("\r\n\r\n").unwrap();
        assert_eq!(head, format!("Content-Length: {}", body.len()));
        let body: Value = serde_json::from_str(body).unwrap();
        assert_eq!(body["id"], id);
        asked.push((
            body["id"].clone(),
            body["method"].clone(),
            body["params"]["accountId"].clone(),
        ));
    }
    let quota = |id: u32, account: &str| (json!(id), json!("account.getQuota"), json!(account));
    assert_eq!(
        asked,
        [
            (json!(2), json!("account.getQuota"), Value::Null),
            quota(3, "https://github.com:mona"),
            quota(4, "https://acme.ghe.com:mona"),
            // Last: what it says of the account in use has the numbers that were just asked for.
            (json!(1), json!("account.getCurrentAuth"), Value::Null),
        ]
    );
}

/// The next question waits for the whole answer, an error too, and not for a request or a notice of Copilot's own.
#[test]
fn an_answer_counts_once_it_is_whole() {
    let message = |body: &str| format!("Content-Length: {}\r\n\r\n{body}", body.len());
    let notice = message(r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#);
    let error = message(r#"{"jsonrpc":"2.0","id":2,"error":{"code":-32603}}"#);
    let answer = message(r#"{"jsonrpc":"2.0","id":3,"result":{}}"#);
    assert!(!super::answered(&notice, 2) && !super::answered(&error[..error.len() - 1], 2));
    let both = format!("Hi!\n{notice}{error}{answer}");
    assert!(super::answered(&both, 2) && super::answered(&both, 3) && !super::answered(&both, 1));
}
