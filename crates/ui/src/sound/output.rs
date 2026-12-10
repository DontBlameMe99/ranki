//! The platform backend: a sound file decodes on a worker thread and streams
//! into Rune's audio output.

use std::collections::VecDeque;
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
#[derive(Clone, Default)]
pub struct Output {
    device: Arc<Device>,
}

impl Output {
    /// Lines a sound up. A click replaces what waits and lets go of what
    /// streams. Autoplay only appends, so a side's sounds play in order.
    pub(super) fn play(&self, path: PathBuf) {
        self.push(path, true);
    }

    /// Lines `path` up behind what already plays, in call order.
    pub(super) fn enqueue(&self, path: PathBuf) {
        self.push(path, false);
    }

    fn push(&self, path: PathBuf, replace: bool) {
        if !path.is_file() {
            return;
        }
        let device = Arc::clone(&self.device);
        let Ok(mut queue) = device.queue.lock() else {
            return;
        };
        if replace {
            queue.pending.clear();
            queue.generation = queue.generation.wrapping_add(1);
        }
        queue.pending.push_back(path);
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
            queue.pending.clear();
            queue.working = false;
        }
    }

    pub(super) fn stop(&self) {
        let Ok(mut queue) = self.device.queue.lock() else {
            return;
        };
        queue.pending.clear();
        queue.current = None;
        queue.generation = queue.generation.wrapping_add(1);
        drop(queue);
        // Drops the frames the device already holds, so the sound stops on the
        // click instead of at the end of its buffer.
        if let Some(audio) = self.device.opened() {
            audio.flush();
        }
    }

    pub(super) fn playing(&self) -> Option<PathBuf> {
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
    pending: VecDeque<PathBuf>,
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
        let Some(path) = queue.pending.pop_front() else {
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
