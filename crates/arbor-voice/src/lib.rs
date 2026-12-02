//! Dictation: talk instead of typing.
//!
//! Recording comes from the computer's microphone, and the speech is turned into text on the
//! same computer by a speech model that is downloaded once. No sound and no text is sent
//! anywhere, and there is no account or key to set up.
//!
//! [`Voice`] is the whole of it as one running service, in the same shape as the rest of the
//! application: [`VoiceCommand`]s go in, [`VoiceUpdate`]s come out. The parts it is made of
//! ([`mic`], [`audio`], [`models`], [`transcribe`]) can each be used and tested alone.

pub mod audio;
pub mod live;
pub mod load;
pub mod mic;
pub mod models;
pub mod transcribe;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, mpsc, oneshot};

use mic::{Microphone, Recording, SystemMicrophone};
use models::ModelSpec;
use transcribe::{Transcriber, Whisper};

/// How often the loudness of what is being recorded is passed on. Often enough to look alive.
const LEVEL_EVERY: Duration = Duration::from_millis(66);

/// Something an interface asks of dictation.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VoiceCommand {
    /// Begin recording. `hints` are words likely to be said, such as names from the project,
    /// which helps them come out spelled right.
    Start {
        #[serde(default)]
        hints: Vec<String>,
    },
    /// Stop recording and turn what was said into text.
    Finish,
    /// Stop, and throw away what was recorded or is being worked out.
    Cancel,
    /// Fetch a speech model: the named one, or the chosen one.
    Download {
        #[serde(default)]
        model: Option<String>,
    },
    ChooseModel {
        model: String,
    },
    /// Record from the microphone with this name, or from the system's default.
    ChooseMicrophone {
        name: Option<String>,
    },
    /// Look again at which microphones there are.
    Refresh,
}

/// What dictation is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Idle,
    /// The microphone is being opened.
    Starting,
    Recording,
    Transcribing,
}

/// Everything an interface needs to offer dictation.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct VoiceStatus {
    pub phase: Phase,
    pub models: Vec<ModelView>,
    /// The id of the model in use.
    pub model: String,
    /// A model being fetched right now.
    pub download: Option<DownloadView>,
    pub microphones: Vec<String>,
    /// The chosen microphone; `None` is the system's default.
    pub microphone: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModelView {
    pub id: String,
    pub label: String,
    pub note: String,
    pub bytes: u64,
    pub installed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DownloadView {
    pub model: String,
    pub received: u64,
    pub total: u64,
}

/// Something that happened in dictation.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum VoiceUpdate {
    Status {
        status: VoiceStatus,
    },
    /// While recording: how loud the sound is right now (0 to 1), and how long it has run.
    Level {
        level: f32,
        elapsed_ms: u64,
    },
    /// While recording: the words so far, as well as they can be made out yet. Each one
    /// replaces the one before, and all of them are only for showing: `Heard` is what was said.
    Partial {
        text: String,
    },
    /// What was said, as text.
    Heard {
        text: String,
    },
    /// Something went wrong that the person should be told.
    Problem {
        text: String,
    },
}

pub struct VoiceConfig {
    /// Where speech models and settings are kept.
    pub dir: PathBuf,
    pub microphone: Arc<dyn Microphone>,
    pub transcriber: Arc<dyn Transcriber>,
    /// The models offered. The first is used until another is chosen.
    pub models: Vec<ModelSpec>,
    /// A recording still running after this long is finished without being asked.
    pub longest: Duration,
}

impl VoiceConfig {
    /// Dictation with this computer's microphone and a speech model run on it, keeping its
    /// files in `dir`.
    ///
    /// `ARBOR_SPEECH_MODEL` may name a model file of your own, in the format `whisper.cpp`
    /// reads. It is then used instead of the ones offered for download, which is how a model
    /// for another language is used.
    pub fn on_this_machine(dir: impl Into<PathBuf>) -> Self {
        let mut models = models::catalogue();
        if let Some(own) = std::env::var_os("ARBOR_SPEECH_MODEL").map(PathBuf::from)
            && let Ok(meta) = own.metadata()
        {
            models.insert(
                0,
                ModelSpec {
                    id: "own".to_owned(),
                    label: "Your own model".to_owned(),
                    note: own.display().to_string(),
                    // An absolute path stays itself when joined to the models folder.
                    file: own.display().to_string(),
                    url: String::new(),
                    bytes: meta.len(),
                    sha256: String::new(),
                },
            );
        }
        Self {
            dir: dir.into(),
            microphone: Arc::new(SystemMicrophone),
            transcriber: Arc::new(Whisper::default()),
            models,
            longest: Duration::from_secs(u64::from(mic::LONGEST_SECS)),
        }
    }
}

/// Where dictation keeps its files when the application has no better place of its own.
pub fn default_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/arbor/speech")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"))
            .join("arbor/speech")
    }
}

/// A handle to running dictation. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Voice {
    messages: mpsc::UnboundedSender<Message>,
    updates: broadcast::Sender<VoiceUpdate>,
}

impl Voice {
    /// Start the task that owns dictation's state. Must be called within a Tokio runtime.
    pub fn start(config: VoiceConfig) -> Self {
        let (messages, inbox) = mpsc::unbounded_channel();
        let (updates, _) = broadcast::channel(256);
        let settings = Settings::load(&config.dir);
        let state = State {
            settings,
            config,
            phase: Phase::Idle,
            recording: None,
            preview: None,
            started: None,
            hints: Vec::new(),
            take: 0,
            download: None,
            microphones: Vec::new(),
            loudest: 0.0,
            told: Instant::now(),
            updates: updates.clone(),
            messages: messages.downgrade(),
        };
        state.look_for_microphones();
        tokio::spawn(state.run(inbox));
        Self { messages, updates }
    }

    pub fn command(&self, command: VoiceCommand) {
        let _ = self.messages.send(Message::Command(command));
    }

    /// `None` only once dictation has shut down.
    pub async fn status(&self) -> Option<VoiceStatus> {
        let (reply, answer) = oneshot::channel();
        self.messages.send(Message::Status(reply)).ok()?;
        answer.await.ok()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<VoiceUpdate> {
        self.updates.subscribe()
    }
}

/// What is remembered between runs.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Settings {
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    microphone: Option<String>,
}

impl Settings {
    fn file(dir: &Path) -> PathBuf {
        dir.join("settings.json")
    }

    /// Settings that cannot be read are the defaults: nothing here is worth failing over.
    fn load(dir: &Path) -> Self {
        std::fs::read(Self::file(dir))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        std::fs::write(Self::file(dir), serde_json::to_vec_pretty(self)?)
    }
}

enum Message {
    Command(VoiceCommand),
    Status(oneshot::Sender<VoiceStatus>),
    Microphones(Vec<String>),
    /// The microphone is open, or could not be opened.
    Opened {
        take: u64,
        outcome: Result<Box<dyn Recording>, String>,
    },
    Level(f32),
    /// The words so far, from the readings made while recording.
    Partial {
        take: u64,
        text: String,
    },
    TooLong {
        take: u64,
    },
    Transcribed {
        take: u64,
        outcome: Result<String, String>,
    },
    Progress {
        received: u64,
    },
    Downloaded {
        outcome: Result<(), String>,
    },
}

struct State {
    config: VoiceConfig,
    settings: Settings,
    phase: Phase,
    recording: Option<Box<dyn Recording>>,
    /// The readings being made of the recording while it is under way.
    preview: Option<live::Preview>,
    started: Option<Instant>,
    hints: Vec<String>,
    /// Counts recordings, so that what arrives late from one that was cancelled is ignored.
    take: u64,
    download: Option<DownloadView>,
    microphones: Vec<String>,
    /// The loudest moment since loudness was last passed on.
    loudest: f32,
    told: Instant,
    updates: broadcast::Sender<VoiceUpdate>,
    /// For the work that reports back. Weak, so dictation stops when its handles go.
    messages: mpsc::WeakUnboundedSender<Message>,
}

impl State {
    async fn run(mut self, mut inbox: mpsc::UnboundedReceiver<Message>) {
        while let Some(message) = inbox.recv().await {
            match message {
                Message::Command(command) => self.command(command),
                Message::Status(reply) => {
                    let _ = reply.send(self.status());
                }
                Message::Microphones(found) => {
                    if found != self.microphones {
                        self.microphones = found;
                        self.tell_status();
                    }
                }
                Message::Opened { take, outcome } => self.opened(take, outcome),
                Message::Level(level) => self.level(level),
                Message::Partial { take, text } => {
                    if take == self.take && self.phase == Phase::Recording {
                        let _ = self.updates.send(VoiceUpdate::Partial { text });
                    }
                }
                Message::TooLong { take } => {
                    if take == self.take && self.phase == Phase::Recording {
                        self.problem(
                            "That recording reached the longest dictation allowed, so it was \
                             finished for you.",
                        );
                        self.finish();
                    }
                }
                Message::Transcribed { take, outcome } => self.transcribed(take, outcome),
                Message::Progress { received } => {
                    if let Some(download) = &mut self.download {
                        download.received = received;
                        self.tell_status();
                    }
                }
                Message::Downloaded { outcome } => {
                    self.download = None;
                    if let Err(why) = outcome {
                        self.problem(&why);
                    }
                    self.tell_status();
                }
            }
        }
    }

    fn command(&mut self, command: VoiceCommand) {
        match command {
            VoiceCommand::Start { hints } => self.start(hints),
            VoiceCommand::Finish => self.finish(),
            VoiceCommand::Cancel => {
                if self.phase != Phase::Idle {
                    // Whatever the cancelled take still has on its way is no longer wanted.
                    self.take += 1;
                    self.recording = None;
                    self.preview = None;
                    self.started = None;
                    self.phase = Phase::Idle;
                    self.tell_status();
                }
            }
            VoiceCommand::Download { model } => self.download(model),
            VoiceCommand::ChooseModel { model } => {
                if self.config.models.iter().any(|known| known.id == model) {
                    self.settings.model = Some(model);
                    self.save_settings();
                    self.tell_status();
                }
            }
            VoiceCommand::ChooseMicrophone { name } => {
                self.settings.microphone = name.filter(|name| !name.trim().is_empty());
                self.save_settings();
                self.tell_status();
            }
            VoiceCommand::Refresh => self.look_for_microphones(),
        }
    }

    /// The model in use: the chosen one if it is still offered, else the first.
    fn model(&self) -> Option<&ModelSpec> {
        let chosen = self.settings.model.as_deref();
        self.config
            .models
            .iter()
            .find(|model| Some(model.id.as_str()) == chosen)
            .or(self.config.models.first())
    }

    fn start(&mut self, hints: Vec<String>) {
        if self.phase != Phase::Idle {
            return;
        }
        let Some(model) = self.model() else {
            return self.problem("There is no speech model to use.");
        };
        if !model.installed(&self.config.dir) {
            let fetching = self.download.as_ref().is_some_and(|d| d.model == model.id);
            return self.problem(if fetching {
                "The speech model is still downloading. Dictation starts working when it has."
            } else {
                "The speech model has not been downloaded yet."
            });
        }
        self.take += 1;
        self.phase = Phase::Starting;
        self.hints = hints;
        self.tell_status();

        // Opening a microphone can take a moment, and with some it takes many.
        let (take, microphone) = (self.take, self.config.microphone.clone());
        let device = self.settings.microphone.clone();
        let messages = self.messages.clone();
        let levels = self.messages.clone();
        tokio::task::spawn_blocking(move || {
            let heard = Box::new(move |level: f32| {
                if let Some(messages) = levels.upgrade() {
                    let _ = messages.send(Message::Level(level));
                }
            });
            let outcome = microphone.start(device.as_deref(), heard);
            if let Some(messages) = messages.upgrade() {
                let _ = messages.send(Message::Opened { take, outcome });
            }
        });
    }

    fn opened(&mut self, take: u64, outcome: Result<Box<dyn Recording>, String>) {
        if take != self.take || self.phase != Phase::Starting {
            // Cancelled while the microphone was opening. Dropping the recording closes it.
            return;
        }
        match outcome {
            Ok(recording) => {
                self.preview = self.show_words_early(take, recording.as_ref());
                self.recording = Some(recording);
                self.started = Some(Instant::now());
                self.loudest = 0.0;
                self.phase = Phase::Recording;
                let (longest, messages) = (self.config.longest, self.messages.clone());
                tokio::spawn(async move {
                    tokio::time::sleep(longest).await;
                    if let Some(messages) = messages.upgrade() {
                        let _ = messages.send(Message::TooLong { take });
                    }
                });
            }
            Err(why) => {
                self.phase = Phase::Idle;
                self.problem(&why);
                // What went wrong may be that the microphone is gone.
                self.look_for_microphones();
            }
        }
        self.tell_status();
    }

    /// Start reading `recording` while it is being made, where it can be listened in on.
    fn show_words_early(&self, take: u64, recording: &dyn Recording) -> Option<live::Preview> {
        let (peek, model) = (recording.peek()?, self.model()?);
        let messages = self.messages.clone();
        Some(live::Preview::start(
            peek,
            self.config.transcriber.clone(),
            model.path(&self.config.dir),
            self.hints.clone(),
            move |text| {
                if let Some(messages) = messages.upgrade() {
                    let _ = messages.send(Message::Partial { take, text });
                }
            },
        ))
    }

    fn level(&mut self, level: f32) {
        if self.phase != Phase::Recording {
            return;
        }
        self.loudest = self.loudest.max(level);
        if self.told.elapsed() >= LEVEL_EVERY {
            self.told = Instant::now();
            let _ = self.updates.send(VoiceUpdate::Level {
                level: std::mem::take(&mut self.loudest),
                elapsed_ms: self.started.map_or(0, |at| at.elapsed().as_millis() as u64),
            });
        }
    }

    fn finish(&mut self) {
        if self.phase != Phase::Recording {
            return;
        }
        let (Some(recording), Some(model)) = (self.recording.take(), self.model()) else {
            return;
        };
        let model = model.path(&self.config.dir);
        self.started = None;
        self.phase = Phase::Transcribing;
        self.tell_status();

        let (take, hints) = (self.take, std::mem::take(&mut self.hints));
        let transcriber = self.config.transcriber.clone();
        let messages = self.messages.clone();
        let preview = self.preview.take();
        tokio::task::spawn_blocking(move || {
            // The readings made while recording end first. The one that is kept must have the
            // speech model to itself, and their work must not be taken for the computer being
            // busy with something else.
            if let Some(preview) = preview {
                preview.stop();
            }
            // Winding the recording up takes a moment, which is long enough to see how busy
            // the computer is.
            transcriber.prepare();
            let recorded = recording.finish();
            let outcome = match audio::for_speech_model(
                &recorded.samples,
                recorded.channels,
                recorded.rate,
            ) {
                Some(speech) => transcriber.transcribe(&model, &speech, &hints),
                None => Err(
                    "Nothing was heard. If you did speak, check that the right microphone is \
                     chosen and that this app is allowed to use it."
                        .to_owned(),
                ),
            };
            if let Some(messages) = messages.upgrade() {
                let _ = messages.send(Message::Transcribed { take, outcome });
            }
        });
    }

    fn transcribed(&mut self, take: u64, outcome: Result<String, String>) {
        if take != self.take || self.phase != Phase::Transcribing {
            return;
        }
        self.phase = Phase::Idle;
        match outcome {
            Ok(text) if text.trim().is_empty() => {
                self.problem(
                    "No words could be made out. Try again, a little closer to the microphone.",
                );
            }
            Ok(text) => {
                let _ = self.updates.send(VoiceUpdate::Heard { text });
            }
            Err(why) => self.problem(&why),
        }
        self.tell_status();
    }

    fn download(&mut self, model: Option<String>) {
        if self.download.is_some() {
            return;
        }
        let wanted = match &model {
            Some(id) => self.config.models.iter().find(|known| known.id == *id),
            None => self.model(),
        };
        let Some(model) = wanted.cloned() else {
            return self.problem("There is no speech model by that name.");
        };
        if model.installed(&self.config.dir) || model.url.is_empty() {
            return self.tell_status();
        }
        self.download = Some(DownloadView {
            model: model.id.clone(),
            received: 0,
            total: model.bytes,
        });
        self.tell_status();

        let dir = self.config.dir.clone();
        let messages = self.messages.clone();
        tokio::task::spawn_blocking(move || {
            let progress = messages.clone();
            let outcome = models::download(&model, &dir, |received| {
                if let Some(messages) = progress.upgrade() {
                    let _ = messages.send(Message::Progress { received });
                }
            });
            if let Some(messages) = messages.upgrade() {
                let _ = messages.send(Message::Downloaded {
                    outcome: outcome.map(|_| ()),
                });
            }
        });
    }

    /// Listing microphones asks the sound system, which can be slow, so it happens elsewhere
    /// and the answer arrives as a message.
    fn look_for_microphones(&self) {
        let (microphone, messages) = (self.config.microphone.clone(), self.messages.clone());
        tokio::task::spawn_blocking(move || {
            let found = microphone.devices();
            if let Some(messages) = messages.upgrade() {
                let _ = messages.send(Message::Microphones(found));
            }
        });
    }

    fn save_settings(&mut self) {
        if let Err(error) = self.settings.save(&self.config.dir) {
            self.problem(&format!(
                "Dictation's settings could not be saved: {error}."
            ));
        }
    }

    fn status(&self) -> VoiceStatus {
        VoiceStatus {
            phase: self.phase,
            models: self
                .config
                .models
                .iter()
                .map(|model| ModelView {
                    id: model.id.clone(),
                    label: model.label.clone(),
                    note: model.note.clone(),
                    bytes: model.bytes,
                    installed: model.installed(&self.config.dir),
                })
                .collect(),
            model: self
                .model()
                .map(|model| model.id.clone())
                .unwrap_or_default(),
            download: self.download.clone(),
            microphones: self.microphones.clone(),
            microphone: self.settings.microphone.clone(),
        }
    }

    fn tell_status(&self) {
        let _ = self.updates.send(VoiceUpdate::Status {
            status: self.status(),
        });
    }

    fn problem(&self, text: &str) {
        let _ = self.updates.send(VoiceUpdate::Problem {
            text: text.to_owned(),
        });
    }
}

#[cfg(test)]
mod tests;
