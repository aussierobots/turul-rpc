//! What the guide says of dispatch, checked.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

use async_trait::async_trait;
use serde_json::{Value, json};
use turul_rpc::batch::parse_json_rpc_batch;
use turul_rpc::prelude::*;
use turul_rpc_examples::{Activity, AppError, MAX_BATCH, Rpc, yield_now};
use turul_rt::prelude::*;
use turul_rt::{SpawnBlockingError, TaskClass};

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

fn backends() -> Vec<&'static str> {
    if cfg!(feature = "tokio") {
        vec!["native", "tokio"]
    } else {
        vec!["native"]
    }
}

const LIMIT: Duration = Duration::from_secs(10);

/// Fails instead of waiting for ever. What `test` holds, such as a sender a blocked thread waits on, is dropped then.
async fn within(limit: Duration, test: impl Future<Output = ()>) {
    let finished = RuntimeHandle::current().timeout(limit, test).await;
    assert!(finished.is_ok(), "not finished after {limit:?}");
}

/// The deadline holds against a loop that never stops yielding.
#[test]
#[should_panic(expected = "not finished")]
fn a_loop_that_never_ends_is_cut_short() {
    let runtime = Runtime::builder().build().expect("a runtime");
    runtime.block_on(within(Duration::from_millis(50), async {
        loop {
            yield_now().await;
        }
    }));
}

/// Only a full pool is "busy": the others do not pass by trying again.
#[test]
fn each_refusal_of_a_blocking_call_has_its_own_answer() {
    let no_thread = std::io::Error::other("the system's own words");
    for (refused, code, message) in [
        (
            SpawnBlockingError::Full { max: 1 },
            -32001,
            "busy, try again",
        ),
        (
            SpawnBlockingError::Unsupported,
            -32002,
            "not available on this server",
        ),
        (
            SpawnBlockingError::NoThread(no_thread),
            INTERNAL_ERROR,
            "Internal error",
        ),
    ] {
        let answer = AppError::from(refused).to_error_object();
        assert_eq!((answer.code, answer.message.as_str()), (code, message));
    }
}

/// One thread for blocking calls, held by the test, and room for one call to wait.
#[test]
fn blocking_calls_are_bounded_and_belong_to_their_request() {
    for backend in backends() {
        let runtime = Runtime::builder()
            .backend(backend)
            .max_blocking_threads(1)
            .max_waiting_blocking_jobs(1)
            .build()
            .expect("a runtime");
        runtime.block_on(within(LIMIT, async {
            let handle = RuntimeHandle::current();
            let activity = Arc::<Activity>::default();
            let rpc = Rpc::new(&activity);
            let (release, held) = std::sync::mpsc::channel::<()>();
            let (started, starts) = futures::channel::oneshot::channel();
            let holder = handle
                .spawn_blocking(move || {
                    let _ = started.send(());
                    let _ = held.recv();
                })
                .expect("a thread");
            starts.await.expect("it started");

            // Of a batch of two, one waits and the other is refused, whichever comes first.
            let scope = handle.scope();
            let call = |id| {
                let params = json!({ "key": id });
                json!({ "jsonrpc": "2.0", "id": id, "method": "record", "params": params })
            };
            let batch = json!([call(1), call(2)]).to_string();
            let answer = rpc.answer(|| scope.task(), parse_json_rpc_batch(&batch));
            let release_when_one_is_refused = async {
                // Both have begun, and one has ended.
                let mut peak = 0;
                while peak < 2 || activity.running() != 1 {
                    yield_now().await;
                    peak = peak.max(activity.take_peak());
                }
                release.send(()).expect("the holder waits");
            };
            let (reply, ()) = futures::join!(answer, release_when_one_is_refused);
            let replies: Vec<Value> = serde_json::from_str(&reply.expect("replies")).expect("JSON");
            let busy = replies
                .iter()
                .filter(|reply| reply["error"]["code"] == -32001);
            let done = replies.iter().filter(|reply| reply["result"].is_object());
            assert_eq!((busy.count(), done.count()), (1, 1), "{replies:?}");
            assert_eq!(activity.blocked(), 1);
            holder.await.expect("it ended");
        }));
    }
}

/// A call cancelled while it waits for a thread never blocks one.
#[test]
fn a_cancelled_call_that_waits_for_a_thread_never_runs() {
    for backend in backends() {
        let runtime = Runtime::builder()
            .backend(backend)
            .max_blocking_threads(1)
            .build()
            .expect("a runtime");
        runtime.block_on(within(LIMIT, async {
            let handle = RuntimeHandle::current();
            let activity = Arc::<Activity>::default();
            let rpc = Rpc::new(&activity);
            let (release, held) = std::sync::mpsc::channel::<()>();
            let holder = handle
                .spawn_blocking(move || held.recv().is_ok())
                .expect("a thread");

            let request = handle.scope();
            let body = r#"{"jsonrpc":"2.0","id":1,"method":"record","params":{"key":1}}"#;
            let answer = rpc.answer(|| request.task(), parse_json_rpc_batch(body));
            let cancel = async {
                while activity.running() == 0 {
                    yield_now().await;
                }
                request.cancel();
            };
            let (reply, ()) = futures::join!(answer, cancel);
            assert!(reply.expect("a reply").contains("cancelled"));
            release.send(()).expect("the holder waits");
            assert!(holder.await.expect("it ended"));
            // With one thread, a job that runs now shows that nothing was left before it.
            let last = handle.spawn_blocking(|| ()).expect("a thread");
            last.await.expect("it ran");
            assert_eq!(activity.blocked(), 0);
        }));
    }
}
