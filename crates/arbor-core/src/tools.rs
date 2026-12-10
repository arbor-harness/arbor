//! Tools the application offers its agents, served over HTTP in the Model Context Protocol.
//!
//! This is only the wire: it checks who is calling, speaks the protocol, and hands each tool call
//! to whoever asked for the server. What the tools do is decided there.
//!
//! An agent that can call these tools can read what other sessions know, so the server listens
//! on the loopback address only, every request must carry a token the application handed to one
//! of its own agents, and requests from web pages are refused outright.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

/// Protocol revisions this server has been checked against, newest first.
const PROTOCOL_VERSIONS: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

#[derive(Debug, Clone)]
pub(crate) struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    /// JSON Schema of the arguments.
    pub input: Value,
}

/// One call to a tool, waiting for its answer.
#[derive(Debug)]
pub(crate) struct ToolCall<Caller> {
    pub caller: Caller,
    pub name: String,
    pub arguments: Value,
    pub reply: oneshot::Sender<ToolReply>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolReply {
    pub text: String,
    pub is_error: bool,
    /// A picture given with the words: a PNG file, in base64.
    pub picture: Option<String>,
}

impl ToolReply {
    pub fn ok(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: false,
            picture: None,
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            is_error: true,
            picture: None,
        }
    }

    /// What a tool says, with a picture for the agent to look at.
    #[cfg_attr(not(any(feature = "computer", test)), allow(dead_code))]
    pub fn shown(text: impl Into<String>, png: &[u8]) -> Self {
        Self {
            picture: Some(crate::oauth::base64(png, crate::oauth::STANDARD)),
            ..Self::ok(text)
        }
    }
}

/// Who may call, by token. Shared with whoever hands the tokens out.
pub(crate) type Callers<Caller> = Arc<Mutex<HashMap<String, Caller>>>;

struct Server<Caller> {
    tools: Vec<ToolSpec>,
    /// Whether a caller is offered the tool of a name: one it is not is not listed for it.
    offered: fn(&Caller, &str) -> bool,
    callers: Callers<Caller>,
    calls: mpsc::UnboundedSender<ToolCall<Caller>>,
}

/// Start serving `tools` on the loopback address, at `port` or with 0 at any free one. Each
/// caller is listed those `offered` says are for it. Returns the URL callers should be given
/// and the task doing the serving. Must be called within a Tokio runtime.
pub(crate) fn serve<Caller>(
    port: u16,
    tools: Vec<ToolSpec>,
    offered: fn(&Caller, &str) -> bool,
    callers: Callers<Caller>,
    calls: mpsc::UnboundedSender<ToolCall<Caller>>,
) -> std::io::Result<(String, JoinHandle<()>)>
where
    Caller: Clone + Send + Sync + 'static,
{
    let listener = std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port)))?;
    listener.set_nonblocking(true)?;
    let url = format!("http://{}/mcp", listener.local_addr()?);
    let listener = tokio::net::TcpListener::from_std(listener)?;
    let server = Arc::new(Server {
        tools,
        offered,
        callers,
        calls,
    });
    // GET would open a stream for server-initiated messages, which this server never sends.
    let router = Router::new()
        .route("/mcp", post(handle::<Caller>))
        .with_state(server);
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Ok((url, task))
}

async fn handle<Caller>(
    State(server): State<Arc<Server<Caller>>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response
where
    Caller: Clone + Send + Sync + 'static,
{
    // Browsers name the page a request comes from; an agent's CLI never does. Refusing these
    // keeps any website from reaching the tools, whatever it knows or guesses.
    if headers.contains_key(header::ORIGIN) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let token = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    let caller = token.and_then(|token| {
        let callers = server.callers.lock().unwrap_or_else(|e| e.into_inner());
        callers.get(token).cloned()
    });
    let Some(caller) = caller else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Ok(request) = serde_json::from_slice::<Value>(&body) else {
        return rpc_error(Value::Null, -32700, "Parse error");
    };
    // No id means a notification: nothing to answer.
    let Some(id) = request.get("id").filter(|id| !id.is_null()).cloned() else {
        return StatusCode::ACCEPTED.into_response();
    };
    let params = &request["params"];
    let result = match request["method"].as_str().unwrap_or_default() {
        "initialize" => {
            // Speak the client's revision when it is one of ours, else offer our newest.
            let wanted = params["protocolVersion"].as_str().unwrap_or_default();
            let version = PROTOCOL_VERSIONS
                .iter()
                .find(|known| **known == wanted)
                .unwrap_or(&PROTOCOL_VERSIONS[0]);
            json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "arbor", "version": env!("CARGO_PKG_VERSION") },
            })
        }
        "ping" => json!({}),
        "tools/list" => json!({
            "tools": server.tools.iter().filter(|tool| (server.offered)(&caller, tool.name)).map(|tool| json!({
                "name": tool.name,
                "description": tool.description,
                "inputSchema": tool.input,
            })).collect::<Vec<_>>(),
        }),
        "tools/call" => {
            let (reply, answer) = oneshot::channel();
            let call = ToolCall {
                caller,
                name: params["name"].as_str().unwrap_or_default().to_owned(),
                arguments: params["arguments"].clone(),
                reply,
            };
            let answer = match server.calls.send(call) {
                Ok(()) => answer.await.ok(),
                Err(_) => None,
            };
            // A tool that fails still answers: the agent should read why, not see a transport error.
            let answer = answer.unwrap_or_else(|| ToolReply::error("Arbor is shutting down."));
            let mut content = vec![json!({ "type": "text", "text": answer.text })];
            if let Some(picture) = answer.picture {
                content.push(json!({ "type": "image", "data": picture, "mimeType": "image/png" }));
            }
            json!({ "content": content, "isError": answer.is_error })
        }
        _ => return rpc_error(id, -32601, "Method not found"),
    };
    axum::Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
}

fn rpc_error(id: Value, code: i64, message: &str) -> Response {
    axum::Json(json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    }))
    .into_response()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A bare HTTP POST, enough to speak to the server without a client library.
    pub(crate) async fn post(url: &str, headers: &[(&str, &str)], body: &Value) -> (u16, Value) {
        let (address, path) = url
            .strip_prefix("http://")
            .and_then(|rest| rest.split_once('/'))
            .unwrap();
        let body = body.to_string();
        let mut request = format!(
            "POST /{path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        );
        for (name, value) in headers {
            request.push_str(&format!("{name}: {value}\r\n"));
        }
        request.push_str("\r\n");
        request.push_str(&body);

        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).await.unwrap();
        let status = response.split(' ').nth(1).unwrap().parse().unwrap();
        let payload = response.split("\r\n\r\n").nth(1).unwrap_or_default();
        (status, serde_json::from_str(payload).unwrap_or(Value::Null))
    }

    /// A server with one tool that says who called it and with what.
    fn echo_server() -> String {
        let callers: Callers<&'static str> = Arc::default();
        callers.lock().unwrap().insert("good-token".into(), "alice");
        let (calls, mut inbox) = mpsc::unbounded_channel::<ToolCall<&'static str>>();
        tokio::spawn(async move {
            while let Some(call) = inbox.recv().await {
                let reply = match call.name.as_str() {
                    "echo" => {
                        ToolReply::ok(format!("{} said {}", call.caller, call.arguments["text"]))
                    }
                    "look" => ToolReply::shown("A picture.", b"png"),
                    other => ToolReply::error(format!("no tool named {other}")),
                };
                let _ = call.reply.send(reply);
            }
        });
        let tools = vec![ToolSpec {
            name: "echo",
            description: "Says it back.",
            input: json!({ "type": "object" }),
        }];
        serve(0, tools, |_, _| true, callers, calls).unwrap().0
    }

    const AUTH: (&str, &str) = ("Authorization", "Bearer good-token");

    #[tokio::test]
    async fn a_client_can_connect_list_and_call() {
        let url = echo_server();
        assert!(url.starts_with("http://127.0.0.1:"), "{url}");

        let (status, hello) = post(
            &url,
            &[AUTH],
            &json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": { "protocolVersion": "2025-06-18" } }),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(hello["result"]["protocolVersion"], "2025-06-18");
        assert!(hello["result"]["capabilities"]["tools"].is_object());

        // A revision from the future is answered with the newest one this server knows.
        let (_, hello) = post(
            &url,
            &[AUTH],
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2099-01-01" } }),
        )
        .await;
        assert_eq!(hello["result"]["protocolVersion"], PROTOCOL_VERSIONS[0]);

        let (status, _) = post(
            &url,
            &[AUTH],
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        )
        .await;
        assert_eq!(status, 202);

        let (_, listed) = post(
            &url,
            &[AUTH],
            &json!({ "jsonrpc": "2.0", "id": "two", "method": "tools/list" }),
        )
        .await;
        assert_eq!(listed["id"], "two", "ids are echoed whatever their type");
        assert_eq!(listed["result"]["tools"][0]["name"], "echo");

        let call = |name: &str| {
            json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/call",
                    "params": { "name": name, "arguments": { "text": "hi" } } })
        };
        let (_, called) = post(&url, &[AUTH], &call("echo")).await;
        assert_eq!(called["result"]["isError"], false);
        assert_eq!(called["result"]["content"][0]["text"], "alice said \"hi\"");

        // A picture is given after the words, as the protocol has images.
        let (_, shown) = post(&url, &[AUTH], &call("look")).await;
        assert_eq!(shown["result"]["content"][0]["text"], "A picture.");
        assert_eq!(
            shown["result"]["content"][1],
            json!({ "type": "image", "data": "cG5n", "mimeType": "image/png" })
        );

        let (_, failed) = post(&url, &[AUTH], &call("nope")).await;
        assert_eq!(failed["result"]["isError"], true);

        // A method from a newer protocol gets a proper "not found", which is how a client
        // learns to fall back.
        let (status, unknown) = post(
            &url,
            &[AUTH],
            &json!({ "jsonrpc": "2.0", "id": 4, "method": "server/discover" }),
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(unknown["error"]["code"], -32601);
    }

    #[tokio::test]
    async fn callers_without_a_known_token_and_web_pages_are_refused() {
        let url = echo_server();
        let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });

        assert_eq!(post(&url, &[], &list).await.0, 401);
        assert_eq!(
            post(&url, &[("Authorization", "Bearer wrong")], &list)
                .await
                .0,
            401
        );
        assert_eq!(
            post(&url, &[("Authorization", "good-token")], &list)
                .await
                .0,
            401
        );
        // Even with a good token, a request that comes from a web page is turned away.
        assert_eq!(
            post(&url, &[AUTH, ("Origin", "http://evil.example")], &list)
                .await
                .0,
            403
        );
        assert_eq!(post(&url, &[AUTH], &list).await.0, 200);
    }
}
