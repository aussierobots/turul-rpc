use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

/// Minimal session context for JSON-RPC handlers.
///
/// Provides basic session information without imposing a transport.
/// Designed to be passed by value (it is `Clone`) into handlers.
///
/// ## Field semantics
///
/// - `session_id`: opaque session identifier; format is caller's choice.
/// - `metadata`: free-form key/value bag, persisted by the caller's
///   session storage if any.
/// - `broadcaster`: optional type-erased back-channel installed by the
///   transport. Stored as `Arc<dyn Any + Send + Sync>` so this crate does
///   not depend on any specific notification channel implementation.
///   Downstream code (e.g. an MCP server) downcasts to its own concrete
///   type.
/// - `timestamp`: Unix milliseconds when the context was created, or `0`
///   where there is no clock (see [`SessionContext::new`]).
/// - `extensions`: request-scoped key/value bag for auth claims, middleware
///   data, etc. Populated by the transport layer; never persisted.
#[derive(Debug, Clone)]
pub struct SessionContext {
    /// Unique session identifier.
    pub session_id: String,
    /// Session metadata.
    pub metadata: HashMap<String, Value>,
    /// Optional type-erased broadcaster for session notifications.
    ///
    /// Stored as `Arc<dyn Any>` to avoid coupling this crate to any
    /// specific notification channel type. Transport layers downcast as
    /// needed.
    pub broadcaster: Option<Arc<dyn std::any::Any + Send + Sync>>,
    /// Session timestamp (Unix milliseconds).
    pub timestamp: u64,
    /// Request-scoped extensions (auth claims, middleware data).
    ///
    /// Populated by the transport layer; never persisted to session
    /// storage by `turul-rpc`.
    pub extensions: HashMap<String, Value>,
}

impl SessionContext {
    /// A context for `session_id`, created now, with everything else empty.
    /// The fields are public: set the ones you need afterwards.
    ///
    /// In a browser (`wasm32-unknown-unknown`) the standard library has no
    /// clock, so `timestamp` is `0` there.
    pub fn new(session_id: impl Into<String>) -> Self {
        Self {
            session_id: session_id.into(),
            metadata: HashMap::new(),
            broadcaster: None,
            timestamp: unix_millis(),
            extensions: HashMap::new(),
        }
    }
}

#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
fn unix_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
fn unix_millis() -> u64 {
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_context_is_empty_and_dated() {
        let before = unix_millis();
        let context = SessionContext::new("s-1");
        assert_eq!(context.session_id, "s-1");
        assert!(context.metadata.is_empty() && context.extensions.is_empty());
        assert!(context.broadcaster.is_none());
        if cfg!(all(target_family = "wasm", target_os = "unknown")) {
            assert_eq!(context.timestamp, 0);
        } else {
            assert!(before > 0 && (before..=unix_millis()).contains(&context.timestamp));
        }
    }
}
