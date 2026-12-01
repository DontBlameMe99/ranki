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
    /// Starts `path` playing without blocking the caller.
    ///
    /// Decoding and the device live on a worker thread, so a slow, broken, or
    /// half-copied file never holds the frame.
    fn play(&self, path: PathBuf);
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

    /// A player wired to a sink a test can watch.
    #[cfg(test)]
    pub(crate) fn with_sink(sink: Arc<dyn Sink>) -> Self {
        Self { sink: Some(sink) }
    }

    /// Plays `path` from the start, after whatever is already playing.
    ///
    /// A missing or unsupported file plays nothing, the way a broken sound in
    /// an Anki collection does.
    pub fn play(&self, path: &Path) {
        if let Some(sink) = &self.sink {
            sink.play(path.to_path_buf());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Player;
    use std::path::Path;

    #[test]
    fn a_silent_player_plays_nothing_and_never_fails() {
        Player::silent().play(Path::new("/nonexistent/beep.mp3"));
    }
}
