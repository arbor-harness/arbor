//! Signing in to a tool server in the person's browser.
//!
//! Some servers have no key to give: they want the person to sign in on a web page and allow
//! the application in. This does that, the way the Model Context Protocol lays it down (OAuth
//! 2.1): it asks the server where signing in is done, introduces the application there if the
//! server lets an application introduce itself, sends the person's browser to the page, waits
//! on this machine for the browser to come back, and trades what it brings for a token. A token
//! runs out, so it comes with a second one to get the next with: see [`renew`].
//!
//! Nothing here keeps anything. What signing in gave is a [`Grant`], which the caller keeps
//! with the server's other secrets.

use std::collections::HashMap;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use axum::Router;
use axum::extract::{Query, State};
use axum::http::header;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::mpsc;

/// Nobody takes this long over a sign-in page; one still open has been forgotten.
const LONGEST: Duration = Duration::from_secs(15 * 60);
/// How long any one question to a server may take.
const PATIENCE: Duration = Duration::from_secs(30);
/// The name the application goes by where it introduces itself.
const CLIENT_NAME: &str = "Arbor";
/// A token this close to running out is renewed before it is used again.
const RENEW_AHEAD_MS: u64 = 60_000;

/// What to sign in to, and what the person said of the application's standing there.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Ask {
    /// The server's address.
    pub url: String,
    /// The application as the service knows it, for a service that wants each application
    /// registered with it by hand. Without one the application introduces itself.
    pub client_id: Option<String>,
    pub client_secret: Option<String>,
    /// The port the browser comes back to on this machine, for a service that has to be told
    /// the whole return address ahead of time. Without one any free port is used.
    pub port: Option<u16>,
    /// What to ask to be allowed, in place of what the server suggests.
    pub scopes: Option<String>,
}

/// Never the secret.
impl std::fmt::Debug for Ask {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ask")
            .field("url", &crate::agent::origin(&self.url))
            .field("client_id", &self.client_id)
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

/// What signing in gave: the token to present, and everything needed to get the next one
/// without asking the server where things are again.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    /// When the token runs out, in milliseconds since the Unix epoch, if the server said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<u64>,
    pub token_endpoint: String,
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    /// The secret goes in the body of a request, rather than in its `Authorization` header.
    #[serde(default)]
    pub secret_in_body: bool,
    /// What the token is for, as the server names itself.
    pub resource: String,
}

/// Never the tokens.
impl std::fmt::Debug for Grant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Grant")
            .field("expires_at_ms", &self.expires_at_ms)
            .field("renewable", &self.refresh_token.is_some())
            .finish_non_exhaustive()
    }
}

impl Grant {
    /// Whether the token has run out, or is about to, at `now_ms`.
    pub fn stale(&self, now_ms: u64) -> bool {
        self.expires_at_ms
            .is_some_and(|at| at <= now_ms.saturating_add(RENEW_AHEAD_MS))
    }
}

/// Why a token could not be renewed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Refused {
    /// The service will not renew it: the person has to sign in again.
    Gone(String),
    /// The service could not be asked. The sign-in may still be good.
    Unreachable(String),
}

/// The HTTP client everything here and the relay use. It follows no redirects: a token is
/// for the address it was given for, and is not carried anywhere a server points.
pub(crate) fn client() -> Result<Client, String> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(20))
        .user_agent(concat!("Arbor/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|error| format!("{error}"))
}

/// Sign in to the server `ask` names. `page` is told the address of the page to sign in on,
/// which the person's browser has to be sent to; this then waits for the browser to come back.
/// Dropping the future calls the sign-in off.
pub(crate) async fn sign_in(
    http: &Client,
    ask: Ask,
    page: impl FnOnce(String) + Send,
) -> Result<Grant, String> {
    let found = discover(http, &ask.url).await?;

    // Before the application introduces itself: the return address is part of the introduction.
    let (port, listeners) = listen(ask.port)?;
    let redirect = format!("http://localhost:{port}/callback");

    let client = match &ask.client_id {
        Some(id) => Registered {
            client_id: id.clone(),
            client_secret: ask.client_secret.clone(),
            // What the service says it takes; a secret in the header is what it takes if it
            // does not say.
            secret_in_body: found.secret_in_body,
        },
        None => match &found.registration_endpoint {
            Some(endpoint) => register(http, endpoint, &redirect, found.secret_in_body).await?,
            None => {
                return Err(format!(
                    "{} does not let an app introduce itself, so Arbor has to be registered \
                     there by hand first. Register an app with the service, give it the \
                     redirect address http://localhost:PORT/callback with a port of your \
                     choosing, then open this server here, choose “The service gave me a client \
                     ID”, and enter the client ID, its secret if it has one, and that port.",
                    crate::agent::origin(&ask.url)
                ));
            }
        },
    };

    let verifier = random(32)?;
    let challenge = base64(&Sha256::digest(verifier.as_bytes()), URL_SAFE);
    let state = random(16)?;
    let scope = ask.scopes.clone().or(found.scope.clone());

    let mut address = Url::parse(&found.authorization_endpoint)
        .map_err(|_| "The server's sign-in page has an address that cannot be read.".to_owned())?;
    {
        let mut query = address.query_pairs_mut();
        query
            .append_pair("response_type", "code")
            .append_pair("client_id", &client.client_id)
            .append_pair("redirect_uri", &redirect)
            .append_pair("state", &state)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("resource", &found.resource);
        if let Some(scope) = scope.as_deref().filter(|scope| !scope.trim().is_empty()) {
            query.append_pair("scope", scope.trim());
        }
    }

    let (returned, mut returns) = mpsc::unbounded_channel();
    let router = Router::new()
        .route("/callback", get(came_back))
        .with_state(Waiting {
            state: state.clone(),
            returned,
        });
    let serving: Vec<_> = listeners
        .into_iter()
        .map(|listener| {
            let router = router.clone();
            tokio::spawn(async move {
                let _ = axum::serve(listener, router).await;
            })
        })
        .collect();
    // However this ends, nothing is left listening.
    let _stop = Stop(serving);

    page(address.into());

    let code = match tokio::time::timeout(LONGEST, returns.recv()).await {
        Ok(Some(Ok(code))) => code,
        Ok(Some(Err(why))) => return Err(why),
        Ok(None) => return Err("Signing in was interrupted.".to_owned()),
        Err(_) => {
            return Err(
                "Signing in was given up on after a quarter of an hour. Try again when you are \
                 ready."
                    .to_owned(),
            );
        }
    };

    let form = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("redirect_uri", redirect.as_str()),
        ("code_verifier", verifier.as_str()),
        ("resource", found.resource.as_str()),
    ];
    let answer = token_request(http, &found.token_endpoint, &client, &form)
        .await
        .map_err(|refused| match refused {
            Refused::Gone(why) => format!("The service did not complete the sign-in: {why}"),
            Refused::Unreachable(why) => {
                format!("The service could not be reached to complete the sign-in: {why}")
            }
        })?;
    Ok(Grant {
        access_token: answer.access_token,
        refresh_token: answer.refresh_token,
        expires_at_ms: answer.expires_at_ms,
        token_endpoint: found.token_endpoint,
        client_id: client.client_id,
        client_secret: client.client_secret,
        secret_in_body: client.secret_in_body,
        resource: found.resource,
    })
}

/// Get the next token with the one kept for that. The service may hand out a new one of those
/// too, and then the old one is spent.
pub(crate) async fn renew(http: &Client, grant: &Grant) -> Result<Grant, Refused> {
    let Some(refresh) = &grant.refresh_token else {
        return Err(Refused::Gone(
            "the sign-in has run out, and the service gave no way to renew it.".to_owned(),
        ));
    };
    let client = Registered {
        client_id: grant.client_id.clone(),
        client_secret: grant.client_secret.clone(),
        secret_in_body: grant.secret_in_body,
    };
    let form = [
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh.as_str()),
        ("resource", grant.resource.as_str()),
    ];
    let answer = token_request(http, &grant.token_endpoint, &client, &form).await?;
    Ok(Grant {
        access_token: answer.access_token,
        refresh_token: answer.refresh_token.or_else(|| grant.refresh_token.clone()),
        expires_at_ms: answer.expires_at_ms,
        ..grant.clone()
    })
}

// ---------------------------------------------------------------- where signing in is done

/// What a server says of signing in to it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Found {
    authorization_endpoint: String,
    token_endpoint: String,
    registration_endpoint: Option<String>,
    /// What the token is to be for.
    resource: String,
    /// What the server suggests asking to be allowed.
    scope: Option<String>,
    secret_in_body: bool,
}

/// Ask the server at `url` where signing in to it is done.
async fn discover(http: &Client, url: &str) -> Result<Found, String> {
    let site = crate::agent::origin(url);
    let address = Url::parse(url)
        .map_err(|_| "The server's address cannot be read as a web address.".to_owned())?;
    if !safe(&address) {
        return Err(
            "Signing in is only done with a server at an https:// address, or one on this \
             computer."
                .to_owned(),
        );
    }

    // A call nobody has signed in for is turned away, and the server says where to go.
    let hello = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": CLIENT_NAME, "version": env!("CARGO_PKG_VERSION") },
        },
    });
    let turned_away = http
        .post(address.clone())
        .timeout(PATIENCE)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream")
        .body(hello.to_string())
        .send()
        .await
        .map_err(|error| format!("{site} could not be reached: {}.", plainly(&error)))?;
    let challenge = turned_away
        .headers()
        .get_all(header::WWW_AUTHENTICATE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .map(parameters)
        .find(|said| !said.is_empty())
        .unwrap_or_default();
    let open = turned_away.status().is_success();
    drop(turned_away);

    // What the server says of itself: who signs people in for it.
    let mut candidates: Vec<Url> = Vec::new();
    if let Some(said) = challenge.get("resource_metadata")
        && let Ok(said) = Url::parse(said)
        && safe(&said)
    {
        candidates.push(said);
    }
    candidates.extend(well_known(&address, "oauth-protected-resource", false));
    let mut about_itself = None;
    for candidate in candidates {
        if let Some(said) = fetch(http, candidate).await
            && said["authorization_servers"]
                .as_array()
                .is_some_and(|servers| servers.iter().any(Value::is_string))
        {
            about_itself = Some(said);
            break;
        }
    }

    // A server that says nothing of itself is taken to sign people in at its own site, as
    // servers did before they said.
    let issuer = about_itself
        .as_ref()
        .and_then(|said| said["authorization_servers"].as_array())
        .and_then(|servers| servers.iter().find_map(Value::as_str))
        .map_or_else(|| site.clone(), str::to_owned);
    let issuer = Url::parse(&issuer)
        .ok()
        .filter(safe)
        .ok_or_else(|| format!("{site} names a place to sign in that cannot be used."))?;

    let mut signing_in = None;
    for candidate in well_known(&issuer, "oauth-authorization-server", true) {
        if let Some(said) = fetch(http, candidate).await
            && said["authorization_endpoint"].is_string()
            && said["token_endpoint"].is_string()
        {
            signing_in = Some(said);
            break;
        }
    }
    let Some(signing_in) = signing_in else {
        return Err(if open && about_itself.is_none() {
            format!(
                "{site} answered without asking who is calling, and says nothing about signing \
                 in. It may need no sign-in at all: set it up without one."
            )
        } else {
            format!("{site} does not say where signing in to it is done.")
        });
    };

    let endpoint = |name: &str| -> Result<String, String> {
        let said = signing_in[name].as_str().unwrap_or_default();
        match Url::parse(said) {
            Ok(address) if safe(&address) => Ok(said.to_owned()),
            _ => Err(format!(
                "{site} gives an address for signing in that cannot be used."
            )),
        }
    };
    // Without this, whoever caught the browser on its way back could sign in instead.
    let listed = |name: &str, wanted: &str| {
        signing_in[name]
            .as_array()
            .is_some_and(|list| list.iter().any(|item| item.as_str() == Some(wanted)))
    };
    if !listed("code_challenge_methods_supported", "S256") {
        return Err(format!(
            "{site} does not say it protects a sign-in on its way back from the browser (PKCE), \
             so Arbor will not sign in to it."
        ));
    }

    // What the token is for: the server as it names itself, when that is this address or
    // what it sits under.
    let own = {
        let mut own = address.clone();
        own.set_fragment(None);
        String::from(own)
    };
    let resource = about_itself
        .as_ref()
        .and_then(|said| said["resource"].as_str())
        .filter(|named| covers(named, &own))
        .map_or(own, str::to_owned);

    // What to ask to be allowed: what the server asked for when it turned the call away, or
    // else everything it says it knows.
    let scope = challenge.get("scope").cloned().or_else(|| {
        let known = about_itself.as_ref()?["scopes_supported"].as_array()?;
        let known: Vec<&str> = known.iter().filter_map(Value::as_str).collect();
        (!known.is_empty()).then(|| known.join(" "))
    });

    Ok(Found {
        authorization_endpoint: endpoint("authorization_endpoint")?,
        token_endpoint: endpoint("token_endpoint")?,
        registration_endpoint: match signing_in["registration_endpoint"].as_str() {
            Some(_) => Some(endpoint("registration_endpoint")?),
            None => None,
        },
        resource,
        scope,
        secret_in_body: signing_in["token_endpoint_auth_methods_supported"].is_array()
            && listed(
                "token_endpoint_auth_methods_supported",
                "client_secret_post",
            )
            && !listed(
                "token_endpoint_auth_methods_supported",
                "client_secret_basic",
            ),
    })
}

/// Whether a server naming itself `named` is the one at `address`, or what it sits under.
fn covers(named: &str, address: &str) -> bool {
    let named = named.trim_end_matches('/');
    address
        .strip_prefix(named)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?']))
}

/// Where a site keeps what it says of itself under `name`, most particular first. With
/// `openid`, the places an OpenID Connect provider keeps the same thing as well.
fn well_known(of: &Url, name: &str, openid: bool) -> Vec<Url> {
    let path = of.path().trim_end_matches('/').to_owned();
    let at = |path: String| {
        let mut address = of.clone();
        address.set_path(&path);
        address.set_query(None);
        address.set_fragment(None);
        address
    };
    let mut places = Vec::new();
    if !path.is_empty() {
        places.push(at(format!("/.well-known/{name}{path}")));
        if openid {
            places.push(at(format!("/.well-known/openid-configuration{path}")));
            places.push(at(format!("{path}/.well-known/openid-configuration")));
        }
    }
    places.push(at(format!("/.well-known/{name}")));
    if openid && path.is_empty() {
        places.push(at("/.well-known/openid-configuration".to_owned()));
    }
    places
}

/// The JSON at `address`, if there is any.
async fn fetch(http: &Client, address: Url) -> Option<Value> {
    let answer = http
        .get(address)
        .timeout(PATIENCE)
        .header(header::ACCEPT, "application/json")
        .send()
        .await
        .ok()?;
    if !answer.status().is_success() {
        return None;
    }
    serde_json::from_slice(&answer.bytes().await.ok()?).ok()
}

/// Whether an address may be asked about signing in, be sent a secret, or be opened in the
/// person's browser: an `https` one, or one on this machine.
fn safe(address: &Url) -> bool {
    match address.scheme() {
        "https" => address.host_str().is_some(),
        "http" => matches!(
            address.host_str(),
            Some("localhost" | "127.0.0.1" | "[::1]")
        ),
        _ => false,
    }
}

/// What a `WWW-Authenticate: Bearer …` header says, by name.
fn parameters(header: &str) -> HashMap<String, String> {
    let mut said = HashMap::new();
    let rest = header.trim();
    let rest = match rest.get(..6) {
        Some(scheme) if scheme.eq_ignore_ascii_case("bearer") => &rest[6..],
        _ => return said,
    };
    let mut letters = rest.chars().peekable();
    loop {
        while letters
            .peek()
            .is_some_and(|c| c.is_whitespace() || *c == ',')
        {
            letters.next();
        }
        let mut name = String::new();
        while let Some(c) = letters.next_if(|c| *c != '=' && *c != ',') {
            name.push(c);
        }
        if letters.next_if_eq(&'=').is_none() {
            if letters.peek().is_none() {
                return said;
            }
            continue;
        }
        let mut value = String::new();
        if letters.next_if_eq(&'"').is_some() {
            while let Some(c) = letters.next() {
                match c {
                    '"' => break,
                    '\\' => value.extend(letters.next()),
                    c => value.push(c),
                }
            }
        } else {
            while let Some(c) = letters.next_if(|c| *c != ',') {
                value.push(c);
            }
            value = value.trim().to_owned();
        }
        said.insert(name.trim().to_ascii_lowercase(), value);
    }
}

// ---------------------------------------------------------------- the application, to a service

/// The application as a service knows it.
struct Registered {
    client_id: String,
    client_secret: Option<String>,
    secret_in_body: bool,
}

/// Introduce the application to a service that lets one introduce itself.
async fn register(
    http: &Client,
    endpoint: &str,
    redirect: &str,
    secret_in_body: bool,
) -> Result<Registered, String> {
    let site = crate::agent::origin(endpoint);
    let introduction = json!({
        "client_name": CLIENT_NAME,
        "redirect_uris": [redirect],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    let answer = http
        .post(endpoint)
        .timeout(PATIENCE)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json")
        .body(introduction.to_string())
        .send()
        .await
        .map_err(|error| format!("{site} could not be reached: {}.", plainly(&error)))?;
    let status = answer.status();
    let said: Value =
        serde_json::from_slice(&answer.bytes().await.unwrap_or_default()).unwrap_or(Value::Null);
    let Some(client_id) = said["client_id"].as_str().filter(|_| status.is_success()) else {
        return Err(format!(
            "{site} would not let Arbor introduce itself{}",
            match why(&said) {
                Some(why) => format!(": {why}"),
                None => format!(" (it answered {}).", status.as_u16()),
            }
        ));
    };
    Ok(Registered {
        client_id: client_id.to_owned(),
        client_secret: said["client_secret"].as_str().map(str::to_owned),
        secret_in_body: match said["token_endpoint_auth_method"].as_str() {
            Some("client_secret_post") => true,
            Some("client_secret_basic") => false,
            _ => secret_in_body,
        },
    })
}

/// What a service gave in answer to a request for a token.
struct Token {
    access_token: String,
    refresh_token: Option<String>,
    expires_at_ms: Option<u64>,
}

/// Ask a service for a token, saying who the application is the way the service wants.
async fn token_request(
    http: &Client,
    endpoint: &str,
    client: &Registered,
    form: &[(&str, &str)],
) -> Result<Token, Refused> {
    let site = crate::agent::origin(endpoint);
    let mut body = form_encoded(form);
    append(&mut body, "client_id", &client.client_id);
    let mut request = http
        .post(endpoint)
        .timeout(PATIENCE)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::ACCEPT, "application/json");
    match &client.client_secret {
        Some(secret) if client.secret_in_body => append(&mut body, "client_secret", secret),
        Some(secret) => {
            let both = format!(
                "{}:{}",
                form_encoded(&[(&client.client_id, "")]).trim_end_matches('='),
                form_encoded(&[(secret, "")]).trim_end_matches('=')
            );
            request = request.header(
                header::AUTHORIZATION,
                format!("Basic {}", base64(both.as_bytes(), STANDARD)),
            );
        }
        None => {}
    }
    let answer = request.body(body).send().await.map_err(|error| {
        Refused::Unreachable(format!("{site} could not be reached: {}.", plainly(&error)))
    })?;
    let status = answer.status();
    let bytes = answer.bytes().await.map_err(|error| {
        Refused::Unreachable(format!(
            "{site} did not finish answering: {}.",
            plainly(&error)
        ))
    })?;
    let said: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    let Some(access_token) = said["access_token"]
        .as_str()
        .filter(|token| !token.is_empty())
    else {
        let why = why(&said).unwrap_or_else(|| format!("it answered {}.", status.as_u16()));
        // A service in trouble is not a service saying no.
        return Err(if status.is_server_error() {
            Refused::Unreachable(why)
        } else {
            Refused::Gone(why)
        });
    };
    // Some services say how long as a number, some as a number in quotes.
    let lasts = said["expires_in"]
        .as_u64()
        .or_else(|| said["expires_in"].as_str()?.parse().ok())
        .filter(|seconds| *seconds > 0);
    Ok(Token {
        access_token: access_token.to_owned(),
        refresh_token: said["refresh_token"]
            .as_str()
            .filter(|token| !token.is_empty())
            .map(str::to_owned),
        expires_at_ms: lasts.map(|seconds| now_ms().saturating_add(seconds.saturating_mul(1000))),
    })
}

/// Why a service said no, in its own words, as a sentence.
fn why(said: &Value) -> Option<String> {
    let words = said["error_description"]
        .as_str()
        .or_else(|| said["error"].as_str())
        .or_else(|| said["message"].as_str())?
        .trim();
    if words.is_empty() {
        return None;
    }
    let words: String = words.chars().take(300).collect();
    Some(if words.ends_with(['.', '!', '?']) {
        words
    } else {
        format!("{words}.")
    })
}

/// What went wrong reaching a site, without the address: an address can have a key in it.
fn plainly(error: &reqwest::Error) -> String {
    if error.is_timeout() {
        "it took too long to answer".to_owned()
    } else if error.is_connect() {
        "no connection could be made".to_owned()
    } else {
        "the connection failed".to_owned()
    }
}

// ---------------------------------------------------------------- the browser coming back

/// Listen on this machine for the browser to come back, at `port` or any free one. Under
/// both of the addresses `localhost` can mean, where both are to be had.
fn listen(port: Option<u16>) -> Result<(u16, Vec<tokio::net::TcpListener>), String> {
    let bind = |address: SocketAddr| -> std::io::Result<tokio::net::TcpListener> {
        let listener = std::net::TcpListener::bind(address)?;
        listener.set_nonblocking(true)?;
        tokio::net::TcpListener::from_std(listener)
    };
    let first = bind(SocketAddr::from((Ipv4Addr::LOCALHOST, port.unwrap_or(0)))).map_err(
        |error| match port {
            Some(port) => format!(
                "Port {port}, where the browser is to come back, is in use on this computer \
                 ({error}). Close what is using it, or choose another port and tell the service."
            ),
            None => format!("No port could be opened for the browser to come back to: {error}."),
        },
    )?;
    let port = first
        .local_addr()
        .map_err(|error| format!("{error}"))?
        .port();
    let mut listeners = vec![first];
    listeners.extend(bind(SocketAddr::from((Ipv6Addr::LOCALHOST, port))).ok());
    Ok((port, listeners))
}

/// Stops the listening when the sign-in is over, however it ends.
struct Stop(Vec<tokio::task::JoinHandle<()>>);

impl Drop for Stop {
    fn drop(&mut self) {
        for task in &self.0 {
            task.abort();
        }
    }
}

#[derive(Clone)]
struct Waiting {
    state: String,
    returned: mpsc::UnboundedSender<Result<String, String>>,
}

/// The browser has come back from the sign-in page.
async fn came_back(
    State(waiting): State<Waiting>,
    Query(brought): Query<HashMap<String, String>>,
) -> Response {
    // Anything that does not carry what was sent out with the browser is not the browser
    // coming back, and the sign-in goes on waiting.
    if brought.get("state") != Some(&waiting.state) {
        return closing(
            "This is not the sign-in Arbor is waiting for",
            "Go back to Arbor and start signing in again from there.",
        );
    }
    if let Some(code) = brought.get("code").filter(|code| !code.is_empty()) {
        let _ = waiting.returned.send(Ok(code.clone()));
        return closing("Signed in", "You can close this tab and go back to Arbor.");
    }
    let refused = brought
        .get("error_description")
        .or_else(|| brought.get("error"))
        .map(|said| said.chars().take(300).collect::<String>());
    let why = match refused.as_deref() {
        Some("access_denied") => "The sign-in was turned down on the service's page.".to_owned(),
        Some(said) => format!("The service did not sign you in: {said}"),
        None => "The service sent the browser back without signing you in.".to_owned(),
    };
    let _ = waiting.returned.send(Err(why.clone()));
    closing("Not signed in", &why)
}

/// The page the browser is left on.
fn closing(title: &str, body: &str) -> Response {
    let escaped = |text: &str| {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    };
    Html(format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Arbor</title>\
         <body style=\"font: 16px system-ui, sans-serif; margin: 15vh auto; max-width: 28em; \
         padding: 0 1em; color: #222\"><h1 style=\"font-size: 1.4em\">{}</h1><p>{}</p>",
        escaped(title),
        escaped(body)
    ))
    .into_response()
}

// ---------------------------------------------------------------- small things

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as u64)
}

/// `bytes` random bytes, as letters that can go in a web address.
fn random(bytes: usize) -> Result<String, String> {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer)
        .map_err(|_| "This computer gave no randomness to sign in safely with.".to_owned())?;
    Ok(base64(&buffer, URL_SAFE))
}

pub(crate) const STANDARD: (&[u8; 64], bool) = (
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/",
    true,
);
const URL_SAFE: (&[u8; 64], bool) = (
    b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_",
    false,
);

/// Base64 of `bytes`, in the given alphabet, padded or not.
pub(crate) fn base64(bytes: &[u8], (alphabet, padded): (&[u8; 64], bool)) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let group = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let sextets = [
            group[0] >> 2,
            (group[0] & 0x03) << 4 | group[1] >> 4,
            (group[1] & 0x0f) << 2 | group[2] >> 6,
            group[2] & 0x3f,
        ];
        for (at, sextet) in sextets.iter().enumerate() {
            if at <= chunk.len() {
                out.push(alphabet[*sextet as usize] as char);
            } else if padded {
                out.push('=');
            }
        }
    }
    out
}

/// Names and values as a form sends them.
fn form_encoded(pairs: &[(&str, &str)]) -> String {
    let mut out = String::new();
    for (name, value) in pairs {
        append(&mut out, name, value);
    }
    out
}

fn append(form: &mut String, name: &str, value: &str) {
    let encoded = |text: &str, out: &mut String| {
        for byte in text.bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'*' => {
                    out.push(byte as char);
                }
                b' ' => out.push('+'),
                byte => out.push_str(&format!("%{byte:02X}")),
            }
        }
    };
    if !form.is_empty() {
        form.push('&');
    }
    encoded(name, form);
    form.push('=');
    encoded(value, form);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    use axum::Form;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::post;

    /// A pretend service: a tool server that wants signing in to, and the place that signs
    /// people in for it, in one.
    #[derive(Clone)]
    pub(crate) struct Service {
        pub base: String,
        pub said: Arc<Mutex<Said>>,
        /// Whether an application may introduce itself.
        open: bool,
    }

    /// What the pretend service was asked, and what it handed out.
    #[derive(Default)]
    pub(crate) struct Said {
        pub registrations: Vec<Value>,
        pub token_requests: Vec<(HashMap<String, String>, Option<String>)>,
        /// The tokens that are good for a call right now.
        pub good: Vec<String>,
        pub handed_out: u32,
        /// The verifier each code handed out has to be redeemed with, by its challenge.
        codes: HashMap<String, String>,
        /// Answer the next request for a token with this error.
        pub refuse: Option<(u16, &'static str)>,
        /// How long the tokens it hands out last, in seconds.
        pub lasts: u64,
    }

    impl Service {
        pub fn url(&self) -> String {
            format!("{}/mcp", self.base)
        }
    }

    /// Start a pretend service. With `open`, an application may introduce itself; without,
    /// only the client `known` with the secret `s3cret` is let in.
    pub(crate) async fn service(open: bool) -> Service {
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let service = Service {
            base: base.clone(),
            said: Arc::new(Mutex::new(Said {
                lasts: 3600,
                ..Said::default()
            })),
            open,
        };
        let router = Router::new()
            .route("/mcp", post(call).get(call))
            .route(
                "/.well-known/oauth-protected-resource/mcp",
                get(about_itself),
            )
            .route(
                "/.well-known/oauth-authorization-server",
                get(about_signing_in),
            )
            .route("/register", post(introduce))
            .route("/authorize", get(authorize))
            .route("/token", post(token))
            .with_state(service.clone());
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        service
    }

    async fn call(State(service): State<Service>, headers: HeaderMap, body: String) -> Response {
        let token = headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "));
        let good = service.said.lock().unwrap().good.clone();
        if !token.is_some_and(|token| good.iter().any(|good| good == token)) {
            let challenge = format!(
                "Bearer realm=\"pretend\", resource_metadata=\"{}/.well-known/oauth-protected-resource/mcp\", scope=\"read write\"",
                service.base
            );
            return (
                StatusCode::UNAUTHORIZED,
                [(header::WWW_AUTHENTICATE, challenge)],
            )
                .into_response();
        }
        let request: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        let result = match request["method"].as_str().unwrap_or_default() {
            "initialize" => json!({
                "protocolVersion": "2025-06-18",
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "pretend", "version": "1" },
            }),
            "tools/list" => {
                json!({ "tools": [{ "name": "look", "inputSchema": { "type": "object" } }] })
            }
            _ => json!({ "said": headers.get("x-extra").and_then(|v| v.to_str().ok()) }),
        };
        (
            [("mcp-session-id", "session-1")],
            axum::Json(json!({ "jsonrpc": "2.0", "id": request["id"], "result": result })),
        )
            .into_response()
    }

    async fn about_itself(State(service): State<Service>) -> axum::Json<Value> {
        axum::Json(json!({
            "resource": service.url(),
            "authorization_servers": [service.base],
            "scopes_supported": ["read", "write", "admin"],
        }))
    }

    async fn about_signing_in(State(service): State<Service>) -> axum::Json<Value> {
        let mut said = json!({
            "issuer": service.base,
            "authorization_endpoint": format!("{}/authorize", service.base),
            "token_endpoint": format!("{}/token", service.base),
            "code_challenge_methods_supported": ["S256"],
            "token_endpoint_auth_methods_supported": ["client_secret_post"],
        });
        if service.open {
            said["registration_endpoint"] = format!("{}/register", service.base).into();
        }
        axum::Json(said)
    }

    async fn introduce(
        State(service): State<Service>,
        axum::Json(asked): axum::Json<Value>,
    ) -> Response {
        service.said.lock().unwrap().registrations.push(asked);
        (
            StatusCode::CREATED,
            axum::Json(json!({ "client_id": "introduced" })),
        )
            .into_response()
    }

    /// The sign-in page: it signs the person in at once and sends the browser back.
    async fn authorize(
        State(service): State<Service>,
        Query(asked): Query<HashMap<String, String>>,
    ) -> Response {
        let back = &asked["redirect_uri"];
        if asked.get("scope").is_some_and(|scope| scope == "nothing") {
            let to = format!("{back}?error=access_denied&state={}", asked["state"]);
            return (StatusCode::FOUND, [(header::LOCATION, to)]).into_response();
        }
        assert_eq!(asked["response_type"], "code");
        assert_eq!(asked["code_challenge_method"], "S256");
        assert_eq!(asked["resource"], service.url());
        let code = format!("code-{}", asked["client_id"]);
        service
            .said
            .lock()
            .unwrap()
            .codes
            .insert(code.clone(), asked["code_challenge"].clone());
        let to = format!("{back}?code={code}&state={}", asked["state"]);
        (StatusCode::FOUND, [(header::LOCATION, to)]).into_response()
    }

    async fn token(
        State(service): State<Service>,
        headers: HeaderMap,
        Form(asked): Form<HashMap<String, String>>,
    ) -> Response {
        let authorization = headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let mut said = service.said.lock().unwrap();
        said.token_requests.push((asked.clone(), authorization));
        if let Some((status, error)) = said.refuse.take() {
            return (
                StatusCode::from_u16(status).unwrap(),
                axum::Json(json!({ "error": error })),
            )
                .into_response();
        }
        let no = |error: &str| {
            (
                StatusCode::BAD_REQUEST,
                axum::Json(json!({ "error": error })),
            )
                .into_response()
        };
        if !service.open
            && (asked.get("client_id").map(String::as_str) != Some("known")
                || asked.get("client_secret").map(String::as_str) != Some("s3cret"))
        {
            return no("invalid_client");
        }
        match asked["grant_type"].as_str() {
            "authorization_code" => {
                let Some(challenge) = said.codes.remove(&asked["code"]) else {
                    return no("invalid_grant");
                };
                if base64(&Sha256::digest(asked["code_verifier"].as_bytes()), URL_SAFE) != challenge
                {
                    return no("invalid_grant");
                }
            }
            "refresh_token" => {
                if asked["refresh_token"] != format!("refresh-{}", said.handed_out) {
                    return no("invalid_grant");
                }
            }
            _ => return no("unsupported_grant_type"),
        }
        said.handed_out += 1;
        let access = format!("access-{}", said.handed_out);
        said.good = vec![access.clone()];
        axum::Json(json!({
            "access_token": access,
            "token_type": "Bearer",
            "expires_in": said.lasts,
            "refresh_token": format!("refresh-{}", said.handed_out),
        }))
        .into_response()
    }

    /// What the person's browser does with the sign-in page: goes there, and back to where
    /// the page sends it. Returns what the application showed it on its return.
    pub(crate) async fn browse(page: &str) -> String {
        let browser = Client::builder().build().unwrap();
        browser
            .get(page)
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap()
    }

    pub(crate) fn ask(service: &Service) -> Ask {
        Ask {
            url: service.url(),
            client_id: None,
            client_secret: None,
            port: None,
            scopes: None,
        }
    }

    /// Sign in to `ask`, with a browser that does as the page says.
    async fn signed_in(ask: Ask) -> (Result<Grant, String>, Option<String>) {
        let http = client().unwrap();
        let (pages, mut page) = mpsc::unbounded_channel();
        let signing_in = sign_in(&http, ask, move |url| {
            let _ = pages.send(url);
        });
        let browsing = async {
            match page.recv().await {
                Some(url) => Some((browse(&url).await, url)),
                None => None,
            }
        };
        let (outcome, browsed) = tokio::join!(signing_in, browsing);
        (outcome, browsed.map(|(shown, _)| shown))
    }

    #[tokio::test]
    async fn signing_in_introduces_the_application_and_brings_back_a_token() {
        let service = service(true).await;
        let (grant, shown) = signed_in(ask(&service)).await;
        let grant = grant.unwrap();
        assert!(shown.unwrap().contains("Signed in"));
        assert_eq!(grant.access_token, "access-1");
        assert_eq!(grant.refresh_token.as_deref(), Some("refresh-1"));
        assert_eq!(grant.client_id, "introduced");
        assert_eq!(grant.resource, service.url());
        assert!(grant.expires_at_ms.unwrap() > now_ms() + 3_000_000);
        assert!(!grant.stale(now_ms()));

        let said = service.said.lock().unwrap();
        let introduced = &said.registrations[0];
        assert_eq!(introduced["client_name"], "Arbor");
        assert_eq!(introduced["token_endpoint_auth_method"], "none");
        let back = introduced["redirect_uris"][0].as_str().unwrap();
        assert!(
            back.starts_with("http://localhost:") && back.ends_with("/callback"),
            "{back}"
        );
        let (asked, authorization) = &said.token_requests[0];
        assert_eq!(asked["redirect_uri"], back);
        assert_eq!(asked["resource"], service.url());
        assert_eq!(asked["client_id"], "introduced");
        assert_eq!(*authorization, None);
    }

    #[tokio::test]
    async fn a_service_that_wants_the_application_registered_by_hand_says_so() {
        let service = service(false).await;
        let (grant, _) = signed_in(ask(&service)).await;
        let why = grant.unwrap_err();
        assert!(
            why.contains("does not let an app introduce itself"),
            "{why}"
        );
        assert!(why.contains("client ID"), "{why}");
    }

    #[tokio::test]
    async fn an_application_registered_by_hand_signs_in_with_its_secret_and_port() {
        let service = service(false).await;
        // A port that is free now.
        let port = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let (grant, _) = signed_in(Ask {
            client_id: Some("known".into()),
            client_secret: Some("s3cret".into()),
            port: Some(port),
            ..ask(&service)
        })
        .await;
        let grant = grant.unwrap();
        assert_eq!(grant.client_id, "known");
        assert_eq!(grant.client_secret.as_deref(), Some("s3cret"));
        assert!(grant.secret_in_body);
        let said = service.said.lock().unwrap();
        assert!(said.registrations.is_empty());
        let (asked, _) = &said.token_requests[0];
        assert_eq!(
            asked["redirect_uri"],
            format!("http://localhost:{port}/callback")
        );
        assert_eq!(asked["client_secret"], "s3cret");
    }

    #[tokio::test]
    async fn a_sign_in_turned_down_on_the_page_says_so() {
        let service = service(true).await;
        let (grant, shown) = signed_in(Ask {
            scopes: Some("nothing".into()),
            ..ask(&service)
        })
        .await;
        assert_eq!(
            grant.unwrap_err(),
            "The sign-in was turned down on the service's page."
        );
        assert!(shown.unwrap().contains("Not signed in"));
    }

    #[tokio::test]
    async fn only_the_browser_that_was_sent_out_can_finish_a_sign_in() {
        let service = service(true).await;
        let http = client().unwrap();
        let (pages, mut page) = mpsc::unbounded_channel();
        let signing_in = sign_in(&http, ask(&service), move |url| {
            let _ = pages.send(url);
        });
        let intruding = async {
            let url = Url::parse(&page.recv().await.unwrap()).unwrap();
            let back = url
                .query_pairs()
                .find(|(name, _)| name == "redirect_uri")
                .unwrap()
                .1
                .into_owned();
            // Somebody else's page sends a browser here with a code of its own.
            let shown = browse(&format!("{back}?code=theirs&state=guessed")).await;
            assert!(
                shown.contains("not the sign-in Arbor is waiting for"),
                "{shown}"
            );
            // The real one still gets through afterwards.
            browse(url.as_str()).await
        };
        let (grant, shown) = tokio::join!(signing_in, intruding);
        assert!(shown.contains("Signed in"));
        assert_eq!(grant.unwrap().access_token, "access-1");
    }

    #[tokio::test]
    async fn a_token_is_renewed_with_the_one_kept_for_that() {
        let service = service(true).await;
        let (grant, _) = signed_in(ask(&service)).await;
        let grant = grant.unwrap();
        let http = client().unwrap();
        let renewed = renew(&http, &grant).await.unwrap();
        assert_eq!(renewed.access_token, "access-2");
        assert_eq!(renewed.refresh_token.as_deref(), Some("refresh-2"));
        assert_eq!(renewed.token_endpoint, grant.token_endpoint);
        // The one it was renewed with is spent.
        assert!(matches!(renew(&http, &grant).await, Err(Refused::Gone(_))));
        // A service in trouble has not said no.
        service.said.lock().unwrap().refuse = Some((503, "temporarily_unavailable"));
        assert!(matches!(
            renew(&http, &renewed).await,
            Err(Refused::Unreachable(_))
        ));
        assert_eq!(
            renew(&http, &renewed).await.unwrap().access_token,
            "access-3"
        );
    }

    #[tokio::test]
    async fn a_server_that_needs_no_sign_in_is_said_to() {
        // Nothing here but a page that answers anything.
        let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let url = format!("http://{}/mcp", listener.local_addr().unwrap());
        let router = Router::new().route("/mcp", post(|| async { "{}" }));
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        let why = discover(&client().unwrap(), &url).await.unwrap_err();
        assert!(why.contains("may need no sign-in"), "{why}");
    }

    #[test]
    fn what_a_server_says_when_it_turns_a_call_away_is_read() {
        let said = parameters(
            r#"Bearer realm="OAuth", resource_metadata="https://mcp.example.com/.well-known/oauth-protected-resource/mcp", scope="read write", error=invalid_token"#,
        );
        assert_eq!(
            said["resource_metadata"],
            "https://mcp.example.com/.well-known/oauth-protected-resource/mcp"
        );
        assert_eq!(said["scope"], "read write");
        assert_eq!(said["error"], "invalid_token");
        assert!(parameters("Basic realm=\"x\"").is_empty());
        assert!(parameters("Bearer").is_empty());
    }

    #[test]
    fn where_a_site_says_things_of_itself() {
        let places = |of: &str, name: &str, openid: bool| -> Vec<String> {
            well_known(&Url::parse(of).unwrap(), name, openid)
                .into_iter()
                .map(String::from)
                .collect()
        };
        assert_eq!(
            places(
                "https://example.com/public/mcp?key=1",
                "oauth-protected-resource",
                false
            ),
            [
                "https://example.com/.well-known/oauth-protected-resource/public/mcp",
                "https://example.com/.well-known/oauth-protected-resource",
            ]
        );
        assert_eq!(
            places(
                "https://auth.example.com/tenant1",
                "oauth-authorization-server",
                true
            ),
            [
                "https://auth.example.com/.well-known/oauth-authorization-server/tenant1",
                "https://auth.example.com/.well-known/openid-configuration/tenant1",
                "https://auth.example.com/tenant1/.well-known/openid-configuration",
                "https://auth.example.com/.well-known/oauth-authorization-server",
            ]
        );
        assert_eq!(
            places(
                "https://auth.example.com",
                "oauth-authorization-server",
                true
            ),
            [
                "https://auth.example.com/.well-known/oauth-authorization-server",
                "https://auth.example.com/.well-known/openid-configuration",
            ]
        );
    }

    #[test]
    fn only_safe_addresses_are_used() {
        let safe = |address: &str| safe(&Url::parse(address).unwrap());
        assert!(safe("https://slack.com/oauth/v2_user/authorize"));
        assert!(safe("http://localhost:8080/authorize"));
        assert!(safe("http://127.0.0.1:8080/authorize"));
        assert!(!safe("http://example.com/authorize"));
        assert!(!safe("file:///etc/passwd"));
        assert!(!safe("javascript:alert(1)"));
        assert!(covers("https://mcp.slack.com", "https://mcp.slack.com/mcp"));
        assert!(covers(
            "https://mcp.linear.app/mcp",
            "https://mcp.linear.app/mcp"
        ));
        assert!(!covers(
            "https://mcp.slack.com.evil.test",
            "https://mcp.slack.com/mcp"
        ));
        assert!(!covers(
            "https://mcp.slack.com/m",
            "https://mcp.slack.com/mcp"
        ));
    }

    #[test]
    fn encodings() {
        assert_eq!(base64(b"", STANDARD), "");
        assert_eq!(base64(b"f", STANDARD), "Zg==");
        assert_eq!(base64(b"fo", STANDARD), "Zm8=");
        assert_eq!(base64(b"foobar", STANDARD), "Zm9vYmFy");
        assert_eq!(base64(&[0xfb, 0xff], URL_SAFE), "-_8");
        // The example in the PKCE specification.
        assert_eq!(
            base64(
                &Sha256::digest(b"dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
                URL_SAFE
            ),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        assert_eq!(
            form_encoded(&[("a b", "c&d=é"), ("x", "")]),
            "a+b=c%26d%3D%C3%A9&x="
        );
    }
}
