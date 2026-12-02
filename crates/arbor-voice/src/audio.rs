//! Getting recorded sound into the shape a speech model wants: one channel, 16 kHz, with the
//! silence before and after the talking cut away.

/// The sample rate speech models are trained on.
pub const SPEECH_RATE: u32 = 16_000;

/// Sound shorter than this is padded with silence: the model refuses anything under a second.
const SHORTEST_SECS: f32 = 1.1;
/// How much quiet is kept either side of the talking, so words are not clipped.
const PADDING_SECS: f32 = 0.25;
/// Loudness is judged over stretches this long.
const FRAME_SECS: f32 = 0.02;
/// A frame quieter than this is silence, whatever else is in the recording (about -50 dBFS).
const SILENCE_FLOOR: f32 = 0.003;

/// Mix interleaved frames of `channels` channels down to one.
pub fn to_mono(samples: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return samples.to_vec();
    }
    samples
        .chunks_exact(channels)
        .map(|frame| frame.iter().sum::<f32>() / channels as f32)
        .collect()
}

/// Change the sample rate of one channel of sound.
///
/// Going down, everything above half the new rate has to be removed first or it folds back
/// into the speech as noise. Each output sample is therefore a weighted sum of the input around
/// it, with weights (a windowed sinc) that do both jobs at once.
pub fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() || from == 0 || to == 0 {
        return input.to_vec();
    }
    /// How many zero crossings of the sinc are kept on each side. More is sharper and slower.
    const CROSSINGS: f64 = 12.0;

    let step = f64::from(from) / f64::from(to);
    // In cycles per input sample: just under half the lower of the two rates.
    let cutoff = 0.46 * f64::from(from.min(to)) / f64::from(from);
    let reach = CROSSINGS / (2.0 * cutoff);
    let length = (input.len() as f64 / step).floor() as usize;

    let mut output = Vec::with_capacity(length);
    for n in 0..length {
        let centre = n as f64 * step;
        let first = (centre - reach).ceil().max(0.0) as usize;
        let last = ((centre + reach).floor() as usize).min(input.len() - 1);
        let (mut sum, mut weights) = (0.0f64, 0.0f64);
        for (k, sample) in input.iter().enumerate().take(last + 1).skip(first) {
            let offset = k as f64 - centre;
            let x = 2.0 * cutoff * offset;
            let sinc = if x.abs() < 1e-9 {
                1.0
            } else {
                (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
            };
            // A Hann window, so the weights fade out instead of stopping dead.
            let window = 0.5 + 0.5 * (std::f64::consts::PI * offset / reach).cos();
            let weight = sinc * window;
            sum += f64::from(*sample) * weight;
            weights += weight;
        }
        // Dividing by the weights keeps the level right, including at the two ends.
        output.push(if weights.abs() > 1e-9 {
            (sum / weights) as f32
        } else {
            0.0
        });
    }
    output
}

/// How loud a stretch of sound is, from 0 (silence) to 1 (as loud as it goes), on a scale
/// that follows how loudness is heard rather than the raw numbers.
pub fn level(samples: &[f32]) -> f32 {
    let rms = rms(samples);
    if rms <= 0.0 {
        return 0.0;
    }
    // -60 dB reads as nothing, -6 dB as full.
    let decibels = 20.0 * rms.log10();
    ((decibels + 60.0) / 54.0).clamp(0.0, 1.0)
}

fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

/// The part of `samples` with talking in it, with a little quiet kept either side. `None` when
/// there is nothing but silence, which a speech model would otherwise turn into made-up words.
pub fn spoken_part(samples: &[f32], rate: u32) -> Option<&[f32]> {
    let frame = ((rate as f32 * FRAME_SECS) as usize).max(1);
    let loudness: Vec<f32> = samples.chunks(frame).map(rms).collect();
    // Talking stands well clear of the room it is in. The quietest tenth of the recording is
    // taken to be that room, and anything three times louder to be talking. But someone who
    // talks from the first moment to the last leaves no quiet to measure, so the bar is never
    // set higher than a fifth of the loudest the recording gets.
    let mut sorted = loudness.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let at = |fraction: f32| {
        let index = ((sorted.len() as f32 * fraction) as usize).min(sorted.len().saturating_sub(1));
        sorted.get(index).copied().unwrap_or(0.0)
    };
    let (room, loudest) = (at(0.1), at(0.95));
    let threshold = (room * 3.0).min(loudest * 0.2).max(SILENCE_FLOOR);

    let first = loudness.iter().position(|l| *l > threshold)?;
    let last = loudness.iter().rposition(|l| *l > threshold)?;
    let padding = (rate as f32 * PADDING_SECS) as usize;
    let start = (first * frame).saturating_sub(padding);
    let end = ((last + 1) * frame + padding).min(samples.len());
    Some(&samples[start..end])
}

/// A recording as the speech model takes it: mono, 16 kHz, trimmed to the talking, and long
/// enough to be accepted. `None` if nobody said anything.
pub fn for_speech_model(samples: &[f32], channels: u16, rate: u32) -> Option<Vec<f32>> {
    let mono = to_mono(samples, usize::from(channels));
    let resampled = resample(&mono, rate, SPEECH_RATE);
    let mut spoken = spoken_part(&resampled, SPEECH_RATE)?.to_vec();
    let shortest = (SPEECH_RATE as f32 * SHORTEST_SECS) as usize;
    if spoken.len() < shortest {
        spoken.resize(shortest, 0.0);
    }
    Some(spoken)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, rate: u32, secs: f32, loudness: f32) -> Vec<f32> {
        (0..(rate as f32 * secs) as usize)
            .map(|n| loudness * (2.0 * std::f32::consts::PI * hz * n as f32 / rate as f32).sin())
            .collect()
    }

    /// How many times the signal crosses zero going up: its frequency, near enough.
    fn cycles(samples: &[f32]) -> usize {
        samples
            .windows(2)
            .filter(|pair| pair[0] <= 0.0 && pair[1] > 0.0)
            .count()
    }

    #[test]
    fn stereo_is_mixed_down_to_one_channel() {
        assert_eq!(
            to_mono(&[1.0, 0.0, 0.5, 0.5, -1.0, 1.0], 2),
            [0.5, 0.5, 0.0]
        );
        assert_eq!(to_mono(&[0.25, 0.5], 1), [0.25, 0.5]);
    }

    #[test]
    fn a_voice_range_tone_survives_resampling_at_the_same_pitch_and_level() {
        for from in [48_000, 44_100, 22_050, 8_000] {
            let input = tone(440.0, from, 1.0, 0.5);
            let output = resample(&input, from, SPEECH_RATE);
            assert_eq!(output.len(), SPEECH_RATE as usize, "from {from}");
            // The middle, away from the ends where there is less to average over.
            let middle = &output[2_000..14_000];
            let pitch = cycles(middle) as f32 / (middle.len() as f32 / SPEECH_RATE as f32);
            assert!((pitch - 440.0).abs() < 5.0, "from {from}: {pitch} Hz");
            assert!(
                (rms(middle) - rms(&input)).abs() < 0.01,
                "from {from}: level {} became {}",
                rms(&input),
                rms(middle)
            );
        }
    }

    #[test]
    fn what_the_new_rate_cannot_carry_is_removed_not_folded_back_in() {
        // 12 kHz is above half of 16 kHz. Left in, it would come out as a loud 4 kHz tone.
        let output = resample(&tone(12_000.0, 48_000, 1.0, 0.5), 48_000, SPEECH_RATE);
        assert!(rms(&output[2_000..14_000]) < 0.005, "{}", rms(&output));
    }

    #[test]
    fn the_same_rate_is_left_alone() {
        let input = tone(300.0, SPEECH_RATE, 0.1, 0.3);
        assert_eq!(resample(&input, SPEECH_RATE, SPEECH_RATE), input);
        assert!(resample(&[], 48_000, SPEECH_RATE).is_empty());
    }

    #[test]
    fn loudness_runs_from_nothing_to_full() {
        assert_eq!(level(&[0.0; 100]), 0.0);
        assert_eq!(level(&[]), 0.0);
        let quiet = level(&tone(200.0, SPEECH_RATE, 0.1, 0.01));
        let normal = level(&tone(200.0, SPEECH_RATE, 0.1, 0.1));
        let loud = level(&tone(200.0, SPEECH_RATE, 0.1, 0.9));
        assert!(
            0.0 < quiet && quiet < normal && normal < loud,
            "{quiet} {normal} {loud}"
        );
        assert!(loud > 0.95);
    }

    #[test]
    fn silence_around_the_talking_is_cut_away() {
        let mut recording = vec![0.0; SPEECH_RATE as usize * 2];
        recording.extend(tone(300.0, SPEECH_RATE, 1.0, 0.2));
        recording.extend(vec![0.0; SPEECH_RATE as usize * 3]);
        let spoken = spoken_part(&recording, SPEECH_RATE).unwrap();
        // The second of talking, and a quarter of a second either side.
        let seconds = spoken.len() as f32 / SPEECH_RATE as f32;
        assert!((seconds - 1.5).abs() < 0.06, "{seconds}");
    }

    #[test]
    fn talking_is_found_over_a_noisy_room() {
        // A steady hum throughout, with talking in the middle.
        let mut recording = tone(60.0, SPEECH_RATE, 4.0, 0.01);
        for (at, sample) in tone(300.0, SPEECH_RATE, 1.0, 0.2).into_iter().enumerate() {
            recording[SPEECH_RATE as usize + at] += sample;
        }
        let seconds = spoken_part(&recording, SPEECH_RATE).unwrap().len() as f32 / 16_000.0;
        assert!((seconds - 1.5).abs() < 0.06, "{seconds}");
    }

    #[test]
    fn talking_from_the_first_moment_to_the_last_is_kept_whole() {
        // No quiet anywhere to tell the room from the voice by.
        let recording = tone(300.0, SPEECH_RATE, 2.0, 0.2);
        assert_eq!(
            spoken_part(&recording, SPEECH_RATE).unwrap().len(),
            recording.len()
        );
    }

    #[test]
    fn nothing_but_silence_is_nothing_to_transcribe() {
        assert_eq!(spoken_part(&vec![0.0; 16_000], SPEECH_RATE), None);
        // The hiss of an open microphone in a quiet room is still silence.
        assert_eq!(
            spoken_part(&tone(1_000.0, SPEECH_RATE, 2.0, 0.001), SPEECH_RATE),
            None
        );
        assert_eq!(for_speech_model(&[0.0; 48_000], 2, 48_000), None);
        assert_eq!(for_speech_model(&[], 1, 48_000), None);
    }

    #[test]
    fn a_recording_is_made_ready_for_the_model() {
        // Half a second of talking in stereo at 48 kHz, between two silences.
        let mut stereo = vec![0.0; 48_000];
        for sample in tone(300.0, 48_000, 0.5, 0.2) {
            stereo.extend([sample, sample]);
        }
        stereo.extend(vec![0.0; 48_000]);
        let ready = for_speech_model(&stereo, 2, 48_000).unwrap();
        // Too short for the model as it stands, so silence is added up to its minimum.
        assert_eq!(ready.len(), (SPEECH_RATE as f32 * SHORTEST_SECS) as usize);
        assert!(rms(&ready[4_000..10_000]) > 0.1, "the talking is in there");
    }
}
