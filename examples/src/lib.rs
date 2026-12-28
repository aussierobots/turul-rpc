//! The service the example programs share: a few handlers, and [`Rpc`], the thin layer a framework would put between
//! `turul-rpc` and a runtime. Handlers and callers never name a task class unless a method computes.

use std::collections::HashMap;
use std::future::{pending, poll_fn};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::Poll;

use async_trait::async_trait;
use futures::{Stream, stream};
use serde::Deserialize;
use serde_json::{Value, json};
use turul_rpc::JsonRpcMessage;
use turul_rpc::batch::BatchOrSingle;
use turul_rpc::prelude::*;
use turul_rt::prelude::*;
use turul_rt::{SpawnBlockingError, TaskBuilder, TaskClass};

#[cfg(doctest)]
#[doc = include_str!("../../docs/workloads.md")]
struct Guide;

/// Members of a batch that [`Rpc::answer`] accepts. This limits the size of one batch, not how many calls run: every
/// member of an accepted batch starts at once, and several batches add up. `turul-rpc` itself sets neither limit.
pub const MAX_BATCH: usize = 32;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("{0}")]
    InvalidParams(&'static str),
    #[error("method not found: {0}")]
    MethodNotFound(String),
    #[error("busy, try again")]
    Busy,
    #[error("not available on this server")]
    Unavailable,
    #[error("a blocking call could not be started")]
    NotStarted(#[source] SpawnBlockingError),
    #[error("the driver failed")]
    Driver,
}

impl ToJsonRpcError for AppError {
    fn to_error_object(&self) -> JsonRpcErrorObject {
        match self {
            Self::InvalidParams(message) => JsonRpcErrorObject::invalid_params(message),
            Self::MethodNotFound(method) => JsonRpcErrorObject::method_not_found(method),
            Self::Busy => JsonRpcErrorObject::server_error(-32001, &self.to_string(), None),
            Self::Unavailable => JsonRpcErrorObject::server_error(-32002, &self.to_string(), None),
            Self::NotStarted(_) | Self::Driver => JsonRpcErrorObject::internal_error(None),
        }
    }
}

impl From<SpawnBlockingError> for AppError {
    fn from(refused: SpawnBlockingError) -> Self {
        match refused {
            // The only one that a client can expect to pass.
            SpawnBlockingError::Full { .. } => Self::Busy,
            // This backend never will, so trying again is no use.
            SpawnBlockingError::Unsupported => Self::Unavailable,
            // The system has no thread to give. That is the server's to look into.
            refused => Self::NotStarted(refused),
        }
    }
}

/// The error of a dispatcher with [`typed`] functions on it: theirs, or that a call did not fit one.
type Failure = TypedError<AppError>;

/// What the handlers have done, so that a program can check it.
#[derive(Default)]
pub struct Activity {
    running: AtomicUsize,
    peak: AtomicUsize,
    logged: AtomicUsize,
    blocked: AtomicUsize,
}

impl Activity {
    pub fn running(&self) -> usize {
        self.running.load(Ordering::SeqCst)
    }

    /// The most calls that were running at once since this was last asked.
    pub fn take_peak(&self) -> usize {
        self.peak.swap(0, Ordering::SeqCst)
    }

    pub fn logged(&self) -> usize {
        self.logged.load(Ordering::SeqCst)
    }

    /// Blocking jobs that got a thread.
    pub fn blocked(&self) -> usize {
        self.blocked.load(Ordering::SeqCst)
    }

    fn enter(self: &Arc<Self>) -> Running {
        let running = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(running, Ordering::SeqCst);
        Running(Arc::clone(self))
    }
}

/// Counts a call as running until it is dropped, whether the call finished or was cancelled.
struct Running(Arc<Activity>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.running.fetch_sub(1, Ordering::SeqCst);
    }
}

#[derive(Deserialize)]
struct Key {
    key: u64,
}

/// Waits on something else. The sleep stands in for a database or an upstream service.
async fn lookup(activity: Arc<Activity>, Key { key }: Key) -> Result<Value, AppError> {
    let _running = activity.enter();
    let runtime = RuntimeHandle::current();
    runtime
        .sleep_until(runtime.now() + Duration::from_millis(50))
        .await;
    Ok(json!({ "key": key, "value": key * 10 }))
}

/// Blocks a thread, as a synchronous driver does. The runtime keeps threads for that and limits them, so a call beyond
/// the limits is refused at once.
async fn record(activity: Arc<Activity>, Key { key }: Key) -> Result<Value, AppError> {
    let _running = activity.enter();
    // Dropped with this call. A job still waiting for a thread is dropped with it; one that has started runs on.
    let call = RuntimeHandle::current().scope();
    let job = call.spawn_blocking(move || {
        activity.blocked.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(20));
        key * 10
    });
    let value = job
        .map_err(AppError::from)?
        .await
        .map_err(|_| AppError::Driver)?;
    Ok(json!({ "key": key, "value": value }))
}

/// Never answers, so that it can only be cancelled.
async fn wait(activity: Arc<Activity>) -> Result<(), AppError> {
    let _running = activity.enter();
    pending().await
}

#[derive(Deserialize)]
struct Below {
    below: u64,
}

/// Computes. It gives its thread back every so often, which is also where it can be cancelled.
async fn primes(Below { below }: Below) -> Result<Value, AppError> {
    if below > 1_000_000 {
        return Err(AppError::InvalidParams("`below` is at most 1000000"));
    }
    let mut count = 0;
    for n in 2..below {
        if (2..).take_while(|d| d * d <= n).all(|d| n % d != 0) {
            count += 1;
        }
        if n % 4096 == 0 {
            yield_now().await;
        }
    }
    Ok(json!({ "count": count }))
}

/// What a client asks to learn whether the server is alive.
async fn status(activity: Arc<Activity>) -> Result<Value, AppError> {
    Ok(json!({ "running": activity.running() }))
}

/// Lets the runtime run something else, or drop this task if it has been cancelled.
pub async fn yield_now() {
    let mut yielded = false;
    poll_fn(|cx| {
        if yielded {
            return Poll::Ready(());
        }
        yielded = true;
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
}

/// Takes notifications, which have no reply. A function would not be called for them, so this implements the trait.
struct Log(Arc<Activity>);

#[async_trait]
impl JsonRpcHandler for Log {
    type Error = Failure;

    async fn handle(
        &self,
        method: &str,
        _params: Option<RequestParams>,
        _session: Option<SessionContext>,
    ) -> Result<Value, Failure> {
        Err(AppError::MethodNotFound(method.to_owned()).into())
    }

    async fn handle_notification(
        &self,
        _method: &str,
        _params: Option<RequestParams>,
        _session: Option<SessionContext>,
    ) -> Result<(), Failure> {
        self.0.logged.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// Sends a notification for each step, then the one response the request is owed.
struct Countdown;

#[async_trait]
impl StreamingJsonRpcHandler for Countdown {
    type Error = AppError;

    async fn handle_streaming(
        &self,
        _method: &str,
        params: Option<RequestParams>,
        _session: Option<SessionContext>,
        request_id: RequestId,
    ) -> Pin<Box<dyn Stream<Item = Result<JsonRpcFrame, AppError>> + Send>> {
        let from = params
            .as_ref()
            .and_then(|params| params.get("from")?.as_u64());
        let Some(from) = from else {
            return Box::pin(stream::iter([Err(AppError::InvalidParams("`from`"))]));
        };
        let steps = stream::unfold(from, |left| async move {
            let next = left.checked_sub(1)?;
            let runtime = RuntimeHandle::current();
            runtime
                .sleep_until(runtime.now() + Duration::from_millis(10))
                .await;
            let step = JsonRpcFrame::Notification {
                method: "countdown/step".to_owned(),
                params: Some(json!({ "left": left })),
            };
            Some((Ok(step), next))
        });
        let last = stream::iter([Ok(JsonRpcFrame::FinalResult {
            request_id,
            result: json!("liftoff"),
        })]);
        Box::pin(futures::StreamExt::chain(steps, last))
    }
}

/// `turul-rpc`'s dispatchers, and what is known about each method.
pub struct Rpc {
    methods: JsonRpcDispatcher<Failure>,
    streams: StreamingJsonRpcDispatcher<AppError>,
    streaming: Vec<&'static str>,
    /// Only what is not ordinary. A method that is not here is [`TaskClass::User`].
    classes: HashMap<&'static str, TaskClass>,
}

impl Rpc {
    /// The example service. A real framework would fill the table from its own protocol and from registrations.
    pub fn new(activity: &Arc<Activity>) -> Arc<Self> {
        let mut rpc = Self {
            methods: JsonRpcDispatcher::new(),
            streams: StreamingJsonRpcDispatcher::new(),
            streaming: Vec::new(),
            classes: HashMap::new(),
        };
        // The protocol's own operation: the framework knows what it is.
        let state = Arc::clone(activity);
        rpc.method("status", typed(move |()| status(Arc::clone(&state))));
        rpc.classes.insert("status", TaskClass::Control);
        // An application's ordinary methods say nothing about scheduling.
        let state = Arc::clone(activity);
        rpc.method("lookup", typed(move |key| lookup(Arc::clone(&state), key)));
        let state = Arc::clone(activity);
        rpc.method("record", typed(move |key| record(Arc::clone(&state), key)));
        let state = Arc::clone(activity);
        rpc.method("wait", typed(move |()| wait(Arc::clone(&state))));
        rpc.method("log", Log(Arc::clone(activity)));
        // One that computes says so once, where it is registered.
        rpc.computing_method("primes", typed(primes));
        rpc.streams
            .register_streaming_method("countdown".to_owned(), Countdown);
        rpc.streaming.push("countdown");
        Arc::new(rpc)
    }

    fn method(
        &mut self,
        name: &'static str,
        handler: impl JsonRpcHandler<Error = Failure> + 'static,
    ) {
        self.methods.register_method(name.to_owned(), handler);
    }

    fn computing_method(
        &mut self,
        name: &'static str,
        handler: impl JsonRpcHandler<Error = Failure> + 'static,
    ) {
        self.method(name, handler);
        // What the framework says of its own operations stands.
        self.classes.entry(name).or_insert(TaskClass::Cpu);
    }

    pub fn class_of(&self, method: &str) -> TaskClass {
        self.classes.get(method).copied().unwrap_or_default()
    }

    /// Starts one message on `task`, which carries its owner: a scope's `task()`, or an HTTP request's.
    pub fn start(self: &Arc<Self>, task: TaskBuilder<'_>, message: JsonRpcMessage) -> Call {
        let rpc = Arc::clone(self);
        match message {
            JsonRpcMessage::Request(request) => Call {
                id: Some(request.id.clone()),
                task: task
                    .class(self.class_of(&request.method))
                    .spawn(async move { Some(rpc.methods.handle_request(request).await) }),
            },
            JsonRpcMessage::Notification(notification) => Call {
                id: None,
                task: task
                    .class(self.class_of(&notification.method))
                    .spawn(async move {
                        // The sender cannot be told, so the server keeps the error for itself.
                        if let Err(error) = rpc.methods.handle_notification(notification).await {
                            eprintln!("notification failed: {error}");
                        }
                        None
                    }),
            },
        }
    }

    /// Answers a parsed body, one message or a batch, running a batch's members at once. `None` means there is nothing
    /// to send back. Every call is spawned with `task`, so its owner cancels them all.
    pub async fn answer<'a>(
        self: &Arc<Self>,
        task: impl Fn() -> TaskBuilder<'a>,
        body: BatchOrSingle,
    ) -> Option<String> {
        let start = |message| match message {
            Ok(message) => Started::Call(self.start(task(), message)),
            Err(error) => Started::Malformed(error),
        };
        match body {
            BatchOrSingle::Single(message) => {
                let response = start(message).response().await?;
                serde_json::to_string(&response).ok()
            }
            BatchOrSingle::EmptyBatch => {
                serde_json::to_string(&JsonRpcError::invalid_request(None)).ok()
            }
            BatchOrSingle::Batch(messages) if messages.len() > MAX_BATCH => {
                let error = JsonRpcErrorObject::invalid_request(Some(json!("batch too large")));
                serde_json::to_string(&JsonRpcError::new(None, error)).ok()
            }
            BatchOrSingle::Batch(messages) => {
                // Collected first: every member is running before any is waited for.
                let started: Vec<_> = messages.into_iter().map(start).collect();
                let mut responses = Vec::new();
                for one in started {
                    responses.extend(one.response().await);
                }
                if responses.is_empty() {
                    return None;
                }
                serde_json::to_string(&responses).ok()
            }
        }
    }

    pub fn streams(&self, method: &str) -> bool {
        self.streaming.contains(&method)
    }

    /// The frames that answer a request. Dropping the stream cancels the call.
    pub async fn stream(
        &self,
        request: JsonRpcRequest,
    ) -> Pin<Box<dyn Stream<Item = JsonRpcFrame> + Send>> {
        let session = SessionContext::new("");
        self.streams
            .handle_request_streaming(request, session)
            .await
    }
}

/// A message being handled. Dropping it leaves the call running; the owner of its task is what cancels it.
pub struct Call {
    id: Option<RequestId>,
    task: JoinHandle<Option<JsonRpcResponse>>,
}

impl Call {
    /// The response, or `None` for a notification. A request whose handler panicked or was cancelled is still answered.
    pub async fn response(self) -> Option<JsonRpcResponse> {
        let failed = match self.task.await {
            Ok(response) => return response,
            Err(error) if error.is_cancelled() => {
                JsonRpcErrorObject::server_error(-32000, "cancelled", None)
            }
            Err(_) => JsonRpcErrorObject::internal_error(None),
        };
        let id = self.id?;
        Some(JsonRpcResponse::error(JsonRpcError::new(Some(id), failed)))
    }
}

enum Started {
    Call(Call),
    Malformed(JsonRpcError),
}

impl Started {
    async fn response(self) -> Option<JsonRpcResponse> {
        match self {
            Self::Call(call) => call.response().await,
            Self::Malformed(error) => Some(JsonRpcResponse::error(error)),
        }
    }
}
