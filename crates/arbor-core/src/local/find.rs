//! Finding the model servers running on this computer, and finding out what a model can do.
//!
//! Nobody should have to know a port number to use a model they already have running. Each
//! runtime listens in a place of its own unless told otherwise, so those places are tried, and
//! whatever answers with a list of models is offered. A server anywhere else is found by its
//! address.
//!
//! Two things are found out about a model, at very different cost. Whether it is there costs
//! one small request, and is asked often. Whether it can use tools, and how fast it is, means
//! having it answer something, which makes its server load it into memory: that is asked when
//! the model is set up, and when the person asks.

use std::time::{Duration, Instant};

use reqwest::Client;
use reqwest::header::AUTHORIZATION;
use serde::Serialize;
use serde_json::{Value, json};

use super::chat::{self, Ask, Endpoint, Piece};

/// How long a place on this computer gets to say whether a server is there.
const LOOK: Duration = Duration::from_millis(1500);
/// How long a server gets to list its models when asked by address.
const LIST: Duration = Duration::from_secs(8);
/// How long a model gets to answer when it is tried. Loading it comes out of this.
const TRY: Duration = Duration::from_secs(240);
/// Less room than this, in tokens, and a task with tools soon has none left.
const ROOM_NEEDED: u64 = 8_000;

/// Where each runtime listens unless it was told otherwise: what it is called, its port, and
/// the path it takes chat completions under.
const USUAL: [(&str, u16, &str); 9] = [
    ("Ollama", 11434, "/v1"),
    ("LM Studio", 1234, "/v1"),
    ("llama.cpp", 8080, "/v1"),
    ("vLLM", 8000, "/v1"),
    ("SGLang", 30000, "/v1"),
    ("Jan", 1337, "/v1"),
    ("Docker Model Runner", 12434, "/engines/v1"),
    ("KoboldCpp", 5001, "/v1"),
    ("text-generation-webui", 5000, "/v1"),
];

/// A model server that was found, and the models it has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Found {
    /// What kind of server it is, as far as can be told.
    pub label: String,
    /// Where it takes chat completions from.
    pub url: String,
    pub models: Vec<FoundModel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FoundModel {
    /// What the server calls it.
    pub id: String,
    /// What is known of it in a few words, such as its size.
    pub note: Option<String>,
    /// It does not run on this computer: the server passes what it is sent on to a service
    /// elsewhere. What such a model is given leaves the machine, and may be charged for.
    pub elsewhere: bool,
}

/// What came of having a model answer something.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Tried {
    /// Why it cannot be given tasks, if it cannot.
    pub problem: Option<String>,
    /// Whether it called the tool it was offered. `None` when it never got that far.
    pub tools: Option<bool>,
    /// Whether it read the picture it was shown. `None` when it never got that far.
    pub sees: Option<bool>,
    /// How fast it writes, in tokens a second, when its server says how much it wrote.
    pub tokens_per_second: Option<u32>,
    /// Things worth knowing that do not stand in its way.
    pub notes: Vec<String>,
}

/// Look in the usual places on this computer and return the servers found there that have at
/// least one model.
pub async fn find(http: &Client) -> Vec<Found> {
    let looks: Vec<_> = USUAL
        .iter()
        .map(|&(usual, port, path)| {
            let http = http.clone();
            tokio::spawn(async move {
                let url = format!("http://127.0.0.1:{port}{path}");
                let (known, models) = models_of(&http, &url, None, LOOK).await.ok()?;
                (!models.is_empty()).then(|| Found {
                    label: known.unwrap_or_else(|| match port {
                        // Half of what serves models listens here, and plenty that does not.
                        8080 | 8000 | 5000 => format!("A model server on port {port}"),
                        _ => usual.to_owned(),
                    }),
                    url,
                    models,
                })
            })
        })
        .collect();
    let mut found = Vec::new();
    for look in looks {
        if let Ok(Some(server)) = look.await {
            found.push(server);
        }
    }
    found
}

/// The models the server at `url` has, for a person who typed its address. `Err` says why
/// there is no list.
pub async fn models_at(http: &Client, url: &str, key: Option<&str>) -> Result<Found, String> {
    let (label, models) = models_of(http, url, key, LIST).await?;
    Ok(Found {
        label: label.unwrap_or_else(|| "A model server".to_owned()),
        url: url.to_owned(),
        models,
    })
}

/// Whether `at` is there to be asked: its server answers, and has the model. `Err` says what
/// is wrong, for the person.
pub async fn reach(http: &Client, at: &Endpoint) -> Result<(), String> {
    let (_, models) = models_of(http, &at.url, at.key.as_deref(), LIST).await?;
    // A server that lists nothing may still serve what it is asked for.
    if models.is_empty() || models.iter().any(|model| same_model(&model.id, &at.model)) {
        return Ok(());
    }
    Err(format!(
        "Its server is running, but has no model called {}. It has: {}.",
        at.model,
        models
            .iter()
            .take(8)
            .map(|model| model.id.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

/// Whether a server's name for a model is the one asked for. Ollama leaves `:latest` off or
/// on as it pleases.
fn same_model(listed: &str, wanted: &str) -> bool {
    let plain = |name: &str| name.strip_suffix(":latest").unwrap_or(name).to_lowercase();
    plain(listed) == plain(wanted)
}

/// What kind of server is at `url`, when it gives itself away, and its models.
async fn models_of(
    http: &Client,
    url: &str,
    key: Option<&str>,
    within: Duration,
) -> Result<(Option<String>, Vec<FoundModel>), String> {
    let listed = get(http, &format!("{url}/models"), key, within).await?;
    let Some(entries) = listed["data"].as_array().or(listed["models"].as_array()) else {
        return Err(format!(
            "Something answers at {}, but not with a list of models. Is that a model server's address?",
            crate::agent::origin(url)
        ));
    };
    let mut models: Vec<FoundModel> = entries
        .iter()
        .filter_map(|entry| entry["id"].as_str().or(entry["name"].as_str()))
        .filter(|id| !id.trim().is_empty())
        .map(|id| FoundModel {
            id: id.to_owned(),
            note: None,
            elsewhere: false,
        })
        .collect();
    // Each runtime signs the models it lists in its own way.
    let owner = entries
        .first()
        .and_then(|entry| entry["owned_by"].as_str())
        .unwrap_or_default();
    let label = match owner.to_lowercase().as_str() {
        "library" | "ollama" => Some("Ollama"),
        "llamacpp" | "llama.cpp" => Some("llama.cpp"),
        "vllm" => Some("vLLM"),
        "sglang" => Some("SGLang"),
        "organization_owner" => Some("LM Studio"),
        "koboldcpp" => Some("KoboldCpp"),
        "docker" => Some("Docker Model Runner"),
        "jan" | "cortex" => Some("Jan"),
        _ => None,
    };
    if label == Some("Ollama") {
        ollama_details(http, url, &mut models).await;
    }
    Ok((label.map(str::to_owned), models))
}

/// Where Ollama's own interface is, given where it takes chat completions from.
fn ollama_root(url: &str) -> &str {
    url.strip_suffix("/v1").unwrap_or(url)
}

/// What Ollama says of its models beyond their names: how large each is, and which of them it
/// only passes on to its cloud.
async fn ollama_details(http: &Client, url: &str, models: &mut [FoundModel]) {
    let Ok(tags) = get(http, &format!("{}/api/tags", ollama_root(url)), None, LOOK).await else {
        return;
    };
    for entry in tags["models"].as_array().into_iter().flatten() {
        let name = entry["name"].as_str().unwrap_or_default();
        let Some(model) = models.iter_mut().find(|model| model.id == name) else {
            continue;
        };
        model.elsewhere = entry["remote_host"]
            .as_str()
            .is_some_and(|host| !host.is_empty());
        let details = &entry["details"];
        let note: Vec<&str> = [&details["parameter_size"], &details["quantization_level"]]
            .into_iter()
            .filter_map(Value::as_str)
            .filter(|part| !part.is_empty())
            .collect();
        if !note.is_empty() {
            model.note = Some(note.join(", "));
        }
    }
}

async fn get(
    http: &Client,
    url: &str,
    key: Option<&str>,
    within: Duration,
) -> Result<Value, String> {
    let site = crate::agent::origin(url);
    let mut request = http.get(url).timeout(within);
    if let Some(key) = key.filter(|key| !key.is_empty()) {
        request = request.header(AUTHORIZATION, format!("Bearer {key}"));
    }
    let response = request.send().await.map_err(|error| {
        if error.is_timeout() {
            format!("The server at {site} took too long to answer.")
        } else {
            format!("Nothing is answering at {site}. Is the model's server running?")
        }
    })?;
    match response.status().as_u16() {
        200..300 => {}
        401 | 403 => {
            return Err(format!(
                "The server at {site} wants a key, or does not take this one."
            ));
        }
        404 => {
            return Err(format!(
                "The server at {site} has no list of models at this address."
            ));
        }
        status => return Err(format!("The server at {site} answered {status}.")),
    }
    let body = response
        .bytes()
        .await
        .map_err(|_| format!("The answer from {site} broke off."))?;
    serde_json::from_slice(&body).map_err(|_| {
        format!("Something answers at {site}, but not with a list of models. Is that a model server's address?")
    })
}

/// Have the model at `at` answer something small, to find out whether it can use tools and how
/// fast it is. This makes its server load it, which for a large model takes a while.
pub async fn try_model(http: &Client, at: &Endpoint, effort: Option<&str>) -> Tried {
    let mut tried = Tried {
        problem: None,
        tools: None,
        sees: None,
        tokens_per_second: None,
        notes: Vec::new(),
    };
    let tool = json!({
        "type": "function",
        "function": {
            "name": "report",
            "description": "Report the answer.",
            "parameters": {
                "type": "object",
                "properties": { "answer": { "type": "string", "description": "The answer." } },
                "required": ["answer"],
            },
        },
    });
    let question = [json!({
        "role": "user",
        "content": "What is 2 + 3? Do not answer in words: call the `report` tool with the answer.",
    })];
    let tools = [tool];
    let ask = Ask {
        messages: &question,
        tools: &tools,
        most_tokens: 1_024,
        effort,
        plain: false,
    };
    let asked = tokio::time::timeout(TRY, chat::complete(http, at, ask, &mut |_| {})).await;
    match asked {
        Err(_) => {
            tried.problem = Some(format!(
                "It did not answer within {} minutes. Its server may still be loading it: try again in a while.",
                TRY.as_secs() / 60
            ));
            return tried;
        }
        Ok(Err(refused)) if refused.no_tools() => {
            tried.tools = Some(false);
            tried.problem = Some(format!(
                "Its server says this model cannot be given tools ({}). Without them it cannot \
                 run a command or open a file, so it cannot be given tasks. Choose a model that \
                 can use tools.",
                refused.message
            ));
            return tried;
        }
        Ok(Err(failed)) => {
            tried.problem = Some(failed.to_string());
            return tried;
        }
        Ok(Ok(reply)) => {
            if reply.reasoning.chars().count() > 600 {
                tried.notes.push(
                    "It thinks at length before it answers, even over a sum. If its tasks take \
                     long, try a lower setting under \"How hard it thinks\"."
                        .to_owned(),
                );
            }
            let called = reply.calls.iter().any(|call| call.name == "report");
            tried.tools = Some(called);
            if !called {
                tried.problem = Some(
                    "It was offered a tool and asked to call it, and answered in words instead. \
                     A model that does not call tools cannot run a command or open a file, so it \
                     cannot be given tasks. Choose a model that can use tools."
                        .to_owned(),
                );
                return tried;
            }
        }
    }

    // How fast it writes, now that it is loaded: from its first word to its last.
    let count = [
        json!({ "role": "user", "content": "Count from 1 to 40, with a space between the numbers." }),
    ];
    let ask = Ask {
        messages: &count,
        tools: &[],
        most_tokens: 160,
        effort,
        plain: false,
    };
    let mut first: Option<Instant> = None;
    let mut heard = |_: Piece<'_>| {
        first.get_or_insert_with(Instant::now);
    };
    if let Ok(Ok(reply)) =
        tokio::time::timeout(TRY, chat::complete(http, at, ask, &mut heard)).await
        && let (Some(first), Some(written)) =
            (first, reply.tokens_out.filter(|written| *written >= 8))
    {
        let took = first.elapsed().as_secs_f64();
        if took > 0.05 {
            tried.tokens_per_second = Some((written as f64 / took).round().max(1.0) as u32);
        }
    }
    if let Some(speed) = tried.tokens_per_second.filter(|speed| *speed < 8) {
        tried.notes.push(format!(
            "It writes about {speed} tokens a second here, which is slow: a task of a few steps \
             will take minutes."
        ));
    }
    if let Some(room) = room_of(http, at).await.filter(|room| *room < ROOM_NEEDED) {
        tried.notes.push(format!(
            "Ollama is running it with room for {room} tokens, which a task with tools soon \
             fills, and a model that has run out of room forgets what it was asked. Raise \
             \"Context length\" in Ollama's settings to 16,000 or more."
        ));
    }
    tried.sees = Some(sees(http, at, effort).await);
    tried
}

/// A small square of plain red, as a PNG in base64: what a model is shown to find out whether
/// it reads pictures.
const RED: &str = "iVBORw0KGgoAAAANSUhEUgAAAEAAAABACAIAAAAlC+aJAAAAT0lEQVR42u3PQQkAAAgEsIty/dMYyQi+hcEKLNO+FgEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQGBywI6LQEAwyG+sAAAAABJRU5ErkJggg==";

/// Whether the model at `at` reads a picture: it is shown a red square and asked its colour. A
/// server that will not take the picture, or a wrong answer, is a no.
async fn sees(http: &Client, at: &Endpoint, effort: Option<&str>) -> bool {
    let question = [json!({
        "role": "user",
        "content": [
            { "type": "text", "text": "What colour is this picture? Answer in one word." },
            { "type": "image_url", "image_url": { "url": format!("data:image/png;base64,{RED}") } },
        ],
    })];
    let ask = Ask {
        messages: &question,
        tools: &[],
        most_tokens: 1_024,
        effort,
        plain: false,
    };
    matches!(
        tokio::time::timeout(TRY, chat::complete(http, at, ask, &mut |_| {})).await,
        Ok(Ok(reply)) if reply
            .text
            .to_lowercase()
            .split(|c: char| !c.is_alphabetic())
            .any(|word| word == "red")
    )
}

/// How much room the model's server has given it, in tokens, when the server says. Only
/// Ollama does, and only of a model it has loaded: it gives a model far less room than the
/// model could use unless it is told otherwise.
pub(crate) async fn room_of(http: &Client, at: &Endpoint) -> Option<u64> {
    let running = get(
        http,
        &format!("{}/api/ps", ollama_root(&at.url)),
        None,
        LOOK,
    )
    .await
    .ok()?;
    running["models"].as_array()?.iter().find(|model| {
        [&model["name"], &model["model"]]
            .into_iter()
            .filter_map(Value::as_str)
            .any(|name| same_model(name, &at.model))
    })?["context_length"]
        .as_u64()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::local::stand_in::{self, Turn};
    use axum::Router;
    use axum::routing::get as on_get;
    use std::net::{Ipv4Addr, SocketAddr};

    /// A pretend Ollama: its list of models in both of the ways it gives it, and what it is
    /// running. Returns where it takes chat completions from.
    fn ollama(room: u64) -> String {
        let listener =
            std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let listener = tokio::net::TcpListener::from_std(listener).unwrap();
        let router = Router::new()
            .route(
                "/v1/models",
                on_get(|| async {
                    axum::Json(json!({ "object": "list", "data": [
                        { "id": "qwen3:4b", "object": "model", "owned_by": "library" },
                        { "id": "kimi:cloud", "object": "model", "owned_by": "library" },
                        { "id": "tiny:latest", "object": "model", "owned_by": "library" },
                    ] }))
                }),
            )
            .route(
                "/api/tags",
                on_get(|| async {
                    axum::Json(json!({ "models": [
                        { "name": "qwen3:4b", "details": { "parameter_size": "4.0B", "quantization_level": "Q4_K_M" } },
                        { "name": "kimi:cloud", "remote_host": "https://ollama.com:443", "details": { "parameter_size": "1T", "quantization_level": "" } },
                    ] }))
                }),
            )
            .route(
                "/api/ps",
                on_get(move || async move {
                    axum::Json(json!({ "models": [{ "name": "stand-in:latest", "model": "stand-in:latest", "context_length": room }] }))
                }),
            );
        tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        url
    }

    #[tokio::test]
    async fn a_servers_models_are_listed_with_what_is_known_of_them() {
        let http = chat::client().unwrap();
        let url = ollama(4096);
        let found = models_at(&http, &url, None).await.unwrap();
        assert_eq!(found.label, "Ollama");
        assert_eq!(found.url, url);
        assert_eq!(
            found.models,
            [
                FoundModel {
                    id: "qwen3:4b".into(),
                    note: Some("4.0B, Q4_K_M".into()),
                    elsewhere: false
                },
                // Passed on to a service elsewhere: not this computer's own.
                FoundModel {
                    id: "kimi:cloud".into(),
                    note: Some("1T".into()),
                    elsewhere: true
                },
                FoundModel {
                    id: "tiny:latest".into(),
                    note: None,
                    elsewhere: false
                },
            ]
        );

        // Any other server is taken as it comes.
        let plain = stand_in::serve(Vec::new());
        let found = models_at(&http, &plain.url, None).await.unwrap();
        assert_eq!(found.label, "A model server");
        assert_eq!(
            found.models,
            [FoundModel {
                id: "stand-in".into(),
                note: None,
                elsewhere: false
            }]
        );

        let nobody = models_at(&http, "http://127.0.0.1:1/v1", None)
            .await
            .unwrap_err();
        assert!(
            nobody.contains("Nothing is answering at http://127.0.0.1:1"),
            "{nobody}"
        );
        // Something that is not a model server at all.
        let wrong = models_at(&http, &format!("{}/chat", plain.url), None)
            .await
            .unwrap_err();
        assert!(wrong.contains("no list of models"), "{wrong}");
    }

    #[tokio::test]
    async fn a_model_is_there_or_what_is_wrong_is_said() {
        let http = chat::client().unwrap();
        let url = ollama(4096);
        let at = |model: &str| Endpoint {
            url: url.clone(),
            model: model.into(),
            key: None,
            at_once: 1,
        };
        assert_eq!(reach(&http, &at("qwen3:4b")).await, Ok(()));
        // With or without the tag Ollama leaves off.
        assert_eq!(reach(&http, &at("tiny")).await, Ok(()));
        assert_eq!(reach(&http, &at("QWEN3:4b")).await, Ok(()));
        let missing = reach(&http, &at("inkling-2-mini")).await.unwrap_err();
        assert!(
            missing.contains(
                "no model called inkling-2-mini. It has: qwen3:4b, kimi:cloud, tiny:latest."
            ),
            "{missing}"
        );
        let gone = Endpoint {
            url: "http://127.0.0.1:1/v1".into(),
            model: "m".into(),
            key: None,
            at_once: 1,
        };
        assert!(
            reach(&http, &gone)
                .await
                .unwrap_err()
                .contains("Nothing is answering")
        );
    }

    #[tokio::test]
    async fn trying_a_model_says_whether_it_uses_tools_and_how_fast_it_is() {
        let http = chat::client().unwrap();

        let server = stand_in::serve(vec![
            Turn::calls(&[("report", json!({ "answer": "5" }))]),
            Turn::says("1 2 3 4 5 6 7 8 9 10"),
        ]);
        let tried = try_model(&http, &server.endpoint(), Some("low")).await;
        assert_eq!((tried.problem.as_deref(), tried.tools), (None, Some(true)));
        let asked = server.asked();
        assert_eq!(asked[0]["tools"][0]["function"]["name"], "report");
        assert_eq!(asked[0]["reasoning_effort"], "low");
        assert!(asked[1].get("tools").is_none());
        // Its server had nothing to say to the picture: it is taken not to see.
        assert_eq!(tried.sees, Some(false));

        // Offered the tool, it answered in words.
        let server = stand_in::serve(vec![Turn::says("The answer is 5.")]);
        let tried = try_model(&http, &server.endpoint(), None).await;
        assert_eq!(tried.tools, Some(false));
        assert!(tried.problem.unwrap().contains("answered in words"));
        assert_eq!(server.left(), 0);

        // Its server will not give it tools at all.
        let server = stand_in::serve(vec![Turn::Fails(
            400,
            r#"{"error":{"message":"stand-in does not support tools"}}"#.into(),
        )]);
        let tried = try_model(&http, &server.endpoint(), None).await;
        assert_eq!(tried.tools, Some(false));
        assert!(tried.problem.unwrap().contains("cannot be given tools"));

        // Something else is wrong: nothing is concluded about tools.
        let server = stand_in::serve(vec![Turn::Fails(
            500,
            r#"{"error":{"message":"out of memory"}}"#.into(),
        )]);
        let tried = try_model(&http, &server.endpoint(), None).await;
        assert_eq!(tried.tools, None);
        assert_eq!(
            tried.problem.as_deref(),
            Some("out of memory (the server answered 500)")
        );
    }

    #[tokio::test]
    async fn trying_a_model_says_whether_it_reads_pictures() {
        let http = chat::client().unwrap();
        let works = || {
            vec![
                Turn::calls(&[("report", json!({ "answer": "5" }))]),
                Turn::says("1 2 3 4 5 6 7 8 9 10"),
            ]
        };

        let mut turns = works();
        turns.push(Turn::says("Red."));
        let server = stand_in::serve(turns);
        let tried = try_model(&http, &server.endpoint(), None).await;
        assert_eq!((tried.problem.as_deref(), tried.sees), (None, Some(true)));
        let shown = &server.asked()[2]["messages"][0]["content"];
        assert_eq!(shown[0]["type"], "text");
        assert!(
            shown[1]["image_url"]["url"]
                .as_str()
                .unwrap()
                .starts_with("data:image/png;base64,iVBOR")
        );

        // It answered, but not with the colour.
        let mut turns = works();
        turns.push(Turn::says("It is a blue square."));
        let server = stand_in::serve(turns);
        let tried = try_model(&http, &server.endpoint(), None).await;
        assert_eq!((tried.problem.as_deref(), tried.sees), (None, Some(false)));

        // Its server will not take pictures: the model still works, without the computer.
        let mut turns = works();
        turns.push(Turn::Fails(
            400,
            r#"{"error":{"message":"this model does not support images"}}"#.into(),
        ));
        let server = stand_in::serve(turns);
        let tried = try_model(&http, &server.endpoint(), None).await;
        assert_eq!((tried.problem.as_deref(), tried.tools), (None, Some(true)));
        assert_eq!(tried.sees, Some(false));

        // One that was never asked has not been tried for it.
        let server = stand_in::serve(vec![Turn::says("The answer is 5.")]);
        assert_eq!(try_model(&http, &server.endpoint(), None).await.sees, None);
    }

    #[tokio::test]
    async fn too_little_room_in_ollama_is_pointed_out() {
        let http = chat::client().unwrap();
        let at = |room| Endpoint {
            url: ollama(room),
            model: "stand-in".into(),
            key: None,
            at_once: 1,
        };
        assert_eq!(room_of(&http, &at(4096)).await, Some(4096));
        assert_eq!(
            room_of(
                &http,
                &Endpoint {
                    model: "other".into(),
                    ..at(4096)
                }
            )
            .await,
            None
        );
        // Not Ollama: nothing to ask.
        let plain = stand_in::serve(Vec::new());
        assert_eq!(room_of(&http, &plain.endpoint()).await, None);
        assert_eq!(
            ollama_root("http://127.0.0.1:11434/v1"),
            "http://127.0.0.1:11434"
        );
        assert!(
            same_model("tiny:latest", "tiny")
                && same_model("Tiny", "tiny:latest")
                && !same_model("tiny:4b", "tiny")
        );
    }
}
