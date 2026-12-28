//! What each feature set gives a consumer who depends on the facade alone: the prelude, and `turul_rpc::batch`.

use turul_rpc::JsonRpcMessage;
use turul_rpc::batch::{BatchOrSingle, parse_json_rpc_batch};
use turul_rpc::prelude::*;

#[test]
fn wire_types_and_batch_need_no_feature() {
    let BatchOrSingle::Batch(members) =
        parse_json_rpc_batch(r#"[{"jsonrpc":"2.0","id":1,"method":"m"}, 1]"#)
    else {
        panic!("an array is a batch");
    };
    let [Ok(JsonRpcMessage::Request(request)), Err(invalid)] = members.as_slice() else {
        panic!("one request, one invalid member");
    };
    assert_eq!(request.id, RequestId::Number(1));
    assert_eq!(invalid.error.code, INVALID_REQUEST);
    let error: JsonRpcErrorObject = JsonRpcErrorObject::invalid_params("`a`");
    assert_eq!(error.code, INVALID_PARAMS);
}

#[cfg(feature = "async")]
mod handlers {
    use async_trait::async_trait;
    use serde_json::{Value, json};
    use turul_rpc::prelude::*;

    #[derive(Debug, thiserror::Error)]
    #[error("refused")]
    pub struct Refused;

    impl ToJsonRpcError for Refused {
        fn to_error_object(&self) -> JsonRpcErrorObject {
            JsonRpcErrorObject::server_error(-32000, "refused", None)
        }
    }

    struct Handler;

    #[async_trait]
    impl JsonRpcHandler for Handler {
        type Error = Refused;

        async fn handle(
            &self,
            method: &str,
            _params: Option<RequestParams>,
            _session: Option<SessionContext>,
        ) -> Result<Value, Refused> {
            if method == "refuse" {
                return Err(Refused);
            }
            Ok(json!(method))
        }
    }

    #[tokio::test]
    async fn a_handler_needs_only_the_prelude() {
        let mut dispatcher = JsonRpcDispatcher::new();
        dispatcher.register_methods(vec!["echo".into(), "refuse".into()], Handler);
        let call = |method: &str| JsonRpcRequest::new_no_params(1.into(), method.into());
        assert!(!dispatcher.handle_request(call("echo")).await.is_error());
        assert!(dispatcher.handle_request(call("refuse")).await.is_error());
    }

    #[cfg(feature = "streams")]
    mod streams {
        use std::pin::Pin;

        use futures::{Stream, StreamExt, stream};

        use super::*;

        struct Once;

        #[async_trait]
        impl StreamingJsonRpcHandler for Once {
            type Error = Refused;

            async fn handle_streaming(
                &self,
                _method: &str,
                _params: Option<RequestParams>,
                _session: Option<SessionContext>,
                request_id: RequestId,
            ) -> Pin<Box<dyn Stream<Item = Result<JsonRpcFrame, Refused>> + Send>> {
                Box::pin(stream::iter([Ok(JsonRpcFrame::FinalResult {
                    request_id,
                    result: json!("done"),
                })]))
            }
        }

        #[tokio::test]
        async fn a_streaming_handler_needs_only_the_prelude() {
            let mut dispatcher = StreamingJsonRpcDispatcher::new();
            dispatcher.register_streaming_method("once".into(), Once);
            let session = SessionContext {
                session_id: String::new(),
                metadata: Default::default(),
                broadcaster: None,
                timestamp: 0,
                extensions: Default::default(),
            };
            let request = JsonRpcRequest::new_no_params(1.into(), "once".into());
            let frames: Vec<_> = dispatcher
                .handle_request_streaming(request, session)
                .await
                .collect()
                .await;
            assert!(matches!(
                frames.as_slice(),
                [JsonRpcFrame::FinalResult { .. }]
            ));
        }
    }
}
