//! Card sound playback: a sound file streams to the system output, or the
//! card keeps its static caption where nothing can play.
//!
//! Rune owns the output device, so a sink decodes the file and hands Rune's
//! audio stream interleaved PCM.

use std::path::Path;

use rune::tooling::is_headless;

mod output;

/// A screen's handle on sound playback.
///
/// A player without an output draws the same rows and plays nothing: every test,
/// every headless render, and any machine where the output device cannot open.
#[derive(Clone)]
pub struct Player {
    output: Option<output::Output>,
}

impl Player {
    /// A player that plays nothing and never fails.
    #[must_use]
    pub const fn silent() -> Self {
        Self { output: None }
    }

    /// The window's player: the system output, or a silent one when this run
    /// renders offscreen.
    #[must_use]
    pub fn open() -> Self {
        if is_headless() {
            return Self::silent();
        }
        Self {
            output: Some(output::Output::default()),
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
        let Some(output) = &self.output else {
            return;
        };
        if output.playing().is_some_and(|playing| playing == path) {
            output.stop();
            return;
        }
        output.play(path.to_path_buf());
    }

    /// Lines `path` up behind what plays, in call order. Autoplay uses
    /// this instead of the click toggle, so a side with several sounds
    /// hears each one in order.
    pub fn play_queued(&self, path: &Path) {
        if let Some(output) = &self.output {
            output.enqueue(path.to_path_buf());
        }
    }

    /// Silences the output, for a card that left the stage or a screen that
    /// went away.
    pub fn stop(&self) {
        if let Some(output) = &self.output {
            output.stop();
        }
    }
}
