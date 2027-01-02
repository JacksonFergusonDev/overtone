//! A small HTTP seam, so tests never reach a real service.

use std::time::Duration;

use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    /// How long the service asked to be left alone.
    pub retry_after: Option<Duration>,
    pub body: String,
}

/// Sends JSON. Implemented by [`UreqPost`] and by test fakes.
pub trait Post {
    fn post(&self, url: &str, body: &Value) -> Result<Reply, String>;
}

/// The real client. It says it is Overtone and sends each request once.
pub struct UreqPost {
    agent: ureq::Agent,
}

impl UreqPost {
    pub fn new() -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .http_status_as_error(false)
            .user_agent(concat!("Overtone/", env!("CARGO_PKG_VERSION")))
            .build()
            .new_agent();
        Self { agent }
    }
}

impl Default for UreqPost {
    fn default() -> Self {
        Self::new()
    }
}

impl Post for UreqPost {
    fn post(&self, url: &str, body: &Value) -> Result<Reply, String> {
        let mut response = self
            .agent
            .post(url)
            .header("Accept", "application/json")
            .send_json(body)
            .map_err(|err| err.to_string())?;
        // The header can also hold a date. Then the pause falls back to
        // Overtone's own, which is at least a minute.
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse().ok())
            .map(Duration::from_secs);
        Ok(Reply {
            status: response.status().as_u16(),
            retry_after,
            body: response
                .body_mut()
                .read_to_string()
                .map_err(|err| err.to_string())?,
        })
    }
}
