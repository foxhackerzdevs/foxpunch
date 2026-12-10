//! FOX9 UDP relay: pairs two peers by session id and forwards their datagrams.

pub mod protocol;
pub mod relay;
pub mod session;

pub use relay::{RelayConfig, RelayServer, DEFAULT_MAX_SESSIONS, DEFAULT_MAX_SESSIONS_PER_IP};
