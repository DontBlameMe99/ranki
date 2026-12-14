use std::path::Path;

use rune::tooling::is_headless;

mod output;

#[derive(Clone)]
pub struct Player {
    output: Option<output::Output>,
}

impl Player {
    #[must_use]
    pub const fn silent() -> Self {
        Self { output: None }
    }

    #[must_use]
    pub fn open() -> Self {
        if is_headless() {
            return Self::silent();
        }
        Self {
            output: Some(output::Output::default()),
        }
    }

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

    pub fn play_queued(&self, path: &Path) {
        if let Some(output) = &self.output {
            output.enqueue(path.to_path_buf());
        }
    }

    pub fn stop(&self) {
        if let Some(output) = &self.output {
            output.stop();
        }
    }
}
