//! `ureq` 3 + rustls (aws-lc-rs) transport (M4.Q7). IO shell: the rules live in `http.rs`.

use super::http::{MAX_BODY, MAX_REDIRECTS, Request, Response, TIMEOUT, Transport, TransportError, user_agent};
use std::sync::Arc;
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

/// Blocking HTTPS client: 10 s deadline, no redirects, platform certificate verifier, proxy from the environment.
pub struct UreqTransport {
    agent: ureq::Agent,
}

impl UreqTransport {
    #[must_use]
    pub fn new() -> Self {
        Self::build(RootCerts::PlatformVerifier, TIMEOUT)
    }

    /// The same client trusting only `roots` (DER certificates) and ending a request after `timeout`: the HTTP
    /// client tests' local TLS server (INT-14, `tests/usage_http.rs`).
    #[cfg(feature = "test-hooks")]
    #[must_use]
    pub fn trusting(roots: &[&[u8]], timeout: Duration) -> Self {
        let certs = roots
            .iter()
            .map(|der| ureq::tls::Certificate::from_der(der).to_owned())
            .collect();
        Self::build(RootCerts::Specific(Arc::new(certs)), timeout)
    }

    fn build(roots: RootCerts, timeout: Duration) -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(timeout))
            .max_redirects(MAX_REDIRECTS)
            .https_only(true)
            .http_status_as_error(false)
            .user_agent(user_agent())
            .tls_config(tls(roots))
            .build();
        Self {
            agent: ureq::Agent::new_with_config(config),
        }
    }
}

/// rustls with the aws-lc-rs provider, trusting `roots`: every client of the workspace.
pub(crate) fn tls(roots: RootCerts) -> TlsConfig {
    TlsConfig::builder()
        .provider(TlsProvider::Rustls)
        .root_certs(roots)
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .build()
}

impl Default for UreqTransport {
    fn default() -> Self {
        Self::new()
    }
}

fn map_err(err: &ureq::Error) -> TransportError {
    match err {
        ureq::Error::Timeout(_) => TransportError::Timeout,
        ureq::Error::BodyExceedsLimit(_) => TransportError::TooLarge,
        _ => TransportError::Network,
    }
}

impl Transport for UreqTransport {
    fn get(&self, req: &Request) -> Result<Response, TransportError> {
        let mut call = self.agent.get(req.endpoint.url());
        for h in &req.headers {
            call = call.header(h.name, h.value.as_str());
        }
        let mut resp = call.call().map_err(|e| map_err(&e))?;
        let status = resp.status().as_u16();
        let retry_after = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let body = resp
            .body_mut()
            .with_config()
            .limit(MAX_BODY as u64)
            .read_to_vec()
            .map_err(|e| map_err(&e))?;
        Ok(Response {
            status,
            body,
            retry_after,
        })
    }
}
