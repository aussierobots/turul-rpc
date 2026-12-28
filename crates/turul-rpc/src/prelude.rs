//! What a handler needs, in one import: the traits and types to write one, to report its errors and to dispatch to it.
//! For most methods an async function and [`typed`](crate::typed) are enough. This one implements the trait:
//!
//! ```rust
//! # #[cfg(feature = "async")]
//! # mod demo {
//! use async_trait::async_trait;
//! use serde_json::{Value, json};
//! use turul_rpc::prelude::*;
//!
//! #[derive(Debug, thiserror::Error)]
//! #[error("unknown method: {0}")]
//! struct Unknown(String);
//!
//! impl ToJsonRpcError for Unknown {
//!     fn to_error_object(&self) -> JsonRpcErrorObject {
//!         JsonRpcErrorObject::method_not_found(&self.0)
//!     }
//! }
//!
//! struct Ping;
//!
//! #[async_trait]
//! impl JsonRpcHandler for Ping {
//!     type Error = Unknown;
//!
//!     async fn handle(
//!         &self,
//!         method: &str,
//!         _params: Option<RequestParams>,
//!         _session: Option<SessionContext>,
//!     ) -> Result<Value, Unknown> {
//!         match method {
//!             "ping" => Ok(json!("pong")),
//!             other => Err(Unknown(other.into())),
//!         }
//!     }
//! }
//!
//! pub fn dispatcher() -> JsonRpcDispatcher<Unknown> {
//!     let mut dispatcher = JsonRpcDispatcher::new();
//!     dispatcher.register_method("ping".into(), Ping);
//!     dispatcher
//! }
//! # pub fn check() { assert_eq!(dispatcher().registered_methods(), ["ping"]) }
//! # }
//! # #[cfg(feature = "async")]
//! # demo::check();
//! ```
//!
//! The handler and dispatcher types need the `async` feature, which is on by default, and the streaming ones need
//! `streams`. Parsing is not here: see [`dispatch`](crate::dispatch) and [`batch`](crate::batch).
//!
//! Another crate's prelude may export a [`RequestId`] too, as turul-http's does. Import the one you mean by name, or
//! under another: `use turul_rpc::RequestId as RpcRequestId;`.

pub use crate::error::{JsonRpcError, JsonRpcErrorCode, JsonRpcErrorObject};
pub use crate::notification::JsonRpcNotification;
pub use crate::request::{JsonRpcRequest, RequestParams};
pub use crate::response::{JsonRpcResponse, JsonRpcSuccessResponse, ResponseResult};
pub use crate::types::{JsonRpcVersion, RequestId};

#[cfg(feature = "async")]
pub use crate::r#async::{JsonRpcDispatcher, JsonRpcHandler, SessionContext, ToJsonRpcError};
#[cfg(feature = "async")]
pub use crate::{TypedError, typed};

#[cfg(feature = "streams")]
pub use crate::{JsonRpcFrame, StreamingJsonRpcDispatcher, StreamingJsonRpcHandler};

pub use crate::error_codes::*;
