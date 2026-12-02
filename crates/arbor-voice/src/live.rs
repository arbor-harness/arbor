//! Words while they are still being said.
//!
//! The speech model reads a finished stretch of sound; it cannot follow along. So while a
//! recording is under way, what there is of it so far is read again and again with the quick
//! kind of reading ([`Transcriber::glimpse`]), and each reading replaces the one before. These
//! are only for showing: what is kept is still the one careful reading of the whole recording
//! once it is finished.
//!
//! Reading everything again each time would take longer and longer, so what has been said is
//! settled as it goes, and only what follows is read again: at every pause long enough to end
//! a thought, and, when someone talks on without one, at the nearest thing to a pause there is.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::audio::{self, SPEECH_RATE};
use crate::mic::Peek;
use crate::transcribe::Transcriber;

/// The shortest wait between one reading and the next: time for more to be said, and for
/// everything else on the computer to have a turn.
const SHORTEST_REST: Duration = Duration::from_millis(400);
/// On a computer where a reading takes long, the wait is half as long as the reading took, so
/// that reading never takes up more than two thirds of the time. But never longer than this.
const LONGEST_REST: Duration = Duration::from_secs(3);
/// Less talking than this is not read yet: a speech model makes things up from a syllable.
const LEAST_SECS: f32 = 0.6;
/// The talking has to have gone on this much further before it is read again. More than the
/// quarter of a second of quiet that is kept after talking, which is not more talking.
const FRESH_SECS: f32 = 0.4;
/// Once this much has been said that is not settled, the text up to a pause is. A reading
/// takes about as long again for every ten seconds it is given (0.6 s for two seconds of talk
/// and 1.5 s for ten, on four threads of a 2021 desktop), so this is what keeps the words
/// coming at the pace they are said.
const SETTLE_AFTER_SECS: f32 = 10.0;
/// The pause to settle at is looked for this far back from the latest sound…
const PAUSE_WITHIN_SECS: f32 = 7.0;
/// …but not in the last of it, which the next reading may still hear differently.
const PAUSE_BEFORE_SECS: f32 = 2.0;
/// How long a quiet stretch counts as a pause.
const PAUSE_SECS: f32 = 0.3;
/// Quiet for this long after talking, and the thought is taken to have ended: its words are
/// settled as they were last read.
const THOUGHT_ENDS_SECS: f32 = 1.5;
/// How much is kept of sound in which nobody has said anything.
const QUIET_KEPT_SECS: f32 = 1.0;

fn samples(secs: f32) -> usize {
    (SPEECH_RATE as f32 * secs) as usize
}

/// Readings being made of a recording under way. Dropping it stops them.
pub struct Preview {
    stop: Arc<AtomicBool>,
    /// Kept only to be dropped, which ends the wait between two readings at once.
    awake: Option<Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

impl Preview {
    /// Begin reading the recording `peek` listens in on, with the model at `model`. `tell` is
    /// called with all the words so far each time they change.
    pub fn start(
        peek: Peek,
        transcriber: Arc<dyn Transcriber>,
        model: PathBuf,
        hints: Vec<String>,
        tell: impl Fn(String) + Send + 'static,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let (awake, asleep) = channel();
        let work = Work {
            peek,
            transcriber,
            model,
            hints,
            stop: stop.clone(),
            stream: audio::Stream::default(),
            unsettled: Vec::new(),
            settled: String::new(),
            last: String::new(),
            read_to: 0,
            read_at_rest: false,
            shown: String::new(),
        };
        let thread = std::thread::Builder::new()
            .name("arbor-dictation-preview".into())
            .spawn(move || work.run(&asleep, &tell))
            // Without a thread there are no words to show early. The dictation still works.
            .ok();
        Self {
            stop,
            awake: Some(awake),
            thread,
        }
    }

    /// Stop, and wait until it has: on return no reading is under way, so the speech model
    /// and the processor are free for the reading that is kept.
    pub fn stop(mut self) {
        self.halt();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    fn halt(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.awake = None;
    }
}

impl Drop for Preview {
    fn drop(&mut self) {
        // The thread is left to end by itself, which it does as soon as it notices.
        self.halt();
    }
}

struct Work {
    peek: Peek,
    transcriber: Arc<dyn Transcriber>,
    model: PathBuf,
    hints: Vec<String>,
    stop: Arc<AtomicBool>,
    stream: audio::Stream,
    /// The sound not yet settled into text, as the speech model takes it.
    unsettled: Vec<f32>,
    /// The words of everything before that sound.
    settled: String,
    /// The words of that sound itself, as last read.
    last: String,
    /// How far into the unsettled sound the talking went when it was last read.
    read_to: usize,
    /// Whether that reading was made after the talking had stopped, and so heard all of it.
    read_at_rest: bool,
    /// What was last passed on, so the same words are not passed on twice.
    shown: String,
}

impl Work {
    fn run(mut self, asleep: &Receiver<()>, tell: &dyn Fn(String)) {
        // The first reading wants to know how busy the computer is until then.
        self.transcriber.prepare();
        let mut rest = SHORTEST_REST;
        // Anything but the wait running out means the recording is over.
        while asleep.recv_timeout(rest) == Err(RecvTimeoutError::Timeout) {
            if self.stopped() {
                return;
            }
            let began = Instant::now();
            match self.read() {
                Read::Words(words) => {
                    if words != self.shown {
                        self.shown.clone_from(&words);
                        tell(words);
                    }
                    rest = (began.elapsed() / 2).clamp(SHORTEST_REST, LONGEST_REST);
                }
                Read::NothingNew => rest = SHORTEST_REST,
                Read::GivenUp => return,
            }
        }
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Take in what has been recorded since last time, and read it if more has been said.
    fn read(&mut self) -> Read {
        let from = self.stream.wants();
        let heard = (self.peek)(from);
        self.unsettled.extend(
            self.stream
                .take(&heard.samples, from, heard.channels, heard.rate),
        );

        let Some(mut talking) = audio::spoken_span(&self.unsettled, SPEECH_RATE) else {
            // Nothing but quiet, and no need to keep it all in case something is said.
            let spare = self
                .unsettled
                .len()
                .saturating_sub(samples(QUIET_KEPT_SECS));
            self.unsettled.drain(..spare);
            return Read::NothingNew;
        };
        if talking.len() < samples(LEAST_SECS) {
            return Read::NothingNew;
        }
        let at_rest = self.unsettled.len() - talking.end >= samples(THOUGHT_ENDS_SECS);
        if talking.end < self.read_to + samples(FRESH_SECS) {
            // Nothing more has been said since the last reading.
            if !at_rest {
                return Read::NothingNew;
            }
            if self.read_at_rest {
                // A thought has ended and been read whole. Its words will not change now, and
                // what is said next is read without it.
                self.settled = joined(&self.settled, &self.last);
                self.unsettled.drain(..talking.end);
                self.last.clear();
                (self.read_to, self.read_at_rest) = (0, false);
                return Read::NothingNew;
            }
            // The last reading may have been made a syllable before the end. One more, now
            // that all of it is there.
        }
        self.read_at_rest = at_rest;

        if talking.len() > samples(SETTLE_AFTER_SECS) {
            let from = talking.end.saturating_sub(samples(PAUSE_WITHIN_SECS));
            let to = talking.end.saturating_sub(samples(PAUSE_BEFORE_SECS));
            let pause = from + audio::quietest(&self.unsettled[from..to], SPEECH_RATE, PAUSE_SECS);
            if let Some(said) = audio::trimmed(&self.unsettled[..pause]) {
                let Some(words) = self.glimpse(&said) else {
                    return Read::GivenUp;
                };
                self.settled = joined(&self.settled, &words);
            }
            self.unsettled.drain(..pause);
            match audio::spoken_span(&self.unsettled, SPEECH_RATE) {
                Some(rest) => talking = rest,
                None => {
                    self.last.clear();
                    (self.read_to, self.read_at_rest) = (0, false);
                    return Read::Words(self.settled.clone());
                }
            }
        }

        self.read_to = talking.end;
        let Some(said) = audio::trimmed(&self.unsettled[talking]) else {
            return Read::NothingNew;
        };
        match self.glimpse(&said) {
            Some(words) => {
                self.last = words;
                Read::Words(joined(&self.settled, &self.last))
            }
            None => Read::GivenUp,
        }
    }

    /// A quick reading of `said`, which follows what is settled.
    fn glimpse(&self, said: &[f32]) -> Option<String> {
        self.transcriber
            .glimpse(&self.model, said, &self.settled, &self.hints, &self.stop)
    }
}

/// How one look at the recording went.
enum Read {
    /// All the words so far.
    Words(String),
    /// Nothing has been said since the last look.
    NothingNew,
    /// The recording is over, or the speech model cannot be read with: no more looks.
    GivenUp,
}

fn joined(before: &str, after: &str) -> String {
    match (before.trim(), after.trim()) {
        ("", words) | (words, "") => words.to_owned(),
        (before, after) => format!("{before} {after}"),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Mutex;

    use super::*;
    use crate::mic::Recorded;

    /// Says how many seconds of sound it was given, and keeps count.
    #[derive(Default)]
    struct Counting {
        given: Mutex<Vec<f32>>,
        /// What each reading was told had been said before it.
        before: Mutex<Vec<String>>,
    }

    impl Transcriber for Counting {
        fn transcribe(&self, _: &Path, _: &[f32], _: &[String]) -> Result<String, String> {
            unreachable!("only the service asks for the reading that is kept")
        }

        fn glimpse(
            &self,
            _: &Path,
            audio: &[f32],
            before: &str,
            _: &[String],
            _: &AtomicBool,
        ) -> Option<String> {
            let secs = audio.len() as f32 / SPEECH_RATE as f32;
            self.given.lock().unwrap().push(secs);
            self.before.lock().unwrap().push(before.to_owned());
            Some(format!("{secs:.0}s."))
        }
    }

    /// Samples `from..to` of someone "talking": bursts of a tone with short pauses between.
    fn talk(from: usize, to: usize) -> Vec<f32> {
        (from..to)
            .map(|n| {
                // Three seconds of sound, then a third of a second without.
                let talking = n % 53_333 < 48_000;
                if talking {
                    0.3 * (n as f32 * 0.05).sin()
                } else {
                    0.0
                }
            })
            .collect()
    }

    fn work(transcriber: Arc<Counting>, length: Arc<Mutex<usize>>) -> Work {
        Work {
            peek: Box::new(move |from| Recorded {
                samples: talk(from, (*length.lock().unwrap()).max(from)),
                channels: 1,
                rate: SPEECH_RATE,
            }),
            transcriber,
            model: PathBuf::from("model.bin"),
            hints: Vec::new(),
            stop: Arc::new(AtomicBool::new(false)),
            stream: audio::Stream::default(),
            unsettled: Vec::new(),
            settled: String::new(),
            last: String::new(),
            read_to: 0,
            read_at_rest: false,
            shown: String::new(),
        }
    }

    #[test]
    fn only_what_is_new_is_read_and_long_recordings_are_settled_at_a_pause() {
        let transcriber = Arc::new(Counting::default());
        let length = Arc::new(Mutex::new(0));
        let mut work = work(transcriber.clone(), length.clone());
        let given = || transcriber.given.lock().unwrap().clone();
        let seconds = |secs: f32| *length.lock().unwrap() = samples(secs);

        // Nothing said yet, then too little to read.
        assert!(matches!(work.read(), Read::NothingNew));
        seconds(0.3);
        assert!(matches!(work.read(), Read::NothingNew));
        assert!(given().is_empty());

        // Two seconds in, there is something to read; with no more said, it is not read again.
        seconds(2.0);
        assert!(matches!(work.read(), Read::Words(words) if words == "2s."));
        assert!(matches!(work.read(), Read::NothingNew));
        assert_eq!(given().len(), 1);

        // Everything so far is read each time, while that is not much.
        seconds(8.0);
        assert!(matches!(work.read(), Read::Words(words) if words == "8s."));

        // Past ten seconds, what came before a pause is read one last time and kept, and from
        // then on only what follows it is read.
        seconds(14.0);
        let Read::Words(words) = work.read() else {
            panic!("there was more to read")
        };
        let pieces = given();
        let (settled, rest) = (pieces[pieces.len() - 2], pieces[pieces.len() - 1]);
        assert!((7.0..12.0).contains(&settled), "settled {settled}s of 14s");
        assert!(rest < 7.5, "{rest}s left to read again");
        assert_eq!(words, format!("{settled:.0}s. {rest:.0}s."));

        seconds(17.0);
        let Read::Words(words) = work.read() else {
            panic!("there was more to read")
        };
        let later = *given().last().unwrap();
        assert!(later < 10.5, "{later}s read, with {settled}s settled");
        assert!(words.starts_with(&format!("{settled:.0}s. ")), "{words}");

        // What follows the pause is read as carrying on from the words before it.
        let before = transcriber.before.lock().unwrap().clone();
        assert_eq!(before[..3], ["", "", ""], "nothing had been said before");
        assert_eq!(before[before.len() - 1], format!("{settled:.0}s."));
    }

    #[test]
    fn a_pause_settles_what_was_said_before_it() {
        let transcriber = Arc::new(Counting::default());
        let length = Arc::new(Mutex::new(0));
        let mut work = work(transcriber.clone(), length.clone());
        let seconds = |secs: f32| *length.lock().unwrap() = samples(secs);
        // Three seconds of talk, three of quiet, and then talk again.
        let playing = length.clone();
        work.peek = Box::new(move |from| {
            let to = (*playing.lock().unwrap()).max(from);
            let mut heard = talk(from, to);
            for (n, sample) in (from..to).zip(&mut heard) {
                if (48_000..96_000).contains(&n) {
                    *sample = 0.0;
                }
            }
            Recorded {
                samples: heard,
                channels: 1,
                rate: SPEECH_RATE,
            }
        });

        // Read while the last word is still being said, and nothing more a moment later.
        seconds(2.9);
        assert!(matches!(work.read(), Read::Words(words) if words == "3s."));
        seconds(3.6);
        assert!(matches!(work.read(), Read::NothingNew));
        assert_eq!(transcriber.given.lock().unwrap().len(), 1);

        // Once it has been quiet for a while, it is read one last time, all of it, and settled.
        seconds(4.8);
        assert!(matches!(work.read(), Read::Words(words) if words == "3s."));
        assert_eq!(transcriber.given.lock().unwrap().len(), 2);
        seconds(5.2);
        assert!(matches!(work.read(), Read::NothingNew));
        assert_eq!(work.settled, "3s.");
        seconds(5.9);
        assert!(matches!(work.read(), Read::NothingNew));
        // The quiet that follows is not kept.
        assert!(work.unsettled.len() <= samples(QUIET_KEPT_SECS));

        // What is said next is read by itself, as carrying on from that.
        seconds(8.0);
        assert!(matches!(work.read(), Read::Words(words) if words == "3s. 2s."));
        let before = transcriber.before.lock().unwrap().clone();
        assert_eq!(before, ["", "", "3s."]);
        assert_eq!(transcriber.given.lock().unwrap().len(), 3);
    }

    #[test]
    fn quiet_in_which_nothing_is_said_is_not_kept() {
        let transcriber = Arc::new(Counting::default());
        let length = Arc::new(Mutex::new(0));
        let mut work = work(transcriber.clone(), length.clone());
        let recorded = length.clone();
        work.peek = Box::new(move |from| Recorded {
            samples: vec![0.0; (*recorded.lock().unwrap()).max(from) - from],
            channels: 1,
            rate: SPEECH_RATE,
        });
        for secs in [5.0, 60.0, 120.0] {
            *length.lock().unwrap() = samples(secs);
            assert!(matches!(work.read(), Read::NothingNew));
            assert!(work.unsettled.len() <= samples(QUIET_KEPT_SECS));
        }
        assert!(transcriber.given.lock().unwrap().is_empty());
    }

    #[test]
    fn a_reading_that_cannot_be_made_ends_the_looking() {
        /// A transcriber with no quick way of reading.
        struct Slow;
        impl Transcriber for Slow {
            fn transcribe(&self, _: &Path, _: &[f32], _: &[String]) -> Result<String, String> {
                Ok(String::new())
            }
        }
        let length = Arc::new(Mutex::new(samples(3.0)));
        let mut work = work(Arc::new(Counting::default()), length);
        work.transcriber = Arc::new(Slow);
        assert!(matches!(work.read(), Read::GivenUp));
    }

    #[test]
    fn stopping_does_not_wait_out_the_rest_between_readings() {
        let preview = Preview::start(
            Box::new(|_| Recorded {
                samples: Vec::new(),
                channels: 1,
                rate: SPEECH_RATE,
            }),
            Arc::new(Counting::default()),
            PathBuf::from("model.bin"),
            Vec::new(),
            |_| {},
        );
        let began = Instant::now();
        preview.stop();
        assert!(began.elapsed() < SHORTEST_REST / 2, "{:?}", began.elapsed());
    }

    #[test]
    fn words_are_joined_with_one_space() {
        assert_eq!(joined("", " Add a limit. "), "Add a limit.");
        assert_eq!(joined("Add a limit.", ""), "Add a limit.");
        assert_eq!(
            joined("Add a limit. ", " Then test it."),
            "Add a limit. Then test it."
        );
    }

    /// Runs only where a real model and a recording are provided, as the one in `transcribe`
    /// does: `ARBOR_TEST_SPEECH_MODEL=<model.bin> ARBOR_TEST_SPEECH_WAV=<wav>`. Plays the
    /// recording at the speed it was made, as a microphone would deliver it, and prints each
    /// set of words shown with when it appeared. Run with `--nocapture` to see them.
    #[test]
    fn real_speech_is_shown_while_it_is_said() {
        let (Ok(model), Ok(wav)) = (
            std::env::var("ARBOR_TEST_SPEECH_MODEL"),
            std::env::var("ARBOR_TEST_SPEECH_WAV"),
        ) else {
            return;
        };
        let mut reader = hound::WavReader::open(&wav).unwrap();
        let spec = reader.spec();
        let sound: Arc<Vec<f32>> = Arc::new(match spec.sample_format {
            hound::SampleFormat::Float => reader.samples::<f32>().map(Result::unwrap).collect(),
            hound::SampleFormat::Int => reader
                .samples::<i32>()
                .map(|s| s.unwrap() as f32 / (1i64 << (spec.bits_per_sample - 1)) as f32)
                .collect(),
        });
        let channels = usize::from(spec.channels);
        let length = Duration::from_secs_f64(
            sound.len() as f64 / channels as f64 / f64::from(spec.sample_rate),
        );

        let began = Instant::now();
        let playing = sound.clone();
        let peek: Peek = Box::new(move |from| {
            let played = (began.elapsed().as_secs_f64() * f64::from(spec.sample_rate)) as usize;
            let to = (played * channels).min(playing.len());
            Recorded {
                samples: playing[(from * channels).min(to)..to].to_vec(),
                channels: spec.channels,
                rate: spec.sample_rate,
            }
        });
        let shown = Arc::new(Mutex::new(Vec::new()));
        let seen = shown.clone();
        let preview = Preview::start(
            peek,
            Arc::new(crate::transcribe::Whisper::default()),
            PathBuf::from(model),
            Vec::new(),
            move |words| {
                println!("{:>5.1}s  {words}", began.elapsed().as_secs_f32());
                seen.lock().unwrap().push(words);
            },
        );
        std::thread::sleep(length + Duration::from_millis(500));
        let asked = Instant::now();
        preview.stop();
        println!(
            "{} readings shown in {:.1}s; stopping took {} ms",
            shown.lock().unwrap().len(),
            length.as_secs_f32(),
            asked.elapsed().as_millis()
        );
        assert!(!shown.lock().unwrap().is_empty(), "nothing was shown");
    }
}
