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

    /// A player wired to a sink a test can watch.
    #[cfg(test)]
    pub(crate) fn with_sink(sink: Arc<dyn Sink>) -> Self {
        Self { sink: Some(sink) }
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

#[cfg(test)]
mod tests {
    use proptest::collection::vec;
    use proptest::prelude::*;
    use proptest::sample::select;

    use super::{Player, Sink};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    /// A sink that remembers each call and the file it would be playing.
    #[derive(Default)]
    struct Recorder {
        calls: Mutex<Vec<String>>,
        playing: Mutex<Option<PathBuf>>,
    }

    impl Sink for Recorder {
        fn play(&self, path: PathBuf) {
            self.calls
                .lock()
                .expect("calls")
                .push(format!("play {}", path.display()));
            *self.playing.lock().expect("playing") = Some(path);
        }

        fn stop(&self) {
            self.calls.lock().expect("calls").push(String::from("stop"));
            *self.playing.lock().expect("playing") = None;
        }

        fn playing(&self) -> Option<PathBuf> {
            self.playing.lock().expect("playing").clone()
        }
    }

    fn recorder() -> (Arc<Recorder>, Player) {
        let recorder = Arc::new(Recorder::default());
        let sink: Arc<dyn Sink> = Arc::clone(&recorder) as Arc<dyn Sink>;
        let player = Player::with_sink(sink);
        (recorder, player)
    }

    fn calls(recorder: &Recorder) -> Vec<String> {
        recorder.calls.lock().expect("calls").clone()
    }

    #[test]
    fn a_silent_player_plays_nothing_and_never_fails() {
        Player::silent().play(Path::new("/nonexistent/beep.mp3"));
        Player::silent().stop();
    }

    #[test]
    fn a_click_on_the_sound_already_playing_stops_it() {
        let (recorder, player) = recorder();
        let path = Path::new("/collection.media/beep.mp3");
        player.play(path);
        player.play(path);
        assert_eq!(
            calls(&recorder),
            ["play /collection.media/beep.mp3", "stop"],
            "the second click stops instead of playing again"
        );
    }

    #[test]
    fn a_click_on_another_sound_replaces_the_one_playing() {
        let (recorder, player) = recorder();
        player.play(Path::new("/collection.media/one.mp3"));
        player.play(Path::new("/collection.media/two.mp3"));
        assert_eq!(
            calls(&recorder),
            [
                "play /collection.media/one.mp3",
                "play /collection.media/two.mp3"
            ],
            "the new sound starts without a stop of its own"
        );
    }

    #[test]
    fn a_finished_sound_plays_again_on_the_next_click() {
        let (recorder, player) = recorder();
        let path = Path::new("/collection.media/beep.mp3");
        player.play(path);
        // The device drops the file when it plays out.
        *recorder.playing.lock().expect("playing") = None;
        player.play(path);
        assert_eq!(
            calls(&recorder),
            [
                "play /collection.media/beep.mp3",
                "play /collection.media/beep.mp3"
            ],
            "nothing is playing, so the click plays the file again"
        );
    }

    // 3a58348c: one sound at a time, and a second click on the playing
    // sound stops it. The oracle is a plain Option of what should play.
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn every_click_sequence_matches_the_toggle_oracle(
            ops in vec((0u32..3, select(vec!["a.mp3", "b.mp3", "c.mp3"])), 0..32)
        ) {
            let (recorder, player) = recorder();
            let mut oracle: Option<String> = None;
            let mut expected: Vec<String> = Vec::new();
            for (kind, name) in &ops {
                let path = format!("/media/{name}");
                match *kind {
                    0 => {
                        player.play(Path::new(&path));
                        if oracle.as_deref() == Some(path.as_str()) {
                            expected.push(String::from("stop"));
                            oracle = None;
                        } else {
                            expected.push(format!("play {path}"));
                            oracle = Some(path);
                        }
                    }
                    1 => {
                        *recorder.playing.lock().expect("playing") = None;
                        oracle = None;
                    }
                    _ => {
                        player.stop();
                        expected.push(String::from("stop"));
                        oracle = None;
                    }
                }
                prop_assert_eq!(&calls(&recorder), &expected);
            }
        }
    }
}
