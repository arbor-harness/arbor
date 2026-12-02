//! Turning speech into text, on this machine.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, OnceLock};

use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

use crate::load::Load;

/// Something that can turn speech into text. The real one is [`Whisper`]; tests use their own.
pub trait Transcriber: Send + Sync + 'static {
    /// Called when a recording is being wound up, a moment before [`Transcriber::transcribe`]:
    /// the place to begin anything that is better begun early.
    fn prepare(&self) {}

    /// The words in `audio`, which is one channel at 16 kHz, read with the model at `model`.
    /// `hints` are words likely to be among them, such as names from the project, to help
    /// them come out spelled right.
    fn transcribe(&self, model: &Path, audio: &[f32], hints: &[String]) -> Result<String, String>;
}

/// OpenAI's Whisper, run by `whisper.cpp`. Nothing leaves the machine.
#[derive(Default)]
pub struct Whisper {
    /// The model in use stays loaded: reading one from disk takes longer than a short
    /// dictation does.
    loaded: Mutex<Option<(PathBuf, WhisperContext)>>,
    /// How busy the computer is while the recording winds up, which decides how many threads
    /// the model gets.
    load: Load,
}

/// What the model is shown as having been said just before. It writes on in the same manner,
/// so this sets both the style (whole sentences, punctuated and capitalised) and the spelling
/// of words that come up when describing software, which a general speech model would
/// otherwise write as their everyday sound-alikes.
const BEFORE: &str = "Add a card to the Kanban board in Arbor. The architect hands the refactor \
    to a sub-agent, and Claude, Codex or Gemini review the pull request on GitHub. The backend is \
    Rust with Cargo and Tauri; the frontend is TypeScript and React, installed with npm. The API \
    endpoint returns JSON over HTTP, the CLI reads a YAML or TOML file, and the SQL runs async in \
    Docker.";

impl Transcriber for Whisper {
    fn prepare(&self) {
        self.load.mark();
    }

    fn transcribe(&self, model: &Path, audio: &[f32], hints: &[String]) -> Result<String, String> {
        quiet();
        // Read before any work of our own is added to it.
        let busy = self.load.busy_cores();
        let mut loaded = self.loaded.lock().unwrap_or_else(|e| e.into_inner());
        if loaded.as_ref().is_none_or(|(path, _)| path != model) {
            // Drop the old model before reading the new one, so both are never held at once.
            *loaded = None;
            let context = WhisperContext::new_with_params(
                model,
                WhisperContextParameters::default(),
            )
            .map_err(|error| {
                format!(
                    "The speech model at {} could not be read ({error}). Deleting that file \
                         makes dictation download it again.",
                    model.display()
                )
            })?;
            *loaded = Some((model.to_owned(), context));
        }
        let (_, context) = loaded.as_ref().expect("loaded just above");
        let mut state = context
            .create_state()
            .map_err(|error| format!("The speech model could not be started: {error}."))?;

        // Searching several readings at once is slower than taking the likeliest word each time
        // and noticeably better at short, technical sentences.
        let mut params = FullParams::new(SamplingStrategy::BeamSearch {
            beam_size: 5,
            patience: -1.0,
        });
        let english_only = model.to_string_lossy().contains(".en");
        params.set_language(Some(if english_only { "en" } else { "auto" }));
        params.set_n_threads(threads_for(logical_cores(), strong_cores(), busy) as std::ffi::c_int);
        // Each dictation stands alone: nothing said before should colour it.
        params.set_no_context(true);
        params.set_suppress_blank(true);
        params.set_suppress_nst(true);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        let prompt = prompt(hints);
        params.set_initial_prompt(&prompt);
        params.set_audio_ctx(listening_span(audio.len(), model));

        state
            .full(params, audio)
            .map_err(|error| format!("The speech could not be turned into text: {error}."))?;
        let mut text = String::new();
        for segment in state.as_iter() {
            // A stretch the model itself takes for silence is where it makes things up.
            if segment.no_speech_probability() > 0.8 {
                continue;
            }
            if let Ok(words) = segment.to_str_lossy() {
                text.push_str(&words);
            }
        }
        Ok(tidy(&text))
    }
}

/// `whisper.cpp` reports its progress on the terminal unless told where else to. Nowhere, here.
fn quiet() {
    static ONCE: Once = Once::new();
    ONCE.call_once(whisper_rs::install_logging_hooks);
}

/// How much sound the model is set up to take in, in its own units of a fiftieth of a second;
/// 0 leaves it at its usual thirty seconds.
///
/// Left alone it prepares for thirty seconds whatever it is given, and most of the time a
/// short dictation takes goes on the silence it was padded with. Sized to the recording, with
/// plenty to spare, a sentence comes back about twice as soon. The smallest models lose words
/// when this is done to them, and are quick anyway, so they are left alone.
fn listening_span(samples: usize, model: &Path) -> std::ffi::c_int {
    const WHOLE: usize = 1500;
    let name = model.file_name().unwrap_or_default().to_string_lossy();
    if name.contains("tiny") || name.contains("base") {
        return 0;
    }
    let needed = samples.div_ceil(320);
    // A quarter more than the sound itself, and never less than fifteen seconds' worth.
    let span = (needed + needed / 4 + 64).max(768);
    if span >= WHOLE {
        0
    } else {
        span as std::ffi::c_int
    }
}

/// How many threads to give the speech model, on a computer with `logical` processors of which
/// `strong` are worth using, when `busy` cores' worth of other work is going on (if known).
///
/// The model's threads wait for one another by spinning, so a single thread that has to share
/// its core holds all the rest up, and it gets worse fast: on four cores, a sentence that takes
/// 3 seconds with four threads on an idle machine takes 11 with one core busy elsewhere and 41
/// with two, while three threads still manage it in 4 with one core busy. Agents run builds
/// and tests while prompts are being dictated, so this is the usual case and not a rare one.
/// So: never every core, and never more threads than there are cores with nothing to do.
fn threads_for(logical: usize, strong: usize, busy: Option<f32>) -> usize {
    let most = strong.min(logical.saturating_sub(1)).clamp(1, 8);
    match busy {
        // A core that is only slightly used still counts as free: readings are never exact.
        Some(busy) => ((logical as f32 - busy + 0.25).floor().max(1.0) as usize).min(most),
        None => most,
    }
}

fn logical_cores() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get())
}

/// The cores worth giving the model: whole cores rather than the two halves of one, and on
/// Apple's chips the fast ones rather than the frugal ones, since a thread on a slow core
/// holds the fast ones up.
fn strong_cores() -> usize {
    static FOUND: OnceLock<usize> = OnceLock::new();
    *FOUND.get_or_init(|| {
        let logical = logical_cores();
        let fast = if cfg!(target_os = "macos") {
            sysctl("hw.perflevel0.physicalcpu")
        } else {
            None
        };
        fast.or_else(sysinfo::System::physical_core_count)
            .unwrap_or(logical)
            .clamp(1, logical)
    })
}

/// A number from macOS's `sysctl`, if it has one by that name.
fn sysctl(name: &str) -> Option<usize> {
    let answer = std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", name])
        .output()
        .ok()?;
    String::from_utf8_lossy(&answer.stdout)
        .trim()
        .parse()
        .ok()
        .filter(|&cores| cores > 0)
}

/// [`BEFORE`], and then the words of this project that are likely to be said.
fn prompt(hints: &[String]) -> String {
    let mut names = String::new();
    // The prompt has a small budget, and what the model reads last weighs most.
    for hint in hints.iter().take(40) {
        let hint = hint.trim();
        if !hint.is_empty() && hint.len() <= 60 && names.len() + hint.len() < 400 {
            if !names.is_empty() {
                names.push_str(", ");
            }
            names.push_str(hint);
        }
    }
    if names.is_empty() {
        BEFORE.to_owned()
    } else {
        format!("{BEFORE} Names used here: {names}.")
    }
}

/// Text as a person would have typed it: no stage directions, no stray spacing.
fn tidy(text: &str) -> String {
    let mut kept = String::new();
    let mut depth = 0usize;
    // Sounds that are not speech arrive as "[BLANK_AUDIO]", "(coughs)", "*music*" and the like.
    let mut starred = false;
    for c in text.chars() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => depth = depth.saturating_sub(1),
            '*' => starred = !starred,
            _ if depth == 0 && !starred => kept.push(c),
            _ => {}
        }
    }
    let text = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    // Dictation is sentences, whichever way the model happened to begin this one.
    let mut letters = text.chars();
    match letters.next() {
        Some(first) if first.is_lowercase() => first.to_uppercase().chain(letters).collect(),
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_not_speech_is_left_out() {
        assert_eq!(tidy(" [BLANK_AUDIO] "), "");
        assert_eq!(
            tidy(" Add a  limit.\n (coughs) Then test it. "),
            "Add a limit. Then test it."
        );
        assert_eq!(tidy("*music* Ship it."), "Ship it.");
        assert_eq!(tidy("  plain  words  "), "Plain words");
        assert_eq!(tidy("300 items at most."), "300 items at most.");
    }

    #[test]
    fn the_projects_own_words_are_put_before_the_model() {
        let hints = vec![
            "pager.py".to_owned(),
            "  ".to_owned(),
            "explorer".to_owned(),
        ];
        let prompt = prompt(&hints);
        assert!(prompt.contains("Kanban"));
        assert!(
            prompt.ends_with("Names used here: pager.py, explorer."),
            "{prompt}"
        );
        assert_eq!(super::prompt(&[]), BEFORE);

        // However many there are, the prompt stays within what the model will read.
        let many: Vec<String> = (0..500).map(|n| format!("some-long-name-{n}")).collect();
        assert!(super::prompt(&many).len() < BEFORE.len() + 450);
    }

    #[test]
    fn short_dictations_are_not_treated_as_thirty_seconds_of_sound() {
        let accurate = Path::new("/models/ggml-small.en-q5_1.bin");
        let seconds = |s: usize| s * 16_000;
        assert_eq!(listening_span(seconds(5), accurate), 768);
        assert_eq!(listening_span(seconds(15), accurate), 1001);
        // Long enough that there is nothing to save.
        assert_eq!(listening_span(seconds(25), accurate), 0);
        // The smallest models get worse when hurried, so they never are.
        assert_eq!(
            listening_span(seconds(5), Path::new("/models/ggml-base.en-q5_1.bin")),
            0
        );
        assert_eq!(
            listening_span(seconds(5), Path::new("/models/ggml-tiny.en.bin")),
            0
        );
    }

    #[test]
    fn the_model_never_gets_more_threads_than_there_are_idle_cores() {
        // Four cores, as measured: nothing known, then idle, and one, two and all of them busy.
        assert_eq!(threads_for(4, 4, None), 3);
        assert_eq!(threads_for(4, 4, Some(0.1)), 3);
        assert_eq!(threads_for(4, 4, Some(1.0)), 3);
        assert_eq!(threads_for(4, 4, Some(1.4)), 2);
        assert_eq!(threads_for(4, 4, Some(2.1)), 2);
        assert_eq!(threads_for(4, 4, Some(4.0)), 1);
        // The two halves of a core count once, and frugal cores are left out.
        assert_eq!(threads_for(8, 4, Some(0.0)), 4);
        assert_eq!(threads_for(8, 4, Some(5.0)), 3);
        assert_eq!(threads_for(10, 8, None), 8);
        // The smallest machines and the largest.
        assert_eq!(threads_for(1, 1, None), 1);
        assert_eq!(threads_for(2, 2, Some(0.0)), 1);
        assert_eq!(threads_for(32, 16, Some(0.0)), 8);
        // Whatever this machine is, it has an answer.
        assert!((1..=logical_cores()).contains(&strong_cores()));
    }

    #[test]
    fn a_missing_model_is_explained() {
        let error = Whisper::default()
            .transcribe(Path::new("/nonexistent/model.bin"), &[0.0; 16_000], &[])
            .unwrap_err();
        assert!(error.contains("could not be read"), "{error}");
    }

    /// Runs only where a real model and a recording of known words are provided:
    /// `ARBOR_TEST_SPEECH_MODEL=<model.bin> ARBOR_TEST_SPEECH_WAV=<16 kHz mono wav>
    /// ARBOR_TEST_SPEECH_WORDS="words,that,must,appear"`.
    #[test]
    fn real_speech_becomes_the_words_that_were_said() {
        let (Ok(model), Ok(wav), Ok(words)) = (
            std::env::var("ARBOR_TEST_SPEECH_MODEL"),
            std::env::var("ARBOR_TEST_SPEECH_WAV"),
            std::env::var("ARBOR_TEST_SPEECH_WORDS"),
        ) else {
            return;
        };
        let mut reader = hound::WavReader::open(&wav).unwrap();
        let spec = reader.spec();
        let samples: Vec<f32> = match spec.sample_format {
            hound::SampleFormat::Float => reader.samples::<f32>().map(Result::unwrap).collect(),
            hound::SampleFormat::Int => reader
                .samples::<i32>()
                .map(|s| s.unwrap() as f32 / (1i64 << (spec.bits_per_sample - 1)) as f32)
                .collect(),
        };
        let audio = crate::audio::for_speech_model(&samples, spec.channels, spec.sample_rate)
            .expect("the recording has speech in it");
        // As the application does it: a look at how busy the machine is while the recording
        // winds up, which decides how many threads the model gets.
        let whisper = Whisper::default();
        whisper.prepare();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let started = std::time::Instant::now();
        // `ARBOR_TEST_SPEECH_HINTS`, comma-separated, are passed on as the project's words.
        let hints: Vec<String> = std::env::var("ARBOR_TEST_SPEECH_HINTS")
            .map(|hints| {
                hints
                    .split(',')
                    .map(|hint| hint.trim().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        let text = whisper
            .transcribe(Path::new(&model), &audio, &hints)
            .unwrap();
        println!(
            "{:.1}s of speech in {:.1}s: {text}",
            audio.len() as f32 / 16_000.0,
            started.elapsed().as_secs_f32()
        );
        let heard = text.to_lowercase();
        for word in words.split(',') {
            assert!(
                heard.contains(&word.trim().to_lowercase()),
                "no \"{word}\" in: {text}"
            );
        }
    }
}
