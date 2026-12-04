//! The way agents reach a tool server the person signed in to.
//!
//! A sign-in gives a token that runs out, often within the hour, and an agent can be at work
//! for longer than that. A CLI handed the token when its agent starts would be left holding a
//! dead one. So no CLI is handed it: each is given an address on this machine instead, and
//! what it sends there is passed on to the server with the token of the moment, renewed when it
//! has to be. One sign-in serves the agents of every CLI, and the token never leaves the
//! application.
//!
//! Like the application's own tools, this listens on the loopback address only, every request
//! must carry a token the application handed to its own agents, and requests from web pages
//! are refused outright.

use std::collections::HashMap;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderName, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use reqwest::Client;
use tokio::task::JoinHandle;

use crate::oauth::{self, Grant, Refused};

/// A server agents reach through here.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Upstream {
    /// What the person called it, for saying what went wrong.
    pub name: String,
    pub url: String,
    /// Sent with every call besides the token, as (name, value).
    pub headers: Vec<(String, String)>,
    pub grant: Grant,
}

/// What the relay has to tell whoever keeps the sign-ins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Told {
    /// A token was renewed: this is what to keep now.
    Renewed { server: u64, grant: Grant },
    /// The sign-in is no longer good, and the person has to sign in again.
    Lapsed { server: u64, why: String },
}

pub(crate) struct Relay {
    http: Client,
    /// Where it listens: `http://127.0.0.1:port`.
    base: String,
    /// What a caller has to present.
    token: String,
    servers: Mutex<HashMap<u64, Arc<Entry>>>,
    tell: Box<dyn Fn(Told) + Send + Sync>,
}

struct Entry {
    name: String,
    url: String,
    headers: Vec<(String, String)>,
    grant: Mutex<Grant>,
    /// Held while a token is renewed: the one it is renewed with can be used once, so two
    /// agents finding the token stale at the same moment must not both try.
    renewing: tokio::sync::Mutex<()>,
}

/// Headers that belong to one connection and are not passed on, in either direction, and the
/// ones that are set afresh for the next leg.
const NOT_PASSED_ON: [&str; 10] = [
    "host",
    "authorization",
    "connection",
    "keep-alive",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "content-length",
];

impl Relay {
    /// Start listening on a free loopback port. `token` is what callers must present, and
    /// `tell` hears of tokens renewed and sign-ins gone. Must be called within a Tokio runtime.
    pub fn serve(
        http: Client,
        token: String,
        tell: impl Fn(Told) + Send + Sync + 'static,
    ) -> std::io::Result<(Arc<Self>, JoinHandle<()>)> {
        let listener = std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
        listener.set_nonblocking(true)?;
        let base = format!("http://{}", listener.local_addr()?);
        let listener = tokio::net::TcpListener::from_std(listener)?;
        let relay = Arc::new(Self {
            http,
            base,
            token,
            servers: Mutex::default(),
            tell: Box::new(tell),
        });
        let router = Router::new()
            .route("/{server}/mcp", any(pass_on))
            .with_state(relay.clone());
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok((relay, task))
    }

    /// Where an agent's CLI reaches the server numbered `server`, and the `Authorization` it
    /// has to send there.
    pub fn door(&self, server: u64) -> (String, String) {
        (
            format!("{}/{server}/mcp", self.base),
            format!("Bearer {}", self.token),
        )
    }

    /// Pass calls for `server` on to `upstream` from now on.
    pub fn set(&self, server: u64, upstream: Upstream) {
        let entry = Arc::new(Entry {
            name: upstream.name,
            url: upstream.url,
            headers: upstream.headers,
            grant: Mutex::new(upstream.grant),
            renewing: tokio::sync::Mutex::default(),
        });
        self.servers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(server, entry);
    }

    /// Pass no more calls on for `server`.
    pub fn forget(&self, server: u64) {
        self.servers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&server);
    }

    /// The sign-in calls for `server` are passed on with, as it now stands.
    pub fn grant(&self, server: u64) -> Option<Grant> {
        let entry = self.entry(server)?;
        let grant = entry
            .grant
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Some(grant.clone())
    }

    fn entry(&self, server: u64) -> Option<Arc<Entry>> {
        self.servers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&server)
            .cloned()
    }

    /// The token to present for `entry`. With `refused`, the token the server has just turned
    /// away: one that is not that one, or failing that a new one. Without, the token there is,
    /// renewed first if it is about to run out.
    async fn token_for(
        &self,
        server: u64,
        entry: &Entry,
        refused: Option<&str>,
    ) -> Result<String, Response> {
        let current = || {
            entry
                .grant
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone()
        };
        let wanting = |grant: &Grant| match refused {
            Some(refused) => grant.access_token == refused,
            None => grant.stale(now_ms()) && grant.refresh_token.is_some(),
        };
        if !wanting(&current()) {
            return Ok(current().access_token);
        }
        let _one_at_a_time = entry.renewing.lock().await;
        // Somebody else may have renewed it while this call waited its turn.
        let grant = current();
        if !wanting(&grant) {
            return Ok(grant.access_token);
        }
        match oauth::renew(&self.http, &grant).await {
            Ok(renewed) => {
                *entry
                    .grant
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner()) = renewed.clone();
                let token = renewed.access_token.clone();
                (self.tell)(Told::Renewed {
                    server,
                    grant: renewed,
                });
                Ok(token)
            }
            Err(Refused::Gone(why)) => {
                self.forget(server);
                (self.tell)(Told::Lapsed {
                    server,
                    why: why.clone(),
                });
                Err(said(
                    StatusCode::UNAUTHORIZED,
                    &format!(
                        "The sign-in to \"{}\" is no longer good: {why} Ask the person to sign \
                         in to it again under MCP servers in Arbor.",
                        entry.name
                    ),
                ))
            }
            // The token there is may yet be taken, when it was only about to run out.
            Err(Refused::Unreachable(_)) if refused.is_none() => Ok(grant.access_token),
            Err(Refused::Unreachable(why)) => Err(said(
                StatusCode::BAD_GATEWAY,
                &format!(
                    "The sign-in to \"{}\" could not be renewed: {why}",
                    entry.name
                ),
            )),
        }
    }
}

/// A refusal of the relay's own, in words an agent can pass on.
fn said(status: StatusCode, why: &str) -> Response {
    (status, why.to_owned()).into_response()
}

async fn pass_on(
    State(relay): State<Arc<Relay>>,
    Path(server): Path<u64>,
    method: Method,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    // Browsers name the page a request comes from; an agent's CLI never does.
    if headers.contains_key(header::ORIGIN) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let presented = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    if presented != Some(relay.token.as_str()) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(entry) = relay.entry(server) else {
        return said(
            StatusCode::UNAUTHORIZED,
            "Nobody is signed in to this server any more. Ask the person to sign in to it again \
             under MCP servers in Arbor.",
        );
    };

    let send = |token: String| {
        let mut request = relay.http.request(method.clone(), &entry.url);
        for (name, value) in &headers {
            if !NOT_PASSED_ON.contains(&name.as_str()) {
                request = request.header(name, value);
            }
        }
        for (name, value) in &entry.headers {
            request = request.header(name, value);
        }
        request
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .body(body.clone())
            .send()
    };
    let unreachable = |error: reqwest::Error| {
        said(
            StatusCode::BAD_GATEWAY,
            &format!(
                "\"{}\" could not be reached{}.",
                entry.name,
                if error.is_timeout() {
                    ": it took too long to answer"
                } else {
                    ""
                }
            ),
        )
    };

    let token = match relay.token_for(server, &entry, None).await {
        Ok(token) => token,
        Err(refusal) => return refusal,
    };
    let mut answer = match send(token.clone()).await {
        Ok(answer) => answer,
        Err(error) => return unreachable(error),
    };
    // Turned away: the token ran out sooner than the service said, or was withdrawn. Once
    // more, with a new one.
    if answer.status() == StatusCode::UNAUTHORIZED {
        let token = match relay.token_for(server, &entry, Some(&token)).await {
            Ok(token) => token,
            Err(refusal) => return refusal,
        };
        answer = match send(token).await {
            Ok(answer) => answer,
            Err(error) => return unreachable(error),
        };
        if answer.status() == StatusCode::UNAUTHORIZED {
            relay.forget(server);
            (relay.tell)(Told::Lapsed {
                server,
                why: "the service no longer takes it.".to_owned(),
            });
            return said(
                StatusCode::UNAUTHORIZED,
                &format!(
                    "The sign-in to \"{}\" is no longer good. Ask the person to sign in to it \
                     again under MCP servers in Arbor.",
                    entry.name
                ),
            );
        }
    }

    let mut response = Response::builder().status(answer.status());
    for (name, value) in answer.headers() {
        // What the server says of signing in is the relay's business, not the CLI's: a CLI
        // told where to sign in would try to, at an address that is not the server's.
        if !NOT_PASSED_ON.contains(&name.as_str()) && name != header::WWW_AUTHENTICATE {
            response = response.header(HeaderName::from(name), value);
        }
    }
    // As it arrives: an answer can be a stream that stays open.
    response
        .body(Body::from_stream(answer.bytes_stream()))
        .unwrap_or_else(|_| StatusCode::BAD_GATEWAY.into_response())
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oauth::tests::{Service, ask, browse, service};
    use serde_json::{Value, json};
    use tokio::sync::mpsc;

    /// A pretend service somebody has signed in to, and a relay passing calls on to it.
    async fn signed_in() -> (Service, Arc<Relay>, mpsc::UnboundedReceiver<Told>, Grant) {
        let service = service(true).await;
        let http = oauth::client().unwrap();
        let (pages, mut page) = mpsc::unbounded_channel();
        let signing_in = oauth::sign_in(&http, ask(&service), move |url| {
            let _ = pages.send(url);
        });
        let browsing = async { browse(&page.recv().await.unwrap()).await };
        let (grant, _) = tokio::join!(signing_in, browsing);
        let grant = grant.unwrap();
        let (told, hears) = mpsc::unbounded_channel();
        let (relay, _task) = Relay::serve(http, "relay-token".to_owned(), move |said| {
            let _ = told.send(said);
        })
        .unwrap();
        relay.set(
            7,
            Upstream {
                name: "pretend".into(),
                url: service.url(),
                headers: vec![("X-Extra".into(), "more".into())],
                grant: grant.clone(),
            },
        );
        (service, relay, hears, grant)
    }

    /// Call the server through the relay, as a CLI would.
    async fn call(relay: &Relay, token: &str, method: &str) -> (u16, HeaderMap, String) {
        let (url, _) = relay.door(7);
        let answer = Client::new()
            .post(url)
            .header("authorization", format!("Bearer {token}"))
            .header("content-type", "application/json")
            .body(json!({ "jsonrpc": "2.0", "id": 1, "method": method }).to_string())
            .send()
            .await
            .unwrap();
        let (status, headers) = (answer.status().as_u16(), answer.headers().clone());
        (status, headers, answer.text().await.unwrap())
    }

    #[tokio::test]
    async fn calls_are_passed_on_with_the_token_and_the_headers_the_person_gave() {
        let (_service, relay, _hears, _) = signed_in().await;
        let (url, authorization) = relay.door(7);
        assert!(
            url.starts_with("http://127.0.0.1:") && url.ends_with("/7/mcp"),
            "{url}"
        );
        assert_eq!(authorization, "Bearer relay-token");

        let (status, headers, body) = call(&relay, "relay-token", "tools/list").await;
        assert_eq!(status, 200);
        assert_eq!(headers["mcp-session-id"], "session-1");
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["result"]["tools"][0]["name"], "look");
        // The header set up with the server went with it.
        let (_, _, body) = call(&relay, "relay-token", "anything").await;
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["result"]["said"], "more");
    }

    #[tokio::test]
    async fn only_the_applications_own_agents_are_let_through() {
        let (_service, relay, _hears, grant) = signed_in().await;
        assert_eq!(call(&relay, "guessed", "tools/list").await.0, 401);
        // Not even with the server's own token: that is not what lets a caller in here.
        assert_eq!(call(&relay, &grant.access_token, "tools/list").await.0, 401);
        let (url, authorization) = relay.door(7);
        let from_a_page = Client::new()
            .post(url)
            .header("authorization", authorization)
            .header("origin", "https://example.test")
            .send()
            .await
            .unwrap();
        assert_eq!(from_a_page.status().as_u16(), 403);
    }

    #[tokio::test]
    async fn a_token_the_server_turns_away_is_renewed_and_the_call_goes_through() {
        let (service, relay, mut hears, _) = signed_in().await;
        // The service withdraws the token before it said it would.
        service.said.lock().unwrap().good.clear();
        let (status, _, _) = call(&relay, "relay-token", "tools/list").await;
        assert_eq!(status, 200);
        let Told::Renewed { server, grant } = hears.recv().await.unwrap() else {
            panic!("a renewal was not told of");
        };
        assert_eq!(server, 7);
        assert_eq!(grant.access_token, "access-2");
        assert_eq!(grant.refresh_token.as_deref(), Some("refresh-2"));
        // And the next call uses it without asking again.
        assert_eq!(call(&relay, "relay-token", "tools/list").await.0, 200);
        assert_eq!(service.said.lock().unwrap().handed_out, 2);
    }

    #[tokio::test]
    async fn a_token_about_to_run_out_is_renewed_once_however_many_calls_find_it_so() {
        let (service, relay, mut hears, grant) = signed_in().await;
        relay.set(
            7,
            Upstream {
                name: "pretend".into(),
                url: service.url(),
                headers: vec![],
                grant: Grant {
                    expires_at_ms: Some(now_ms() + 5_000),
                    ..grant
                },
            },
        );
        let calls: Vec<_> = (0..6)
            .map(|_| {
                let relay = relay.clone();
                tokio::spawn(async move { call(&relay, "relay-token", "tools/list").await.0 })
            })
            .collect();
        let mut statuses = Vec::new();
        for call in calls {
            statuses.push(call.await.unwrap());
        }
        assert_eq!(statuses, [200; 6]);
        assert!(matches!(hears.recv().await, Some(Told::Renewed { .. })));
        assert_eq!(service.said.lock().unwrap().handed_out, 2);
    }

    #[tokio::test]
    async fn a_sign_in_the_service_will_not_renew_is_told_of_and_the_agent_told_why() {
        let (service, relay, mut hears, _) = signed_in().await;
        {
            let mut said = service.said.lock().unwrap();
            said.good.clear();
            said.refuse = Some((400, "invalid_grant"));
        }
        let (status, headers, body) = call(&relay, "relay-token", "tools/list").await;
        assert_eq!(status, 401);
        assert!(!headers.contains_key("www-authenticate"));
        assert!(
            body.contains("sign in to it again under MCP servers"),
            "{body}"
        );
        assert!(matches!(
            hears.recv().await,
            Some(Told::Lapsed { server: 7, .. })
        ));
        // From then on nothing is passed on for it.
        let (status, _, body) = call(&relay, "relay-token", "tools/list").await;
        assert_eq!(status, 401);
        assert!(body.contains("Nobody is signed in"), "{body}");
    }
}
