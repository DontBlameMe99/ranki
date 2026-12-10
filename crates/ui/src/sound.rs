//! Card sound playback: a sound file streams to the system output, or the
//! card keeps its static caption where nothing can play.
//!
//! Rune owns the output device, so a sink decodes the file and hands Rune's
//! audio stream interleaved PCM.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rune::tooling::is_headless;

mod output;

/// Where a player hands its files. One implementation per platform.
pub trait Sink: Send + Sync {
    /// Starts `path` playing without blocking the caller, replacing whatever
    /// plays.
    ///
    /// Decoding and the device live on a worker thread, so a slow, broken, or
    /// half-copied file never holds the frame.
    fn play(&self, path: PathBuf);

    /// Silences the output now, dropping what plays and what was waiting.
    fn stop(&self);

    /// The file playing now, or nothing once it has finished.
    fn playing(&self) -> Option<PathBuf>;
}

/// A screen's handle on sound playback.
///
/// A player without a sink draws the same rows and plays nothing: every test,
/// every headless render, and any machine where the output device cannot open.
#[derive(Clone)]
pub struct Player {
    sink: Option<Arc<dyn Sink>>,
}

impl Player {
    /// A player that plays nothing and never fails.
    #[must_use]
    pub const fn silent() -> Self {
        Self { sink: None }
    }

    /// The window's player: the system output, or a silent one when this run
    /// renders offscreen.
    #[must_use]
    pub fn open() -> Self {
        if is_headless() {
            return Self::silent();
        }
        Self {
            sink: Some(Arc::new(output::Output::default())),
        }
    }

    /// Plays `path`, or stops it when it is the sound already playing.
    ///
    /// A click replaces what plays instead of waiting behind it, so clicking a
    /// row twice in a row plays one sound and then silence.
    ///
    /// A missing or unsupported file plays nothing, the way a broken sound in
    /// an Anki collection does.
    pub fn play(&self, path: &Path) {
        let Some(sink) = &self.sink else {
            return;
        };
        if sink.playing().is_some_and(|playing| playing == path) {
            sink.stop();
            return;
        }
        sink.play(path.to_path_buf());
    }

    /// Silences the output, for a card that left the stage or a screen that
    /// went away.
    pub fn stop(&self) {
        if let Some(sink) = &self.sink {
            sink.stop();
        }
    }
}
