//! The dictation service with a pretend microphone and a pretend speech model, so that every
//! path through it can be tried without sound hardware or a download.

use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use serde_json::json;
use tempfile::TempDir;

use super::*;
use crate::mic::Recorded;
use crate::models::tests::fake_model;

/// A microphone that "records" half a second of a tone, or of silence, or cannot be opened.
#[derive(Default)]
struct FakeMicrophone {
    silent: bool,
    broken: Option<&'static str>,
    /// The device each recording was asked to use.
    opened: Mutex<Vec<Option<String>>>,
}

struct FakeRecording {
    silent: bool,
    began: Instant,
}

/// One frame of what the pretend microphone hears: a tone, the same in both ears.
fn frame(n: usize, silent: bool) -> [f32; 2] {
    let sample = if silent {
        0.0
    } else {
        0.3 * (n as f32 * 0.05).sin()
    };
    [sample, sample]
}

impl Microphone for FakeMicrophone {
    fn devices(&self) -> Vec<String> {
        vec!["Built-in".to_owned(), "USB headset".to_owned()]
    }

    fn start(
        &self,
        device: Option<&str>,
        heard: Box<dyn Fn(f32) + Send>,
    ) -> Result<Box<dyn Recording>, String> {
        if let Some(why) = self.broken {
            return Err(why.to_owned());
        }
        self.opened.lock().unwrap().push(device.map(str::to_owned));
        // Sound keeps arriving for as long as anyone is listening.
        std::thread::spawn(move || {
            for _ in 0..200 {
                heard(0.6);
                std::thread::sleep(Duration::from_millis(10));
            }
        });
        Ok(Box::new(FakeRecording {
            silent: self.silent,
            began: Instant::now(),
        }))
    }
}

impl Recording for FakeRecording {
    fn finish(self: Box<Self>) -> Recorded {
        // Stereo at 48 kHz, as a real device would give it.
        Recorded {
            samples: (0..48_000).flat_map(|n| frame(n, self.silent)).collect(),
            channels: 2,
            rate: 48_000,
        }
    }

    /// Sound has been arriving at the device's rate since the recording began.
    fn peek(&self) -> Option<mic::Peek> {
        let (silent, began) = (self.silent, self.began);
        Some(Box::new(move |from| {
            let arrived = (began.elapsed().as_secs_f32() * 48_000.0) as usize;
            Recorded {
                samples: (from..arrived.max(from))
                    .flat_map(|n| frame(n, silent))
                    .collect(),
                channels: 2,
                rate: 48_000,
            }
        }))
    }
}

/// A speech model that always hears the same words, and notes what it was given.
struct FakeTranscriber {
    says: Result<&'static str, &'static str>,
    given: Mutex<Vec<(PathBuf, usize, Vec<String>)>>,
    /// How much sound each quick reading was given, in samples.
    glimpsed: Mutex<Vec<usize>>,
}

impl FakeTranscriber {
    fn saying(says: Result<&'static str, &'static str>) -> Arc<Self> {
        Arc::new(Self {
            says,
            given: Mutex::default(),
            glimpsed: Mutex::default(),
        })
    }
}

impl Transcriber for FakeTranscriber {
    fn transcribe(&self, model: &Path, audio: &[f32], hints: &[String]) -> Result<String, String> {
        self.given
            .lock()
            .unwrap()
            .push((model.to_owned(), audio.len(), hints.to_vec()));
        self.says.map(str::to_owned).map_err(str::to_owned)
    }

    /// The quick reading makes out the first few words, and says how many times it has looked.
    fn glimpse(
        &self,
        _: &Path,
        audio: &[f32],
        _: &str,
        _: &[String],
        _: &AtomicBool,
    ) -> Option<String> {
        let mut glimpsed = self.glimpsed.lock().unwrap();
        glimpsed.push(audio.len());
        Some(format!("Add a page ({})", glimpsed.len()))
    }
}

struct Fixture {
    voice: Voice,
    updates: broadcast::Receiver<VoiceUpdate>,
    dir: TempDir,
    microphone: Arc<FakeMicrophone>,
    transcriber: Arc<FakeTranscriber>,
    model: ModelSpec,
}

/// Dictation with a model that is already downloaded, unless `installed` says otherwise.
fn fixture(microphone: FakeMicrophone, installed: bool) -> Fixture {
    fixture_saying(
        microphone,
        installed,
        Ok("Add a page limit of three hundred."),
    )
}

fn fixture_saying(
    microphone: FakeMicrophone,
    installed: bool,
    says: Result<&'static str, &'static str>,
) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let content = b"not really a speech model";
    let model = fake_model(content);
    if installed {
        std::fs::write(model.path(dir.path()), content).unwrap();
    }
    let microphone = Arc::new(microphone);
    let transcriber = FakeTranscriber::saying(says);
    let voice = Voice::start(VoiceConfig {
        dir: dir.path().to_owned(),
        microphone: microphone.clone(),
        transcriber: transcriber.clone(),
        models: vec![model.clone()],
        longest: Duration::from_secs(60),
    });
    let updates = voice.subscribe();
    Fixture {
        voice,
        updates,
        dir,
        microphone,
        transcriber,
        model,
    }
}

impl Fixture {
    /// The next update matching `wanted`, skipping the others.
    async fn next<T>(&mut self, mut wanted: impl FnMut(&VoiceUpdate) -> Option<T>) -> T {
        let search = async {
            loop {
                let update = self.updates.recv().await.expect("dictation stopped");
                if let Some(found) = wanted(&update) {
                    return found;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(10), search)
            .await
            .expect("the expected update never came")
    }

    async fn phase(&mut self, phase: Phase) -> VoiceStatus {
        self.next(|update| match update {
            VoiceUpdate::Status { status } if status.phase == phase => Some(status.clone()),
            _ => None,
        })
        .await
    }

    async fn heard(&mut self) -> String {
        self.next(|update| match update {
            VoiceUpdate::Heard { text } => Some(text.clone()),
            _ => None,
        })
        .await
    }

    async fn partial(&mut self) -> String {
        self.next(|update| match update {
            VoiceUpdate::Partial { text } => Some(text.clone()),
            _ => None,
        })
        .await
    }

    async fn problem(&mut self) -> String {
        self.next(|update| match update {
            VoiceUpdate::Problem { text } => Some(text.clone()),
            _ => None,
        })
        .await
    }

    fn start(&self) {
        self.voice
            .command(VoiceCommand::Start { hints: Vec::new() });
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn dictation_goes_from_talking_to_text() {
    let mut f = fixture(FakeMicrophone::default(), true);
    f.voice.command(VoiceCommand::Start {
        hints: vec!["pager.py".into()],
    });
    f.phase(Phase::Starting).await;
    f.phase(Phase::Recording).await;

    // While recording, the interface is told how loud it is and for how long.
    let (level, _elapsed) = f
        .next(|update| match update {
            VoiceUpdate::Level { level, elapsed_ms } => Some((*level, *elapsed_ms)),
            _ => None,
        })
        .await;
    assert!((level - 0.6).abs() < 1e-6);

    f.voice.command(VoiceCommand::Finish);
    f.phase(Phase::Transcribing).await;
    assert_eq!(f.heard().await, "Add a page limit of three hundred.");
    f.phase(Phase::Idle).await;

    // The model was given the sound the way it wants it, and the project's words.
    let given = f.transcriber.given.lock().unwrap().clone();
    assert_eq!(given.len(), 1);
    let (model, samples, hints) = &given[0];
    assert_eq!(*model, f.model.path(f.dir.path()));
    // A second of stereo at 48 kHz became a second of mono at 16 kHz, with a little silence
    // added to reach the shortest sound the model accepts.
    assert_eq!(*samples, 17_600);
    assert_eq!(*hints, ["pager.py"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_words_so_far_are_shown_while_recording() {
    let mut f = fixture(FakeMicrophone::default(), true);
    f.voice.command(VoiceCommand::Start {
        hints: vec!["pager.py".into()],
    });
    f.phase(Phase::Recording).await;

    // As more is said, it is read again, and each reading replaces the one before.
    assert_eq!(f.partial().await, "Add a page (1)");
    assert_eq!(f.partial().await, "Add a page (2)");
    // Each time with more sound than the time before: all of it so far.
    let glimpsed = f.transcriber.glimpsed.lock().unwrap().clone();
    assert!(glimpsed[0] >= 9_600, "{glimpsed:?}");
    assert!(glimpsed[1] > glimpsed[0], "{glimpsed:?}");

    // What is kept is the careful reading of the whole recording, made once, after the quick
    // ones have stopped.
    f.voice.command(VoiceCommand::Finish);
    f.phase(Phase::Transcribing).await;
    assert_eq!(f.heard().await, "Add a page limit of three hundred.");
    f.phase(Phase::Idle).await;
    assert_eq!(f.transcriber.given.lock().unwrap().len(), 1);
    let looks = f.transcriber.glimpsed.lock().unwrap().len();
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert_eq!(f.transcriber.glimpsed.lock().unwrap().len(), looks);
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_more_is_shown_of_a_recording_that_was_thrown_away() {
    let mut f = fixture(FakeMicrophone::default(), true);
    f.start();
    f.phase(Phase::Recording).await;
    f.partial().await;
    f.voice.command(VoiceCommand::Cancel);
    f.phase(Phase::Idle).await;

    // Long enough for two more readings, had they not been stopped.
    let more = tokio::time::timeout(Duration::from_millis(1_100), f.partial()).await;
    assert!(more.is_err(), "shown after cancelling: {more:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn silence_shows_no_words() {
    let microphone = FakeMicrophone {
        silent: true,
        ..FakeMicrophone::default()
    };
    let mut f = fixture(microphone, true);
    f.start();
    f.phase(Phase::Recording).await;
    let shown = tokio::time::timeout(Duration::from_millis(1_100), f.partial()).await;
    assert!(shown.is_err(), "{shown:?}");
    assert!(f.transcriber.glimpsed.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn silence_is_reported_instead_of_being_turned_into_made_up_words() {
    let microphone = FakeMicrophone {
        silent: true,
        ..FakeMicrophone::default()
    };
    let mut f = fixture(microphone, true);
    f.start();
    f.phase(Phase::Recording).await;
    f.voice.command(VoiceCommand::Finish);
    assert!(f.problem().await.starts_with("Nothing was heard."));
    f.phase(Phase::Idle).await;
    assert!(f.transcriber.given.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_throws_the_recording_away() {
    let mut f = fixture(FakeMicrophone::default(), true);
    f.start();
    f.phase(Phase::Recording).await;
    f.voice.command(VoiceCommand::Cancel);
    f.phase(Phase::Idle).await;

    // Finishing what is no longer there does nothing, and the next dictation works as usual.
    f.voice.command(VoiceCommand::Finish);
    f.start();
    f.phase(Phase::Recording).await;
    f.voice.command(VoiceCommand::Finish);
    f.heard().await;
    assert_eq!(f.transcriber.given.lock().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn starting_twice_is_one_recording() {
    let mut f = fixture(FakeMicrophone::default(), true);
    f.start();
    f.start();
    f.phase(Phase::Recording).await;
    f.start();
    f.voice.command(VoiceCommand::Finish);
    f.heard().await;
    assert_eq!(f.microphone.opened.lock().unwrap().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_microphone_that_cannot_be_opened_says_why() {
    let microphone = FakeMicrophone {
        broken: Some("No microphone was found."),
        ..FakeMicrophone::default()
    };
    let mut f = fixture(microphone, true);
    f.start();
    assert_eq!(f.problem().await, "No microphone was found.");
    f.phase(Phase::Idle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_model_that_fails_or_hears_no_words_says_so() {
    let mut f = fixture_saying(
        FakeMicrophone::default(),
        true,
        Err("The speech model broke."),
    );
    f.start();
    f.phase(Phase::Recording).await;
    f.voice.command(VoiceCommand::Finish);
    assert_eq!(f.problem().await, "The speech model broke.");
    f.phase(Phase::Idle).await;

    let mut f = fixture_saying(FakeMicrophone::default(), true, Ok("  "));
    f.start();
    f.phase(Phase::Recording).await;
    f.voice.command(VoiceCommand::Finish);
    assert!(f.problem().await.starts_with("No words could be made out."));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_model_is_downloaded_before_the_first_dictation() {
    let mut f = fixture(FakeMicrophone::default(), false);
    let status = f.voice.status().await.unwrap();
    assert!(!status.models[0].installed);

    f.start();
    assert_eq!(
        f.problem().await,
        "The speech model has not been downloaded yet."
    );

    f.voice.command(VoiceCommand::Download { model: None });
    let fetching = f
        .next(|update| match update {
            VoiceUpdate::Status { status } => status.download.clone(),
            _ => None,
        })
        .await;
    assert_eq!(fetching.model, "test");
    assert_eq!(fetching.total, f.model.bytes);
    // Downloaded: nothing is being fetched any more and the model is there.
    f.next(|update| match update {
        VoiceUpdate::Status { status }
            if status.download.is_none() && status.models[0].installed =>
        {
            Some(())
        }
        _ => None,
    })
    .await;

    f.start();
    f.phase(Phase::Recording).await;
    f.voice.command(VoiceCommand::Finish);
    assert_eq!(f.heard().await, "Add a page limit of three hundred.");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_download_that_fails_is_reported_and_can_be_tried_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut model = fake_model(b"the real thing");
    let good = std::mem::replace(&mut model.url, "http://127.0.0.1:1/unreachable".into());
    let config = |model: &ModelSpec| VoiceConfig {
        dir: dir.path().to_owned(),
        microphone: Arc::new(FakeMicrophone::default()),
        transcriber: FakeTranscriber::saying(Ok("words")),
        models: vec![model.clone()],
        longest: Duration::from_secs(60),
    };
    let voice = Voice::start(config(&model));
    let mut updates = voice.subscribe();
    voice.command(VoiceCommand::Download { model: None });
    let problem = loop {
        if let VoiceUpdate::Problem { text } = updates.recv().await.unwrap() {
            break text;
        }
    };
    assert!(
        problem.starts_with("The speech model could not be downloaded"),
        "{problem}"
    );
    assert!(!model.installed(dir.path()));

    // With the connection back, the same request works.
    model.url = good;
    let voice = Voice::start(config(&model));
    let mut updates = voice.subscribe();
    voice.command(VoiceCommand::Download { model: None });
    loop {
        if let VoiceUpdate::Status { status } = updates.recv().await.unwrap()
            && status.models[0].installed
        {
            break;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_recording_left_running_is_finished_for_you() {
    let dir = tempfile::tempdir().unwrap();
    let content = b"model";
    let model = fake_model(content);
    std::fs::write(model.path(dir.path()), content).unwrap();
    let voice = Voice::start(VoiceConfig {
        dir: dir.path().to_owned(),
        microphone: Arc::new(FakeMicrophone::default()),
        transcriber: FakeTranscriber::saying(Ok("still talking")),
        models: vec![model],
        longest: Duration::from_millis(150),
    });
    let mut updates = voice.subscribe();
    voice.command(VoiceCommand::Start { hints: Vec::new() });
    let (mut warned, mut heard) = (false, None);
    while heard.is_none() {
        match tokio::time::timeout(Duration::from_secs(10), updates.recv())
            .await
            .expect("it was never finished")
            .unwrap()
        {
            VoiceUpdate::Problem { text } => warned |= text.contains("longest dictation"),
            VoiceUpdate::Heard { text } => heard = Some(text),
            _ => {}
        }
    }
    assert!(warned);
    assert_eq!(heard.as_deref(), Some("still talking"));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_chosen_microphone_and_model_are_used_and_remembered() {
    let mut f = fixture(FakeMicrophone::default(), true);
    // The microphones there are become known shortly after starting.
    let status = f
        .next(|update| match update {
            VoiceUpdate::Status { status } if !status.microphones.is_empty() => {
                Some(status.clone())
            }
            _ => None,
        })
        .await;
    assert_eq!(status.microphones, ["Built-in", "USB headset"]);
    assert_eq!(
        status.microphone, None,
        "the system's default until one is chosen"
    );

    f.voice.command(VoiceCommand::ChooseMicrophone {
        name: Some("USB headset".into()),
    });
    f.voice.command(VoiceCommand::ChooseModel {
        model: "no-such-model".into(),
    });
    f.start();
    f.phase(Phase::Recording).await;
    assert_eq!(
        *f.microphone.opened.lock().unwrap(),
        [Some("USB headset".to_owned())]
    );
    f.voice.command(VoiceCommand::Cancel);

    // A later run starts with the same choices. A model that was never offered is not one.
    let again = Voice::start(VoiceConfig {
        dir: f.dir.path().to_owned(),
        microphone: Arc::new(FakeMicrophone::default()),
        transcriber: FakeTranscriber::saying(Ok("x")),
        models: vec![f.model.clone()],
        longest: Duration::from_secs(60),
    });
    let status = again.status().await.unwrap();
    assert_eq!(status.microphone.as_deref(), Some("USB headset"));
    assert_eq!(status.model, "test");

    // Back to the default.
    again.command(VoiceCommand::ChooseMicrophone { name: None });
    assert_eq!(again.status().await.unwrap().microphone, None);
}

#[test]
fn commands_and_updates_have_the_json_shape_the_interface_expects() {
    let parse = |value| serde_json::from_value::<VoiceCommand>(value).unwrap();
    assert_eq!(
        parse(json!({ "type": "start", "hints": ["pager.py"] })),
        VoiceCommand::Start {
            hints: vec!["pager.py".into()]
        }
    );
    assert_eq!(
        parse(json!({ "type": "start" })),
        VoiceCommand::Start { hints: Vec::new() }
    );
    assert_eq!(parse(json!({ "type": "finish" })), VoiceCommand::Finish);
    assert_eq!(parse(json!({ "type": "cancel" })), VoiceCommand::Cancel);
    assert_eq!(
        parse(json!({ "type": "download" })),
        VoiceCommand::Download { model: None }
    );
    assert_eq!(
        parse(json!({ "type": "choose_microphone", "name": null })),
        VoiceCommand::ChooseMicrophone { name: None }
    );
    assert_eq!(
        parse(json!({ "type": "choose_model", "model": "small.en" })),
        VoiceCommand::ChooseModel {
            model: "small.en".into()
        }
    );

    let status = VoiceStatus {
        phase: Phase::Recording,
        models: vec![ModelView {
            id: "base.en".into(),
            label: "Fast".into(),
            note: "Quick.".into(),
            bytes: 59,
            installed: false,
        }],
        model: "base.en".into(),
        download: Some(DownloadView {
            model: "base.en".into(),
            received: 10,
            total: 59,
        }),
        microphones: vec!["Built-in".into()],
        microphone: None,
    };
    assert_eq!(
        serde_json::to_value(VoiceUpdate::Status { status }).unwrap(),
        json!({ "type": "status", "status": {
            "phase": "recording",
            "models": [{ "id": "base.en", "label": "Fast", "note": "Quick.", "bytes": 59, "installed": false }],
            "model": "base.en",
            "download": { "model": "base.en", "received": 10, "total": 59 },
            "microphones": ["Built-in"],
            "microphone": null,
        } })
    );
    assert_eq!(
        serde_json::to_value(VoiceUpdate::Level {
            level: 0.5,
            elapsed_ms: 1200
        })
        .unwrap(),
        json!({ "type": "level", "level": 0.5, "elapsed_ms": 1200 })
    );
    assert_eq!(
        serde_json::to_value(VoiceUpdate::Partial { text: "Hi".into() }).unwrap(),
        json!({ "type": "partial", "text": "Hi" })
    );
    assert_eq!(
        serde_json::to_value(VoiceUpdate::Heard { text: "Hi.".into() }).unwrap(),
        json!({ "type": "heard", "text": "Hi." })
    );
}
