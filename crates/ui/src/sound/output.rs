//! The platform backend: a sound file decodes on a worker thread and streams
//! into Rune's audio output.

use std::ffi::OsStr;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use opuscule::{Channels, Decoder as OpusDecoder, SampleRate};
use rune::{AudioOutput, AudioOutputSpec, AudioOutputState, SampleFormat};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{
    CODEC_TYPE_NULL, CODEC_TYPE_OPUS, DecoderOptions,
};
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::default::{get_codecs, get_probe};

use super::Sink;

/// The rate every sound mixes to, so one device serves them all.
const SAMPLE_RATE: u32 = 44_100;
/// The channel count every sound mixes to.
const CHANNELS: u16 = 2;
/// Every Opus stream decodes at this rate, whatever the file claims.
const OPUS_RATE: u32 = 48_000;
/// The longest Opus packet, 120 ms, which sizes its scratch buffer.
const OPUS_FRAMES: usize = 5_760;
/// Frames handed to the device in one push.
const PUSH_FRAMES: usize = 1024;
/// How long a worker waits for the ring to make room before trying again.
const PUSH_WAIT: Duration = Duration::from_millis(5);
/// How long a worker waits for room in the ring before giving up on a sound.
/// Longer than Rune's default ring, so a chunk always gets room once the device plays.
const ROOM_WAIT: Duration = Duration::from_secs(5);
/// How long a worker waits for the device to play a sound out. Longer than the
/// ring it may hold, so a fully buffered sound still finishes draining.
const DRAIN_WAIT: Duration = Duration::from_secs(5);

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
        queue.asked = Some(path);
        // The worker lets go of the sound it streams, so a click replaces it
        // instead of lining up behind it.
        queue.generation = queue.generation.wrapping_add(1);
        if queue.working {
            return;
        }
        queue.working = true;
        drop(queue);
        let worker = Arc::clone(&device);
        let started = thread::Builder::new()
            .name(String::from("ranki-sound"))
            .spawn(move || worker.drain());
        // A machine that cannot start a thread stays silent, and the next sound
        // tries again instead of waiting on a worker that never ran.
        if started.is_err()
            && let Ok(mut queue) = device.queue.lock()
        {
            queue.asked = None;
            queue.working = false;
        }
    }

    fn stop(&self) {
        let Ok(mut queue) = self.device.queue.lock() else {
            return;
        };
        queue.asked = None;
        queue.current = None;
        queue.generation = queue.generation.wrapping_add(1);
        drop(queue);
        // Drops the frames the device already holds, so the sound stops on the
        // click instead of at the end of its buffer.
        if let Some(audio) = self.device.opened() {
            audio.flush();
        }
    }

    fn playing(&self) -> Option<PathBuf> {
        self.device.queue.lock().ok()?.current.clone()
    }
}

#[derive(Default)]
struct Device {
    audio: OnceLock<Option<AudioOutput>>,
    /// The sound that plays, and whether a worker is streaming it.
    queue: Mutex<Queue>,
}

/// The one sound a click asked for, and the sound streaming now.
#[derive(Default)]
struct Queue {
    /// The sound the worker streams, so a click on it stops instead of playing.
    current: Option<PathBuf>,
    /// The sound the worker has yet to start.
    asked: Option<PathBuf>,
    working: bool,
    /// Counts clicks, so a worker streaming an older sound lets go of it.
    generation: u64,
}

impl Device {
    /// Plays the sounds clicks ask for, one at a time.
    fn drain(&self) {
        while let Some((path, generation)) = self.next_sound() {
            self.stream(&path, generation);
            self.done(generation);
        }
    }

    /// Takes the sound a click asked for, marking the worker idle when nothing
    /// waits.
    fn next_sound(&self) -> Option<(PathBuf, u64)> {
        let mut queue = self.queue.lock().ok()?;
        let Some(path) = queue.asked.take() else {
            queue.working = false;
            queue.current = None;
            return None;
        };
        queue.current = Some(path.clone());
        Some((path, queue.generation))
    }

    /// Drops the sound once it played out, unless a click replaced it while the
    /// worker was letting go.
    fn done(&self, generation: u64) {
        if let Ok(mut queue) = self.queue.lock()
            && queue.generation == generation
        {
            queue.current = None;
        }
    }

    fn audio(&self) -> Option<&AudioOutput> {
        self.audio.get_or_init(open).as_ref()
    }

    /// The output a sound already opened, which never opens the device: a
    /// machine that stayed quiet stays quiet.
    fn opened(&self) -> Option<&AudioOutput> {
        self.audio.get().and_then(Option::as_ref)
    }

    /// Decodes `path` and plays it on the device, letting go when a click asks
    /// for another sound.
    fn stream(&self, path: &Path, generation: u64) {
        let Some(audio) = self.audio() else {
            return;
        };
        let Some(samples) = decode(path) else {
            return;
        };
        let claim = Claim {
            queue: &self.queue,
            generation,
        };
        play_on(audio, &samples, &claim);
    }
}

/// One click's claim on the device: a worker streaming it lets go once a later
/// click takes it.
struct Claim<'a> {
    queue: &'a Mutex<Queue>,
    generation: u64,
}

impl Claim<'_> {
    /// Whether a later click asked for another sound.
    fn lost(&self) -> bool {
        self.queue
            .lock()
            .map_or(true, |state| state.generation != self.generation)
    }
}

/// Plays interleaved samples on `audio` and waits until they have been heard.
///
/// Waiting matters: the next sound flushes the device first, so returning early
/// would cut this one short.
fn play_on(audio: &AudioOutput, samples: &[f32], claim: &Claim) {
    audio.flush();
    audio.play();
    let push = PUSH_FRAMES.saturating_mul(usize::from(CHANNELS));
    for chunk in samples.chunks(push) {
        if claim.lost() {
            break;
        }
        if !wait_for_room(audio, chunk.len(), claim) {
            return;
        }
        if audio.push_f32(chunk).is_err() {
            return;
        }
    }
    if claim.lost() {
        // A click landed while the last chunk went out, and the frames it
        // already handed over would still be heard.
        audio.flush();
        return;
    }
    audio.finish();
    wait_for_drain(audio, claim);
}

/// Waits until the ring can take `bytes` of interleaved samples.
///
/// False when a click asked for another sound, the device went away, or it
/// stopped making room: a stuck device must not park the worker for the rest of
/// the session.
fn wait_for_room(audio: &AudioOutput, bytes: usize, claim: &Claim) -> bool {
    let deadline = Instant::now().checked_add(ROOM_WAIT);
    loop {
        if claim.lost() {
            return false;
        }
        if audio.free_frames().saturating_mul(usize::from(CHANNELS)) >= bytes {
            return true;
        }
        let expired = deadline.is_none_or(|at| Instant::now() >= at);
        if expired || matches!(audio.state(), AudioOutputState::DeviceLost(_)) {
            return false;
        }
        thread::sleep(PUSH_WAIT);
    }
}

/// Waits until the device has played what it holds, so the next sound starts
/// from silence instead of cutting this one off.
fn wait_for_drain(audio: &AudioOutput, claim: &Claim) {
    let deadline = Instant::now().checked_add(DRAIN_WAIT);
    while audio.is_playing() {
        if deadline.is_none_or(|at| Instant::now() >= at) || claim.lost() {
            return;
        }
        thread::sleep(PUSH_WAIT);
    }
}

fn open() -> Option<AudioOutput> {
    let spec = AudioOutputSpec::new(SampleFormat::F32, SAMPLE_RATE, CHANNELS)
        .app_name("Ranki")
        .stream_name("Card sounds");
    AudioOutput::open(spec).map_or_else(
        |error| {
            eprintln!("ranki: cannot open the audio output: {error}");
            None
        },
        Some,
    )
}

#[cfg(test)]
impl Device {
    /// A device that streams into `audio` instead of opening the speakers.
    fn on(audio: AudioOutput) -> Self {
        let device = Self::default();
        let _ = device.audio.set(Some(audio));
        device
    }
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
    if params.codec == CODEC_TYPE_OPUS {
        return opus_stream(
            format.as_mut(),
            track_id,
            params.extra_data.as_deref()?,
        );
    }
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

/// Decodes an Ogg Opus stream: symphonia demuxes it, opuscule reads each packet.
///
/// Symphonia maps Opus in Ogg but ships no decoder for it, so a sound Anki plays
/// was otherwise silent here.
fn opus_stream(
    format: &mut dyn FormatReader,
    track_id: u32,
    head: &[u8],
) -> Option<Vec<f32>> {
    let mut opus = Opus::new(head)?;
    let mut interleaved = Vec::new();
    while let Ok(packet) = format.next_packet() {
        if packet.track_id() == track_id {
            interleaved.extend_from_slice(opus.decode(&packet.data));
        }
    }
    if interleaved.is_empty() {
        return None;
    }
    Some(mix(&interleaved, opus.channels, OPUS_RATE))
}

/// One Opus stream's decoder, read from its `OpusHead` header (RFC 7845 §5.1).
struct Opus {
    decoder: OpusDecoder,
    channels: usize,
    /// Frames at the start of the stream to drop, so it starts where the
    /// encoder trimmed it.
    skip: usize,
    /// The header's output gain, linear.
    gain: f32,
    buffer: Vec<f32>,
    samples: Vec<f32>,
}

impl Opus {
    fn new(head: &[u8]) -> Option<Self> {
        if head.get(..8)? != b"OpusHead" {
            return None;
        }
        let channels = usize::from(*head.get(9)?);
        if !(1..=2).contains(&channels) {
            return None;
        }
        let skip =
            usize::from(u16::from_le_bytes([*head.get(10)?, *head.get(11)?]));
        let gain_db =
            f32::from(i16::from_le_bytes([*head.get(16)?, *head.get(17)?]))
                / 256.0;
        Some(Self {
            decoder: OpusDecoder::new(
                SampleRate::Hz48000,
                if channels == 1 {
                    Channels::Mono
                } else {
                    Channels::Stereo
                },
            ),
            channels,
            skip,
            gain: 10f32.powf(gain_db / 20.0),
            buffer: vec![0.0; OPUS_FRAMES.saturating_mul(channels)],
            samples: Vec::new(),
        })
    }

    /// Decodes one packet to interleaved samples at [`OPUS_RATE`].
    ///
    /// A damaged packet plays nothing, the way a player skips it.
    fn decode(&mut self, packet: &[u8]) -> &[f32] {
        self.samples.clear();
        let Ok(frames) =
            self.decoder.decode(Some(packet), &mut self.buffer, false)
        else {
            return &self.samples;
        };
        let dropped = self.skip.min(frames);
        self.skip = self.skip.saturating_sub(dropped);
        let gain = self.gain;
        let start = dropped.saturating_mul(self.channels);
        let end = frames.saturating_mul(self.channels);
        let Some(played) = self.buffer.get(start..end) else {
            return &self.samples;
        };
        self.samples.extend(
            played.iter().map(|sample| (sample * gain).clamp(-1.0, 1.0)),
        );
        &self.samples
    }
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
    use super::{
        CHANNELS, Claim, Device, Output, Queue, SAMPLE_RATE, Sink, decode,
        play_on,
    };
    use rune::{AudioOutput, AudioOutputSpec, SampleFormat};
    use std::fs;
    use std::path::PathBuf;
    use std::process;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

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
    fn a_sound_is_heard_before_the_next_one_starts() {
        /// 40 ms at the device rate: long enough that a cut would show.
        const FRAMES: usize = 1_764;
        let audio = AudioOutput::open_silent(AudioOutputSpec::new(
            SampleFormat::F32,
            SAMPLE_RATE,
            CHANNELS,
        ))
        .expect("silent output");
        let silence =
            vec![0.0f32; FRAMES.saturating_mul(usize::from(CHANNELS))];
        let queue = Mutex::new(Queue::default());
        let claim = Claim {
            queue: &queue,
            generation: 0,
        };
        play_on(&audio, &silence, &claim);
        let heard = audio.heard_frames();
        assert!(
            heard >= 800,
            "the sound reached the device before the next one could flush it: {heard} frames"
        );
    }

    #[test]
    fn a_click_that_lands_mid_sound_leaves_the_rest_unplayed() {
        /// 400 ms at the device rate: many chunks of sound to cut through.
        const FRAMES: usize = 17_640;
        let audio = AudioOutput::open_silent(AudioOutputSpec::new(
            SampleFormat::F32,
            SAMPLE_RATE,
            CHANNELS,
        ))
        .expect("silent output");
        let silence =
            vec![0.0f32; FRAMES.saturating_mul(usize::from(CHANNELS))];
        let queue = Mutex::new(Queue::default());
        let claim = Claim {
            queue: &queue,
            generation: 0,
        };
        // A click that already arrived belongs to the next sound, so this one
        // must not start at all.
        queue.lock().expect("queue").generation = 1;
        play_on(&audio, &silence, &claim);
        assert_eq!(
            audio.heard_frames(),
            0,
            "an interrupted sound never reaches the device"
        );
    }

    #[test]
    fn a_second_click_cuts_the_sound_that_plays() {
        let audio = AudioOutput::open_silent(AudioOutputSpec::new(
            SampleFormat::F32,
            SAMPLE_RATE,
            CHANNELS,
        ))
        .expect("silent output");
        let device = Arc::new(Device::on(audio));
        let output = Output {
            device: Arc::clone(&device),
        };
        // The silent machine paces itself by the clock, so four seconds of
        // sound take four seconds unless the click cuts them.
        let four_seconds = vec![1_000i16; 176_400];
        let long = scratch("long", &wav(SAMPLE_RATE, &four_seconds));
        let short = scratch("short", &wav(SAMPLE_RATE, &[1_000; 4_410]));
        let started = Instant::now();
        output.play(long.clone());
        thread::sleep(Duration::from_millis(100));
        output.play(short.clone());
        let deadline = Instant::now() + Duration::from_secs(3);
        while device.queue.lock().expect("queue").working {
            assert!(Instant::now() < deadline, "the worker never let go");
            thread::sleep(Duration::from_millis(5));
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "the click cuts the four second sound: {:?}",
            started.elapsed()
        );
        for path in [long, short] {
            fs::remove_dir_all(path.parent().expect("scratch dir"))
                .expect("cleanup");
        }
    }

    #[test]
    fn an_opus_file_decodes_to_the_device_layout() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/beep.opus");
        let decoded = decode(&path).expect("decoded opus");
        assert_eq!(decoded.len() % 2, 0, "stereo, interleaved");
        // A quarter second at the device's 44.1 kHz.
        let frames = decoded.as_chunks::<2>().0.len();
        assert!((10_000..=12_000).contains(&frames), "{frames} frames");
        let peak = decoded.iter().copied().fold(f32::MIN, f32::max);
        assert!(peak > 0.5, "the tone survives the mix: {peak}");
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
