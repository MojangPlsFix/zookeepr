//! INT-14 · the usage HTTP client against a local TLS server (M4.Q7; AC-SEC-11, AC-SEC-12, AC-USE-42). The client is
//! the daemon's `ureq` transport trusting a test CA (`tests/fixtures/usage_tls/`: a CA and a leaf for
//! `api.anthropic.com` and `chatgpt.com`); it reaches the hard-coded hosts through `HTTPS_PROXY`, a local recording
//! proxy that answers `CONNECT` and then plays the provider's server with that leaf. Nothing leaves the machine.
//!
//! The proxy picks its answer from the bearer token of the request (`redirect-302`, `big`, `hang`, else a usage
//! answer), so one proxy per test process serves every test, and `HTTPS_PROXY` is set once, before any client
//! exists.
#![cfg(feature = "test-hooks")]

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::json;
use zookeepr::usage::claude::Claude;
use zookeepr::usage::codex::Codex;
use zookeepr::usage::http::{MAX_BODY, Transport, user_agent};
use zookeepr::usage::provider::{FetchCtx, FetchError, UsageProvider};
use zookeepr::usage::{StdFs, UreqTransport};
use zookeepr_proto::model::EnvId;
use zookeepr_proto::msg::UsageSwitches;
use zookeepr_proto::usage::{Failure, Reading, Status};

const CA: &[u8] = include_bytes!("fixtures/usage_tls/ca.der");
const LEAF: &[u8] = include_bytes!("fixtures/usage_tls/leaf.der");
const LEAF_KEY: &[u8] = include_bytes!("fixtures/usage_tls/leaf.key.der");
const FAR_S: i64 = 4_102_444_800;

/// One proxied exchange: the cleartext the proxy saw before TLS, and the request inside the tunnel.
#[derive(Clone, Debug, Default)]
struct Seen {
    connect: String,
    inner: String,
}

struct Proxy {
    log: Mutex<Vec<Seen>>,
    /// Connections to the redirect target (`https://127.0.0.2:<port>/steal`).
    stolen: AtomicUsize,
    steal: SocketAddr,
}

/// Reads up to the end of an HTTP head.
fn head(stream: &mut impl Read) -> String {
    let mut bytes = Vec::new();
    let mut byte = [0u8];
    while !bytes.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(1) => bytes.push(byte[0]),
            _ => break,
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn token(head: &str) -> String {
    head.lines()
        .find_map(|l| {
            let (name, value) = l.split_once(':')?;
            name.eq_ignore_ascii_case("authorization")
                .then(|| value.trim().trim_start_matches("Bearer ").to_owned())
        })
        .unwrap_or_default()
}

fn usage_body() -> String {
    json!({"five_hour": {"utilization": 42.0, "resets_at": FAR_S}, "seven_day": {"utilization": 18.0, "resets_at": FAR_S}})
        .to_string()
}

fn serve(proxy: &Proxy, mut tcp: TcpStream, tls: &Arc<rustls::ServerConfig>) {
    let connect = head(&mut tcp);
    let mut seen = Seen {
        connect,
        inner: String::new(),
    };
    if tcp.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").is_err() {
        proxy.log.lock().unwrap().push(seen);
        return;
    }
    let conn = rustls::ServerConnection::new(Arc::clone(tls)).unwrap();
    let mut stream = rustls::StreamOwned::new(conn, tcp);
    seen.inner = head(&mut stream);
    let token = token(&seen.inner);
    proxy.log.lock().unwrap().push(seen);
    let reply = if let Some(code) = token.strip_prefix("redirect-") {
        format!(
            "HTTP/1.1 {code} Moved\r\nLocation: https://{}/steal\r\nContent-Length: 0\r\n\r\n",
            proxy.steal
        )
        .into_bytes()
    } else if token == "big" {
        let body = "x".repeat(MAX_BODY + 4096);
        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
    } else if token == "hang" {
        // Never answer: hold the tunnel until the client gives up.
        let mut rest = Vec::new();
        let _ = stream.read_to_end(&mut rest);
        return;
    } else {
        let body = usage_body();
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    };
    let _ = stream.write_all(&reply);
    let _ = stream.flush();
    stream.conn.send_close_notify();
    let _ = stream.flush();
}

/// The process's recording proxy, `HTTPS_PROXY` pointing at it.
static PROXY: LazyLock<Arc<Proxy>> = LazyLock::new(|| {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let steal_listener = TcpListener::bind("127.0.0.2:0").unwrap();
    let proxy = Arc::new(Proxy {
        log: Mutex::new(Vec::new()),
        stolen: AtomicUsize::new(0),
        steal: steal_listener.local_addr().unwrap(),
    });
    let counter = Arc::clone(&proxy);
    thread::spawn(move || {
        for _ in steal_listener.incoming() {
            counter.stolen.fetch_add(1, Ordering::SeqCst);
        }
    });
    let tls = Arc::new(
        rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![LEAF.to_vec().into()],
                rustls::pki_types::PrivateKeyDer::Pkcs8(LEAF_KEY.to_vec().into()),
            )
            .unwrap(),
    );
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = Arc::clone(&proxy);
    thread::spawn(move || {
        for tcp in listener.incoming().flatten() {
            let (tls, server) = (Arc::clone(&tls), Arc::clone(&server));
            thread::spawn(move || serve(&server, tcp, &tls));
        }
    });
    #[allow(unsafe_code)]
    // SAFETY: set once, before this test process creates any HTTP client or other thread that reads the
    // environment (nextest runs every test in its own process).
    unsafe {
        for var in ["ALL_PROXY", "all_proxy", "https_proxy", "NO_PROXY", "no_proxy"] {
            std::env::remove_var(var);
        }
        std::env::set_var("HTTPS_PROXY", &url);
    }
    proxy
});

fn proxy() -> &'static Proxy {
    &PROXY
}

/// The exchanges whose tunnelled request carried `token`.
fn seen(token: &str) -> Vec<Seen> {
    proxy()
        .log
        .lock()
        .unwrap()
        .iter()
        .filter(|s| s.inner.contains(&format!("Bearer {token}")))
        .cloned()
        .collect()
}

/// A provider and the folder its login lies in, which goes with it.
struct Login<P> {
    of: P,
    dir: PathBuf,
}

impl<P> Drop for Login<P> {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn scratch(name: &str) -> PathBuf {
    static N: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "zk-usage-http-{}-{name}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn transport(timeout: Duration) -> Arc<dyn Transport> {
    proxy();
    Arc::new(UreqTransport::trusting(&[CA], timeout))
}

fn fetch<P: UsageProvider>(login: &Login<P>) -> Result<Reading, FetchError> {
    let switches = UsageSwitches::default();
    login.of.fetch(&FetchCtx {
        env: &EnvId::Native,
        now_ms: 1_765_612_300_000,
        switches: &switches,
        manual: true,
    })
}

/// Claude with `token` as its OAuth access token, over the test transport.
fn claude(token: &str, timeout: Duration) -> Login<Claude> {
    let dir = scratch("claude");
    let creds = json!({"claudeAiOauth": {"accessToken": token, "refreshToken": "r", "expiresAt": FAR_S * 1000,
                                         "subscriptionType": "max"}});
    std::fs::write(dir.join(".credentials.json"), creds.to_string()).unwrap();
    let of = Claude::new(
        dir.clone(),
        dir.join(".claude.json"),
        Arc::new(StdFs),
        transport(timeout),
    );
    Login { of, dir }
}

fn b64url(bytes: &[u8]) -> String {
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

/// Codex with a ChatGPT login whose access token is returned.
fn codex() -> (Login<Codex>, String) {
    let dir = scratch("codex");
    let claims = json!({"exp": FAR_S}).to_string();
    let token = format!(
        "{}.{}.{}",
        b64url(br#"{"alg":"none"}"#),
        b64url(claims.as_bytes()),
        b64url(b"codex-sig")
    );
    let auth = json!({"auth_mode": "chatgpt", "tokens": {"access_token": token, "account_id": "acct-1"}});
    std::fs::write(dir.join("auth.json"), auth.to_string()).unwrap();
    let of = Codex::new(
        dir.clone(),
        Vec::new(),
        Arc::new(StdFs),
        transport(Duration::from_secs(10)),
    );
    (Login { of, dir }, token)
}

#[test]
fn proxy_sees_only_connect() {
    let reading = fetch(&claude("ok-claude", Duration::from_secs(10))).expect("Claude through the proxy");
    assert_eq!(reading.status, Status::Ok, "{reading:?}");
    let (codex, token) = codex();
    let _ = fetch(&codex);
    for (token, host) in [
        ("ok-claude", "api.anthropic.com:443"),
        (token.as_str(), "chatgpt.com:443"),
    ] {
        let exchanges = seen(token);
        assert_eq!(exchanges.len(), 1, "one request for {host}: {exchanges:?}");
        let s = &exchanges[0];
        assert!(
            s.connect.starts_with(&format!("CONNECT {host} HTTP/1.1\r\n")),
            "{:?}",
            s.connect
        );
        assert!(
            !s.connect.to_ascii_lowercase().contains("authorization"),
            "a credential in cleartext: {:?}",
            s.connect
        );
        assert!(!s.connect.contains(token), "the token in cleartext");
        assert!(
            s.inner.contains(&format!("Bearer {token}")),
            "the credential went inside the tunnel"
        );
    }
}

#[test]
fn redirects_not_followed() {
    for code in [301, 302, 303, 307, 308] {
        let token = format!("redirect-{code}");
        let err = fetch(&claude(&token, Duration::from_secs(10))).expect_err("a redirect is no reading");
        assert_eq!(err.failure, Failure::Server, "{code}: {err:?}");
        assert_eq!(seen(&token).len(), 1, "{code}: exactly one request");
    }
    let steal = proxy().steal.to_string();
    let log = proxy().log.lock().unwrap().clone();
    assert!(
        !log.iter().any(|s| s.connect.contains(&steal)),
        "no tunnel to the redirect target"
    );
    assert_eq!(
        proxy().stolen.load(Ordering::SeqCst),
        0,
        "the redirect target saw no connection"
    );
}

#[test]
fn body_cap_and_timeout() {
    // The honest User-Agent on every request.
    fetch(&claude("ua", Duration::from_secs(10))).expect("a reading");
    let ua = format!("zookeepr/{}", env!("CARGO_PKG_VERSION"));
    assert_eq!(user_agent(), ua);
    let inner = seen("ua").pop().expect("the request").inner.to_ascii_lowercase();
    assert!(
        inner.contains(&format!("user-agent: {}", ua.to_ascii_lowercase())),
        "{inner}"
    );
    assert!(!inner.contains("claude-code") && !inner.contains("orca"), "{inner}");

    let err = fetch(&claude("big", Duration::from_secs(10))).expect_err("an oversized body");
    assert_eq!(err.failure, Failure::Parse, "{err:?}");

    let timeout = Duration::from_millis(300);
    let started = Instant::now();
    let err = fetch(&claude("hang", timeout)).expect_err("no answer");
    let took = started.elapsed();
    assert_eq!(err.failure, Failure::Network, "{err:?}");
    assert!(took >= timeout && took < Duration::from_secs(10), "{took:?}");
}
