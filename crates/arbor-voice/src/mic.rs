//! Recording from a microphone.

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, FromSample, Sample, SampleFormat, SizedSample, SupportedBufferSize};

use crate::audio;

/// How long recording carries on after being told to finish. Sound takes a moment to get from
/// the microphone to here, and people stop the recording on their last syllable.
const TAIL: Duration = Duration::from_millis(300);

/// The longest recording kept, in seconds. Dictation is a few sentences at a time; this only
/// stops a forgotten recording from growing without end.
pub const LONGEST_SECS: u32 = 600;

/// Sound as it came off the device: interleaved frames at the device's own rate.
#[derive(Debug, Clone, PartialEq)]
pub struct Recorded {
    pub samples: Vec<f32>,
    pub channels: u16,
    pub rate: u32,
}

/// Something that can record sound. The real one is [`SystemMicrophone`]; tests use their own.
pub trait Microphone: Send + Sync + 'static {
    /// The microphones there are, by the names to show. Empty when there are none.
    fn devices(&self) -> Vec<String>;

    /// Begin recording from the microphone called `device`, or from the system's default.
    /// `heard` is told how loud each stretch of sound is as it arrives, from 0 to 1.
    fn start(
        &self,
        device: Option<&str>,
        heard: Box<dyn Fn(f32) + Send>,
    ) -> Result<Box<dyn Recording>, String>;
}

/// A recording under way. Dropping it stops recording and throws the sound away.
pub trait Recording: Send {
    /// Stop, and hand over what was recorded.
    fn finish(self: Box<Self>) -> Recorded;

    /// A way to listen in while the recording carries on, for showing words as they are said.
    /// `None` for a recording that can only be heard once it is finished.
    fn peek(&self) -> Option<Peek> {
        None
    }
}

/// Reads a recording that is still under way: given a number of frames, what has been recorded
/// after that many, which is nothing once the recording is finished or dropped.
pub type Peek = Box<dyn Fn(usize) -> Recorded + Send>;

/// The computer's own microphones.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemMicrophone;

/// The sound system to record through.
fn host() -> cpal::Host {
    // On Linux the desktop's sound server is asked first: it lists the microphones by the
    // names people know them by and follows the default chosen in the system's settings. ALSA
    // beneath it lists its own plumbing as well. Without a sound server, ALSA it is.
    #[cfg(target_os = "linux")]
    if let Ok(server) = cpal::host_from_id(cpal::HostId::PulseAudio)
        && server.default_input_device().is_some()
    {
        return server;
    }
    cpal::default_host()
}

impl Microphone for SystemMicrophone {
    fn devices(&self) -> Vec<String> {
        let Ok(devices) = host().input_devices() else {
            return Vec::new();
        };
        let mut names: Vec<String> = devices
            .filter_map(|device| name_of(&device))
            // A sound server also offers whatever is being played as something to record. That
            // is not a microphone.
            .filter(|name| !name.starts_with("Monitor of "))
            .collect();
        names.sort();
        names.dedup();
        names
    }

    fn start(
        &self,
        device: Option<&str>,
        heard: Box<dyn Fn(f32) + Send>,
    ) -> Result<Box<dyn Recording>, String> {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let (ready, opened) = channel();
        let (stop, stopped) = channel();
        let wanted = device.map(str::to_owned);
        let sink = buffer.clone();
        // The stream cannot leave the thread it was made on, so it gets one of its own, which
        // holds it open until told to stop.
        let thread = std::thread::Builder::new()
            .name("arbor-microphone".into())
            .spawn(move || hold_open(wanted.as_deref(), sink, heard, &ready, &stopped))
            .map_err(|error| format!("Recording could not start: {error}."))?;
        let (channels, rate) = opened
            .recv_timeout(Duration::from_secs(8))
            .map_err(|_| "The microphone did not respond.".to_owned())??;
        Ok(Box::new(SystemRecording {
            buffer,
            channels,
            rate,
            stop,
            thread: Some(thread),
        }))
    }
}

fn name_of(device: &cpal::Device) -> Option<String> {
    let description = device.description().ok()?;
    let name = description.name().trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// Open the microphone, say how that went, and keep recording until `stopped` hears something
/// or its other end is dropped.
fn hold_open(
    wanted: Option<&str>,
    sink: Arc<Mutex<Vec<f32>>>,
    heard: Box<dyn Fn(f32) + Send>,
    ready: &Sender<Result<(u16, u32), String>>,
    stopped: &Receiver<()>,
) {
    let stream = match open(wanted, sink, heard) {
        Ok((stream, channels, rate)) => {
            let _ = ready.send(Ok((channels, rate)));
            stream
        }
        Err(why) => {
            let _ = ready.send(Err(why));
            return;
        }
    };
    let _ = stopped.recv();
    drop(stream);
}

fn open(
    wanted: Option<&str>,
    sink: Arc<Mutex<Vec<f32>>>,
    heard: Box<dyn Fn(f32) + Send>,
) -> Result<(cpal::Stream, u16, u32), String> {
    // Shared, because opening may be tried twice.
    let heard: Arc<dyn Fn(f32) + Send + Sync> = {
        let heard = Mutex::new(heard);
        Arc::new(move |level| {
            if let Ok(heard) = heard.lock() {
                heard(level);
            }
        })
    };
    let host = host();
    let device = match wanted {
        Some(name) => host
            .input_devices()
            .ok()
            .and_then(|mut devices| devices.find(|d| name_of(d).as_deref() == Some(name)))
            .ok_or_else(|| format!("The microphone \"{name}\" is not there any more."))?,
        None => host.default_input_device().ok_or_else(|| {
            "No microphone was found. Connect one, or check that this app is allowed to use it."
                .to_owned()
        })?,
    };
    let config = device
        .default_input_config()
        .map_err(|error| format!("The microphone could not be used: {error}."))?;
    let (channels, rate, format) = (
        config.channels(),
        config.sample_rate(),
        config.sample_format(),
    );
    let most = rate as usize * usize::from(channels) * LONGEST_SECS as usize;

    // Ask for sound in small pieces, a twenty-fifth of a second each. Left to itself a sound
    // server may hand it over seconds at a time, which makes the start of a recording late, the
    // loudness shown jumpy, and the end of what was said still in transit when recording stops.
    let prompt = match config.buffer_size() {
        SupportedBufferSize::Range { min, max } => BufferSize::Fixed((rate / 25).clamp(*min, *max)),
        SupportedBufferSize::Unknown => BufferSize::Default,
    };
    let attempt = |buffer_size: BufferSize| {
        let config = cpal::StreamConfig {
            channels,
            sample_rate: rate,
            buffer_size,
        };
        let (sink, heard) = (sink.clone(), heard.clone());
        match format {
            SampleFormat::F32 => listen::<f32>(&device, config, sink, heard, most),
            SampleFormat::I16 => listen::<i16>(&device, config, sink, heard, most),
            SampleFormat::U16 => listen::<u16>(&device, config, sink, heard, most),
            SampleFormat::I32 => listen::<i32>(&device, config, sink, heard, most),
            SampleFormat::I8 => listen::<i8>(&device, config, sink, heard, most),
            SampleFormat::U8 => listen::<u8>(&device, config, sink, heard, most),
            other => Err(format!(
                "The microphone records in a format ({other}) this cannot read."
            )),
        }
    };
    // Not every device takes the size asked for; its own choice is better than no recording.
    let stream = match attempt(prompt) {
        Ok(stream) => stream,
        Err(_) if prompt != BufferSize::Default => attempt(BufferSize::Default)?,
        Err(why) => return Err(why),
    };
    stream
        .play()
        .map_err(|error| format!("Recording could not start: {error}."))?;
    Ok((stream, channels, rate))
}

/// Record samples of type `T`, whatever the device's own format is, as `f32`.
fn listen<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    sink: Arc<Mutex<Vec<f32>>>,
    heard: Arc<dyn Fn(f32) + Send + Sync>,
    most: usize,
) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let mut chunk = Vec::new();
    device
        .build_input_stream(
            config,
            move |data: &[T], _: &cpal::InputCallbackInfo| {
                chunk.clear();
                chunk.extend(data.iter().map(|sample| f32::from_sample(*sample)));
                heard(audio::level(&chunk));
                if let Ok(mut recorded) = sink.lock() {
                    let room = most.saturating_sub(recorded.len());
                    recorded.extend_from_slice(&chunk[..chunk.len().min(room)]);
                }
            },
            // A glitch in the stream loses a moment of sound; there is nothing better to do
            // with it here than carry on.
            |_error| {},
            None,
        )
        .map_err(|error| format!("The microphone could not be opened: {error}."))
}

struct SystemRecording {
    buffer: Arc<Mutex<Vec<f32>>>,
    channels: u16,
    rate: u32,
    stop: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Recording for SystemRecording {
    fn peek(&self) -> Option<Peek> {
        let (buffer, channels, rate) = (self.buffer.clone(), self.channels, self.rate);
        Some(Box::new(move |frames| {
            let recorded = buffer.lock().unwrap_or_else(|e| e.into_inner());
            let from = (frames * usize::from(channels)).min(recorded.len());
            Recorded {
                samples: recorded[from..].to_vec(),
                channels,
                rate,
            }
        }))
    }

    fn finish(mut self: Box<Self>) -> Recorded {
        std::thread::sleep(TAIL);
        let _ = self.stop.send(());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        let samples = std::mem::take(&mut *self.buffer.lock().unwrap_or_else(|e| e.into_inner()));
        Recorded {
            samples,
            channels: self.channels,
            rate: self.rate,
        }
    }
}

impl Drop for SystemRecording {
    fn drop(&mut self) {
        // Ends the thread holding the stream, whether or not `finish` already did.
        let _ = self.stop.send(());
    }
}
