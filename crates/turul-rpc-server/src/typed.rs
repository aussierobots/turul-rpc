use std::fmt;
use std::marker::PhantomData;

use async_trait::async_trait;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use turul_rpc_core::error::JsonRpcErrorObject;
use turul_rpc_core::request::RequestParams;

use crate::handler::{JsonRpcHandler, ToJsonRpcError};
use crate::session::SessionContext;

/// Makes a handler of an async function from parameters to a result.
///
/// The parameters are any type `serde` can read, by name or by position, and
/// the result any type it can write. A call without parameters suits a
/// function of `()`, an `Option`, or a struct whose fields all have defaults.
///
/// Parameters that do not fit are answered with `-32602`, and the function is
/// not called. Its own error is answered as its [`ToJsonRpcError`] says. See
/// [`TypedError`], which is the error type of the handler and so of the
/// dispatcher it is registered on.
///
/// A closure can hold state. Implement [`JsonRpcHandler`] instead for a method
/// that needs the session or takes notifications, which do not reach a typed
/// function.
///
/// ```rust
/// use serde::Deserialize;
/// use turul_rpc_core::error::JsonRpcErrorObject;
/// use turul_rpc_server::{JsonRpcDispatcher, ToJsonRpcError, typed};
///
/// #[derive(Debug, thiserror::Error)]
/// #[error("division by zero")]
/// struct DivisionByZero;
///
/// impl ToJsonRpcError for DivisionByZero {
///     fn to_error_object(&self) -> JsonRpcErrorObject {
///         JsonRpcErrorObject::server_error(-32000, "division by zero", None)
///     }
/// }
///
/// #[derive(Deserialize)]
/// struct Operands {
///     a: f64,
///     b: f64,
/// }
///
/// async fn divide(args: Operands) -> Result<f64, DivisionByZero> {
///     if args.b == 0.0 {
///         return Err(DivisionByZero);
///     }
///     Ok(args.a / args.b)
/// }
///
/// let mut dispatcher = JsonRpcDispatcher::new();
/// dispatcher.register_method("divide".into(), typed(divide));
///
/// let body = r#"{"jsonrpc":"2.0","id":1,"method":"divide","params":{"a":6,"b":3}}"#;
/// let reply = futures::executor::block_on(dispatcher.handle_batch(body));
/// assert_eq!(reply.unwrap(), r#"{"jsonrpc":"2.0","id":1,"result":2.0}"#);
/// ```
pub fn typed<P, F, Fut, R, E>(function: F) -> impl JsonRpcHandler<Error = TypedError<E>> + 'static
where
    P: DeserializeOwned + 'static,
    F: Fn(P) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<R, E>> + Send,
    R: Serialize,
    E: ToJsonRpcError,
{
    Typed(function, PhantomData)
}

struct Typed<P, F>(F, PhantomData<fn(P)>);

#[async_trait]
impl<P, F, Fut, R, E> JsonRpcHandler for Typed<P, F>
where
    P: DeserializeOwned + 'static,
    F: Fn(P) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<R, E>> + Send,
    R: Serialize,
    E: ToJsonRpcError,
{
    type Error = TypedError<E>;

    async fn handle(
        &self,
        _method: &str,
        params: Option<RequestParams>,
        _session_context: Option<SessionContext>,
    ) -> Result<Value, TypedError<E>> {
        let params = decode(params).map_err(TypedError::InvalidParams)?;
        let result = (self.0)(params).await.map_err(TypedError::Application)?;
        serde_json::to_value(result).map_err(TypedError::Encoding)
    }
}

/// Reads `params` as `P`. A client may say that there are none by leaving
/// them out or by sending `{}` or `[]`, and `P` may expect none as `null` or
/// as an object with nothing in it, so those are tried in turn.
fn decode<P: DeserializeOwned>(params: Option<RequestParams>) -> Result<P, serde_json::Error> {
    let none = || serde_json::from_value(Value::Null);
    match params {
        // The second error is the one to report: it names the missing field.
        None => none().or_else(|_| serde_json::from_value(Value::Object(Map::new()))),
        Some(params) => {
            let empty = params.is_empty();
            let value = match params {
                RequestParams::Object(map) => Value::Object(map.into_iter().collect()),
                RequestParams::Array(list) => Value::Array(list),
            };
            match serde_json::from_value(value) {
                Err(error) if empty => none().map_err(|_| error),
                decoded => decoded,
            }
        }
    }
}

/// Why a call to a [`typed`] function failed. `E` is the function's own error,
/// which `?` converts to this.
#[derive(Debug)]
pub enum TypedError<E> {
    /// The parameters are not what the function takes. Answered with `-32602`
    /// and `serde`'s description of what is wrong with them.
    InvalidParams(serde_json::Error),
    /// The function returned an error. Answered as that error says.
    Application(E),
    /// The result could not be written as JSON. Answered with `-32603`; the
    /// client is not told why.
    Encoding(serde_json::Error),
}

impl<E> From<E> for TypedError<E> {
    fn from(error: E) -> Self {
        Self::Application(error)
    }
}

impl<E: fmt::Display> fmt::Display for TypedError<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidParams(error) => write!(f, "invalid parameters: {error}"),
            Self::Application(error) => error.fmt(f),
            Self::Encoding(error) => write!(f, "the result cannot be written as JSON: {error}"),
        }
    }
}

impl<E: std::error::Error> std::error::Error for TypedError<E> {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Application(error) => error.source(),
            // `Display` has already said what it is.
            Self::InvalidParams(_) | Self::Encoding(_) => None,
        }
    }
}

impl<E: ToJsonRpcError> ToJsonRpcError for TypedError<E> {
    fn to_error_object(&self) -> JsonRpcErrorObject {
        match self {
            Self::InvalidParams(error) => JsonRpcErrorObject::invalid_params(&error.to_string()),
            Self::Application(error) => error.to_error_object(),
            Self::Encoding(_) => JsonRpcErrorObject::internal_error(None),
        }
    }
}
