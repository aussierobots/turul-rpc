//! Two ways to write a method, on one dispatcher: an async function, which is enough for most, and the handler trait,
//! for one that needs the session or takes notifications.
//!
//! ```text
//! cargo run -p turul-rpc --example handler_styles
//! ```

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use turul_rpc::prelude::*;

#[derive(Debug, thiserror::Error)]
enum AppError {
    #[error("division by zero")]
    DivisionByZero,
    #[error("no session")]
    NoSession,
}

impl ToJsonRpcError for AppError {
    fn to_error_object(&self) -> JsonRpcErrorObject {
        JsonRpcErrorObject::server_error(-32000, &self.to_string(), None)
    }
}

#[derive(Deserialize)]
struct Operands {
    a: i64,
    b: i64,
}

#[derive(Serialize)]
struct Quotient {
    quotient: i64,
    remainder: i64,
}

async fn divide(Operands { a, b }: Operands) -> Result<Quotient, AppError> {
    if b == 0 {
        return Err(AppError::DivisionByZero);
    }
    Ok(Quotient {
        quotient: a / b,
        remainder: a % b,
    })
}

struct WhoAmI;

#[async_trait]
impl JsonRpcHandler for WhoAmI {
    // The error type of the functions beside it. `?` converts an `AppError`.
    type Error = TypedError<AppError>;

    async fn handle(
        &self,
        _method: &str,
        _params: Option<RequestParams>,
        session: Option<SessionContext>,
    ) -> Result<Value, Self::Error> {
        let session = session.ok_or(AppError::NoSession)?;
        Ok(json!(session.session_id))
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut dispatcher = JsonRpcDispatcher::new();
    dispatcher.register_method("divide".into(), typed(divide));
    dispatcher.register_method("whoami".into(), WhoAmI);

    for (method, params) in [
        ("divide", json!({ "a": 7, "b": 2 })),
        ("divide", json!([7, 2])),
        ("divide", json!({ "a": 7, "b": 0 })),
        ("divide", json!({ "a": 7 })),
        ("whoami", json!({})),
    ] {
        let params = serde_json::from_value(params)?;
        let request = JsonRpcRequest::new(1.into(), method.into(), Some(params));
        let reply = dispatcher
            .handle_request_with_context(request, SessionContext::new("session-1"))
            .await;
        println!("{}", serde_json::to_string(&reply)?);
    }
    Ok(())
}
