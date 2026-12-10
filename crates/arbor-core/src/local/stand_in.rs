//! A pretend model server for tests. It speaks chat completions as the real ones do, says what
//! it was told to say, one turn for each time it is asked, and remembers what it was asked.

use std::collections::VecDeque;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Value, json};
use tokio::task::JoinHandle;

use super::chat::Endpoint;

/// What the server answers with, one for each request it gets.
pub(crate) enum Turn {
    /// A stream of events, each what one `data:` line carries.
    Stream(Vec<Value>),
    /// The whole answer at once, though a stream was asked for.
    Whole(Value),
    /// A refusal: the status, and what it says.
    Fails(u16, String),
    /// Nothing, ever: the request is left hanging.
    Hangs,
}

impl Turn {
    pub fn says(text: &str) -> Self {
        Self::Stream(vec![
            delta(json!({ "role": "assistant", "content": text })),
            finished("stop"),
            usage(40, 12),
        ])
    }

    pub fn thinks_then_says(thought: &str, text: &str) -> Self {
        Self::Stream(vec![
            delta(json!({ "role": "assistant", "reasoning_content": thought })),
            delta(json!({ "content": text })),
            finished("stop"),
            usage(40, 12),
        ])
    }

    /// Calls for tools, each by name and with arguments, saying `text` first if there is any.
    pub fn calls_saying(text: &str, calls: &[(&str, Value)]) -> Self {
        let calls: Vec<Value> = calls
            .iter()
            .enumerate()
            .map(|(index, (name, arguments))| {
                json!({
                    "index": index,
                    "id": format!("call_{name}_{index}"),
                    "type": "function",
                    "function": { "name": name, "arguments": arguments.to_string() },
                })
            })
            .collect();
        let mut said = json!({ "role": "assistant", "tool_calls": calls });
        if !text.is_empty() {
            said["content"] = text.into();
        }
        Self::Stream(vec![delta(said), finished("tool_calls"), usage(60, 20)])
    }

    pub fn calls(calls: &[(&str, Value)]) -> Self {
        Self::calls_saying("", calls)
    }

    /// One call whose arguments are written exactly as given, sound or not.
    pub fn calls_badly(name: &str, arguments: &str) -> Self {
        Self::Stream(vec![
            delta(json!({ "tool_calls": [{
                "index": 0, "id": "call_bad", "type": "function",
                "function": { "name": name, "arguments": arguments },
            }] })),
            finished("tool_calls"),
        ])
    }
}

fn delta(delta: Value) -> Value {
    json!({ "choices": [{ "index": 0, "delta": delta }] })
}

fn finished(why: &str) -> Value {
    json!({ "choices": [{ "index": 0, "delta": {}, "finish_reason": why }] })
}

fn usage(read: u64, written: u64) -> Value {
    json!({ "choices": [], "usage": { "prompt_tokens": read, "completion_tokens": written } })
}

struct Inner {
    turns: Mutex<VecDeque<Turn>>,
    asked: Mutex<Vec<Value>>,
    keys: Mutex<Vec<String>>,
}

pub(crate) struct StandIn {
    /// Where it takes chat completions from, up to and including the version.
    pub url: String,
    inner: Arc<Inner>,
    task: JoinHandle<()>,
}

impl StandIn {
    /// The one model it has, with the key it is always given.
    pub fn endpoint(&self) -> Endpoint {
        Endpoint {
            url: self.url.clone(),
            model: "stand-in".into(),
            key: Some("s3cret".into()),
            at_once: 1,
        }
    }

    /// Every request it has had, as it was sent.
    pub fn asked(&self) -> Vec<Value> {
        self.inner.asked.lock().unwrap().clone()
    }

    /// What each request presented to be let in.
    pub fn keys(&self) -> Vec<String> {
        self.inner.keys.lock().unwrap().clone()
    }

    /// How many of its turns it has not been asked for yet.
    pub fn left(&self) -> usize {
        self.inner.turns.lock().unwrap().len()
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Start a server that answers with `turns` in order. Must be called within a Tokio runtime.
pub(crate) fn serve(turns: Vec<Turn>) -> StandIn {
    let listener = std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let listener = tokio::net::TcpListener::from_std(listener).unwrap();
    let inner = Arc::new(Inner {
        turns: Mutex::new(turns.into()),
        asked: Mutex::default(),
        keys: Mutex::default(),
    });
    let router = Router::new()
        .route("/v1/chat/completions", post(chat))
        .route("/v1/models", get(models))
        .with_state(inner.clone());
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    StandIn { url, inner, task }
}

async fn models() -> Response {
    axum::Json(json!({
        "object": "list",
        "data": [{ "id": "stand-in", "object": "model", "owned_by": "stand-in" }],
    }))
    .into_response()
}

async fn chat(State(inner): State<Arc<Inner>>, headers: HeaderMap, body: Bytes) -> Response {
    let key = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    inner.keys.lock().unwrap().push(key.to_owned());
    let asked = serde_json::from_slice(&body).unwrap_or(Value::Null);
    inner.asked.lock().unwrap().push(asked);
    let turn = inner.turns.lock().unwrap().pop_front();
    match turn {
        Some(Turn::Stream(events)) => {
            let mut stream = String::new();
            for event in events {
                stream.push_str(&format!("data: {event}\n\n"));
            }
            stream.push_str("data: [DONE]\n\n");
            ([(header::CONTENT_TYPE, "text/event-stream")], stream).into_response()
        }
        Some(Turn::Whole(answer)) => axum::Json(answer).into_response(),
        Some(Turn::Fails(status, said)) => {
            (StatusCode::from_u16(status).unwrap(), said).into_response()
        }
        Some(Turn::Hangs) => std::future::pending().await,
        None => (
            StatusCode::INTERNAL_SERVER_ERROR,
            r#"{"error":{"message":"The stand-in was asked more often than it was told what to say."}}"#,
        )
            .into_response(),
    }
}
