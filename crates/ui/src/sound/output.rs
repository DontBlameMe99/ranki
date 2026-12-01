//! The platform backend: a sound file decodes on a worker thread and streams
//! into Rune's audio output.

use std::collections::VecDeque;
use std::ffi::OsStr;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use rune::{AudioOutput, AudioOutputSpec, AudioOutputState, SampleFormat};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::default::{get_codecs, get_probe};

use super::Sink;

/// The rate every sound mixes to, so one device serves them all.
const SAMPLE_RATE: u32 = 44_100;
/// The channel count every sound mixes to.
const CHANNELS: u16 = 2;
/// Frames handed to the device in one push.
const PUSH_FRAMES: usize = 1024;
/// How long a worker waits for the ring to make room before trying again.
const PUSH_WAIT: Duration = Duration::from_millis(5);

/// The system audio device, opened by the first sound that needs it.
#[derive(Default)]
pub struct Output {
    device: Arc<Device>,
}

impl Sink for Output {
    fn play(&self, path: PathBuf) {
        if !path.is_file() {
            return;
        }
        let device = Arc::clone(&self.device);
        let Ok(mut queue) = device.queue.lock() else {
            return;
        };
        queue.pending.push_back(path);
        if queue.working {
            return;
        }
        queue.working = true;
        drop(queue);
        // A machine that cannot start a thread stays silent.
        let _ = thread::Builder::new()
            .name(String::from("ranki-sound"))
            .spawn(move || device.drain());
    }
}

#[derive(Default)]
struct Device {
    audio: OnceLock<Option<AudioOutput>>,
    /// Sounds waiting for the worker, and whether it is running.
    queue: Mutex<Queue>,
}

/// The sounds one worker plays, in the order the card lists them.
#[derive(Default)]
struct Queue {
    pending: VecDeque<PathBuf>,
    working: bool,
}

impl Device {
    /// Plays queued sounds one after another until the queue runs dry.
    fn drain(&self) {
        while let Some(path) = self.next_sound() {
            self.stream(&path);
        }
    }

    /// Takes the next sound, marking the worker idle when the queue is empty.
    fn next_sound(&self) -> Option<PathBuf> {
        let mut queue = self.queue.lock().ok()?;
        let path = queue.pending.pop_front();
        if path.is_none() {
            queue.working = false;
        }
        path
    }

    fn audio(&self) -> Option<&AudioOutput> {
        self.audio.get_or_init(open).as_ref()
    }

    /// Decodes `path` and writes it to the device.
    #[expect(
        clippy::excessive_nesting,
        reason = "one sound is decode, wait for room, push: three steps around a device"
    )]
    fn stream(&self, path: &Path) {
        let Some(audio) = self.audio() else {
            return;
        };
        let Some(samples) = decode(path) else {
            return;
        };
        audio.flush();
        audio.play();
        let push = PUSH_FRAMES.saturating_mul(usize::from(CHANNELS));
        for chunk in samples.chunks(push) {
            if !wait_for_room(audio, chunk.len()) {
                return;
            }
            if audio.push_f32(chunk).is_err() {
                return;
            }
        }
        audio.finish();
    }
}

/// Waits until the ring can take `bytes` of interleaved samples.
///
/// False when the device went away: a lost device never makes room.
fn wait_for_room(audio: &AudioOutput, bytes: usize) -> bool {
    loop {
        if audio.free_frames().saturating_mul(usize::from(CHANNELS)) >= bytes {
            return true;
        }
        if matches!(audio.state(), AudioOutputState::DeviceLost(_)) {
            return false;
        }
        thread::sleep(PUSH_WAIT);
    }
}

fn open() -> Option<AudioOutput> {
    let spec = AudioOutputSpec::new(SampleFormat::F32, SAMPLE_RATE, CHANNELS)
        .app_name("Ranki")
        .stream_name("Card sounds");
    AudioOutput::open(spec).ok()
}

/// Decodes a sound file to the device's rate and channel count.
///
/// Returns nothing for a missing file, a file still being copied, or a codec
/// this build cannot read, so a broken sound leaves its caption alone.
fn decode(path: &Path) -> Option<Vec<f32>> {
    let file = File::open(path).ok()?;
    let source = MediaSourceStream::new(
        Box::new(file),
        MediaSourceStreamOptions::default(),
    );
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(OsStr::to_str) {
        hint.with_extension(extension);
    }
    let probed = get_probe()
        .format(
            &hint,
            source,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .ok()?;
    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|track| track.codec_params.codec != CODEC_TYPE_NULL)?;
    let track_id = track.id;
    let params = track.codec_params.clone();
    let mut decoder = get_codecs()
        .make(&params, &DecoderOptions::default())
        .ok()?;
    let mut interleaved = Vec::new();
    let mut channels = 0usize;
    let mut rate = SAMPLE_RATE;
    while let Ok(packet) = format.next_packet() {
        if packet.track_id() != track_id {
            continue;
        }
        let Ok(audio_buffer) = decoder.decode(&packet) else {
            continue;
        };
        let spec = *audio_buffer.spec();
        channels = spec.channels.count();
        rate = spec.rate;
        let mut buffer =
            SampleBuffer::<f32>::new(audio_buffer.capacity() as u64, spec);
        buffer.copy_interleaved_ref(audio_buffer);
        interleaved.extend_from_slice(buffer.samples());
    }
    if interleaved.is_empty() || channels == 0 {
        return None;
    }
    Some(mix(&interleaved, channels, rate))
}

/// Mixes decoded samples to the device's rate and channel count.
///
/// Sounds are short, so a straight line between neighboring samples is
/// enough, and it keeps every format on one device stream.
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::excessive_nesting,
    reason = "sample positions and frame counts are small integers, read through one closure"
)]
fn mix(samples: &[f32], channels: usize, rate: u32) -> Vec<f32> {
    let frames = samples.chunks_exact(channels).count();
    if rate == SAMPLE_RATE && channels == usize::from(CHANNELS) {
        return samples.to_vec();
    }
    let step = f64::from(rate) / f64::from(SAMPLE_RATE);
    let out_frames = (frames as f64 / step).round() as usize;
    let mut mixed =
        Vec::with_capacity(out_frames.saturating_mul(usize::from(CHANNELS)));
    let last = frames.saturating_sub(1);
    for index in 0..out_frames {
        let position = index as f64 * step;
        let at = (position as usize).min(last);
        let next = at.saturating_add(1).min(last);
        let weight = (position - at as f64) as f32;
        for channel in 0..usize::from(CHANNELS) {
            let source = channel.min(channels.saturating_sub(1));
            let read = |frame: usize| {
                samples
                    .get(frame.saturating_mul(channels).saturating_add(source))
                    .copied()
                    .unwrap_or(0.0)
            };
            let sample = read(at);
            let after = read(next);
            mixed.push(sample + (after - sample) * weight);
        }
    }
    mixed
}

#[cfg(test)]
mod tests {
    use super::{SAMPLE_RATE, decode};
    use std::fs;
    use std::path::PathBuf;
    use std::process;

    /// A canonical 16-bit mono WAV holding `samples` at `rate`.
    fn wav(rate: u32, samples: &[i16]) -> Vec<u8> {
        let data = samples.len().saturating_mul(2);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(
            &u32::try_from(data.saturating_add(36))
                .unwrap_or(u32::MAX)
                .to_le_bytes(),
        );
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&rate.to_le_bytes());
        bytes.extend_from_slice(&rate.saturating_mul(2).to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(
            &u32::try_from(data).unwrap_or(u32::MAX).to_le_bytes(),
        );
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        bytes
    }

    fn scratch(name: &str, bytes: &[u8]) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(".tmp")
            .join(format!("sound-{name}-{}", process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("scratch directory");
        let path = dir.join("sound.wav");
        fs::write(&path, bytes).expect("write sound");
        path
    }

    #[test]
    fn a_wav_file_decodes_to_the_device_layout() {
        let samples = [0i16, 16_384, 32_767, -32_768];
        let path = scratch("wav", &wav(8_000, &samples));
        let decoded = decode(&path).expect("decoded sound");
        assert_eq!(decoded.len() % 2, 0, "stereo, interleaved");
        // 4 frames at 8 kHz are about 22 frames at the device's 44.1 kHz.
        let frames = decoded.as_chunks::<2>().0.len();
        assert!((20..=24).contains(&frames), "{frames} frames");
        let peak = decoded.iter().copied().fold(f32::MIN, f32::max);
        assert!(peak > 0.9, "the peak survives the mix: {peak}");
        fs::remove_dir_all(path.parent().expect("scratch dir"))
            .expect("cleanup");
    }

    #[test]
    fn a_file_that_is_not_audio_decodes_to_nothing() {
        let path = scratch("garbage", b"not a sound file at all");
        assert!(decode(&path).is_none());
        fs::remove_dir_all(path.parent().expect("scratch dir"))
            .expect("cleanup");
    }

    #[test]
    fn a_missing_file_decodes_to_nothing() {
        assert!(decode(&PathBuf::from("/nonexistent/beep.mp3")).is_none());
    }

    #[test]
    fn a_file_still_being_copied_plays_what_has_landed() {
        let whole = wav(SAMPLE_RATE, &[1_000; 512]);
        let mut bytes = whole.clone();
        bytes.truncate(60);
        let path = scratch("partial", &bytes);
        let landed = decode(&path).map_or(0, |samples| samples.len());
        assert!(landed > 0, "the frames that arrived play");
        assert!(
            landed < whole.len(),
            "a half-copied file is not played whole"
        );

        let empty = scratch("empty", b"");
        assert!(decode(&empty).is_none(), "an empty file plays nothing");
        fs::remove_dir_all(path.parent().expect("scratch dir"))
            .expect("cleanup");
        fs::remove_dir_all(empty.parent().expect("scratch dir"))
            .expect("cleanup");
    }
}
