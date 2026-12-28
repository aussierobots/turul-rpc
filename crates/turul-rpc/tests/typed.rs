//! Handlers made from async functions with `typed` (ADR-006).
#![cfg(feature = "async")]

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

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
        let data = json!({ "from": "the application" });
        JsonRpcErrorObject::server_error(-32001, &self.to_string(), Some(data))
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

/// A map whose keys JSON cannot have.
async fn unwritable(_: ()) -> Result<HashMap<(u8, u8), u8>, AppError> {
    Ok(HashMap::from([((0, 0), 0)]))
}

type Dispatcher = JsonRpcDispatcher<TypedError<AppError>>;

/// `divide` and `unwritable`, and how often `divide` was called.
fn dispatcher() -> (Dispatcher, Arc<AtomicUsize>) {
    let calls = Arc::<AtomicUsize>::default();
    let counted = Arc::clone(&calls);
    let mut dispatcher = Dispatcher::new();
    dispatcher.register_method(
        "divide".into(),
        typed(move |operands| {
            counted.fetch_add(1, Ordering::SeqCst);
            divide(operands)
        }),
    );
    dispatcher.register_method("unwritable".into(), typed(unwritable));
    (dispatcher, calls)
}

fn request(id: i64, method: &str, params: Option<Value>) -> Value {
    let mut request = json!({ "jsonrpc": "2.0", "id": id, "method": method });
    if let Some(params) = params {
        request["params"] = params;
    }
    request
}

async fn send(dispatcher: &Dispatcher, body: Value) -> Option<Value> {
    let reply = dispatcher.handle_batch(&body.to_string()).await?;
    Some(serde_json::from_str(&reply).expect("a reply is JSON"))
}

async fn call(dispatcher: &Dispatcher, method: &str, params: Option<Value>) -> Value {
    send(dispatcher, request(1, method, params))
        .await
        .expect("a request is answered")
}

#[tokio::test]
async fn parameters_by_name_and_by_position() {
    let (dispatcher, _) = dispatcher();
    let expected = json!({ "quotient": 3, "remainder": 1 });
    for params in [json!({ "a": 7, "b": 2 }), json!([7, 2])] {
        let reply = call(&dispatcher, "divide", Some(params)).await;
        assert_eq!(reply["result"], expected, "{reply}");
    }
}

#[tokio::test]
async fn parameters_that_do_not_fit_are_the_callers_error() {
    let (dispatcher, calls) = dispatcher();
    for (params, says) in [
        (None, "missing field `a`"),
        (Some(json!({})), "missing field `a`"),
        (Some(json!({ "a": 7 })), "missing field `b`"),
        (Some(json!({ "a": 7, "b": "2" })), "expected i64"),
        (Some(json!([7])), "invalid length 1"),
        (Some(json!([7, 2, 1])), "invalid length 3"),
    ] {
        let reply = call(&dispatcher, "divide", params).await;
        assert_eq!(reply["error"]["code"], INVALID_PARAMS, "{reply}");
        let message = reply["error"]["message"].as_str().expect("a message");
        assert!(message.contains(says), "{message}");
        assert_eq!(reply["id"], 1);
    }
    // Not an object or an array: refused by the parser, before any handler.
    let reply = call(&dispatcher, "divide", Some(json!(7))).await;
    assert_eq!(reply["error"]["code"], INVALID_REQUEST);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn no_parameters_however_the_client_says_it() {
    fn ten() -> u32 {
        10
    }
    #[derive(Deserialize)]
    struct Page {
        #[serde(default = "ten")]
        limit: u32,
    }
    #[derive(Deserialize)]
    struct Name {
        name: String,
    }

    let mut dispatcher = Dispatcher::new();
    dispatcher.register_method("unit".into(), typed(async |_: ()| Ok("done")));
    dispatcher.register_method("defaults".into(), typed(async |page: Page| Ok(page.limit)));
    dispatcher.register_method(
        "option".into(),
        typed(async |name: Option<Name>| Ok(name.map(|name| name.name))),
    );
    for params in [None, Some(json!({})), Some(json!([]))] {
        for (method, expected) in [
            ("unit", json!("done")),
            ("defaults", json!(10)),
            ("option", Value::Null),
        ] {
            let reply = call(&dispatcher, method, params.clone()).await;
            assert_eq!(reply.get("result"), Some(&expected), "{method}: {reply}");
        }
    }
    let reply = call(&dispatcher, "option", Some(json!({ "name": "Ada" }))).await;
    assert_eq!(reply["result"], "Ada");
}

#[tokio::test]
async fn the_applications_error_is_answered_as_it_says() {
    let (dispatcher, _) = dispatcher();
    let reply = call(&dispatcher, "divide", Some(json!({ "a": 7, "b": 0 }))).await;
    assert_eq!(
        reply["error"],
        json!({
            "code": -32001,
            "message": "division by zero",
            "data": { "from": "the application" }
        })
    );
}

#[tokio::test]
async fn a_result_that_is_not_json_is_the_servers_error() {
    let (dispatcher, _) = dispatcher();
    let reply = call(&dispatcher, "unwritable", None).await;
    assert_eq!(
        reply["error"],
        json!({ "code": INTERNAL_ERROR, "message": "Internal error" })
    );
    // The server can find out why.
    let error = typed(unwritable)
        .handle("unwritable", None, None)
        .await
        .expect_err("no such JSON");
    assert!(matches!(error, TypedError::Encoding(_)));
    assert!(
        error.to_string().contains("key must be a string"),
        "{error}"
    );
}

#[tokio::test]
async fn notifications_do_not_reach_the_function() {
    let (dispatcher, calls) = dispatcher();
    let notification = json!({ "jsonrpc": "2.0", "method": "divide", "params": [7, 2] });
    assert_eq!(send(&dispatcher, notification.clone()).await, None);
    assert_eq!(send(&dispatcher, json!([notification])).await, None);
    dispatcher
        .handle_notification(JsonRpcNotification::new_no_params("divide".into()))
        .await
        .expect("nothing to fail");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_batch_answers_each_request_in_order() {
    let (dispatcher, calls) = dispatcher();
    let body = json!([
        request(1, "divide", Some(json!([7, 2]))),
        { "jsonrpc": "2.0", "method": "divide", "params": [7, 2] },
        request(2, "divide", Some(json!([7]))),
        request(3, "divide", Some(json!([7, 0]))),
        request(4, "unwritable", None),
        request(5, "none", None),
    ]);
    let replies = send(&dispatcher, body).await.expect("replies");
    let replies: Vec<_> = replies
        .as_array()
        .expect("an array")
        .iter()
        .map(|reply| (reply["id"].as_i64(), reply["error"]["code"].as_i64()))
        .collect();
    assert_eq!(
        replies,
        [
            (Some(1), None),
            (Some(2), Some(INVALID_PARAMS)),
            (Some(3), Some(-32001)),
            (Some(4), Some(INTERNAL_ERROR)),
            (Some(5), Some(METHOD_NOT_FOUND)),
        ]
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

/// Needs the session, so it implements the trait.
struct WhoAmI;

#[async_trait]
impl JsonRpcHandler for WhoAmI {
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

#[tokio::test]
async fn a_trait_handler_with_a_session_on_the_same_dispatcher() {
    let (mut dispatcher, _) = dispatcher();
    dispatcher.register_method("whoami".into(), WhoAmI);
    for (method, params, expected) in [
        ("whoami", json!({}), json!("s-1")),
        (
            "divide",
            json!([4, 2]),
            json!({ "quotient": 2, "remainder": 0 }),
        ),
    ] {
        let params = serde_json::from_value(params).expect("parameters");
        let request = JsonRpcRequest::new(1.into(), method.into(), Some(params));
        let reply = dispatcher
            .handle_request_with_context(request, SessionContext::new("s-1"))
            .await;
        let reply = serde_json::to_value(reply).expect("JSON");
        assert_eq!(reply["result"], expected, "{reply}");
    }
    let reply = call(&dispatcher, "whoami", None).await;
    assert_eq!(reply["error"]["message"], "no session");
}

#[cfg(feature = "streams")]
#[tokio::test]
async fn beside_streaming_methods() {
    use futures::StreamExt;

    let mut dispatcher = StreamingJsonRpcDispatcher::new();
    dispatcher.register_fallback_method("divide".into(), typed(divide));
    for (params, ok) in [(vec![json!(7), json!(2)], true), (vec![], false)] {
        let request = JsonRpcRequest::new_with_array_params(1.into(), "divide".into(), params);
        let frames: Vec<_> = dispatcher
            .handle_request_streaming(request, SessionContext::new(""))
            .await
            .collect()
            .await;
        match frames.as_slice() {
            [JsonRpcFrame::FinalResult { result, .. }] if ok => assert_eq!(result["quotient"], 3),
            [JsonRpcFrame::Error { error, .. }] if !ok => assert_eq!(error.code, INVALID_PARAMS),
            other => panic!("{other:?}"),
        }
    }
}
