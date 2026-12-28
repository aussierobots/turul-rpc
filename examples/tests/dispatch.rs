//! What the guide says of dispatch, checked.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

use async_trait::async_trait;
use serde_json::{Value, json};
use turul_rpc::batch::parse_json_rpc_batch;
use turul_rpc::prelude::*;
use turul_rpc_examples::{Activity, AppError, MAX_BATCH, Rpc, yield_now};
use turul_rt::TaskClass;
use turul_rt::prelude::*;

/// `handle_batch` waits for each member before it starts the next.
#[test]
fn handle_batch_runs_members_in_turn() {
    #[derive(Default)]
    struct Overlap(AtomicUsize, AtomicUsize);
    struct Handler(Arc<Overlap>);

    #[async_trait]
    impl JsonRpcHandler for Handler {
        type Error = AppError;
        async fn handle(
            &self,
            _: &str,
            _: Option<RequestParams>,
            _: Option<SessionContext>,
        ) -> Result<Value, AppError> {
            let running = self.0.0.fetch_add(1, Ordering::SeqCst) + 1;
            self.0.1.fetch_max(running, Ordering::SeqCst);
            yield_now().await;
            self.0.0.fetch_sub(1, Ordering::SeqCst);
            Ok(json!(null))
        }
    }

    let overlap = Arc::<Overlap>::default();
    let mut dispatcher = JsonRpcDispatcher::new();
    dispatcher.register_method("m".to_owned(), Handler(Arc::clone(&overlap)));
    let body = r#"[{"jsonrpc":"2.0","id":1,"method":"m"},{"jsonrpc":"2.0","id":2,"method":"m"}]"#;
    futures::executor::block_on(dispatcher.handle_batch(body)).expect("a reply");
    assert_eq!(overlap.1.load(Ordering::SeqCst), 1);
}

/// With one worker and one compute worker, ordinary calls are served while a `Cpu` task holds its thread.
#[test]
fn a_compute_worker_leaves_the_others_free() {
    let runtime = Runtime::builder()
        .backend("native")
        .worker_threads(1)
        .compute_workers(1)
        .build()
        .expect("a runtime");
    runtime.block_on(async {
        let handle = RuntimeHandle::current();
        assert!(handle.schedules(TaskClass::Cpu));
        let served = Arc::new(AtomicBool::new(false));
        let seen = Arc::clone(&served);
        let scope = handle.scope();
        let computing = scope.task().class(TaskClass::Cpu).spawn(async move {
            // Never yields, and gives up after a while so that a failure is reported and not a hang.
            let start = Instant::now();
            while !seen.load(Ordering::SeqCst) && start.elapsed().as_secs() < 10 {
                std::hint::spin_loop();
            }
            seen.load(Ordering::SeqCst)
        });
        let rpc = Rpc::new(&Arc::<Activity>::default());
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"lookup","params":{"key":1}}"#;
        rpc.answer(|| scope.task(), parse_json_rpc_batch(body))
            .await
            .expect("a reply");
        served.store(true, Ordering::SeqCst);
        assert!(computing.await.expect("it ran"), "the call was held up");
    });
}

#[test]
fn malformed_and_oversized_batches_are_answered() {
    let runtime = Runtime::builder().build().expect("a runtime");
    runtime.block_on(async {
        let rpc = Rpc::new(&Arc::<Activity>::default());
        let scope = RuntimeHandle::current().scope();
        let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "status" });
        for (body, code) in [
            ("{".to_owned(), -32700),
            ("[]".to_owned(), -32600),
            (json!(vec![call; MAX_BATCH + 1]).to_string(), -32600),
            (
                r#"{"jsonrpc":"2.0","id":1,"method":"none"}"#.to_owned(),
                -32601,
            ),
            (
                r#"{"jsonrpc":"2.0","id":1,"method":"lookup"}"#.to_owned(),
                -32602,
            ),
        ] {
            let reply = rpc
                .answer(|| scope.task(), parse_json_rpc_batch(&body))
                .await
                .expect("a reply");
            let reply: Value = serde_json::from_str(&reply).expect("JSON");
            assert_eq!(reply["error"]["code"], code);
        }
    });
}
