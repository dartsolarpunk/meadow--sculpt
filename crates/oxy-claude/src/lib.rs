//! Claude inside Meadow Sculpt: the in-app chat panel's model side.
//!
//! The panel talks to the Anthropic Messages API with the user's **own** API
//! key (from the Anthropic Console), which is stored on this device only and
//! never logged. Claude drives the app through the same tools the local MCP
//! server offers (`oxy-mcp`), called in-process by the app; this crate only
//! knows them as JSON schemas and a [`chat::ToolHost`].
//!
//! Everything here is GPU-free and testable without a network: the HTTP layer
//! is a [`Transport`], and the real one (ureq + rustls, [`net`]) is behind the
//! `network` feature. Design: `docs/rfcs/0092-claude-connector.md`.

pub mod api;
mod base64;
pub mod chat;
pub mod image_size;
pub mod keystore;
#[cfg(feature = "network")]
pub mod net;
pub mod sse;
pub mod stream;

pub use api::{DEFAULT_MODEL, Effort, MODELS, ModelInfo, RequestConfig};
pub use chat::{Api, Attachment, ChatEvent, Conversation, Picture, ToolHost, ToolOutput, UserMessage, run_turn};
pub use keystore::{ApiKey, KeyStore};

/// One HTTP response: the status and a reader of the body (streamed).
pub struct HttpResponse {
    pub status: u16,
    /// Seconds from a `retry-after` header, when the server sent one.
    pub retry_after: Option<u64>,
    pub body: Box<dyn std::io::Read + Send>,
}

/// How requests leave the app. The real one is [`net::HttpsTransport`];
/// tests use a mock that replays recorded server-sent events.
pub trait Transport: Send + Sync {
    /// POST `body` to `url` with `headers`. `Err` is a connection failure
    /// (no response at all); an HTTP error status is an `Ok` response.
    fn post(&self, url: &str, headers: &[(String, String)], body: Vec<u8>) -> Result<HttpResponse, String>;
}
