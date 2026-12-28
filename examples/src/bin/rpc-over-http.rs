//! `turul-rpc` behind `POST /rpc` on turul-http. A reply is JSON, or server-sent events for a method that streams.
//! With an address it serves until interrupted; without one it calls itself and exits.

use std::future::poll_fn;
use std::pin::Pin;
use std::sync::Arc;

use futures::StreamExt;
use http_body::Body as _;
use serde_json::{Value, json};
use turul_http::hyper::{Client, Server};
use turul_http::prelude::*;
use turul_rpc::{JsonRpcMessage, JsonRpcRequest};
use turul_rpc_examples::{Activity, Rpc};
use turul_rpc_jsonrpc::batch::{BatchOrSingle, parse_json_rpc_batch};
use turul_rt::prelude::*;
use turul_sse::{Decoder, Event, EventStream, Item, StreamConfig};

const MAX_BODY: usize = 1 << 20;

async fn serve(rpc: Arc<Rpc>, request: Request<Body>, cx: HttpRequestContext) -> Response<Body> {
    if request.uri().path() != "/rpc" {
        return status(StatusCode::NOT_FOUND);
    }
    if request.method() != Method::POST {
        return status(StatusCode::METHOD_NOT_ALLOWED);
    }
    let body = match request.into_body().collect(MAX_BODY).await {
        Ok(body) => body,
        Err(BodyError::TooLarge { .. }) => return status(StatusCode::PAYLOAD_TOO_LARGE),
        Err(_) => return status(StatusCode::BAD_REQUEST),
    };
    // Bytes that are not UTF-8 are not JSON either, so the parser answers them.
    let body = String::from_utf8_lossy(&body);

    // Parsed once: what the message is decides how it is answered.
    match parse_json_rpc_batch(&body) {
        BatchOrSingle::Single(Ok(JsonRpcMessage::Request(request)))
            if rpc.streams(&request.method) =>
        {
            stream(rpc, request, &cx)
        }
        body => match rpc.answer(|| cx.task(), body).await {
            Some(reply) => typed(Body::from(reply), "application/json"),
            None => status(StatusCode::ACCEPTED),
        },
    }
}

fn stream(rpc: Arc<Rpc>, request: JsonRpcRequest, cx: &HttpRequestContext) -> Response<Body> {
    // Asked before the handler does anything.
    if cx.reserve_stream().is_err() {
        return status(StatusCode::SERVICE_UNAVAILABLE);
    }
    let (events, body) = EventStream::channel(StreamConfig::default(), cx.shutdown());
    // The request owns this task. When the client leaves, the task and the handler's stream are dropped.
    cx.spawn(async move {
        let mut frames = rpc.stream(request).await;
        while let Some(frame) = frames.next().await {
            let event = Event {
                data: frame.to_json().to_string(),
                ..Event::default()
            };
            if events.send(&event).await.is_err() {
                return;
            }
        }
    });
    typed(body, "text/event-stream")
}

fn status(code: StatusCode) -> Response<Body> {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = code;
    response
}

fn typed(body: Body, content_type: &'static str) -> Response<Body> {
    let mut response = Response::new(body);
    let value = turul_http::http::HeaderValue::from_static(content_type);
    response.headers_mut().insert("content-type", value);
    response
}

#[turul_rt::main(compute_workers = 1)]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let address = std::env::args().nth(1);
    let listener = TcpListener::bind(address.as_deref().unwrap_or("127.0.0.1:0").parse()?).await?;
    let activity = Arc::<Activity>::default();
    let rpc = Rpc::new(&activity);
    let mut server = Server::builder()
        .listener(listener)
        .handler(move |request: Request<Body>, cx: HttpRequestContext| {
            serve(Arc::clone(&rpc), request, cx)
        })
        .build()?;
    if address.is_some() {
        println!("serving http://{}/rpc", server.local_addr());
        return Err(server.failed().await.into());
    }

    let client = Client::builder()
        .connector(TcpConnector::new(Net::current()?))
        .build()?;
    let uri: Uri = format!("http://{}/rpc", server.local_addr()).parse()?;
    let post = async |body: Value, options: SendOptions| {
        let request = Request::post(uri.clone())
            .body(Body::from(body.to_string()))
            .expect("a valid request");
        client.send(request, options).await
    };

    let call =
        json!({ "jsonrpc": "2.0", "id": 1, "method": "primes", "params": { "below": 1000 } });
    let response = post(call, SendOptions::default()).await?;
    assert_eq!(response.status(), StatusCode::OK);
    let reply: Value = serde_json::from_slice(&response.into_body().collect(MAX_BODY).await?)?;
    println!("unary: {reply}");
    assert_eq!(reply["result"]["count"], 168);

    let note = json!({ "jsonrpc": "2.0", "method": "log" });
    let response = post(note.clone(), SendOptions::default()).await?;
    println!("notification: {}", response.status());
    assert_eq!(response.status(), StatusCode::ACCEPTED);
    response.into_body().collect(MAX_BODY).await?;
    assert_eq!(activity.logged(), 1);

    let lookup =
        |id| json!({ "jsonrpc": "2.0", "id": id, "method": "lookup", "params": { "key": id } });
    activity.take_peak();
    let response = post(json!([lookup(1), lookup(2), note]), SendOptions::default()).await?;
    let replies: Vec<Value> =
        serde_json::from_slice(&response.into_body().collect(MAX_BODY).await?)?;
    println!("batch: {} replies", replies.len());
    assert_eq!((replies.len(), activity.take_peak()), (2, 2));

    let call = json!({ "jsonrpc": "2.0", "id": 2, "method": "countdown", "params": { "from": 3 } });
    let mut body = post(call, SendOptions::default()).await?.into_body();
    let mut decoder = Decoder::new();
    let mut frames = Vec::<Value>::new();
    while let Some(frame) = poll_fn(|cx| Pin::new(&mut body).poll_frame(cx)).await {
        let Ok(data) = frame?.into_data() else {
            continue;
        };
        for item in decoder.push(data)? {
            if let Item::Event(event) = item {
                println!("event: {}", event.data);
                frames.push(serde_json::from_str(&event.data)?);
            }
        }
    }
    assert_eq!(frames.len(), 4);
    assert_eq!(frames[3]["result"], "liftoff");

    // The client gives up, which closes the connection, which cancels the handler.
    let runtime = RuntimeHandle::current();
    let deadline = SendOptions {
        deadline: Some(runtime.now() + Duration::from_millis(100)),
        cancel: None,
    };
    let call = json!({ "jsonrpc": "2.0", "id": 3, "method": "wait" });
    let given_up = post(call, deadline).await;
    assert!(matches!(given_up, Err(HttpError::Timeout)));
    assert_eq!(activity.take_peak(), 1, "the handler had started");
    let ended = async {
        while activity.running() > 0 {
            runtime
                .sleep_until(runtime.now() + Duration::from_millis(1))
                .await;
        }
    };
    runtime.timeout(Duration::from_secs(5), ended).await?;
    println!("disconnect: the handler was dropped");

    server.shutdown(Duration::from_secs(1)).await;
    Ok(())
}
