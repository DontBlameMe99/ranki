use std::collections::VecDeque;
use std::ffi::OsStr;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use opuscule::{Channels, Decoder as OpusDecoder, SampleRate};
use ranki_model::num::{
    f32_from_f64, f64_from_usize, usize_from_f64_saturating,
};
use rune::{AudioOutput, AudioOutputSpec, AudioOutputState, SampleFormat};
use symphonia::core::codecs::audio::{
    AudioDecoderOptions, CODEC_ID_NULL_AUDIO, well_known::CODEC_ID_OPUS,
};
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::default::{get_codecs, get_probe};

const SAMPLE_RATE: u32 = 44_100;
const CHANNELS: u16 = 2;
const OPUS_RATE: u32 = 48_000;
const OPUS_FRAMES: usize = 5_760;
const PUSH_FRAMES: usize = 1024;
const PUSH_WAIT: Duration = Duration::from_millis(5);
const ROOM_WAIT: Duration = Duration::from_secs(5);
const DRAIN_WAIT: Duration = Duration::from_secs(5);

#[derive(Clone, Default)]
pub struct Output {
    device: Arc<Device>,
}

impl Output {
    pub(super) fn play(&self, path: PathBuf) {
        self.push(path, true);
    }

    pub(super) fn enqueue(&self, path: PathBuf) {
        self.push(path, false);
    }

    fn push(&self, path: PathBuf, replace: bool) {
        Arc::clone(&self.device).push(path, replace);
    }

    pub(super) fn stop(&self) {
        self.device.stop();
    }

    pub(super) fn playing(&self) -> Option<PathBuf> {
        self.device.playing()
    }
}

#[derive(Default)]
struct Device {
    audio: OnceLock<Option<AudioOutput>>,
    queue: Mutex<Queue>,
}

#[derive(Default)]
struct Queue {
    current: Option<PathBuf>,
    pending: VecDeque<PathBuf>,
    working: bool,
    generation: u64,
}

impl Device {
    fn push(self: &Arc<Self>, path: PathBuf, replace: bool) {
        if !path.is_file() {
            return;
        }
        let worker = Arc::clone(self);
        let Ok(mut queue) = worker.queue.lock() else {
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
        let spawned = Arc::clone(&worker);
        let started = thread::Builder::new()
            .name(String::from("ranki-sound"))
            .spawn(move || spawned.drain());
        if started.is_err()
            && let Ok(mut queue) = worker.queue.lock()
        {
            queue.pending.clear();
            queue.working = false;
        }
    }

    fn stop(&self) {
        let Ok(mut queue) = self.queue.lock() else {
            return;
        };
        queue.pending.clear();
        queue.current = None;
        queue.generation = queue.generation.wrapping_add(1);
        drop(queue);
        if let Some(audio) = self.opened() {
            audio.flush();
        }
    }

    fn playing(&self) -> Option<PathBuf> {
        self.queue.lock().ok()?.current.clone()
    }

    fn drain(&self) {
        while let Some((path, generation)) = self.next_sound() {
            self.stream(&path, generation);
            self.done(generation);
        }
    }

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

    fn opened(&self) -> Option<&AudioOutput> {
        self.audio.get().and_then(Option::as_ref)
    }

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

struct Claim<'a> {
    queue: &'a Mutex<Queue>,
    generation: u64,
}

impl Claim<'_> {
    fn lost(&self) -> bool {
        self.queue
            .lock()
            .map_or(true, |state| state.generation != self.generation)
    }
}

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
        audio.flush();
        return;
    }
    audio.finish();
    wait_for_drain(audio, claim);
}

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
    let mut format = get_probe()
        .probe(
            &hint,
            source,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .ok()?;
    let (track_id, params) = format.tracks().iter().find_map(|track| {
        let params = track.codec_params.as_ref()?.audio()?;
        (params.codec != CODEC_ID_NULL_AUDIO)
            .then(|| (track.id, params.clone()))
    })?;
    if params.codec == CODEC_ID_OPUS {
        return opus_stream(
            format.as_mut(),
            track_id,
            params.extra_data.as_deref()?,
        );
    }
    let mut decoder = get_codecs()
        .make_audio_decoder(&params, &AudioDecoderOptions::default())
        .ok()?;
    let mut interleaved = Vec::new();
    let mut channels = 0usize;
    let mut rate = SAMPLE_RATE;
    while let Ok(Some(packet)) = format.next_packet() {
        if packet.track_id != track_id {
            continue;
        }
        let Ok(audio_buffer) = decoder.decode(&packet) else {
            continue;
        };
        channels = audio_buffer.spec().channels().count();
        rate = audio_buffer.spec().rate();
        let mut samples = Vec::new();
        audio_buffer.copy_to_vec_interleaved::<f32>(&mut samples);
        interleaved.extend(samples);
    }
    if interleaved.is_empty() || channels == 0 {
        return None;
    }
    Some(mix(&interleaved, channels, rate))
}

fn opus_stream(
    format: &mut dyn FormatReader,
    track_id: u32,
    head: &[u8],
) -> Option<Vec<f32>> {
    let mut opus = Opus::new(head)?;
    let mut interleaved = Vec::new();
    while let Ok(Some(packet)) = format.next_packet() {
        if packet.track_id == track_id {
            interleaved.extend_from_slice(opus.decode(&packet.data));
        }
    }
    if interleaved.is_empty() {
        return None;
    }
    Some(mix(&interleaved, opus.channels, OPUS_RATE))
}

struct Opus {
    decoder: OpusDecoder,
    channels: usize,
    skip: usize,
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

fn mix(samples: &[f32], channels: usize, rate: u32) -> Vec<f32> {
    let frames = samples.chunks_exact(channels).count();
    if rate == SAMPLE_RATE && channels == usize::from(CHANNELS) {
        return samples.to_vec();
    }
    let step = f64::from(rate) / f64::from(SAMPLE_RATE);
    let out_frames =
        usize_from_f64_saturating((f64_from_usize(frames) / step).round());
    let mut mixed =
        Vec::with_capacity(out_frames.saturating_mul(usize::from(CHANNELS)));
    let last = frames.saturating_sub(1);
    for index in 0..out_frames {
        let position = f64_from_usize(index) * step;
        let at = usize_from_f64_saturating(position).min(last);
        let next = at.saturating_add(1).min(last);
        let weight = f32_from_f64(position - f64_from_usize(at));
        for channel in 0..usize::from(CHANNELS) {
            let source = channel.min(channels.saturating_sub(1));
            let sample = samples
                .get(at.saturating_mul(channels).saturating_add(source))
                .copied()
                .unwrap_or(0.0);
            let after = samples
                .get(next.saturating_mul(channels).saturating_add(source))
                .copied()
                .unwrap_or(0.0);
            mixed.push(sample + (after - sample) * weight);
        }
    }
    mixed
}
