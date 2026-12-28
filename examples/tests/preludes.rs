//! The three preludes in one program. They share one name, `RequestId`, so the one that is meant is imported by name.

use turul_http::prelude::*;
use turul_rpc::RequestId as RpcRequestId;
use turul_rpc::prelude::*;
use turul_rt::prelude::*;

#[test]
fn the_preludes_work_together() {
    let runtime = Runtime::builder().build().expect("a runtime");
    runtime.block_on(async {
        let request = JsonRpcRequest::new_no_params(RpcRequestId::Number(1), "none".into());
        let dispatcher = JsonRpcDispatcher::<turul_rpc_examples::AppError>::new();
        let reply = RuntimeHandle::current()
            .spawn(async move { dispatcher.handle_request(request).await })
            .await
            .expect("it ran");
        let JsonRpcResponse::Error(error) = &reply else {
            panic!("no such method");
        };
        assert_eq!(error.error.code, METHOD_NOT_FOUND);
        let response = Response::new(Body::from(serde_json::to_string(&reply).expect("JSON")));
        assert_eq!(response.status(), StatusCode::OK);
    });
}
