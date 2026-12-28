//! `turul-rpc` on turul-rt with no transport: each kind of call, and what cancels it.

use futures::StreamExt;
use serde_json::{Value, json};
use turul_rpc::JsonRpcMessage;
use turul_rpc::batch::parse_json_rpc_batch;
use turul_rpc::prelude::*;
use turul_rpc_examples::{Activity, Rpc};
use turul_rt::TaskClass;
use turul_rt::prelude::*;

fn request(id: i64, method: &str, params: Value) -> JsonRpcMessage {
    let params = serde_json::from_value(params).expect("an object");
    JsonRpcMessage::Request(JsonRpcRequest::new(
        RequestId::Number(id),
        method.to_owned(),
        Some(params),
    ))
}

// A compute worker keeps `primes` off the workers that serve everything else. Without one it runs with the rest, as it
// does on the Tokio backend, which ignores the setting.
#[turul_rt::main(compute_workers = 1)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let runtime = RuntimeHandle::current();
    let activity = std::sync::Arc::<Activity>::default();
    let rpc = Rpc::new(&activity);
    let scope = runtime.scope();

    // Unary: a call, awaited.
    let call = rpc.start(scope.task(), request(1, "lookup", json!({ "key": 4 })));
    let reply = serde_json::to_value(call.response().await)?;
    println!("unary: {reply}");
    assert_eq!(reply["result"]["value"], 40);

    // Concurrent: every call is started before any is awaited.
    activity.take_peak();
    let calls: Vec<_> = (0..8)
        .map(|key| rpc.start(scope.task(), request(key, "lookup", json!({ "key": key }))))
        .collect();
    for call in calls {
        call.response().await.ok_or("no response")?;
    }
    let peak = activity.take_peak();
    println!("concurrent: {peak} lookups at once");
    assert_eq!(peak, 8);

    // Notification: handled, and nothing comes back.
    let body = r#"{"jsonrpc":"2.0","method":"log","params":{"line":"hello"}}"#;
    assert_eq!(
        rpc.answer(|| scope.task(), parse_json_rpc_batch(body))
            .await,
        None
    );
    println!("notification: {} logged, no reply", activity.logged());
    assert_eq!(activity.logged(), 1);

    // Batch: the members run at once, and the notification among them has no reply.
    let body = r#"[
        {"jsonrpc":"2.0","id":1,"method":"lookup","params":{"key":1}},
        {"jsonrpc":"2.0","id":2,"method":"lookup","params":{"key":2}},
        {"jsonrpc":"2.0","method":"log"}
    ]"#;
    let reply = rpc
        .answer(|| scope.task(), parse_json_rpc_batch(body))
        .await
        .ok_or("no reply")?;
    let peak = activity.take_peak();
    println!("batch: {peak} lookups at once, {reply}");
    assert_eq!(peak, 2);
    let replies: Vec<Value> = serde_json::from_str(&reply)?;
    assert_eq!(replies.len(), 2);

    // Streaming: notifications, then the response.
    let JsonRpcMessage::Request(countdown) = request(3, "countdown", json!({ "from": 3 })) else {
        unreachable!()
    };
    let frames: Vec<_> = rpc.stream(countdown).await.collect().await;
    println!("streaming: {} frames", frames.len());
    assert_eq!(frames.len(), 4);
    assert!(frames[3].is_terminal());

    // Cancellation: each request a client may cancel has a child scope, found by its id.
    let child = scope.handle().child();
    let call = rpc.start(child.task(), request(4, "wait", json!({})));
    let started = async {
        while activity.running() == 0 {
            runtime
                .sleep_until(runtime.now() + Duration::from_millis(1))
                .await;
        }
    };
    runtime.timeout(Duration::from_secs(5), started).await?;
    child.cancel();
    let reply = serde_json::to_value(call.response().await)?;
    println!("cancelled: {reply}, {} running", activity.running());
    assert_eq!(reply["error"]["message"], "cancelled");
    assert_eq!(activity.running(), 0);

    // Blocking: on the runtime's threads for that, so the workers go on serving.
    let calls: Vec<_> = (0..4)
        .map(|key| rpc.start(scope.task(), request(key, "record", json!({ "key": key }))))
        .collect();
    for (key, call) in calls.into_iter().enumerate() {
        let reply = serde_json::to_value(call.response().await)?;
        assert_eq!(reply["result"]["value"], key * 10, "{reply}");
    }
    println!("blocking: {} jobs", activity.blocked());
    assert_eq!(activity.blocked(), 4);

    // Computing: classed where it is dispatched, from what its registration said.
    assert_eq!(rpc.class_of("primes"), TaskClass::Cpu);
    assert_eq!(rpc.class_of("lookup"), TaskClass::User);
    let primes = rpc.start(
        scope.task(),
        request(5, "primes", json!({ "below": 200_000 })),
    );
    let status = rpc.start(scope.task(), request(6, "status", json!({})));
    status.response().await.ok_or("no response")?;
    let reply = serde_json::to_value(primes.response().await)?;
    println!(
        "computing: {}, kept apart: {}",
        reply["result"],
        runtime.schedules(TaskClass::Cpu)
    );
    assert_eq!(reply["result"]["count"], 17_984);
    Ok(())
}
