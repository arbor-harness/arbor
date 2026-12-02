//! Record from the microphone and print what was said. For trying dictation without the app.
//!
//! ```sh
//! cargo run --release -p arbor-voice --example dictate -- --seconds 6
//! ```
//!
//! Options: `--seconds N` (how long to record; default 5), `--model ID` (`small.en` or
//! `base.en`), `--dir DIR` (where models are kept), `--microphone NAME`, `--list` (print the
//! microphones and stop), `--save FILE` (also keep the recording, as raw 32-bit float samples
//! at the device's rate and channel count). The model is downloaded first if it is not there.
//!
//! While it listens, the words made out so far are printed as they change, as the app shows
//! them under a field being dictated into. The last line is what was said.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arbor_voice::live::Preview;
use arbor_voice::mic::{Microphone, SystemMicrophone};
use arbor_voice::transcribe::{Transcriber, Whisper};
use arbor_voice::{audio, models};

fn main() {
    let mut args = std::env::args().skip(1);
    let mut seconds = 5.0;
    let mut wanted = None;
    let mut dir = arbor_voice::default_dir();
    let mut microphone = None;
    let mut save = None;
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .unwrap_or_else(|| fail(&format!("{arg} needs a value")))
        };
        match arg.as_str() {
            "--seconds" => seconds = value().parse().unwrap_or_else(|_| fail("seconds")),
            "--model" => wanted = Some(value()),
            "--dir" => dir = PathBuf::from(value()),
            "--microphone" => microphone = Some(value()),
            "--save" => save = Some(PathBuf::from(value())),
            "--list" => {
                for name in SystemMicrophone.devices() {
                    println!("{name}");
                }
                return;
            }
            other => fail(&format!("unknown option {other}")),
        }
    }

    let catalogue = models::catalogue();
    let model = match &wanted {
        Some(id) => catalogue.iter().find(|model| model.id == *id),
        None => catalogue.first(),
    }
    .unwrap_or_else(|| fail("no such model"));
    if !model.installed(&dir) {
        eprintln!(
            "Downloading the {} speech model ({} MB)...",
            model.label,
            model.bytes / 1_000_000
        );
        models::download(model, &dir, |_| {}).unwrap_or_else(|why| fail(&why));
    }

    // With ARBOR_TRACE set, when each stretch of sound arrived and how loud it was.
    let trace = std::env::var_os("ARBOR_TRACE").is_some();
    let began = Instant::now();
    let opened = Instant::now();
    let recording = SystemMicrophone
        .start(
            microphone.as_deref(),
            Box::new(move |level| {
                if trace {
                    eprintln!("  +{:>5} ms  level {level:.2}", began.elapsed().as_millis());
                }
            }),
        )
        .unwrap_or_else(|why| fail(&why));
    if trace {
        eprintln!("microphone open after {} ms", opened.elapsed().as_millis());
    }
    eprintln!("Listening for {seconds} seconds...");
    let whisper = Arc::new(Whisper::default());
    let listening = Instant::now();
    let preview = recording.peek().map(|peek| {
        Preview::start(
            peek,
            whisper.clone(),
            model.path(&dir),
            Vec::new(),
            move |words| eprintln!("  {:>4.1}s  {words}", listening.elapsed().as_secs_f32()),
        )
    });
    std::thread::sleep(Duration::from_secs_f64(seconds));
    // As the app does it: the early readings end before the one that is kept begins.
    if let Some(preview) = preview {
        preview.stop();
    }
    whisper.prepare();
    let recorded = recording.finish();
    eprintln!(
        "Recorded {:.1}s at {} Hz, {} channel(s).",
        recorded.samples.len() as f32 / recorded.rate as f32 / f32::from(recorded.channels),
        recorded.rate,
        recorded.channels
    );
    if let Some(path) = save {
        let bytes: Vec<u8> = recorded
            .samples
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        std::fs::write(&path, bytes).unwrap_or_else(|error| fail(&error.to_string()));
    }
    let Some(speech) = audio::for_speech_model(&recorded.samples, recorded.channels, recorded.rate)
    else {
        fail("Nothing was heard.");
    };
    let started = Instant::now();
    let text = whisper
        .transcribe(&model.path(&dir), &speech, &[])
        .unwrap_or_else(|why| fail(&why));
    eprintln!(
        "{:.1}s of speech turned into text in {:.1}s.",
        speech.len() as f32 / 16_000.0,
        started.elapsed().as_secs_f32()
    );
    println!("{text}");
}

fn fail(why: &str) -> ! {
    eprintln!("{why}");
    std::process::exit(1);
}
