//! Reading a watch's source: calling the read-only tool, getting the address, or running the
//! command, and taking what comes back apart into the entries its reading names.
//!
//! No model is involved. A read has [`READ_SECS`] for each thing it asks and takes in at most
//! [`MOST_BYTES`]; a source that returns a page at a time is asked for the rest, up to
//! [`MOST_ITEMS`] items. Whatever goes wrong is a [`Failure`] that says what kind of trouble
//! it is, so that the watch can show it and wait as long as suits it. A failure is never an
//! empty read: nothing is taken to have gone because the source could not be asked.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use reqwest::{Client, Url};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt};

use super::TroubleKind;
use super::reading::{Fetched, MOST_ITEMS, Reading, next_page, parsed, shortened};
use crate::agent::ToolServer;
use crate::local::served::Connection;

/// How long a source has to answer one thing asked of it, in seconds.
pub const READ_SECS: u64 = 30;
/// The most a source may return to one thing asked of it, in bytes.
pub const MOST_BYTES: usize = 2 * 1024 * 1024;
/// The most pages one read asks for.
const MOST_PAGES: usize = 20;
/// The most of what a source returned that is kept to show, in characters.
const MOST_OF_A_SAMPLE: usize = 20_000;
/// The most of what a source said when it failed that is shown, in characters.
const MOST_SAID: usize = 300;

/// A source with everything it takes to read it: the values of what is sent along, and the
/// program and its arguments apart.
pub enum Resolved {
    Tool {
        server: ToolServer,
        tool: String,
        arguments: Value,
    },
    Address {
        url: String,
        headers: Vec<(String, String)>,
    },
    Command {
        program: String,
        args: Vec<String>,
        env: Vec<(String, String)>,
    },
}

/// Why a source could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub kind: TroubleKind,
    pub why: String,
    /// How long the source asked to be left alone, in seconds, where it said.
    pub wait_secs: Option<u64>,
}

impl Failure {
    fn new(kind: TroubleKind, why: impl Into<String>) -> Self {
        Self {
            kind,
            why: why.into(),
            wait_secs: None,
        }
    }

    /// A failure the source put in words of its own: by those words, a sign-in that ran out
    /// or a refusal for asking too often, and otherwise that it failed.
    fn said(why: String) -> Self {
        Self::new(kind_of(&why).unwrap_or(TroubleKind::Unreachable), why)
    }
}

/// What kind of trouble a source's own words say it is, if they say.
fn kind_of(said: &str) -> Option<TroubleKind> {
    let said = said.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|word| said.contains(word));
    if has(&[
        "rate limit",
        "ratelimit",
        "rate_limit",
        "too many requests",
        "429",
    ]) {
        Some(TroubleKind::TooOften)
    } else if has(&[
        "auth",
        "credential",
        "forbidden",
        "sign in",
        "signed in",
        "expired",
        "401",
        "403",
    ]) {
        Some(TroubleKind::SignIn)
    } else {
        None
    }
}

/// What one read brought back.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Read {
    pub fetched: Fetched,
    /// What the source returned to the first thing asked, as much of it as is kept, for the
    /// person and for the model that works out a reading.
    pub sample: String,
    /// What the tool takes as arguments, for a source that is one.
    pub schema: Option<Value>,
}

/// One answer of a source: what it returned, how it answered where that is a number, and how
/// long it asked to be left alone.
struct Answer {
    text: String,
    /// What it returned as data already, where it handed that over beside the text.
    data: Option<Value>,
    status: Option<u16>,
}

/// Read `source` as `reading` says, from `cwd` where it is a program.
pub async fn read(
    http: &Client,
    source: &Resolved,
    reading: &Reading,
    cwd: &Path,
) -> Result<Read, Failure> {
    let within = Duration::from_secs(READ_SECS);
    let mut connection = None;
    let mut schema = None;
    if let Resolved::Tool { server, tool, .. } = source {
        let (reached, listed) = open(http, server, cwd).await?;
        schema = Some(read_only(&listed, tool, &server.name)?);
        connection = Some(reached);
    }

    let mut read = Read {
        schema,
        ..Read::default()
    };
    let mut asked: Option<Value> = None;
    let mut number = reading.pages.as_ref().map_or(1, |pages| pages.first);
    let mut last: Option<Vec<Value>> = None;
    for page in 0..MOST_PAGES {
        let next = reading
            .pages
            .as_ref()
            .zip(asked.as_ref())
            .map(|(pages, value)| (pages.argument.as_str(), value));
        let answer = match source {
            Resolved::Tool {
                tool, arguments, ..
            } => {
                let Some(connection) = connection.as_mut() else {
                    break;
                };
                let mut arguments = match arguments {
                    Value::Object(named) => named.clone(),
                    _ => serde_json::Map::new(),
                };
                if let Some((argument, value)) = next {
                    arguments.insert(argument.to_owned(), value.clone());
                }
                let call = connection.call_whole(tool, Value::Object(arguments));
                let result = tokio::time::timeout(within, call).await.map_err(|_| {
                    Failure::new(
                        TroubleKind::Unreachable,
                        format!("`{tool}` did not answer within {READ_SECS} seconds."),
                    )
                })?;
                called(&result)?
            }
            Resolved::Address { url, headers } => get(http, url, headers, next, reading).await?,
            Resolved::Command { program, args, env } => {
                run(program, args, env, cwd, reading).await?
            }
        };
        if answer.text.len() > MOST_BYTES {
            return Err(Failure::new(
                TroubleKind::NoFit,
                format!(
                    "It returned more than {} MB, which is more than a watch reads.",
                    MOST_BYTES / (1024 * 1024)
                ),
            ));
        }
        let result = answer.data.unwrap_or_else(|| parsed(&answer.text));
        if page == 0 {
            read.sample = shortened(answer.text.trim(), MOST_OF_A_SAMPLE);
            read.fetched.status = answer.status;
        }
        let (found, list) = reading.entries(&result).map_err(|why| {
            let returned = shortened(answer.text.trim(), MOST_SAID);
            let why = format!("{why} It returned: {returned}");
            // A source that refuses often says so in what it returns, and not by failing.
            Failure::new(kind_of(&returned).unwrap_or(TroubleKind::NoFit), why)
        })?;
        if page == 0 {
            read.fetched.list = list;
            read.fetched.vague = reading.nothing_there(&result);
        }
        // A source that takes no notice of the page it is asked for returns the same one.
        if last.as_ref() == Some(&found) && !found.is_empty() {
            break;
        }
        let none = found.is_empty();
        read.fetched.entries.extend(found.iter().cloned());
        last = Some(found);
        if read.fetched.entries.len() > MOST_ITEMS {
            read.fetched.entries.truncate(MOST_ITEMS);
            read.fetched.cut = true;
            break;
        }
        let Some(pages) = reading.pages.as_ref().filter(|_| list) else {
            break;
        };
        match next_page(pages, &result, number) {
            Some(_) if pages.cursor.is_none() && none => {
                read.fetched.whole = true;
                break;
            }
            Some(next) if asked.as_ref() != Some(&next) => {
                if read.fetched.entries.len() >= MOST_ITEMS || page + 1 == MOST_PAGES {
                    read.fetched.cut = true;
                    break;
                }
                asked = Some(next);
                number = number.saturating_add(1);
            }
            Some(_) => break,
            None => {
                read.fetched.whole = true;
                break;
            }
        }
        if matches!(source, Resolved::Command { .. }) {
            break;
        }
    }
    Ok(read)
}

/// Reach a tool server and hear what tools it has.
async fn open(
    http: &Client,
    server: &ToolServer,
    cwd: &Path,
) -> Result<(Connection, Vec<Value>), Failure> {
    Connection::open(http, server, cwd)
        .await
        .map_err(|why| Failure::said(format!("The tool server `{}`{why}", server.name)))
}

/// The tools of `server` that it marks as only reading, as it lists them: the ones a watch
/// may read with.
pub async fn tools(http: &Client, server: &ToolServer, cwd: &Path) -> Result<Vec<Value>, String> {
    let (_, listed) = open(http, server, cwd)
        .await
        .map_err(|failure| failure.why)?;
    let only_read = |tool: &Value| tool["annotations"]["readOnlyHint"] == true;
    Ok(listed.into_iter().filter(only_read).collect())
}

/// What `tool` takes as arguments, if `server` has it and marks it as only reading. A watch
/// calls nothing else: a tool that is not so marked may change what it is asked about.
fn read_only(listed: &[Value], tool: &str, server: &str) -> Result<Value, Failure> {
    let Some(found) = listed.iter().find(|listed| listed["name"] == tool) else {
        return Err(Failure::new(
            TroubleKind::Refused,
            format!("The tool server `{server}` has no tool `{tool}`."),
        ));
    };
    if found["annotations"]["readOnlyHint"] != true {
        return Err(Failure::new(
            TroubleKind::Refused,
            format!(
                "The tool server `{server}` does not mark `{tool}` as read-only, so a watch \
                 may not call it."
            ),
        ));
    }
    Ok(found["inputSchema"].clone())
}

/// What a tool gave back: its data where it handed data over, and otherwise its text.
fn called(result: &Value) -> Result<Answer, Failure> {
    let texts: Vec<&str> = result["content"]
        .as_array()
        .map(|blocks| {
            blocks
                .iter()
                .filter_map(|block| block["text"].as_str())
                .collect()
        })
        .unwrap_or_default();
    if result["isError"] == true {
        let said = shortened(texts.join("\n").trim(), MOST_SAID);
        return Err(Failure::said(match said.is_empty() {
            true => "The tool failed and did not say why.".to_owned(),
            false => said,
        }));
    }
    let data = match result.get("structuredContent") {
        Some(data) if !data.is_null() => Some(data.clone()),
        // Several texts are several things: each is read for what it is.
        _ if texts.len() > 1 => Some(Value::Array(
            texts.iter().map(|text| parsed(text)).collect(),
        )),
        _ => None,
    };
    let text = match (&data, texts.is_empty()) {
        (Some(data), true) => data.to_string(),
        _ => texts.join("\n"),
    };
    Ok(Answer {
        text,
        data,
        status: None,
    })
}

/// Read up to [`MOST_BYTES`] and one more from `from`, which is how more than that is told
/// from exactly that.
async fn limited(mut from: impl AsyncRead + Unpin) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut piece = [0u8; 16 * 1024];
    while bytes.len() <= MOST_BYTES {
        match from.read(&mut piece).await {
            Ok(0) | Err(_) => break,
            Ok(read) => bytes.extend_from_slice(&piece[..read]),
        }
    }
    bytes
}

/// GET `url`, and nothing else, with `page` as one of its parameters where a page is asked.
async fn get(
    http: &Client,
    url: &str,
    headers: &[(String, String)],
    page: Option<(&str, &Value)>,
    reading: &Reading,
) -> Result<Answer, Failure> {
    let unreachable = |why: String| Failure::new(TroubleKind::Unreachable, why);
    let mut address = Url::parse(url)
        .map_err(|error| unreachable(format!("The address cannot be read: {error}.")))?;
    if let Some((parameter, value)) = page {
        let value = match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        let others: Vec<(String, String)> = address
            .query_pairs()
            .filter(|(name, _)| name != parameter)
            .map(|(name, value)| (name.into_owned(), value.into_owned()))
            .collect();
        address
            .query_pairs_mut()
            .clear()
            .extend_pairs(others)
            .append_pair(parameter, &value);
    }
    let mut request = http.get(address).timeout(Duration::from_secs(READ_SECS));
    for (name, value) in headers {
        request = request.header(name, value);
    }
    // Without the address: it can have a key in it, and this is shown.
    let mut response = request.send().await.map_err(|error| {
        let error = error.without_url();
        unreachable(match (error.is_timeout(), error.is_connect()) {
            (true, _) => format!("It did not answer within {READ_SECS} seconds."),
            (_, true) => "It could not be reached: nothing answers there.".to_owned(),
            _ => format!("It could not be reached: {error}."),
        })
    })?;
    let status = response.status();
    let wait_secs = response
        .headers()
        .get("retry-after")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok());
    let mut bytes = Vec::new();
    while bytes.len() <= MOST_BYTES {
        match response.chunk().await {
            Ok(Some(chunk)) => bytes.extend_from_slice(&chunk),
            Ok(None) => break,
            Err(error) => {
                return Err(unreachable(format!(
                    "Its answer broke off: {}.",
                    error.without_url()
                )));
            }
        }
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    let code = status.as_u16();
    let said = || shortened(text.trim(), MOST_SAID);
    match code {
        429 => Err(Failure {
            kind: TroubleKind::TooOften,
            why: "It refused for being asked too often (429).".to_owned(),
            wait_secs,
        }),
        401 | 403 | 407 => Err(Failure::new(
            TroubleKind::SignIn,
            format!(
                "It refused what was sent to sign in with ({code}). {}",
                said()
            )
            .trim()
            .to_owned(),
        )),
        _ if !status.is_success() && !reading.tests_status() => Err(Failure {
            kind: TroubleKind::Unreachable,
            why: format!("It answered {code}. {}", said()).trim().to_owned(),
            wait_secs,
        }),
        _ => Ok(Answer {
            text,
            data: None,
            status: Some(code),
        }),
    }
}

/// Run a command with no shell and take what it prints.
async fn run(
    program: &str,
    args: &[String],
    env: &[(String, String)],
    cwd: &Path,
    reading: &Reading,
) -> Result<Answer, Failure> {
    let unreachable = |why: String| Failure::new(TroubleKind::Unreachable, why);
    let mut command = tokio::process::Command::new(program);
    command
        .args(args)
        .envs(env.iter().map(|(name, value)| (name, value)))
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command.spawn().map_err(|error| {
        unreachable(match error.kind() {
            std::io::ErrorKind::NotFound => {
                format!("`{program}` could not be started: there is no such program.")
            }
            _ => format!("`{program}` could not be started: {error}."),
        })
    })?;
    let pid = child.id();
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        return Err(unreachable(format!(
            "`{program}` could not be listened to."
        )));
    };
    let finished = async {
        let (printed, complained, exited) =
            tokio::join!(limited(stdout), limited(stderr), child.wait());
        (printed, complained, exited)
    };
    let within = Duration::from_secs(READ_SECS);
    let Ok((printed, complained, exited)) = tokio::time::timeout(within, finished).await else {
        // Whatever it started goes with it.
        #[cfg(unix)]
        if let Some(pid) = pid {
            crate::process::kill_group(pid);
        }
        let _ = pid;
        return Err(unreachable(format!(
            "`{program}` did not finish within {READ_SECS} seconds."
        )));
    };
    let code = exited.ok().and_then(|status| status.code());
    let text = String::from_utf8_lossy(&printed).into_owned();
    if code != Some(0) && !reading.tests_status() {
        let complained = String::from_utf8_lossy(&complained);
        let last = complained
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty());
        let how = match code {
            Some(code) => format!("`{program}` exited with {code}"),
            None => format!("`{program}` was stopped before it finished"),
        };
        return Err(Failure::said(match last {
            Some(last) => format!("{how}: {}", shortened(last.trim(), MOST_SAID)),
            None => format!("{how}."),
        }));
    }
    Ok(Answer {
        text,
        data: None,
        status: code.and_then(|code| u16::try_from(code).ok()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_a_tool_gives_back_is_read_as_data_or_as_text() {
        // One text that holds data, as GitHub's server answers.
        let one = called(&json!({ "content": [{ "type": "text", "text": "[{\"number\":1}]" }] }))
            .unwrap();
        assert_eq!((one.text.as_str(), one.data), ("[{\"number\":1}]", None));
        // Data handed over beside the text is what is read.
        let both = called(&json!({
            "content": [{ "type": "text", "text": "1 pull request" }],
            "structuredContent": { "pulls": [{ "number": 1 }] },
        }))
        .unwrap();
        assert_eq!(both.data, Some(json!({ "pulls": [{ "number": 1 }] })));
        // Several texts are several things.
        let many = called(&json!({ "content": [
            { "type": "text", "text": "{\"id\":1}" }, { "type": "text", "text": "plain" },
        ]}))
        .unwrap();
        assert_eq!(many.data, Some(json!([{ "id": 1 }, "plain"])));

        let failed = called(
            &json!({ "isError": true, "content": [{ "type": "text", "text": "API rate limit exceeded" }] }),
        );
        assert_eq!(failed.err().unwrap().kind, TroubleKind::TooOften);
        let failed = called(
            &json!({ "isError": true, "content": [{ "type": "text", "text": "Bad credentials" }] }),
        );
        assert_eq!(failed.err().unwrap().kind, TroubleKind::SignIn);
        let failed = called(&json!({ "isError": true, "content": [] }));
        assert_eq!(failed.err().unwrap().kind, TroubleKind::Unreachable);
    }

    #[test]
    fn only_a_tool_marked_read_only_may_be_called() {
        let listed = [
            json!({ "name": "list", "annotations": { "readOnlyHint": true }, "inputSchema": { "type": "object" } }),
            json!({ "name": "merge", "annotations": { "readOnlyHint": false } }),
            json!({ "name": "unmarked" }),
        ];
        assert_eq!(
            read_only(&listed, "list", "hub").unwrap(),
            json!({ "type": "object" })
        );
        for tool in ["merge", "unmarked"] {
            let refused = read_only(&listed, tool, "hub").unwrap_err();
            assert_eq!(refused.kind, TroubleKind::Refused);
            assert!(refused.why.contains("does not mark"), "{}", refused.why);
        }
        assert!(
            read_only(&listed, "gone", "hub")
                .unwrap_err()
                .why
                .contains("has no tool")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_command_is_run_with_no_shell_and_what_it_prints_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let ran = async |program: &str, args: &[&str], reading: &Reading| {
            let command = Resolved::Command {
                program: program.into(),
                args: args.iter().map(|arg| (*arg).to_owned()).collect(),
                env: vec![("WATCHED".into(), "yes".into())],
            };
            read(&Client::new(), &command, reading, dir.path()).await
        };
        std::fs::write(dir.path().join("alerts.json"), "[{\"id\":1},{\"id\":2}]").unwrap();
        let reading = Reading::default();
        let found = ran("cat", &["alerts.json"], &reading).await.unwrap();
        assert_eq!(found.fetched.entries.len(), 2);
        assert!(found.fetched.list && found.sample.contains("\"id\":1"));
        assert_eq!(found.fetched.status, Some(0));

        // Nothing is expanded or piped: the words are the program's own arguments.
        let said = ran("echo", &["$WATCHED", "|", "wc"], &reading)
            .await
            .unwrap();
        assert_eq!(said.fetched.entries, [json!("$WATCHED | wc")]);
        let given = ran("printenv", &["WATCHED"], &reading).await.unwrap();
        assert_eq!(given.fetched.entries, [json!("yes")]);

        // One that fails is a failed read, unless the condition goes by how it exited.
        let failed = ran("cat", &["missing.json"], &reading).await.unwrap_err();
        assert_eq!(failed.kind, TroubleKind::Unreachable);
        assert!(failed.why.contains("exited with 1"), "{}", failed.why);
        let by_exit: Reading = serde_json::from_value(json!({
            "when": [{ "path": "$status", "is": "not_equal", "value": 0 }],
        }))
        .unwrap();
        let exited = ran("cat", &["missing.json"], &by_exit).await.unwrap();
        assert_eq!(exited.fetched.status, Some(1));
        let missing = ran("no-such-program-here", &[], &reading)
            .await
            .unwrap_err();
        assert!(missing.why.contains("no such program"));
    }
}
