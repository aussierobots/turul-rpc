//! One method written two ways: with the handler trait, and as a plain async function that takes typed parameters.
//! Both are ordinary Rust, answer alike and can be registered on one dispatcher.
//!
//! `Typed` is application code, not part of `turul-rpc`. ADR-006 proposes it for the library.
//!
//! ```text
//! cargo run -p turul-rpc --example handler_styles
//! ```

use std::future::Future;
use std::marker::PhantomData;

use async_trait::async_trait;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use turul_rpc::prelude::*;

#[derive(Debug, thiserror::Error)]
enum CalcError {
    #[error("invalid parameters: {0}")]
    Params(#[from] serde_json::Error),
    #[error("division by zero")]
    DivisionByZero,
}

impl ToJsonRpcError for CalcError {
    fn to_error_object(&self) -> JsonRpcErrorObject {
        JsonRpcErrorObject::invalid_params(&self.to_string())
    }
}

#[derive(Deserialize)]
struct Operands {
    a: f64,
    b: f64,
}

// The trait: use it for state, sessions, notifications, or one handler for several methods.

struct Divide;

#[async_trait]
impl JsonRpcHandler for Divide {
    type Error = CalcError;

    async fn handle(
        &self,
        _method: &str,
        params: Option<RequestParams>,
        _session: Option<SessionContext>,
    ) -> Result<Value, CalcError> {
        let params = params.map_or(Value::Null, |params| params.to_value());
        let Operands { a, b } = serde_json::from_value(params)?;
        if b == 0.0 {
            return Err(CalcError::DivisionByZero);
        }
        Ok(json!(a / b))
    }
}

// The function: the same method, with the parsing written once in `Typed`.

async fn divide(Operands { a, b }: Operands) -> Result<f64, CalcError> {
    if b == 0.0 {
        return Err(CalcError::DivisionByZero);
    }
    Ok(a / b)
}

/// Makes a handler of an async function from parameters to a result.
struct Typed<P, F>(F, PhantomData<fn(P)>);

fn typed<P, F>(function: F) -> Typed<P, F> {
    Typed(function, PhantomData)
}

#[async_trait]
impl<P, F, Fut, R, E> JsonRpcHandler for Typed<P, F>
where
    P: DeserializeOwned + Send + 'static,
    F: Fn(P) -> Fut + Send + Sync,
    Fut: Future<Output = Result<R, E>> + Send,
    R: Into<Value> + Send,
    E: ToJsonRpcError + From<serde_json::Error>,
{
    type Error = E;

    async fn handle(
        &self,
        _method: &str,
        params: Option<RequestParams>,
        _session: Option<SessionContext>,
    ) -> Result<Value, E> {
        let params = params.map_or(Value::Null, |params| params.to_value());
        let answer = (self.0)(serde_json::from_value(params)?).await?;
        Ok(answer.into())
    }
}

fn dispatcher() -> JsonRpcDispatcher<CalcError> {
    let mut dispatcher = JsonRpcDispatcher::new();
    dispatcher.register_method("trait".into(), Divide);
    dispatcher.register_method("function".into(), typed(divide));
    dispatcher
}

/// The result, or the error's code and message, of one call.
async fn call(method: &str, params: &str) -> String {
    let body = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"{method}","params":{params}}}"#);
    dispatcher().handle_batch(&body).await.unwrap_or_default()
}

#[tokio::main]
async fn main() {
    for params in [r#"{"a":6,"b":3}"#, r#"{"a":1,"b":0}"#, r#"{"a":1}"#] {
        println!("trait:    {}", call("trait", params).await);
        println!("function: {}", call("function", params).await);
    }
}

#[tokio::test]
async fn both_styles_answer_alike() {
    for (params, expected) in [
        (r#"{"a":6,"b":3}"#, r#""result":2.0"#),
        (r#"{"a":1,"b":0}"#, "division by zero"),
        (r#"{"a":1}"#, "missing field `b`"),
        (r#"[6]"#, "-32602"),
    ] {
        let reply = call("trait", params).await;
        assert!(reply.contains(expected), "{reply}");
        assert_eq!(reply, call("function", params).await);
    }
}
