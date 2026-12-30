//! HTTPS to the Claude API over the updater's stack (ureq + rustls + ring,
//! the documented exception to the pure-Rust rule). Only built with the
//! `network` feature; only used after the user turns Claude on and saves
//! their own API key.

use crate::{HttpResponse, Transport};
use std::time::Duration;

pub struct HttpsTransport {
    agent: ureq::Agent,
}

impl HttpsTransport {
    pub fn new(user_agent: &str) -> Self {
        let config = ureq::Agent::config_builder()
            .https_only(true)
            // Error bodies carry the API's explanation: read them, don't fail.
            .http_status_as_error(false)
            .user_agent(user_agent)
            .timeout_connect(Some(Duration::from_secs(20)))
            // Thinking before the first byte can take a while.
            .timeout_recv_response(Some(Duration::from_secs(300)))
            .build();
        Self { agent: config.into() }
    }
}

impl Transport for HttpsTransport {
    fn post(&self, url: &str, headers: &[(String, String)], body: Vec<u8>) -> Result<HttpResponse, String> {
        let mut request = self.agent.post(url);
        for (k, v) in headers {
            request = request.header(k.as_str(), v.as_str());
        }
        // Errors never include the request headers, so the key can't leak here.
        let response = request.send(&body[..]).map_err(|e| e.to_string())?;
        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
        let body = response.into_body().into_reader();
        Ok(HttpResponse { status, retry_after, body: Box::new(body) })
    }
}
