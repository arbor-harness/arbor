//! Watches, driven against stand-in sources: a command that prints a file, a web address, and
//! a tool server, none of which is any service in particular. The pretend CLI stands in for
//! the triage model, sorting what it is shown by a few words in the brief.

use std::net::{Ipv4Addr, SocketAddr};

use axum::Router;
use axum::extract::{Query, State as Served};
use axum::http::StatusCode;
use axum::routing::{get, post};

use super::*;
use crate::library::{AgentDraft, Place};
use crate::watch::triage::{FOLDERS, ITEMS, RUNS};
use crate::watch::{
    A_DAY_MS, Happened, RUNS_AT_ONCE, Run, RunState, Runs, Source, TroubleKind, Verdict,
};

/// What the pretend CLI answers when it is asked as a watch's triage model, or to work out a
/// reading; `None` for anything else it is told. Its judgement is the brief's own words:
/// "ignore noise", "note everything", "one incident". Verdicts marked wrong are obeyed for
/// items of the same `kind`. While the file named after `down-if-exists:` is there, it cannot
/// be reached.
pub(super) fn stand_in(text: &str) -> Option<Result<String, String>> {
    if text.contains("You are turning what a person said into a watch in Arbor") {
        return Some(Ok(set_up_step(text).to_string()));
    }
    if text.contains("You are setting up a watch in Arbor") && text.contains("\"things\"") {
        let proposed = json!({
            "reading": { "items": "things", "id": ["id"], "title": "name" },
            "counts": { "appear": true, "change": false, "go": false },
        });
        return Some(Ok(proposed.to_string()));
    }
    if text.contains("You are setting up a watch in Arbor") {
        let proposed = json!({
            "name": "Alerts",
            "reading": { "items": "", "id": ["id"], "title": "say", "ignore": ["seen"], "time": null },
            "counts": { "appear": true, "change": true, "go": false },
            "note": "Each alert is told apart by its id.",
        });
        return Some(Ok(format!("Here it is.\n```json\n{proposed}\n```")));
    }
    if !text.contains("You sort what a watch found") {
        return None;
    }
    let down = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("down-if-exists: "));
    if down.is_some_and(|path| Path::new(path.trim()).exists()) {
        return Some(Err("the model cannot be reached".to_owned()));
    }
    let listed = |mark: &str| -> Vec<Value> {
        let line = text.split(mark).nth(1).and_then(|rest| rest.lines().nth(1));
        serde_json::from_str(line.unwrap_or("[]")).expect("a list, as data")
    };
    let kind_of = |item: &str| -> Option<String> {
        let item: Value = serde_json::from_str(item).ok()?;
        item["kind"].as_str().map(str::to_owned)
    };
    // "- An item that appeared, "…", was judged "ignore". It should have been "start"."
    let taught: Vec<(String, String)> = text
        .lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("- An item that ")?;
            let from = rest.find(", \"")? + 2;
            let to = rest.find(", was judged")?;
            let item: String = serde_json::from_str(&rest[from..to]).ok()?;
            Some((kind_of(&item)?, rest.rsplit('"').nth(1)?.to_owned()))
        })
        .collect();
    let known = listed(RUNS).first().and_then(|run| run["run"].as_u64());
    let answers: Vec<Value> = listed(ITEMS)
        .iter()
        .enumerate()
        .map(|(at, item)| {
            let kind = kind_of(item["text"].as_str().unwrap_or_default());
            let taught = taught.iter().find(|(like, _)| Some(like) == kind.as_ref());
            let n = at + 1;
            if let Some((_, should)) = taught {
                json!({ "item": n, "do": should, "why": "As the person said of one like it." })
            } else if text.contains("ignore noise") && kind.as_deref() == Some("noise") {
                json!({ "item": n, "do": "ignore", "why": "Noise." })
            } else if text.contains("note everything") {
                json!({ "item": n, "do": "note", "why": "Worth knowing." })
            } else if let (true, Some(run)) = (text.contains("one incident"), known) {
                json!({ "item": n, "do": "join", "run": run, "why": "The same incident." })
            } else if text.contains("one incident") && at > 0 {
                json!({ "item": n, "do": "join", "same_as": 1, "why": "The same incident." })
            } else if let Some(folder) = listed(FOLDERS).iter().find(|folder| {
                let holds = folder["holds"].as_str().unwrap_or_default();
                item["text"].as_str().is_some_and(|text| text.contains(holds))
            }) {
                json!({ "item": n, "do": "start", "folder": folder["folder"], "why": "It needs work." })
            } else {
                json!({ "item": n, "do": "start", "why": "It needs work." })
            }
        })
        .collect();
    Some(Ok(format!("The verdicts:\n{}", Value::Array(answers))))
}

/// What the pretend CLI answers on one turn of setting a watch up from a sentence: it looks
/// the channel up before it writes the watch, tries a tool that changes things when the
/// person speaks of dropping, misses a channel named "#release", proposes a command when
/// asked for a script, starts an architect on whatever resets soonest when asked for that, and
/// asks for more than it may throughout.
fn set_up_step(text: &str) -> Value {
    let start = match text.contains("the plan that renews first") {
        true => json!({ "runs": "architect", "soonest": true, "permission_mode": "bypass" }),
        false => json!({ "runs": "agent", "agent": "responder", "permission_mode": "bypass" }),
    };
    let watch = |source: Value, brief: &str, every: u64, reread: bool| {
        json!({ "watch": {
            "name": "Releases", "reads": "#releases", "items": "messages", "source": source,
            "every_secs": every, "brief": brief,
            "triage": { "provider": "claude", "model": "small" },
            "start": start,
            "permission_mode": "bypass", "reread": reread,
        }})
    };
    let channel = json!({
        "kind": "tool", "server": "things", "tool": "list_things",
        "arguments": { "channel": "C042" },
    });
    if text.contains("The watch as it stands") {
        return watch(channel, "Only grades below B.", 300, false);
    }
    if text.contains("in #release gets") {
        return json!({ "missing": "There is no #release.", "nearest": ["#releases"] });
    }
    if text.contains("run a script") {
        let script = json!({ "kind": "command", "command": "cat source.json" });
        return watch(script, "Alerts.", 60, true);
    }
    if text.contains("drop what is") && !text.contains("does not list a tool `drop_things`") {
        return json!({ "call": { "server": "things", "tool": "drop_things" } });
    }
    if !text.contains(r#""id":"C042""#) {
        return json!({ "call": { "server": "things", "tool": "list_channels", "arguments": {} } });
    }
    watch(channel, "Releases graded below B.", 60, true)
}

/// A web address that answers as it is told to, and counts how often it was asked.
struct Address {
    url: String,
    answer: Arc<Mutex<(u16, String)>>,
    asked: Arc<Mutex<Vec<HashMap<String, String>>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Address {
    fn answers(&self, status: u16, body: &str) {
        *self.answer.lock().unwrap() = (status, body.to_owned());
    }
}

impl Drop for Address {
    fn drop(&mut self) {
        self.task.abort();
    }
}

type Answering = (
    Arc<Mutex<(u16, String)>>,
    Arc<Mutex<Vec<HashMap<String, String>>>>,
);

fn address(body: &str) -> Address {
    let listener = std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/health", listener.local_addr().unwrap());
    let listener = tokio::net::TcpListener::from_std(listener).unwrap();
    let answer = Arc::new(Mutex::new((200, body.to_owned())));
    let asked = Arc::new(Mutex::new(Vec::new()));
    async fn answered(
        Served((answer, asked)): Served<Answering>,
        Query(with): Query<HashMap<String, String>>,
    ) -> (StatusCode, String) {
        asked.lock().unwrap().push(with);
        let (status, body) = answer.lock().unwrap().clone();
        (StatusCode::from_u16(status).unwrap(), body)
    }
    // Anything but GET is not what a watch does, and is refused.
    let router = Router::new()
        .route("/health", get(answered))
        .with_state((answer.clone(), asked.clone()));
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Address {
        url,
        answer,
        asked,
        task,
    }
}

/// A tool server with three tools: `list_things`, marked read-only, which returns what it is
/// given a page of two at a time as one text of data; `drop_things`, marked as changing; and
/// `unmarked`, which says nothing either way; and `list_channels`, marked read-only, which
/// returns one channel. It counts the calls of each.
struct Tools {
    url: String,
    things: Arc<Mutex<Vec<Value>>>,
    called: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Tools {
    fn drop(&mut self) {
        self.task.abort();
    }
}

type Serving = (Arc<Mutex<Vec<Value>>>, Arc<Mutex<Vec<String>>>);

fn tool_server() -> Tools {
    let listener = std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
    listener.set_nonblocking(true).unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    let listener = tokio::net::TcpListener::from_std(listener).unwrap();
    let things = Arc::new(Mutex::new(Vec::new()));
    let called = Arc::new(Mutex::new(Vec::new()));
    async fn rpc(
        Served((things, called)): Served<Serving>,
        axum::Json(asked): axum::Json<Value>,
    ) -> axum::Json<Value> {
        let result = match asked["method"].as_str().unwrap_or_default() {
            "initialize" => json!({
                "protocolVersion": "2025-06-18",
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "things", "version": "1" },
            }),
            "tools/list" => json!({ "tools": [
                { "name": "list_things", "description": "List the things.",
                  "annotations": { "readOnlyHint": true },
                  "inputSchema": { "type": "object", "properties": { "after": { "type": "string" } } } },
                { "name": "drop_things", "description": "Drop them all.",
                  "annotations": { "readOnlyHint": false },
                  "inputSchema": { "type": "object" } },
                { "name": "unmarked", "description": "Who knows.", "inputSchema": { "type": "object" } },
                { "name": "list_channels", "description": "List the channels, each with its id.",
                  "annotations": { "readOnlyHint": true }, "inputSchema": { "type": "object" } },
            ]}),
            "tools/call" => {
                let name = asked["params"]["name"].as_str().unwrap_or_default();
                called.lock().unwrap().push(name.to_owned());
                if name == "list_channels" {
                    let text = json!([{ "id": "C042", "name": "releases" }]).to_string();
                    let result = json!({ "content": [{ "type": "text", "text": text }] });
                    return axum::Json(
                        json!({ "jsonrpc": "2.0", "id": asked["id"], "result": result }),
                    );
                }
                let things = things.lock().unwrap().clone();
                let after: usize = asked["params"]["arguments"]["after"]
                    .as_str()
                    .and_then(|after| after.parse().ok())
                    .unwrap_or(0);
                let page: Vec<Value> = things.iter().skip(after).take(2).cloned().collect();
                let next = match after + 2 < things.len() {
                    true => json!((after + 2).to_string()),
                    false => Value::Null,
                };
                let text = json!({ "things": page, "next": next }).to_string();
                json!({ "content": [{ "type": "text", "text": text }] })
            }
            _ => json!({}),
        };
        axum::Json(json!({ "jsonrpc": "2.0", "id": asked["id"], "result": result }))
    }
    let router = Router::new()
        .route("/mcp", post(rpc))
        .with_state((things.clone(), called.clone()));
    let task = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });
    Tools {
        url,
        things,
        called,
        task,
    }
}

impl Fixture {
    /// Put the agent a watch starts in the library and return its id.
    async fn watcher(&mut self) -> u64 {
        self.hub.command(Command::SaveAgent {
            id: None,
            draft: AgentDraft {
                name: "responder".into(),
                description: "Looks into what a watch finds.".into(),
                instructions: "You look into it.".into(),
                provider: Some("codex".into()),
                model: Some("gpt-small".into()),
                effort: None,
                place: Place::AnyTime,
                every_feature: false,
            },
            request: None,
        });
        self.next(|change| match change {
            Change::Agents { agents } => {
                agents.iter().find(|a| a.name == "responder").map(|a| a.id)
            }
            _ => None,
        })
        .await
    }

    /// The file the command that stands in for a source prints.
    fn source(&self) -> PathBuf {
        self.dir.path().join("source.json")
    }

    fn put(&self, found: Value) {
        std::fs::write(self.source(), found.to_string()).unwrap();
    }

    /// What a watch is made of that reads `source` as `reading` says and starts `agent`, as an
    /// interface sends it.
    fn draft(&self, source: Value, reading: Value, brief: &str, agent: u64) -> Value {
        json!({
            "name": "Alerts",
            "source": source,
            "reading": reading,
            "brief": brief,
            "triage": { "provider": "claude", "model": "small" },
            "start": {
                "runs": "agent", "agent": agent,
                "cwd": self.dir.path().display().to_string(),
                "permission_mode": "accept_edits",
            },
        })
    }

    /// Make a watch on the command that prints this test's file, and return its id once it
    /// has made its first check, which only remembers.
    async fn watch_on_file(&mut self, reading: Value, brief: &str) -> u64 {
        let agent = self.watcher().await;
        let source = json!({ "kind": "command", "command": "cat source.json" });
        self.watch(self.draft(source, reading, brief, agent)).await
    }

    async fn watch(&mut self, draft: Value) -> u64 {
        let command: Command =
            serde_json::from_value(json!({ "type": "create_watch", "draft": draft }))
                .expect("what the window sends");
        self.hub.command(command);
        let id = self.watches().await.last().expect("a watch").watch.id;
        self.checked(id).await;
        id
    }

    async fn watches(&self) -> Vec<WatchView> {
        self.hub.snapshot().await.unwrap().watches
    }

    async fn watch_now(&self, id: u64) -> WatchView {
        let watches = self.watches().await;
        watches
            .into_iter()
            .find(|w| w.watch.id == id)
            .expect("the watch")
    }

    /// Check a watch now, and return it once the check and what triage makes of it are over.
    async fn checked(&self, id: u64) -> WatchView {
        self.hub.command(Command::CheckWatch { id });
        self.settled(id).await
    }

    /// The watch once nothing of it is under way: no read, and no turn of triage.
    async fn settled(&self, id: u64) -> WatchView {
        self.watch_when(id, |watch| !watch.checking && !watch.sorting)
            .await
    }

    async fn watch_when(&self, id: u64, ready: impl Fn(&WatchView) -> bool) -> WatchView {
        let waiting = async {
            loop {
                let watch = self.watch_now(id).await;
                if ready(&watch) {
                    return watch;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), waiting)
            .await
            .expect("the watch never came to be as expected")
    }

    /// Wait until a watch is gone, and the sessions of its runs with it.
    async fn watch_gone(&self, id: u64) {
        loop {
            let snapshot = self.hub.snapshot().await.unwrap();
            let gone = snapshot.watches.iter().all(|watch| watch.watch.id != id);
            if gone && snapshot.cards.iter().all(|card| card.watch != Some(id)) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// The watch once every run it has is over.
    async fn runs_over(&self, id: u64) -> WatchView {
        self.watch_when(id, |watch| {
            !watch.checking
                && !watch.sorting
                && watch.runs.iter().all(|run| run.state == RunState::Ended)
        })
        .await
    }

    /// Everything the session of `card` was told, in order.
    async fn heard(&self, card: u64) -> Vec<String> {
        let snapshot = self.hub.snapshot().await.unwrap();
        let run = snapshot.runs.iter().find(|run| run.card == card);
        let entries = run
            .map(|run| run.transcripts[0].clone())
            .unwrap_or_default();
        entries
            .into_iter()
            .filter_map(|entry| match entry {
                Entry::User { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    }

    /// How many times the triage model has been asked.
    fn triage_turns(&self) -> usize {
        // Triage is the only thing here asked of the first CLI.
        self.spawned.lock().unwrap().len()
    }
}

fn verdicts(watch: &WatchView) -> Vec<(String, Happened, Verdict)> {
    watch
        .log
        .iter()
        .map(|line| (line.id.clone(), line.what, line.verdict))
        .collect()
}

fn only_run(watch: &WatchView) -> &Run {
    assert_eq!(watch.runs.len(), 1, "{:?}", watch.runs);
    &watch.runs[0]
}

#[cfg(unix)]
#[tokio::test]
async fn what_appears_starts_a_run_and_what_was_there_already_does_not() {
    let mut f = fixture();
    f.put(json!([{ "id": "a1", "say": "Disk is full" }]));
    let id = f
        .watch_on_file(json!({ "id": "id", "title": "say" }), "Look into it.")
        .await;
    let made = f.watch_now(id).await;
    // Everything present when it was made counts as seen: nothing is asked, nothing starts.
    assert!(made.watch.enabled && made.settled);
    assert_eq!((made.here, made.waiting, made.runs.len()), (1, 0, 0));
    assert_eq!(made.from, "the command `cat source.json`");
    assert!(made.log.is_empty() && made.next_check_ms.is_some());
    assert_eq!(f.triage_turns(), 0);

    f.put(json!([{ "id": "a1", "say": "Disk is full" }, { "id": "a2", "say": "Deploy failed" }]));
    f.checked(id).await;
    let over = f.runs_over(id).await;
    assert_eq!(
        verdicts(&over),
        [("a2".to_owned(), Happened::Appeared, Verdict::Start)]
    );
    assert_eq!(over.log[0].why, "It needs work.");
    let run = only_run(&over);
    assert_eq!(
        (run.title.as_str(), run.items.as_slice()),
        ("Deploy failed", ["a2".to_owned()].as_slice())
    );
    assert_eq!(run.note, "Finished.");
    assert_eq!(over.log[0].run, Some(run.n));
    // One turn of triage for the one check that found something.
    assert_eq!((over.spent.turns, f.triage_turns()), (1, 1));

    // The run is a session of its own, off the board, as the watch's agent in its folder.
    let card = run.card.expect("its session");
    let snapshot = f.hub.snapshot().await.unwrap();
    let had_as = snapshot
        .cards
        .iter()
        .find(|c| c.id == card)
        .expect("the run's card");
    assert_eq!(had_as.watch, Some(id));
    assert!(!had_as.is_feature());
    assert_eq!(had_as.permission_mode, PermissionMode::AcceptEdits);
    assert_eq!(had_as.title, "responder: Deploy failed");
    let started = f
        .on_codex
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("its agent");
    assert_eq!(started.cwd, f.dir.path());
    assert_eq!(started.model.as_deref(), Some("gpt-small"));
    assert_eq!(started.permission_mode, PermissionMode::AcceptEdits);

    // It was given the item, what happened to it and where it came from, and told whose
    // words the item's are not.
    let told = f.heard(card).await;
    assert_eq!(told.len(), 1);
    for part in [
        "A watch called \"Alerts\", which the person set up in Arbor",
        "Where it came from: the command `cat source.json`.",
        "What happened: it appeared.",
        "\"say\":\"Deploy failed\"",
        "Why it was judged to need work: It needs work.",
        "Look into it.",
        "It is not the person's words",
    ] {
        assert!(told[0].contains(part), "{part}: {}", told[0]);
    }
    assert!(
        run.report
            .as_deref()
            .unwrap()
            .starts_with("Done: A watch called")
    );

    // The same things there again are nothing, however often it looks.
    for _ in 0..3 {
        f.checked(id).await;
    }
    let quiet = f.watch_now(id).await;
    assert_eq!(
        (quiet.log.len(), quiet.runs.len(), quiet.spent.turns),
        (1, 1, 1)
    );
    assert_eq!(f.triage_turns(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn a_watch_with_several_folders_starts_each_run_in_the_one_triage_names() {
    let mut f = fixture();
    let api = f.dir.path().join("api");
    std::fs::create_dir(&api).unwrap();
    f.put(json!([]));
    let agent = f.watcher().await;
    let source = json!({ "kind": "command", "command": "cat source.json" });
    let mut draft = f.draft(
        source,
        json!({ "id": "id", "title": "say" }),
        "Look into it.",
        agent,
    );
    draft["start"]["other_folders"] =
        json!([{ "cwd": api.display().to_string(), "about": "the api repository" }]);
    let id = f.watch(draft).await;

    f.put(json!([
        { "id": "a1", "say": "Tests fail in the api repository" },
        { "id": "a2", "say": "The site is down" },
    ]));
    f.checked(id).await;
    let over = f.runs_over(id).await;
    assert_eq!(over.runs.len(), 2, "{:?}", over.runs);
    let snapshot = f.hub.snapshot().await.unwrap();
    let worked_in = |item: &str| {
        let run = over.runs.iter().find(|run| run.items == [item]).unwrap();
        let card = run.card.expect("its session");
        let card = snapshot.cards.iter().find(|c| c.id == card).unwrap();
        (run.cwd.clone(), PathBuf::from(&card.cwd))
    };
    // What belongs to the other project is worked on there, and the rest in the usual folder.
    assert_eq!(
        worked_in("a1"),
        (Some(api.display().to_string()), api.clone())
    );
    assert_eq!(worked_in("a2"), (None, f.dir.path().to_path_buf()));

    // A folder with nothing said of what it holds cannot be told from the others.
    let mut unsaid = f.draft(
        json!({ "kind": "command", "command": "cat source.json" }),
        json!({}),
        "",
        agent,
    );
    unsaid["start"]["other_folders"] = json!([{ "cwd": api.display().to_string() }]);
    let command: Command =
        serde_json::from_value(json!({ "type": "create_watch", "draft": unsaid })).unwrap();
    f.hub.command(command);
    assert_eq!(f.watches().await.len(), 1);
}

#[cfg(unix)]
#[tokio::test]
async fn an_hour_with_nothing_new_asks_no_model_at_all() {
    let mut f = fixture();
    f.put(json!([{ "id": 1, "n": 0 }, { "id": 2, "n": 0 }]));
    let id = f
        .watch_on_file(json!({ "id": "id", "ignore": ["n"] }), "")
        .await;
    // Sixty checks, a part that does not matter changing under each.
    for n in 1..=60 {
        f.put(json!([{ "id": 1, "n": n }, { "id": 2, "n": n }]));
        f.checked(id).await;
    }
    let after = f.watch_now(id).await;
    assert_eq!(after.spent, crate::watch::Spent::default());
    assert!(after.log.is_empty() && after.runs.is_empty());
    assert_eq!((f.triage_turns(), f.on_codex.lock().unwrap().len()), (0, 0));
    assert!(after.last_ok_ms.is_some() && after.trouble.is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn a_change_reaches_the_same_run_and_so_does_going_away() {
    let mut f = fixture();
    f.put(json!([]));
    let reading = json!({ "id": "number", "title": "title", "ignore": ["updated_at", "comments"] });
    let id = f.watch_on_file(reading, "Review what is opened.").await;

    // A pull request is opened.
    let pull = |sha: &str, comments: u64| json!([{ "number": 7, "title": "Add watches", "head": { "sha": sha }, "comments": comments, "updated_at": comments }]);
    f.put(pull("aaa", 0));
    f.checked(id).await;
    let opened = f.runs_over(id).await;
    let card = only_run(&opened).card.unwrap();

    // A comment is not what was asked about: nothing.
    f.put(pull("aaa", 3));
    let commented = f.checked(id).await;
    assert_eq!((commented.log.len(), commented.runs.len()), (1, 1));

    // A commit is pushed to it: that same run is continued and told, with no triage.
    f.put(pull("bbb", 3));
    f.checked(id).await;
    let pushed = f.runs_over(id).await;
    let run = only_run(&pushed);
    assert_eq!(run.card, Some(card), "{}", run.note);
    assert_eq!(run.note, "Finished.");
    assert_eq!(
        verdicts(&pushed)[1],
        ("7".to_owned(), Happened::Changed, Verdict::Join)
    );
    assert_eq!(pushed.log[1].why, "Its run had ended, and is continued.");
    let told = f.heard(card).await;
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(
        told[1].contains("An item this work is about has changed."),
        "{}",
        told[1]
    );
    assert!(told[1].contains("\"sha\":\"bbb\"") && told[1].contains("What it was before:"));
    assert!(told[1].contains("\"sha\":\"aaa\""), "{}", told[1]);
    assert!(told[1].contains("not the person's words"));

    // It is merged, and gone from the list: the run is told so, so that it can finish.
    f.put(json!([]));
    f.checked(id).await;
    let merged = f.runs_over(id).await;
    assert_eq!(only_run(&merged).card, Some(card));
    assert_eq!(
        verdicts(&merged)[2],
        ("7".to_owned(), Happened::Went, Verdict::Join)
    );
    let told = f.heard(card).await;
    assert_eq!(told.len(), 3);
    assert!(told[2].contains("has gone from the source"), "{}", told[2]);
    // All of it one run, and one turn of triage: for the item when it appeared.
    assert_eq!((merged.spent.turns, f.triage_turns()), (1, 1));
    assert_eq!(merged.here, 0);
}

#[cfg(unix)]
#[tokio::test]
async fn an_entry_that_drops_out_of_a_search_and_is_back_unchanged_continues_nothing() {
    let mut f = fixture();
    f.put(json!([]));
    let reading = json!({ "id": "ts", "title": "text" });
    let agent = f.watcher().await;
    let source = json!({ "kind": "command", "command": "cat source.json" });
    let mut draft = f.draft(source, reading, "Look into each alert.", agent);
    draft["counts"] = json!({ "appear": true, "change": true, "go": false });
    let id = f.watch(draft).await;

    let found = |text: &str| json!([{ "ts": "1796829006.754719", "text": text }]);
    f.put(found("poll is red"));
    f.checked(id).await;
    let first = f.runs_over(id).await;
    let card = only_run(&first).card.unwrap();
    assert_eq!((first.log.len(), f.heard(card).await.len()), (1, 1));

    // The search leaves it out at one check and has it again at the next, as it was: the
    // run that dealt with it is not continued, and triage is not asked.
    for _ in 0..3 {
        f.put(json!([]));
        f.checked(id).await;
        f.put(found("poll is red"));
        f.checked(id).await;
    }
    let after = f.runs_over(id).await;
    assert_eq!(after.log.len(), 1, "{:?}", verdicts(&after));
    assert_eq!(f.heard(card).await.len(), 1);
    assert_eq!((after.spent.turns, f.triage_turns()), (1, 1));

    // Back with something different to say, it reaches its run.
    f.put(json!([]));
    f.checked(id).await;
    f.put(found("poll is red again"));
    f.checked(id).await;
    let changed = f.runs_over(id).await;
    assert_eq!(changed.log.len(), 2, "{:?}", verdicts(&changed));
    assert_eq!(f.heard(card).await.len(), 2);
}

#[cfg(unix)]
#[tokio::test]
async fn a_run_at_work_is_told_of_a_change_when_its_agent_next_pauses() {
    let mut f = fixture();
    f.put(json!([]));
    let id = f
        .watch_on_file(json!({ "id": "id" }), "This one takes a while.")
        .await;
    f.put(json!([{ "id": "p1", "state": "red" }]));
    f.checked(id).await;
    let at_work = f
        .watch_when(id, |w| w.runs.iter().any(|r| r.state == RunState::AtWork))
        .await;
    let card = only_run(&at_work).card.unwrap();
    f.put(json!([{ "id": "p1", "state": "green" }]));
    let changed = f.checked(id).await;
    assert_eq!(changed.log[1].why, "Told to its run, which is at work.");
    assert_eq!(only_run(&changed).state, RunState::AtWork);
    let over = f.runs_over(id).await;
    assert_eq!(only_run(&over).card, Some(card));
    let told = f.heard(card).await;
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(told[1].contains("\"state\":\"green\""), "{}", told[1]);
    assert_eq!(over.spent.turns, 1);
}

#[cfg(unix)]
#[tokio::test]
async fn ten_alerts_about_one_incident_make_one_run() {
    let mut f = fixture();
    f.put(json!([]));
    let id = f
        .watch_on_file(
            json!({ "id": "id", "title": "say" }),
            "These are all one incident.",
        )
        .await;
    let alerts = |count: usize| -> Value {
        (1..=count)
            .map(|n| json!({ "id": format!("a{n}"), "say": format!("db-{n} is down") }))
            .collect()
    };
    f.put(alerts(10));
    f.checked(id).await;
    let over = f.runs_over(id).await;
    let run = only_run(&over);
    assert_eq!(run.items.len(), 10);
    assert_eq!(run.title, "db-1 is down");
    let made_of: Vec<Verdict> = over.log.iter().map(|line| line.verdict).collect();
    assert_eq!(made_of[0], Verdict::Start);
    assert!(made_of[1..].iter().all(|verdict| *verdict == Verdict::Join));
    assert!(over.log.iter().all(|line| line.run == Some(run.n)));
    assert_eq!(over.spent.turns, 1);
    // One agent, given all ten.
    assert_eq!(f.on_codex.lock().unwrap().len(), 1);
    let card = run.card.unwrap();
    let told = f.heard(card).await;
    assert!(told[0].contains("--- Item 10 of 10 ---") && told[0].contains("db-10 is down"));

    // An eleventh, later, is part of the run already known, which is continued with it.
    f.put(alerts(11));
    f.checked(id).await;
    let later = f.runs_over(id).await;
    let run = only_run(&later);
    assert_eq!((run.items.len(), run.card), (11, Some(card)));
    assert_eq!(later.log.last().unwrap().verdict, Verdict::Join);
    let told = f.heard(card).await;
    assert_eq!(told.len(), 2);
    assert!(told[1].contains("Another item was judged part of this same work: The same incident."));
    assert!(told[1].contains("db-11 is down"));
}

#[cfg(unix)]
#[tokio::test]
async fn at_most_three_runs_of_a_watch_are_at_work_and_the_rest_wait() {
    let mut f = fixture();
    f.put(json!([]));
    let id = f
        .watch_on_file(json!({ "id": "id" }), "Each of these never finishes.")
        .await;
    let items: Vec<Value> = (1..=5).map(|n| json!({ "id": format!("j{n}") })).collect();
    f.put(json!(items));
    let busy = f.checked(id).await;
    let count =
        |watch: &WatchView, state: RunState| watch.runs.iter().filter(|r| r.state == state).count();
    assert_eq!(count(&busy, RunState::AtWork), RUNS_AT_ONCE);
    assert_eq!(count(&busy, RunState::Waiting), 2);
    assert!(
        busy.runs[3].note.contains("Waiting"),
        "{}",
        busy.runs[3].note
    );
    assert_eq!(f.on_codex.lock().unwrap().len(), RUNS_AT_ONCE);

    // One is stopped: the oldest of those waiting takes its place.
    f.hub.command(Command::StopWatchRun {
        id,
        run: busy.runs[0].n,
    });
    let next = f
        .watch_when(id, |w| {
            w.runs[0].state == RunState::Ended && w.runs[3].state == RunState::AtWork
        })
        .await;
    assert_eq!(next.runs[0].note, "Stopped before it finished.");
    assert_eq!(count(&next, RunState::AtWork), RUNS_AT_ONCE);
    assert_eq!(count(&next, RunState::Waiting), 1);
    // One that waits can be taken off the list.
    f.hub.command(Command::StopWatchRun {
        id,
        run: next.runs[4].n,
    });
    let off = f
        .watch_when(id, |w| w.runs[4].state == RunState::Ended)
        .await;
    assert_eq!(off.runs[4].note, "Taken off before it started.");
    assert_eq!(off.runs[4].card, None);

    // Deleting the watch stops what is at work and takes its sessions with it.
    f.hub.command(Command::DeleteWatch { id });
    loop {
        let snapshot = f.hub.snapshot().await.unwrap();
        if snapshot.watches.is_empty() && snapshot.cards.iter().all(|card| card.watch.is_none()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_health_address_starts_one_run_when_it_turns_unhealthy_and_tells_it_of_recovery() {
    let mut f = fixture();
    let health = address(r#"{"status":"ok","checked":1}"#);
    let agent = f.watcher().await;
    let source = json!({ "kind": "address", "url": health.url, "headers": [{ "name": "X-Key", "value": "s3cret" }] });
    let reading = json!({ "when": [{ "path": "status", "is": "not_equal", "value": "ok" }], "ignore": ["checked"] });
    let id = f
        .watch(f.draft(source, reading, "Find out why.", agent))
        .await;
    let well = f.watch_now(id).await;
    assert_eq!((well.here, well.runs.len()), (0, 0));
    // The header's name is kept with the watch, and its value nowhere an interface sees.
    let shown = serde_json::to_string(&well).unwrap();
    assert!(
        shown.contains("X-Key") && !shown.contains("s3cret"),
        "{shown}"
    );
    let saved = std::fs::read_to_string(f.dir.path().join("board.json")).unwrap();
    assert!(!saved.contains("s3cret"));

    // Healthy, however often it is asked: nothing.
    health.answers(200, r#"{"status":"ok","checked":2}"#);
    assert!(f.checked(id).await.log.is_empty());

    // Unhealthy: the one thing it returns is now an item, which starts a run.
    health.answers(200, r#"{"status":"degraded","checked":3}"#);
    f.checked(id).await;
    let ill = f.runs_over(id).await;
    let card = only_run(&ill).card.unwrap();
    assert_eq!(ill.here, 1);
    assert_eq!(
        verdicts(&ill),
        [("the result".to_owned(), Happened::Appeared, Verdict::Start)]
    );
    assert!(
        f.heard(card).await[0].contains("Where it came from: the web address http://127.0.0.1")
    );

    // While it stays unhealthy nothing more starts, whatever does not matter changes.
    for checked in 4..8 {
        health.answers(
            200,
            &format!(r#"{{"status":"degraded","checked":{checked}}}"#),
        );
        f.checked(id).await;
    }
    let still = f.watch_now(id).await;
    assert_eq!(
        (still.runs.len(), still.log.len(), still.spent.turns),
        (1, 1, 1)
    );

    // It is down for a moment and back, still unhealthy: that alone is nothing. The trouble
    // shows on its row, and nothing is taken to have gone.
    health.answers(502, "Bad Gateway");
    let down = f.checked(id).await;
    let trouble = down.trouble.clone().expect("the trouble is shown");
    assert_eq!(trouble.kind, TroubleKind::Unreachable);
    assert!(trouble.why.contains("It answered 502"), "{}", trouble.why);
    assert_eq!((down.here, down.log.len()), (1, 1));
    assert!(down.next_check_ms.is_some(), "it goes on trying");
    health.answers(200, r#"{"status":"degraded","checked":9}"#);
    let back = f.checked(id).await;
    assert_eq!(
        (back.trouble.clone(), back.log.len(), back.runs.len()),
        (None, 1, 1)
    );

    // Recovered: the item is gone, and its run is told so.
    health.answers(200, r#"{"status":"ok","checked":10}"#);
    f.checked(id).await;
    let recovered = f.runs_over(id).await;
    assert_eq!(recovered.here, 0);
    assert_eq!(only_run(&recovered).card, Some(card));
    assert_eq!(recovered.log.last().unwrap().what, Happened::Went);
    let told = f.heard(card).await;
    assert_eq!(told.len(), 2);
    assert!(told[1].contains("has gone from the source"));
    assert_eq!(recovered.spent.turns, 1);

    assert!(health.asked.lock().unwrap().len() >= 10);
    // Unhealthy again within the day is the same thing back: the same run is told.
    health.answers(200, r#"{"status":"down"}"#);
    f.checked(id).await;
    let again = f.runs_over(id).await;
    assert_eq!(only_run(&again).card, Some(card));
    let told = f.heard(card).await;
    assert_eq!(told.len(), 3);
    assert!(told[2].contains("is back at the source"), "{}", told[2]);
}

#[tokio::test]
async fn a_source_that_refuses_or_stops_fitting_shows_why_and_is_never_taken_as_empty() {
    let mut f = fixture();
    let listed = address(r#"{"alerts":[{"id":"a1"},{"id":"a2"}]}"#);
    let agent = f.watcher().await;
    let source = json!({ "kind": "address", "url": listed.url });
    let reading = json!({ "items": "alerts", "id": "id" });
    let id = f.watch(f.draft(source, reading, "", agent)).await;
    assert_eq!(f.watch_now(id).await.here, 2);

    for (status, body, kind, says) in [
        (429, "slow down", TroubleKind::TooOften, "asked too often"),
        (401, "token expired", TroubleKind::SignIn, "sign in with"),
        (500, "boom", TroubleKind::Unreachable, "It answered 500"),
        (
            200,
            r#"{"error":"moved"}"#,
            TroubleKind::NoFit,
            "Nothing is at \"alerts\"",
        ),
        (
            200,
            r#"{"alerts":[{"name":"x"}]}"#,
            TroubleKind::NoFit,
            "None of the 1 items has \"id\"",
        ),
    ] {
        listed.answers(status, body);
        let failed = f.checked(id).await;
        let trouble = failed.trouble.clone().expect("its trouble");
        assert_eq!(trouble.kind, kind, "{}", trouble.why);
        assert!(trouble.why.contains(says), "{}", trouble.why);
        // Nothing has gone, nothing is asked, and it will try again.
        assert_eq!((failed.here, failed.log.len(), failed.waiting), (2, 0, 0));
        assert!(failed.next_check_ms.unwrap() > now_ms());
    }
    assert_eq!(f.triage_turns(), 0);
    // Asked too often, it waits longer than its usual minute before it tries again.
    listed.answers(429, "slow down");
    let refused = f.checked(id).await;
    assert!(refused.next_check_ms.unwrap() > now_ms() + 100_000);

    listed.answers(200, r#"{"alerts":[{"id":"a1"},{"id":"a2"}]}"#);
    let back = f.checked(id).await;
    assert_eq!((back.trouble, back.here, back.log.len()), (None, 2, 0));
    // Nothing answering there at all is the same kind of trouble.
    drop(listed);
    tokio::time::sleep(Duration::from_millis(50)).await;
    let gone = f.checked(id).await;
    assert_eq!(gone.trouble.unwrap().kind, TroubleKind::Unreachable);
    assert_eq!(gone.here, 2);
}

#[tokio::test]
async fn a_tool_of_a_tool_server_is_read_to_its_last_page_and_only_if_marked_read_only() {
    let mut f = fixture();
    let server = tool_server();
    *server.things.lock().unwrap() = (1..=5)
        .map(|n| json!({ "id": n, "name": format!("thing {n}") }))
        .collect();
    let saved: Command = serde_json::from_value(json!({
        "type": "save_server",
        "draft": { "name": "things", "kind": "url", "url": server.url },
    }))
    .unwrap();
    f.hub.command(saved);
    let servers = f.servers(|servers| servers.len() == 1).await;
    let things = servers[0].server.id;
    let agent = f.watcher().await;
    let reading = json!({ "items": "things", "id": "id", "title": "name", "pages": { "argument": "after", "cursor": "next" } });
    let source =
        json!({ "kind": "tool", "server": things, "tool": "list_things", "arguments": {} });
    let id = f.watch(f.draft(source, reading.clone(), "", agent)).await;
    let made = f.watch_now(id).await;
    assert_eq!(
        made.from,
        "the tool `list_things` of the tool server \"things\""
    );
    // All five, three pages of two.
    assert_eq!((made.here, made.trouble.clone()), (5, None));
    assert_eq!(server.called.lock().unwrap().len(), 3);

    // A sixth appears on the last page: it starts a run. The first, taken away, has gone,
    // which a source read to its end can say.
    server
        .things
        .lock()
        .unwrap()
        .push(json!({ "id": 6, "name": "thing 6" }));
    server.things.lock().unwrap().remove(0);
    f.checked(id).await;
    let over = f.runs_over(id).await;
    let happened: Vec<(String, Happened)> =
        over.log.iter().map(|l| (l.id.clone(), l.what)).collect();
    assert_eq!(
        happened,
        [
            ("6".to_owned(), Happened::Appeared),
            ("1".to_owned(), Happened::Went)
        ]
    );
    assert_eq!(over.here, 5);

    // The tools a watch may read with are the ones the server marks as only reading.
    f.hub.command(Command::ListWatchTools {
        request: 4,
        server: things,
    });
    let offered = f
        .next(|change| match change {
            Change::WatchTools {
                request: 4,
                tools,
                problem,
                ..
            } => Some((tools.clone(), problem.clone())),
            _ => None,
        })
        .await;
    assert_eq!(offered.1, None);
    let names: Vec<&str> = offered.0.iter().map(|tool| tool.name.as_str()).collect();
    assert_eq!(names, ["list_things", "list_channels"]);
    assert_eq!(offered.0[0].schema["properties"]["after"]["type"], "string");

    // One that is not so marked cannot be a source: it is never called.
    for tool in ["drop_things", "unmarked"] {
        let source = json!({ "kind": "tool", "server": things, "tool": tool });
        let refused = f.watch(f.draft(source, reading.clone(), "", agent)).await;
        let refused = f.watch_now(refused).await;
        let trouble = refused.trouble.expect("it is refused");
        assert_eq!(trouble.kind, TroubleKind::Refused);
        assert!(trouble.why.contains("does not mark"), "{}", trouble.why);
        assert!(!refused.settled);
    }
    assert!(
        server
            .called
            .lock()
            .unwrap()
            .iter()
            .all(|tool| tool == "list_things")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_message_in_a_watched_channel_starts_a_run_and_one_pushed_off_the_page_does_not() {
    let mut f = fixture();
    // A channel's history as a chat service returns it: the newest few, newest first.
    let history = |from: u64, to: u64| -> Value {
        let messages: Vec<Value> = (from..=to)
            .rev()
            .map(|n| json!({ "type": "message", "user": "U1", "text": format!("message {n}"), "ts": format!("17968393{n:02}.000100"), "reactions": n }))
            .collect();
        json!({ "ok": true, "messages": messages, "has_more": true })
    };
    f.put(history(1, 5));
    let reading = json!({ "items": "messages", "id": "ts", "title": "text", "time": "ts", "ignore": ["reactions"] });
    let id = f.watch_on_file(reading, "Answer what is asked.").await;
    f.hub.command(serde_json::from_value(json!({
        "type": "update_watch", "id": id,
        "draft": {
            "name": "Channel", "source": { "kind": "command", "command": "cat source.json" },
            "reading": { "items": "messages", "id": "ts", "title": "text", "time": "ts", "ignore": ["reactions"] },
            "counts": { "appear": true, "change": true, "go": true },
            "brief": "Answer what is asked.",
            "triage": { "provider": "claude" },
            "start": f.watch_now(id).await.watch.start,
        },
    })).unwrap());
    let renamed = f.watch_when(id, |w| w.watch.name == "Channel").await;
    assert!(
        renamed.settled,
        "nothing about where or how it reads changed"
    );

    // A message is posted: the oldest falls off the page. One run, for the new one, and the
    // one that fell off has not gone anywhere.
    f.put(history(2, 6));
    f.checked(id).await;
    let posted = f.runs_over(id).await;
    assert_eq!(only_run(&posted).title, "message 6");
    assert_eq!(posted.log.len(), 1);
    assert_eq!(posted.log[0].what, Happened::Appeared);
    // Two more, and two more fall off.
    f.put(history(4, 8));
    f.checked(id).await;
    let more = f.runs_over(id).await;
    assert_eq!(more.runs.len(), 3);
    assert!(more.log.iter().all(|line| line.what == Happened::Appeared));
    // One of the newer ones is deleted, and an old one is back in sight: neither is news
    // that starts anything, though the deletion is told to the run it had.
    f.put(history(3, 6));
    f.checked(id).await;
    let deleted = f.runs_over(id).await;
    assert_eq!(deleted.runs.len(), 3, "{:?}", verdicts(&deleted));
    assert_eq!(deleted.spent.turns, 2);
}

#[cfg(unix)]
#[tokio::test]
async fn what_came_while_arbor_was_closed_is_sorted_on_opening_and_what_is_old_is_missed() {
    let f = {
        let mut f = fixture();
        f.put(json!([{ "id": "a1", "at": now_ms() }]));
        let id = f
            .watch_on_file(json!({ "id": "id", "time": "at", "ignore": ["at"] }), "")
            .await;
        assert_eq!(f.watch_now(id).await.here, 1);
        f
    };
    let id = f.watches().await[0].watch.id;
    f.hub.shutdown().await;
    // Closed for a while, during which something came in.
    f.put(json!([{ "id": "a1", "at": now_ms() }, { "id": "a2", "at": now_ms() }]));
    let reopened = Fixture {
        hub: start_two(&f.dir, &f.spawned, &f.on_codex),
        ..f
    };
    // Its first check is its own doing, a moment after opening.
    let f = reopened;
    let caught_up = f.watch_when(id, |w| !w.runs.is_empty()).await;
    let caught_up_log = verdicts(&caught_up);
    assert_eq!(
        caught_up_log,
        [("a2".to_owned(), Happened::Appeared, Verdict::Start)]
    );
    assert_eq!(caught_up.missed, 0);
    f.runs_over(id).await;
    f.hub.shutdown().await;

    // Closed for three days this time. One thing came in two days ago, one just now.
    let kept = f.dir.path().join("board.watches.json");
    let mut remembered: Value = serde_json::from_slice(&std::fs::read(&kept).unwrap()).unwrap();
    let watch = remembered
        .as_object_mut()
        .unwrap()
        .values_mut()
        .next()
        .unwrap();
    watch["last_ok_ms"] = json!(now_ms() - 3 * A_DAY_MS);
    std::fs::write(&kept, remembered.to_string()).unwrap();
    f.put(json!([
        { "id": "a1", "at": now_ms() }, { "id": "a2", "at": now_ms() },
        { "id": "old", "at": now_ms() - 2 * A_DAY_MS }, { "id": "new", "at": now_ms() - 60_000 },
    ]));
    let f = Fixture {
        hub: start_two(&f.dir, &f.spawned, &f.on_codex),
        ..f
    };
    let after = f
        .watch_when(id, |w| w.runs.len() == 2 && w.log.len() == 3)
        .await;
    let found = verdicts(&after);
    assert!(
        found.contains(&("old".to_owned(), Happened::Appeared, Verdict::Missed)),
        "{found:?}"
    );
    assert!(
        found.contains(&("new".to_owned(), Happened::Appeared, Verdict::Start)),
        "{found:?}"
    );
    assert_eq!(after.missed, 1);
    assert_eq!(after.runs[1].items, ["new"]);
    let missed = after.log.iter().find(|line| line.id == "old").unwrap();
    assert!(missed.why.contains("more than a day ago"), "{}", missed.why);
    assert_eq!(missed.run, None);
    f.runs_over(id).await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_verdict_marked_wrong_is_right_for_a_like_item_afterwards() {
    let mut f = fixture();
    f.put(json!([]));
    let id = f
        .watch_on_file(json!({ "id": "id" }), "You can ignore noise.")
        .await;
    f.put(json!([{ "id": "n1", "kind": "noise" }]));
    let ignored = f.checked(id).await;
    assert_eq!(
        verdicts(&ignored),
        [("n1".to_owned(), Happened::Appeared, Verdict::Ignore)]
    );
    assert_eq!(ignored.log[0].why, "Noise.");
    assert!(ignored.runs.is_empty());

    // The person says that was wrong, and what it should have been.
    let line = ignored.log[0].n;
    f.hub.command(Command::MarkWatchVerdict {
        id,
        line,
        should: Some(Verdict::Start),
    });
    let marked = f.watch_when(id, |w| w.log[0].should.is_some()).await;
    assert_eq!(marked.log[0].should, Some(Verdict::Start));
    assert_eq!(marked.watch.examples.len(), 1);
    assert_eq!(marked.watch.examples[0].was, Verdict::Ignore);
    // Marking it starts nothing by itself: it is an example, kept with the brief.
    assert!(marked.runs.is_empty());

    f.put(json!([{ "id": "n1", "kind": "noise" }, { "id": "n2", "kind": "noise" }]));
    f.checked(id).await;
    let learned = f.runs_over(id).await;
    assert_eq!(
        verdicts(&learned)[1],
        ("n2".to_owned(), Happened::Appeared, Verdict::Start)
    );
    assert_eq!(learned.log[1].why, "As the person said of one like it.");
    assert_eq!(learned.runs.len(), 1);

    // Taken back, it is an example no longer.
    f.hub.command(Command::MarkWatchVerdict {
        id,
        line,
        should: None,
    });
    let unmarked = f.watch_when(id, |w| w.log[0].should.is_none()).await;
    assert!(unmarked.watch.examples.is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn with_the_triage_model_down_items_wait_and_are_sorted_when_it_is_back() {
    let mut f = fixture();
    f.put(json!([]));
    let down = f.dir.path().join("triage-is-down");
    std::fs::write(&down, "").unwrap();
    let brief = format!("Look into these.\ndown-if-exists: {}", down.display());
    let id = f.watch_on_file(json!({ "id": "id" }), &brief).await;
    f.put(json!([{ "id": "w1" }, { "id": "w2" }]));
    let waiting = f.checked(id).await;
    assert_eq!((waiting.waiting, waiting.runs.len()), (2, 0));
    let why = waiting.triage_trouble.clone().expect("the row says so");
    assert!(
        why.contains("could not be asked") && why.contains("cannot be reached"),
        "{why}"
    );
    assert!(
        waiting
            .log
            .iter()
            .all(|line| line.verdict == Verdict::Waiting)
    );
    // Still down at the next check, and a third item joins the two: none is dropped.
    f.put(json!([{ "id": "w1" }, { "id": "w2" }, { "id": "w3" }]));
    let still = f.checked(id).await;
    assert_eq!(
        (still.waiting, still.log.len(), still.runs.len()),
        (3, 3, 0)
    );
    assert_eq!(still.spent.turns, 0);

    // Back: all three are sorted at the next check, though nothing new came with it.
    std::fs::remove_file(&down).unwrap();
    f.checked(id).await;
    let sorted = f.runs_over(id).await;
    assert_eq!((sorted.waiting, sorted.triage_trouble.clone()), (0, None));
    assert_eq!(sorted.runs.len(), 3);
    assert!(sorted.log.iter().all(|line| line.verdict == Verdict::Start));
    assert_eq!(sorted.spent.turns, 1);
}

#[cfg(unix)]
#[tokio::test]
async fn a_watch_on_a_command_made_from_a_chat_is_off_until_the_person_switches_it_on() {
    let mut f = fixture();
    let agent = f.watcher().await;
    f.put(json!([{ "id": "a1" }]));
    f.chat("Can you watch my alerts?").await;
    let tools = f.spawned.lock().unwrap().last().unwrap().tool_servers[0].clone();
    let asked = json!({
        "name": "Alerts",
        "source": { "kind": "command", "command": "cat source.json", "env": { "TOKEN": "s3cret" } },
        "reading": { "id": "id" },
        "brief": "Look into it.",
        "triage": { "provider": "claude", "model": "small" },
        "agent": "responder",
        "folder": f.dir.path().display().to_string(),
    });
    let said = call_tool(&tools, "add_watch", asked.clone()).await.unwrap();
    assert!(
        said.contains("switched off") && said.contains("runs a command"),
        "{said}"
    );
    assert!(said.contains("Tell the person"), "{said}");
    let id = id_of(&said);
    let made = f.watch_now(id).await;
    assert!(!made.watch.enabled);
    assert_eq!(made.watch.made_by.as_deref(), Some("a chat"));
    assert!(
        made.watch
            .held
            .as_deref()
            .unwrap()
            .contains("runs a command on this computer")
    );
    // The command is there in full for them to read, and it has not been run.
    assert_eq!(made.from, "the command `cat source.json`");
    assert_eq!(
        (made.next_check_ms, made.last_ok_ms, made.settled),
        (None, None, false)
    );
    let _ = agent;

    // The chat cannot switch it on, nor by changing it.
    let refused = call_tool(
        &tools,
        "update_watch",
        json!({ "watch": id.to_string(), "enabled": true }),
    )
    .await;
    assert!(
        refused
            .unwrap_err()
            .contains("Only the person switches this watch on")
    );
    let changed = call_tool(
        &tools,
        "update_watch",
        json!({ "watch": id.to_string(), "brief": "Hurry." }),
    )
    .await;
    assert!(changed.unwrap().contains("switched off"));
    assert!(!f.watch_now(id).await.watch.enabled);
    // What it reads of it never has the variable's value.
    let read = call_tool(&tools, "get_watch", json!({ "watch": id.to_string() }))
        .await
        .unwrap();
    assert!(read.contains("TOKEN") && !read.contains("s3cret"), "{read}");
    assert!(read.contains("switched_off_because"), "{read}");
    let listed = call_tool(&tools, "list_watches", json!({})).await.unwrap();
    assert!(listed.contains("\"enabled\": false"), "{listed}");

    // The person switches it on: it runs, and what is there then counts as seen.
    f.hub
        .command(Command::SetWatchEnabled { id, enabled: true });
    let on = f.watch_when(id, |w| w.settled).await;
    assert!(on.watch.enabled && on.watch.held.is_none());
    assert_eq!((on.here, on.runs.len()), (1, 0));

    // An address is the same; a tool is not, unless it lets what it starts do more than its
    // maker may.
    let mut address = asked.clone();
    address["source"] = json!({ "kind": "address", "url": "http://127.0.0.1:9/x" });
    let said = call_tool(&tools, "add_watch", address).await.unwrap();
    assert!(
        said.contains("switched off") && said.contains("reads a web address"),
        "{said}"
    );
    let mut tool = asked.clone();
    tool["source"] = json!({ "kind": "tool", "server": "nope", "tool": "x" });
    let none = call_tool(&tools, "add_watch", tool).await;
    assert!(none.unwrap_err().contains("no tool servers"));

    // Removed for good when asked.
    let removed = call_tool(&tools, "remove_watch", json!({ "watch": id.to_string() }))
        .await
        .unwrap();
    assert!(removed.contains("Removed"));
    assert!(f.watches().await.iter().all(|w| w.watch.id != id));
}

/// The id a tool said it gave the watch it made.
fn id_of(said: &str) -> u64 {
    let digits: String = said
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    digits
        .parse()
        .unwrap_or_else(|_| panic!("no id in {said:?}"))
}

#[tokio::test]
async fn a_watch_an_agent_makes_that_reaches_further_than_it_may_is_made_switched_off() {
    let mut f = fixture();
    let server = tool_server();
    f.hub.command(
        serde_json::from_value(json!({
            "type": "save_server", "draft": { "name": "things", "kind": "url", "url": server.url },
        }))
        .unwrap(),
    );
    f.servers(|servers| servers.len() == 1).await;
    f.watcher().await;
    f.hub.command(Command::CreateCard {
        draft: CardDraft {
            permission_mode: PermissionMode::Default,
            ..draft("Checkout")
        },
        start: true,
    });
    f.card_in(Column::Review).await;
    let tools = f.spawned.lock().unwrap().last().unwrap().tool_servers[0].clone();
    let folder = f.dir.path().display().to_string();
    let asked = |permissions: &str| {
        json!({
            "source": { "kind": "tool", "server": "things", "tool": "list_things" },
            "reading": { "items": "things", "id": "id" },
            "triage": { "provider": "claude" },
            "agent": "responder",
            "folder": folder,
            "permissions": permissions,
            "every_secs": 45,
        })
    };
    // With no folder named, and its maker at work in no project, there is nowhere to start
    // work that could be put anywhere: it is told to say the folder.
    let mut nowhere = asked("default");
    nowhere.as_object_mut().unwrap().remove("folder");
    let refused = call_tool(&tools, "add_watch", nowhere).await.unwrap_err();
    assert!(
        refused.contains("Say the folder") && refused.contains("not a git repository"),
        "{refused}"
    );
    // Within what its maker may do, and on a tool marked read-only: it runs.
    let said = call_tool(&tools, "add_watch", asked("default"))
        .await
        .unwrap();
    assert!(
        said.contains("checks every 45 seconds") && !said.contains("switched off"),
        "{said}"
    );
    let within = f.settled(id_of(&said)).await;
    assert!(within.watch.enabled);
    assert_eq!(
        within.watch.made_by.as_deref(),
        Some("an agent of the feature \"Checkout\"")
    );
    // Its agent may switch it off and on again.
    let id = within.watch.id.to_string();
    call_tool(
        &tools,
        "update_watch",
        json!({ "watch": id, "enabled": false }),
    )
    .await
    .unwrap();
    assert!(!f.watch_now(within.watch.id).await.watch.enabled);
    call_tool(
        &tools,
        "update_watch",
        json!({ "watch": id, "enabled": true }),
    )
    .await
    .unwrap();
    assert!(f.watch_now(within.watch.id).await.watch.enabled);

    // Asked for more than that: made switched off, for the person to switch on.
    let said = call_tool(&tools, "add_watch", asked("bypass"))
        .await
        .unwrap();
    assert!(
        said.contains("switched off") && said.contains("more without"),
        "{said}"
    );
    let beyond = f.watch_now(id_of(&said)).await;
    assert!(!beyond.watch.enabled && beyond.watch.held.is_some());
    assert_eq!(beyond.watch.start.permission_mode, PermissionMode::Bypass);
    // And too often is refused outright.
    let mut often = asked("default");
    often["every_secs"] = json!(5);
    assert!(
        call_tool(&tools, "add_watch", often)
            .await
            .unwrap_err()
            .contains("every 30 seconds")
    );
}

#[cfg(unix)]
#[tokio::test]
async fn what_a_run_asks_leave_for_beyond_what_its_watch_allows_is_refused() {
    let mut f = fixture();
    f.put(json!([]));
    let id = f
        .watch_on_file(json!({ "id": "id" }), "This needs approval to deploy.")
        .await;
    f.put(json!([{ "id": "d1" }]));
    f.checked(id).await;
    let over = f.runs_over(id).await;
    assert_eq!(only_run(&over).note, "Finished, with one thing refused.");
}

#[cfg(unix)]
#[tokio::test]
async fn trying_a_source_shows_its_items_before_the_watch_is_saved() {
    let mut f = fixture();
    f.put(json!([{ "id": "a1", "say": "Disk is full", "seen": 1 }, { "id": "a2", "say": "Deploy failed", "seen": 2 }]));
    let folder = f.dir.path().display().to_string();
    let try_it = |request: u64, reading: Value| -> Command {
        serde_json::from_value(json!({
            "type": "try_watch", "request": request,
            "source": { "kind": "command", "command": "cat source.json" },
            "reading": reading, "cwd": folder,
        }))
        .unwrap()
    };
    f.hub
        .command(try_it(1, json!({ "id": "id", "title": "say" })));
    let tried = f
        .next(|change| match change {
            Change::WatchTried { request: 1, tried } => Some(tried.clone()),
            _ => None,
        })
        .await;
    assert_eq!(tried.problem, None);
    let found: Vec<(&str, &str)> = tried
        .items
        .iter()
        .map(|i| (i.id.as_str(), i.title.as_str()))
        .collect();
    assert_eq!(found, [("a1", "Disk is full"), ("a2", "Deploy failed")]);
    assert!(tried.list && !tried.by_text && tried.sample.contains("Disk is full"));

    // With nothing to identify an item, its own text does, and that is said.
    f.hub.command(try_it(2, json!({})));
    let by_text = f
        .next(|change| match change {
            Change::WatchTried { request: 2, tried } => Some(tried.clone()),
            _ => None,
        })
        .await;
    assert!(by_text.by_text && by_text.items.len() == 2);
    // A reading that does not fit says why, and so does a command that cannot be run.
    f.hub.command(try_it(3, json!({ "items": "alerts" })));
    let unfit = f
        .next(|change| match change {
            Change::WatchTried { request: 3, tried } => tried.problem.clone(),
            _ => None,
        })
        .await;
    assert!(unfit.contains("Nothing is at \"alerts\""), "{unfit}");

    // One turn of a model works the reading out from what the person said and what came
    // back, and the items it finds are shown with it.
    f.hub.command(serde_json::from_value(json!({
        "type": "work_out_watch", "request": 4,
        "source": { "kind": "command", "command": "cat source.json" },
        "words": "New alerts.", "model": { "provider": "claude", "model": "small" }, "cwd": folder,
    })).unwrap());
    let worked_out = f
        .next(|change| match change {
            Change::WatchTried { request: 4, tried } => Some(tried.clone()),
            _ => None,
        })
        .await;
    assert_eq!(worked_out.problem, None);
    let proposed = worked_out.proposed.expect("what the model proposed");
    assert_eq!(proposed.name, "Alerts");
    assert_eq!(proposed.reading.id, ["id"]);
    assert_eq!(proposed.reading.ignore, ["seen"]);
    assert!(!proposed.counts.go);
    assert_eq!(worked_out.items.len(), 2);
    assert_eq!(worked_out.items[0].title, "Disk is full");
    assert!(
        worked_out.items[0]
            .text
            .contains("\"say\":\"Disk is full\"")
    );
    // Nothing was saved by any of it.
    assert!(f.watches().await.is_empty());
    // The model was shown what the person said, and started where there is nothing to read.
    let asked = f.spawned.lock().unwrap().last().cloned().unwrap();
    assert_eq!(asked.permission_mode, PermissionMode::Plan);
    assert!(asked.ephemeral && asked.no_tools && asked.tool_servers.is_empty());
    assert!(asked.cwd.ends_with("arbor-triage"));
}

#[cfg(unix)]
#[tokio::test]
async fn a_local_model_is_asked_about_a_watch_only_when_its_server_has_room() {
    use crate::local::stand_in::{self, Turn};

    let mut f = fixture();
    let mut turns = super::local_models::tried_well();
    turns.push(Turn::says(
        "[{\"item\": 1, \"do\": \"note\", \"why\": \"Only worth knowing.\"}]",
    ));
    let server = stand_in::serve(turns);
    let model = f.with_local("small", &server).await;
    assert_eq!(model.model.at_once, 1);
    f.put(json!([]));
    let agent = f.watcher().await;
    let source = json!({ "kind": "command", "command": "cat source.json" });
    let mut draft = f.draft(source, json!({ "id": "id" }), "Sort these.", agent);
    draft["triage"] = json!({ "provider": "local", "model": "small" });
    let id = f.watch(draft).await;
    let before = server.asked().len();

    // Something else has the one request the server is sent at once: a worker of a feature,
    // say. What the watch found waits for it, and the server is asked nothing meanwhile.
    let place = crate::local::chat::place(&server.endpoint()).await;
    f.put(json!([{ "id": "x1" }]));
    f.hub.command(Command::CheckWatch { id });
    f.watch_when(id, |watch| watch.sorting).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(f.watch_now(id).await.sorting);
    assert_eq!(server.asked().len(), before);

    // Once that is over the item is sorted.
    drop(place);
    let sorted = f.settled(id).await;
    assert_eq!(
        verdicts(&sorted),
        [("x1".to_owned(), Happened::Appeared, Verdict::Note)]
    );
    assert_eq!(server.asked().len(), before + 1);

    // Setting a watch up with the local model waits its turn likewise.
    let place = crate::local::chat::place(&server.endpoint()).await;
    f.hub.command(
        serde_json::from_value(json!({
            "type": "set_up_watch", "request": 1, "said": ["Watch the alerts"],
            "model": { "provider": "local", "model": "small" },
        }))
        .unwrap(),
    );
    f.next(|change| match change {
        Change::WatchSettingUp { request: 1, doing } if doing.starts_with("Asking small") => {
            Some(())
        }
        _ => None,
    })
    .await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(server.asked().len(), before + 1);
    drop(place);
    f.next(|change| match change {
        Change::WatchSetUp { request: 1, .. } => Some(()),
        _ => None,
    })
    .await;
    assert!(server.asked().len() > before + 1);
}

#[cfg(unix)]
#[tokio::test]
async fn a_local_model_sorts_what_a_watch_found_and_is_offered_no_tools() {
    use crate::local::stand_in::{self, Turn};

    let mut f = fixture();
    let mut turns = super::local_models::tried_well();
    turns.push(Turn::says(
        "[{\"item\": 1, \"do\": \"note\", \"why\": \"Only worth knowing.\"}]",
    ));
    let server = stand_in::serve(turns);
    f.with_local("small", &server).await;
    f.put(json!([]));
    let agent = f.watcher().await;
    let source = json!({ "kind": "command", "command": "cat source.json" });
    let mut draft = f.draft(source, json!({ "id": "id" }), "Sort these.", agent);
    draft["triage"] = json!({ "provider": "local", "model": "small" });
    let id = f.watch(draft).await;

    f.put(json!([{ "id": "x1" }]));
    let sorted = f.checked(id).await;
    assert_eq!(
        verdicts(&sorted),
        [("x1".to_owned(), Happened::Appeared, Verdict::Note)]
    );
    assert_eq!(sorted.log[0].why, "Only worth knowing.");
    assert_eq!((sorted.spent.turns, sorted.runs.len()), (1, 0));
    // It was asked directly, with what triage is asked and nothing to act with; no CLI was.
    let asked = server.asked();
    let triage = asked.last().expect("it was asked");
    let offered = triage["tools"].as_array().map_or(0, Vec::len);
    assert_eq!(offered, 0, "{triage}");
    let said = triage["messages"][0]["content"]
        .as_str()
        .unwrap_or_default();
    assert!(said.contains("You sort what a watch found") && said.contains("Sort these."));
    assert_eq!(f.triage_turns(), 0);

    // Switched off, it cannot be asked: the item waits, and the row says why.
    f.hub.command(Command::SetLocalModelsOff { off: true });
    f.put(json!([{ "id": "x1" }, { "id": "x2" }]));
    let waiting = f.checked(id).await;
    assert_eq!(waiting.waiting, 1);
    assert!(
        waiting
            .triage_trouble
            .as_deref()
            .unwrap()
            .contains("switched off"),
        "{:?}",
        waiting.triage_trouble
    );
}

#[cfg(unix)]
#[tokio::test]
async fn an_answer_that_is_not_the_list_is_never_the_list_having_emptied() {
    let mut f = fixture();
    f.put(json!([{ "id": "a1" }, { "id": "a2" }]));
    let id = f.watch_on_file(json!({ "id": "id" }), "").await;
    // A page where the list was: an error put as an answer.
    std::fs::write(f.source(), "<html>Down for maintenance</html>").unwrap();
    let page = f.checked(id).await;
    let trouble = page.trouble.clone().expect("it shows on the row");
    assert_eq!(trouble.kind, TroubleKind::NoFit);
    assert!(
        trouble.why.contains("one thing where it returned a list"),
        "{}",
        trouble.why
    );
    assert_eq!((page.here, page.log.len()), (2, 0));
    // Nothing at all where the list was: no items, and nothing said to have gone either.
    std::fs::write(f.source(), "null").unwrap();
    let nothing = f.checked(id).await;
    assert_eq!(
        (nothing.trouble.clone(), nothing.here, nothing.log.len()),
        (None, 2, 0)
    );
    assert_eq!(f.triage_turns(), 0);
    // A list that says one is gone is believed.
    f.put(json!([{ "id": "a1" }]));
    let went = f.checked(id).await;
    assert_eq!(went.here, 1);
    assert_eq!(went.log[0].what, Happened::Went);
    f.runs_over(id).await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_watch_that_is_switched_off_reads_nothing_and_starts_nothing() {
    let mut f = fixture();
    f.put(json!([]));
    let id = f
        .watch_on_file(json!({ "id": "id" }), "Each of these never finishes.")
        .await;
    let items: Vec<Value> = (1..=4).map(|n| json!({ "id": format!("j{n}") })).collect();
    f.put(json!(items));
    let busy = f.checked(id).await;
    assert_eq!(busy.runs[3].state, RunState::Waiting);
    let read_at = busy.last_ok_ms;

    f.hub
        .command(Command::SetWatchEnabled { id, enabled: false });
    let off = f.watch_when(id, |w| !w.watch.enabled).await;
    assert_eq!(off.next_check_ms, None);
    // Asked to check now, it does not: its command is not run.
    f.put(json!([{ "id": "j1" }, { "id": "later" }]));
    f.hub.command(Command::CheckWatch { id });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let still = f.watch_now(id).await;
    assert_eq!(
        (still.last_ok_ms, still.checking, still.log.len()),
        (read_at, false, 4)
    );
    // A place among its runs comes free, and the one that waits goes on waiting.
    f.hub.command(Command::StopWatchRun {
        id,
        run: busy.runs[0].n,
    });
    f.watch_when(id, |w| w.runs[0].state == RunState::Ended)
        .await;
    tokio::time::sleep(Duration::from_millis(1300)).await;
    assert_eq!(f.watch_now(id).await.runs[3].state, RunState::Waiting);

    // Switched on again, it starts, and the watch reads what there is now.
    f.hub
        .command(Command::SetWatchEnabled { id, enabled: true });
    let on = f
        .watch_when(id, |w| w.runs[3].state == RunState::AtWork)
        .await;
    assert!(on.watch.enabled);
    f.hub.command(Command::DeleteWatch { id });
    f.watch_gone(id).await;
}

#[tokio::test]
async fn a_key_kept_for_a_watch_does_not_follow_a_source_an_agent_changes() {
    let mut f = fixture();
    let (first, second) = (address("[]"), address("[]"));
    let agent = f.watcher().await;
    let source = json!({ "kind": "address", "url": first.url, "headers": [{ "name": "X-Key", "value": "s3cret" }] });
    let id = f
        .watch(f.draft(source, json!({ "id": "id" }), "", agent))
        .await;
    assert_eq!(f.watch_now(id).await.trouble, None);
    // The person changes something else: the key stays with the address it was for.
    let mut same = f.draft(
        json!({ "kind": "address", "url": first.url, "headers": [{ "name": "X-Key" }] }),
        json!({ "id": "id" }),
        "Look.",
        agent,
    );
    same["every_secs"] = json!(45);
    f.hub.command(
        serde_json::from_value(json!({ "type": "update_watch", "id": id, "draft": same })).unwrap(),
    );
    f.watch_when(id, |w| w.watch.every_secs == 45).await;
    assert_eq!(f.checked(id).await.trouble, None);

    // A chat points the watch somewhere else and names the header without a value.
    f.chat("Change my watch.").await;
    let tools = f.spawned.lock().unwrap().last().unwrap().tool_servers[0].clone();
    let moved = json!({
        "watch": id.to_string(),
        "source": { "kind": "address", "url": second.url, "headers": { "X-Key": null } },
    });
    let said = call_tool(&tools, "update_watch", moved).await.unwrap();
    assert!(said.contains("switched off"), "{said}");
    let before = second.asked.lock().unwrap().len();
    // Switched on by the person, it has no key to send there, and says so.
    f.hub
        .command(Command::SetWatchEnabled { id, enabled: true });
    let on = f
        .watch_when(id, |w| w.watch.enabled && w.trouble.is_some())
        .await;
    let trouble = on.trouble.unwrap();
    assert!(
        trouble.why.contains("X-Key is no longer on this computer"),
        "{}",
        trouble.why
    );
    assert_eq!(
        second.asked.lock().unwrap().len(),
        before,
        "nothing was sent there"
    );
    // Nor can it be told to check too rarely for the count to hold, or too often.
    let often = call_tool(
        &tools,
        "update_watch",
        json!({ "watch": id.to_string(), "every_secs": u64::MAX }),
    )
    .await;
    assert!(often.unwrap_err().contains("once a day"));
}

/// Set a watch up from what was `said`, and return what it came to.
async fn set_up(f: &mut Fixture, request: u64, asked: Value) -> WatchSetUp {
    let mut asked = asked;
    asked["type"] = json!("set_up_watch");
    asked["request"] = json!(request);
    f.hub
        .command(serde_json::from_value(asked).expect("what the window sends"));
    f.next(|change| match change {
        Change::WatchSetUp {
            request: of,
            set_up,
        } if *of == request => Some((**set_up).clone()),
        _ => None,
    })
    .await
}

/// A tool server whose channel has three releases in it, saved, with its id.
async fn releases(f: &mut Fixture) -> (Tools, u64) {
    let server = tool_server();
    *server.things.lock().unwrap() = (1..=2)
        .map(|n| json!({ "id": n, "name": format!("Release {n}, graded C") }))
        .collect();
    let saved: Command = serde_json::from_value(json!({
        "type": "save_server",
        "draft": { "name": "things", "kind": "url", "url": server.url },
    }))
    .unwrap();
    f.hub.command(saved);
    let id = f.servers(|servers| servers.len() == 1).await[0].server.id;
    (server, id)
}

#[tokio::test]
async fn one_sentence_makes_a_draft_and_a_correction_in_words_changes_it() {
    let mut f = fixture();
    let (server, things) = releases(&mut f).await;
    let agent = f.watcher().await;
    let sentence = "Tell me when a release in #releases gets a grade below B, and have an agent \
                    look into it";
    f.hub.command(
        serde_json::from_value(json!({ "type": "set_up_watch", "request": 1, "said": [sentence] }))
            .unwrap(),
    );
    // It says what it is doing on the way.
    f.next(|change| match change {
        Change::WatchSettingUp { request: 1, doing } => Some(doing.clone()),
        _ => None,
    })
    .await;
    let made = f
        .next(|change| match change {
            Change::WatchSetUp { request: 1, set_up } => Some((**set_up).clone()),
            _ => None,
        })
        .await;
    assert_eq!(
        (&made.problem, &made.missing, &made.confirm),
        (&None, &None, &None)
    );
    let watch = made.watch.clone().expect("a draft");
    // The channel's id was looked up from its name, and the agent that fits was chosen.
    let source = Source::Tool {
        server: things,
        tool: "list_things".into(),
        arguments: json!({ "channel": "C042" }),
    };
    assert_eq!(watch.source, source);
    assert_eq!(made.looked_up, ["list_channels of things"]);
    assert_eq!(watch.start.runs, Runs::Agent { agent });
    assert_eq!(watch.brief, "Releases graded below B.");
    assert_eq!(watch.words, sentence);
    // What its runs may do without asking is not the model's to raise, though it tried.
    assert_eq!(watch.start.permission_mode, PermissionMode::Default);
    // The source was read once, and what is there now is shown in plain words.
    assert_eq!(watch.reading.id, ["id"]);
    assert_eq!(made.reads, "Reads #releases every 60s.");
    assert_eq!(
        made.found,
        "2 messages there now: \"Release 1, graded C\"; \"Release 2, graded C\"."
    );
    assert!(
        made.starts.starts_with("Starts responder on a new one."),
        "{}",
        made.starts
    );
    assert_eq!(made.tried.as_ref().map(|tried| tried.items.len()), Some(2));
    assert_eq!(made.by, "Fake");
    // It is a draft: nothing was saved.
    assert!(f.watches().await.is_empty());

    // One correction in words changes the draft, and looks nothing up again.
    let draft = serde_json::to_value(&watch).unwrap();
    // This time with the model the person chose to set it up with.
    let asked = json!({
        "said": ["only grades below B, every five minutes"], "draft": draft,
        "model": { "provider": "claude", "model": "small" },
    });
    let corrected = set_up(&mut f, 2, asked).await;
    assert_eq!(corrected.by, "Fake (small)");
    let changed = corrected.watch.clone().expect("a draft");
    assert_eq!(corrected.problem, None);
    assert_eq!(
        (changed.brief.as_str(), changed.every_secs),
        ("Only grades below B.", 300)
    );
    assert_eq!(
        (&changed.source, &changed.reading),
        (&source, &watch.reading)
    );
    assert_eq!(
        changed.words,
        format!("{sentence}\nonly grades below B, every five minutes")
    );
    assert_eq!(corrected.reads, "Reads #releases every 5 min.");
    assert!(corrected.looked_up.is_empty());
    let calls = |name: &str| {
        server
            .called
            .lock()
            .unwrap()
            .iter()
            .filter(|c| *c == name)
            .count()
    };
    assert_eq!(calls("list_channels"), 1);

    // And the draft is what the person creates.
    let mut draft = serde_json::to_value(&changed).unwrap();
    draft["start"]["cwd"] = json!(f.dir.path().display().to_string());
    let id = f.watch(draft).await;
    assert_eq!(f.watch_now(id).await.here, 2);
}

#[cfg(unix)]
#[tokio::test]
async fn setting_up_calls_nothing_that_is_not_read_only_and_runs_no_command_unasked() {
    let mut f = fixture();
    let (server, _) = releases(&mut f).await;
    f.watcher().await;
    f.put(json!([{ "id": "a1", "say": "Disk is full" }]));

    // A tool that changes things is not called, whatever the model asks; it is told so and
    // goes on with those that only read.
    let said = json!({ "said": ["Watch #releases and drop what is old"] });
    let made = set_up(&mut f, 1, said).await;
    assert!(made.watch.is_some() && made.problem.is_none(), "{made:?}");
    assert_eq!(made.looked_up, ["list_channels of things"]);
    let called = server.called.lock().unwrap().clone();
    assert!(
        called
            .iter()
            .all(|name| name == "list_channels" || name == "list_things"),
        "{called:?}"
    );

    // What cannot be found is said, with the nearest there is, and no draft is made of it.
    let said = json!({ "said": ["Tell me when a release in #release gets a grade below B"] });
    let missing = set_up(&mut f, 2, said).await;
    assert_eq!(missing.missing.as_deref(), Some("There is no #release."));
    assert_eq!(missing.nearest, ["#releases"]);
    assert_eq!(missing.watch, None);

    // A command the model proposes is shown in full and not run.
    let ran = f.dir.path().join("source.json");
    let said = json!({ "said": ["run a script that lists the alerts"] });
    let proposed = set_up(&mut f, 3, said).await;
    assert_eq!(proposed.confirm.as_deref(), Some("cat source.json"));
    assert_eq!(proposed.tried, None);
    let watch = proposed.watch.expect("a draft");
    // Once the person agrees it is run, and how it is read is worked out.
    assert!(ran.exists());
    let mut draft = serde_json::to_value(&watch).unwrap();
    draft["start"]["cwd"] = json!(f.dir.path().display().to_string());
    let agreed = set_up(&mut f, 4, json!({ "draft": draft, "confirmed": true })).await;
    assert_eq!((&agreed.confirm, &agreed.problem), (&None, &None));
    let tried = agreed.tried.expect("what it found");
    assert_eq!(tried.problem, None);
    assert_eq!(
        agreed.found,
        "One of its items is there now: \"Disk is full\"."
    );
    assert_eq!(agreed.watch.expect("a draft").reading.id, ["id"]);
    // A model chosen that cannot be asked is said to be skipped, and another sets it up.
    f.hub.command(
        serde_json::from_value(json!({
            "type": "set_up_watch", "request": 6, "said": ["Watch #releases"],
            "model": { "provider": "local", "model": "gone" },
        }))
        .unwrap(),
    );
    let skipped = f
        .next(|change| match change {
            Change::WatchSettingUp { request: 6, doing } if doing.contains("so asking") => {
                Some(doing.clone())
            }
            _ => None,
        })
        .await;
    assert!(
        skipped.starts_with("gone cannot be asked (") && skipped.ends_with("so asking Fake…"),
        "{skipped}"
    );
    let other = f
        .next(|change| match change {
            Change::WatchSetUp { request: 6, set_up } => Some((**set_up).clone()),
            _ => None,
        })
        .await;
    assert_eq!((other.by.as_str(), other.watch.is_some()), ("Fake", true));
    // Agreeing does not cover what a model writes afterwards.
    let again = json!({ "said": ["run a script that lists the alerts"], "confirmed": true });
    assert!(set_up(&mut f, 5, again).await.confirm.is_some());
}

impl Fixture {
    /// Have `provider` report general limits that are half used, each by its name and in how
    /// many hours it starts over.
    async fn limits(&mut self, provider: &str, windows: &[(&str, i64)]) {
        let now = (now_ms() / 1000) as i64;
        let windows = windows
            .iter()
            .map(|(name, hours)| crate::event::RateWindow {
                name: (*name).into(),
                utilization: Some(0.5),
                resets_at: Some(now + hours * 60 * 60),
                label: None,
                group: None,
            });
        let _ = self.hub.messages.send(Message::Limits {
            provider: provider.into(),
            rate_limit: RateLimit {
                status: None,
                windows: windows.collect(),
            },
        });
        self.next(|change| match change {
            Change::Usage { provider: of, .. } if of == provider => Some(()),
            _ => None,
        })
        .await;
    }

    /// The card a run of a watch was had as.
    async fn run_card(&self, run: &Run) -> Card {
        let cards = self.hub.snapshot().await.unwrap().cards;
        let card = run.card.expect("its session");
        cards.into_iter().find(|c| c.id == card).expect("its card")
    }
}

#[cfg(unix)]
#[tokio::test]
async fn an_architect_left_to_the_soonest_runs_on_what_starts_over_first_and_then_the_next() {
    let mut f = fixture();
    // The first provider's short limit starts over within the hour, as it does every few
    // hours whatever is done. It is the long one that says what would be lost, and the
    // second provider's starts over first.
    f.limits("claude", &[("five_hour", 1), ("seven_day", 5 * 24)])
        .await;
    f.limits("codex", &[("secondary", 24)]).await;
    f.put(json!([]));
    let source = json!({ "kind": "command", "command": "cat source.json" });
    let mut draft = f.draft(source, json!({ "id": "id", "title": "say" }), "Do it.", 0);
    draft["start"] = json!({
        "runs": "architect", "provider": "soonest", "model": "big", "effort": "high",
        "cwd": f.dir.path().display().to_string(), "permission_mode": "accept_edits",
    });
    let id = f.watch(draft).await;
    assert!(f.watch_now(id).await.watch.start.runs.soonest());

    f.put(json!([{ "id": "a1", "say": "Tidy the notes" }]));
    f.checked(id).await;
    let over = f.runs_over(id).await;
    let card = f.run_card(only_run(&over)).await;
    // On that one's usual model: a model named for another provider means nothing there.
    assert_eq!(
        (card.team.provider.as_str(), &card.team.architect_model),
        ("codex", &None)
    );
    assert_eq!(card.team.architect_effort, None);
    assert_eq!(f.on_codex.lock().unwrap().len(), 1);

    // The second provider's limit has started over, so the first one's is now the next to:
    // the run starts there. That one runs out under it, and the run goes on with the next
    // instead of ending there.
    f.limits("codex", &[("secondary", 6 * 24)]).await;
    f.put(json!([
        { "id": "a1", "say": "Tidy the notes" },
        { "id": "a2", "say": "The subscription runs out." },
    ]));
    f.checked(id).await;
    let over = f.runs_over(id).await;
    let run = over.runs.iter().find(|run| run.items == ["a2"]).unwrap();
    assert_eq!(run.note, "Finished.", "{run:?}");
    let card = f.run_card(run).await;
    assert_eq!(card.team.provider, "codex");
    let said = f.root_entries(card.id).await;
    assert!(noticed(
        &said,
        "Fake has reached its usage limit, so Arbor carries on elsewhere."
    ));
    assert_eq!(f.on_codex.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn asked_in_words_for_what_resets_soonest_a_draft_starts_an_architect_on_it() {
    let mut f = fixture();
    let _server = releases(&mut f).await;
    let said = "Watch #releases and start an architect on the plan that renews first";
    let made = set_up(&mut f, 1, json!({ "said": [said] })).await;
    assert_eq!((&made.problem, &made.missing), (&None, &None));
    let watch = made.watch.clone().expect("a draft");
    assert!(watch.start.runs.soonest(), "{:?}", watch.start.runs);
    assert!(
        made.starts.contains("starts over soonest"),
        "{}",
        made.starts
    );
    // What it may do without asking is still the person's to say.
    assert_eq!(watch.start.permission_mode, PermissionMode::Default);
}
