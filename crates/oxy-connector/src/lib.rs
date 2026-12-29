//! The remote Claude connector, app side (RFC 0092 §6).
//!
//! With "Connect to Claude (remote)" on, Meadow Sculpt dials **out** to the
//! relay over a WebSocket (it never listens), shows a pairing code, and
//! answers the MCP `tools/list` and `tools/call` requests the relay forwards
//! from the user's own Claude app (claude.ai, desktop, mobile, Claude Code).
//! The app runs every call through the same in-process tool layer as the
//! Claude panel, so each edit is one undo step labelled `Claude:`.
//!
//! Network code is behind the `network` feature (rustls with ring); without
//! it the protocol, framing and token store still build and test.

pub mod config;
pub mod device;
#[cfg(feature = "network")]
pub mod net;
pub mod run;
pub mod ws;

pub use config::{DeviceStore, RelayUrl};
pub use device::{Command, Event, Tools};
pub use run::{Connector, Dialer, State, Status};

/// Whether this build can reach a relay (the `network` feature).
pub const NETWORK_BUILT_IN: bool = cfg!(feature = "network");

/// Start the connector with the real network dialer.
#[cfg(feature = "network")]
pub fn connect(
    relay: RelayUrl,
    store: Option<DeviceStore>,
    tools: Box<dyn Tools>,
    wake: std::sync::Arc<dyn Fn() + Send + Sync>,
) -> Result<Connector, String> {
    Connector::start(net::NetDialer::new()?, relay, store, tools, wake)
}
