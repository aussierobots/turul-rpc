# Workload guide

How to run each kind of JSON-RPC work with `turul-rpc`: single calls, concurrent calls, notifications, batches and
streams, how they are cancelled, and what to do about handlers that compute.

`turul-rpc` is a library of futures. It never spawns a task, starts a timer, opens a socket or names a runtime. The
caller decides what runs at once, for how long and where. That makes these choices yours, or your framework's:

| You want | `turul-rpc` gives you | You add |
|---|---|---|
| One call | `JsonRpcDispatcher::handle_request` | an `await` |
| Calls at once | a dispatcher to share in an `Arc` | a task for each call |
| Notifications | `handle_notification` | a task, if the sender should not wait |
| Batches | `handle_batch`, one member after another | tasks, if members should run at once |
| Streams | `StreamingJsonRpcDispatcher` (feature `streams`) | a transport that carries many messages |
| Cancellation | futures and streams that stop when dropped | an owner that drops them |
| Computing off the I/O threads | nothing | a runtime that keeps it apart |

```mermaid
flowchart LR
    T["Transport<br/>turul-http, stdio, yours"] -- body --> F
    subgraph F["Framework or application"]
        P[parse] --> C[classify] --> S[spawn on the request's scope]
    end
    S --> D["turul-rpc<br/>dispatcher"] --> H[your handler]
    S -. runs on .-> R["Runtime<br/>turul-rt, Tokio, yours"]
```

The programs in [`examples/`](../examples/README.md) do all of this on
[turul-rt](https://github.com/aussierobots/turul-rt) and [turul-http](https://github.com/aussierobots/turul-http). Both
are pre-release and not on crates.io, and no `turul-rpc` crate depends on either.

## Safe defaults

- Await the handler and say nothing about scheduling. That is right for a handler that waits on I/O.
- Give every request an owner that cancels it: a task scope, or a future you drop.
- Run each request in its own task, so that a panic ends one call and not the connection.
- Limit the body size, the number of batch members and the calls in flight. `turul-rpc` limits none of them.
- Do not start a thread for each request. Tasks are cheap; threads are not, and nothing bounds them.
- Mark a method as computing only if it computes for about a millisecond or more between awaits. Measure first.

## Imports

`turul_rpc::prelude` has `typed` and the types a handler needs, with the streaming ones under the `streams` feature. Import parsing by
name, from `turul_rpc::dispatch` or `turul_rpc::batch`.

The preludes of turul-rt and turul-http work beside it. One name is in two of them: turul-http has a `RequestId` of its
own, for the HTTP request. Import the one you mean by name, or give it a name of its own:

```rust
use turul_http::prelude::*;
use turul_rpc::RequestId as RpcRequestId;
use turul_rpc::prelude::*;

let call = JsonRpcRequest::new_no_params(RpcRequestId::Number(1), "ping".into());
let accepted: Response<Body> = Response::new(Body::empty());
assert_eq!(call.method, "ping");
assert_eq!(accepted.status(), StatusCode::OK);
```

## Unary calls

Any executor will do. This one has no runtime at all:

```rust
use serde::{Deserialize, Serialize};
use turul_rpc::prelude::*;

#[derive(Debug, thiserror::Error)]
#[error("nothing to echo")]
struct Nothing;

impl ToJsonRpcError for Nothing {
    fn to_error_object(&self) -> JsonRpcErrorObject {
        JsonRpcErrorObject::server_error(-32000, "nothing to echo", None)
    }
}

#[derive(Deserialize, Serialize)]
struct Text {
    text: String,
}

async fn echo(said: Text) -> Result<Text, Nothing> {
    if said.text.is_empty() {
        return Err(Nothing);
    }
    Ok(said)
}

fn main() {
    let mut dispatcher = JsonRpcDispatcher::new();
    dispatcher.register_method("echo".into(), typed(echo));
    let call = |body| futures::executor::block_on(dispatcher.handle_batch(body)).unwrap();
    assert_eq!(
        call(r#"{"jsonrpc":"2.0","id":1,"method":"echo","params":{"text":"hi"}}"#),
        r#"{"jsonrpc":"2.0","id":1,"result":{"text":"hi"}}"#
    );
    // The parameters do not fit, so `echo` is not called.
    assert!(call(r#"{"jsonrpc":"2.0","id":2,"method":"echo"}"#).contains("-32602"));
}
```

`typed` makes a handler of an async function. Its parameters and result are any types `serde` can read and write. It
answers parameters that do not fit with `-32602`, and a result that cannot be written as JSON with `-32603`. A closure
can hold state, as [`Rpc::new`](../examples/src/lib.rs) shows.

Implement `JsonRpcHandler` instead for a method that needs the session, takes notifications or serves several names. Beside
typed functions its error type is `TypedError<YourError>`
([`handler_styles`](../crates/turul-rpc/examples/handler_styles.rs) has one of each).

`handle_batch` takes a raw body, whether it holds one message or a batch. To pass a `SessionContext`, parse the message
yourself and call `handle_request_with_context`; `handle_batch` always passes `None`.

## Concurrent dispatch

Build the dispatcher once, put it in an `Arc` and spawn a task for each request. Handlers take `&self`, so several calls
can be inside one handler at once: keep its shared state behind something that allows that.

[`Rpc::start`](../examples/src/lib.rs) does this on turul-rt. On another runtime, use that runtime's spawn. Requests may
finish in any order; clients match replies by `id`.

Nothing here limits how many calls run. Put the limit where work is accepted: `max_connections`, `max_handlers` and
`max_streams` in [turul-http's `Config`](https://github.com/aussierobots/turul-http#limits-and-timeouts), or
`try_reserve` in [turul-rt](https://github.com/aussierobots/turul-rt/blob/main/crates/turul-rt/README.md#configuration).

## Notifications

A notification has no `id` and is never answered, not even with an error.

- `handle_notification` returns the handler's error to you. Log it; there is nobody to send it to.
- `handle_batch` discards that error. Call `handle_notification` yourself if you need it.
- A notification for a method nobody registered is `Ok(())`.
- A handler's default `handle_notification` does nothing. Implement it for the methods that take notifications.
- A `typed` function is not called for a notification.

Over HTTP, answer a body of notifications alone with an empty `202`, as the example does. JSON-RPC does not say which
status to use.

## Batches

`handle_batch` follows the specification's rules on replies and runs the members **one after another**. A batch of ten
50 ms lookups takes half a second.

To run them at once, parse with `turul_rpc::batch::parse_json_rpc_batch` and spawn each member, as
[`Rpc::answer`](../examples/src/lib.rs) does. Two things change when you do:

- **Members no longer run in sequence.** A write and a read of it in one batch may run in either order. Replies still come
  back in request order in the example, because it waits for them in that order.
- **A batch multiplies work.** One small body can start hundreds of calls, so it needs limits, and there are two:

| Limit | What it bounds | In the example |
|---|---|---|
| Batch size | the members one body may hold | 32; a larger batch is refused whole |
| Concurrent execution | the calls in progress at once, over all batches and requests | none of its own: every member of an accepted batch starts at once |

A size limit does not bound the total: ten batches of 32 can have 320 calls in progress. turul-http's `max_handlers`
does not either, as it counts a batch as one request. To bound the calls themselves, take a place for each member before
you spawn it, and answer a member that gets none with an error of its own. turul-rt's `try_reserve` does this once
`limit_reservations` has set the limit; elsewhere, use a semaphore shared by all requests.

If a handler panics inside `handle_batch`, the whole batch is lost. With a task for each member, one reply becomes an
internal error and the others arrive.

`handle_batch` stays sequential, and running members at once is the framework's to do and to limit:
[ADR-005](adr/005-bounded-concurrent-batch.md).

## Streaming

With the `streams` feature, a `StreamingJsonRpcHandler` returns a stream of `JsonRpcFrame`. Send `Notification` frames
for progress and end with one `FinalResult` or `Error`.

```mermaid
sequenceDiagram
    participant C as Client
    participant H as turul-http
    participant R as Request task
    participant S as Handler's stream
    C->>H: POST /rpc (countdown)
    H->>R: spawn on the request's scope
    loop each frame
        R->>S: poll
        S-->>R: Notification
        R-->>C: server-sent event
    end
    S-->>R: FinalResult
    R-->>C: event, then the body ends
    Note over C,S: If the client leaves, the task is cancelled<br/>and the stream is dropped with it
```

- The stream is lazy: a slow client slows the handler, as long as the transport's buffer is bounded. Do not drain the
  stream into an unbounded queue.
- The dispatcher does not check how a stream ends. Your handler must send exactly one terminal frame, last. After an
  `Err` item the dispatcher sends an error frame and keeps polling, so end the stream there.
- `Progress` and `PartialResult` carry MCP-style `_meta` fields outside the JSON-RPC specification. A strict client reads
  the first `PartialResult` as the final reply. Prefer `Notification`
  ([ADR-004](adr/004-non-goals-for-v0-1.md)).
- `JsonRpcDispatcher` and `StreamingJsonRpcDispatcher` are separate. `handle_batch` does not reach streaming methods.

## Cancellation

There is no cancel call and no token in `turul-rpc`. Drop the future from `handle_request`, or the stream from
`handle_request_streaming`, and the handler is dropped at the await where it was waiting. Destructors run, so guards and
transactions held in the handler clean up.

On turul-rt a scope does the dropping:

```rust
use std::sync::Arc;
use turul_rpc_examples::{Activity, Rpc};
use turul_rpc::batch::parse_json_rpc_batch;
use turul_rt::prelude::*;

#[turul_rt::main]
async fn main() {
    let rpc = Rpc::new(&Arc::<Activity>::default());
    let scope = RuntimeHandle::current().scope();

    let body = r#"{"jsonrpc":"2.0","id":7,"method":"wait"}"#;
    scope.cancel(); // the client left, or asked for it
    let reply = rpc.answer(|| scope.task(), parse_json_rpc_batch(body)).await;
    assert!(reply.unwrap().contains("cancelled"));
}
```

| What ends the request | Who notices | What it reaches |
|---|---|---|
| The client disconnects | turul-http | the handler and every task on the request's scope |
| `request_timeout` passes (30 s by default) | turul-http, which answers a bare `503`, not JSON-RPC | the same |
| Server shutdown, after its grace period | turul-http | the same |
| A cancel message names the request, such as MCP's on stdio | your framework | the child scope it keeps for that request |

For the last one, give each request a child scope and keep it by session and request id: ids are unique only within one
client. Remove the entry when the call ends. Whether a cancelled request is answered is your protocol's rule. JSON-RPC
expects a response to every request, so the example sends one; MCP says not to.

MCP 2026-07-28 [cancels by transport](https://modelcontextprotocol.io/specification/2026-07-28/basic/patterns/cancellation):

| Transport | How a client cancels | What your framework does |
|---|---|---|
| Streamable HTTP | it closes the request's response stream; no message is sent | nothing more: turul-http ends the request's scope, as for any client that disconnects |
| stdio | it sends `notifications/cancelled` with the request's id, as all requests share one stream | cancels the child scope it keeps for that id |

**What cancellation does not reach**

- A handler that computes without awaiting runs on until its next await.
- A blocking call that has started, a thread you started, or work on another service carries on. Cancel it yourself on
  drop.
- A task spawned outside the request's scope. That is where work that must outlive the request belongs.

## Handlers that wait and handlers that compute

| The handler | Example | What to do |
|---|---|---|
| Waits | a database, another service | nothing |
| Computes briefly | parsing, small transforms | nothing |
| Computes for long | hashing, search, inference on the CPU | mark it once, where it is registered, and yield now and then |
| Blocks its thread | synchronous drivers, file I/O | prefer an asynchronous one; otherwise see [below](#blocking-calls) |

A computing handler holds its thread, and every other call on that thread waits. Two steps help, and they are separate:

1. **Yield.** `primes` in the [example service](../examples/src/lib.rs) gives its thread back every few thousand numbers.
   That lets other calls in, and is where it can be cancelled. It works on every runtime.
2. **Keep it apart.** On turul-rt, spawn it with `TaskClass::Cpu` and give the native backend a compute worker. Other
   calls then never share a thread with it.

A class does nothing until the application sets workers for it:

| Setting on `#[turul_rt::main(..)]` | Default | Effect on Turul Native |
|---|---|---|
| `compute_workers = 1` | none | `Cpu` tasks run on threads of their own |
| `control_workers = 1` | none | `Control` tasks run although every other worker is busy |

Without them, and always on Tokio and WebAssembly, a classed task runs with the rest. `RuntimeHandle::schedules` says
which applies. Start with neither setting; add one compute worker if measurements show that computing delays other
calls. The settings are experimental:
[turul-rt's configuration](https://github.com/aussierobots/turul-rt/blob/main/crates/turul-rt/README.md#configuration)
has the full list.

[turul-rt's guides](https://github.com/aussierobots/turul-rt/blob/main/docs/workloads/README.md) say when to change
these settings, and what was measured.

### Blocking calls

Use an asynchronous client or driver where there is one. For a call that must block, turul-rt keeps threads apart from
its workers, on either backend:

```rust
use turul_rt::prelude::*;

#[turul_rt::main(max_blocking_threads = 16, max_waiting_blocking_jobs = 32)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let call = RuntimeHandle::current().scope();
    let read = call.spawn_blocking(|| std::fs::read_to_string("Cargo.toml"))?;
    assert!(read.await??.contains("[package]"));
    Ok(())
}
```

[`record`](../examples/src/lib.rs) is a method that does this. It opens the scope itself, so whoever registers or calls it
says nothing about threads. The scope ends with the call, and the call with its request.

| The job | When its request ends |
|---|---|
| Waits for a thread | is dropped and never runs |
| Has started | runs to its end and keeps its thread. Give it a flag to look at if it takes long |

- **Both limits are there without being set**: 64 threads and 256 waiting jobs, which turul-rt calls provisional and has not
  measured. Set your own when you know what the driver or the database behind it can take.
- **Beyond them a job is refused at once** with `SpawnBlockingError::Full`. Answer with a server error the client can
  retry. In a batch, each member is refused or served by itself.
- **The other refusals are not "busy".** `Unsupported` means that the backend has no such threads and never will, as on
  WebAssembly. `NoThread` means that the system would not start one. `record` answers `-32001`, `-32002` and `-32603`.
- Do not start a thread for each request, and do not use compute workers for blocking calls: a few slow calls would hold
  them all.
- Do not reach for `TaskClass::Blocking`. A task of that class runs with the rest. The method stays `User`: it only waits.
- On Tokio without turul-rt, `spawn_blocking` limits its threads but not the calls waiting for them. Limit those yourself.

A framework that has turul-http's `RequestContext` can use its `spawn_blocking`, which is on the request's scope already.
[turul-rt's guide](https://github.com/aussierobots/turul-rt/blob/main/docs/workloads/mixed-compute.md#calls-that-block)
has the other settings and what shutdown does.

## For framework authors: classify at dispatch

A framework such as an MCP or A2A server knows what each operation is, so its users should not have to. The rule comes
from turul-rt's
[ADR-002 D9](https://github.com/aussierobots/turul-rt/blob/main/docs/adr/ADR-002-runtime-contract.md), most specific
first:

```mermaid
flowchart TD
    M[Message] --> Q1{"The protocol's own control<br/>operation?"}
    Q1 -- yes --> Control["Control, whatever a<br/>registration says"]
    Q1 -- no --> Q2{Did its registration<br/>say what it is?}
    Q2 -- yes --> Said[that class]
    Q2 -- no --> Q3{Did the application<br/>set a default?}
    Q3 -- yes --> Default[the default]
    Q3 -- no --> User[User]
```

How that could look in each protocol. Neither framework does this yet:

| Class | MCP | A2A |
|---|---|---|
| `Control` | `server/discover`; on stdio, `notifications/cancelled` | `CancelTask`, `GetTask` |
| From the registration | `tools/call`, by the tool's name | `SendMessage`, by the agent or skill it reaches |
| `User` | everything else | everything else |

The MCP column is for 2026-07-28, which removed `ping`; for 2025-11-25 and earlier, `ping` is `Control` too.
`server/discover` is there because the framework answers it itself, from what it already knows, and a client may wait
for it before anything else. If answering it runs application code, leave it `User`.

**The method name is not always enough.** Every MCP tool arrives as `tools/call`, so the framework has to read the tool's
name from the parameters. It has the parsed `JsonRpcRequest` in hand before it spawns, so this costs one lookup.

An application then says only what the framework cannot know, once:

```rust
use std::sync::Arc;
use turul_rpc_examples::{Activity, Rpc};
use turul_rt::TaskClass;

let rpc = Rpc::new(&Arc::<Activity>::default());
assert_eq!(rpc.class_of("status"), TaskClass::Control); // the framework's own
assert_eq!(rpc.class_of("primes"), TaskClass::Cpu); // registered as computing
assert_eq!(rpc.class_of("lookup"), TaskClass::User); // nobody said anything
```

Keep the class out of handlers and off the wire. A client that could choose its class could take the control workers.
The table belongs in the framework: `turul-rpc` has no field for it, and its handlers run unchanged on any runtime.

Classify each member of a batch by itself, and spawn each with its own class. `handle_batch` runs a whole batch in the
caller's task, so it can have only one.

## Serving over HTTP

[`rpc-over-http`](../examples/src/bin/rpc-over-http.rs) puts the service behind `POST /rpc`:

| Body | Answer |
|---|---|
| A request, or a batch with at least one | `200`, `application/json` |
| Notifications alone | `202`, empty |
| A request for a streaming method | `200`, `text/event-stream`, one frame to an event |
| Not JSON, or not JSON-RPC | `200` with a JSON-RPC error |
| Over 1 MiB (the example's own limit) | `413` |
| A stream over `max_streams`, if you set one | `503`, before the handler runs |

It parses the body once with `parse_json_rpc_batch` and decides from the result: stream, answer, or refuse. Do not call
`handle_batch` after looking at a message yourself; it takes the raw body and would parse it again.

Its calls run on the request's scope, `cx.task()`, so a client that leaves cancels them. The example has no
authentication, sessions or TLS. It is a starting point for an application, not an implementation of the MCP or A2A
transport.

## Limitations

- `handle_batch` runs members in turn, passes no session context and discards notification errors.
- `SessionContext` has no cancellation token. A handler learns of cancellation by being dropped.
- No threads for blocking calls. They are the runtime's.
- No limits on body size, batch size, concurrency or time. All four are the caller's.
- A panic in a handler reaches whoever polls the dispatcher. Only a task boundary turns it into an error reply.
- No client: [ADR-004](adr/004-non-goals-for-v0-1.md) leaves out request ids and matching replies to requests.

## Checking this guide

`cargo test --features tokio` in [`examples/`](../examples/README.md) compiles and runs the Rust snippets above, runs
both programs on Turul Native and on Tokio, and checks that `handle_batch` is sequential, that a compute worker keeps
other calls moving, and that blocking calls are bounded and dropped with their request. It needs turul-rt and turul-http
cloned beside this repository, so the main workspace's tests do not include it.
[CI](../.github/workflows/examples.yml) runs it for every pull request, on each backend, against pinned revisions of
both.
