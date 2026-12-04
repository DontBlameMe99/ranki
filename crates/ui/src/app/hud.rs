//! A frame-time HUD, for telling a slow frame from one the display skipped.
//!
//! Built with `--features frame-hud`, and drawn in the window's top right corner above every
//! overlay; a build without the feature does not contain it. Rune reports
//! every frame the window encodes, when that frame reached the screen (where the compositor
//! publishes `wp_presentation` times), and how long each stage of the frame took, so the lines
//! can put the display's own rate beside the window's and name the stage that costs the time: a window drawing fewer frames than the display refreshes is short of time, one drawing
//! them all without presenting them is waiting on the compositor, and a stage that eats the
//! refresh says which.
//!
//! Without the feature no hook is attached and the window pays nothing for it.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use rune::tok::TextStyle;
use rune::{
    App, El, FrameEncoded, FrameOutcome, FramePresented, FrameStage,
    FrameStageEvent, StageBoundary, col, text,
};

use crate::app::State;
use crate::theme::{Pad, Palette, Space, alpha};

/// The seconds of frames one line covers.
const WINDOW: f64 = 0.5;
/// A gap longer than this is the window waking, not refreshes it missed.
const REST: f64 = 0.5;
/// The face the line is set in.
const FACE: TextStyle = TextStyle::new(11.0, 500.0).mono();
/// The stages worth naming, nested ones included: they explain a slow update or a slow present.
const STAGES: [(FrameStage, &str); 6] = [
    (FrameStage::Paint, "paint"),
    (FrameStage::GlyphAtlas, "glyph"),
    (FrameStage::Layout, "layout"),
    (FrameStage::Text, "text"),
    (FrameStage::Submit, "submit"),
    (FrameStage::Present, "present"),
];
/// The window's size in points and its device scale, as the shell reports them.
#[derive(Clone, Copy, Debug, Default)]
pub struct Screen {
    pub size: [f32; 2],
    pub scale: f32,
}

impl Screen {
    /// The pixels the window draws into.
    fn drawable(&self) -> (f32, f32) {
        let [width, height] = self.size;
        (width * self.scale, height * self.scale)
    }
}

/// One stage's frames in the window.
#[derive(Clone, Copy, Default)]
struct StageTime {
    sum_ms: f64,
    busy: u32,
    opened: Option<Instant>,
}

/// One frame the window drew, as Rune reported it.
#[derive(Clone, Copy)]
struct Drawn {
    seq: u64,
    at: Instant,
    refresh_hz: Option<f64>,
    update_ms: f64,
    encode_ms: f64,
}

/// The frames the hooks recorded since the line was last taken.
#[derive(Default)]
pub struct Tally {
    drawn: u32,
    skipped: u32,
    shown: u32,
    update_ms: f64,
    encode_ms: f64,
    work_max_ms: f64,
    /// Refreshes the window missed: the gaps it left the display without a frame.
    missed: u32,
    /// The first and last frames of the window: the span the rates are taken over.
    first: Option<Instant>,
    last: Option<Instant>,
    /// The last frame the display showed, and the shortest and longest gaps between them.
    shown_at: Option<Instant>,
    shown_min_ms: Option<f64>,
    shown_max_ms: Option<f64>,
    refresh_hz: Option<f64>,
    /// A presentation time has arrived at least once, so `shown` is real rather than absent.
    reported: bool,
    /// The frame the last line change drew, which lands in this window. It moves the clock,
    /// not the window's rate: a window that only drew that one was not drawing.
    own: u32,
    /// The sequence of that frame, so the presentation of it is not the window's either.
    own_seq: Option<u64>,
    stages: [StageTime; STAGES.len()],
}

impl Tally {
    /// Records one frame the window drew.
    fn frame(&mut self, frame: Drawn) {
        let own = self.own > 0;
        self.missed = self
            .missed
            .saturating_add(self.missed_since(frame.at, frame.refresh_hz));
        if frame.refresh_hz.is_some() {
            self.refresh_hz = frame.refresh_hz;
        }
        self.last = Some(frame.at);
        if own {
            self.own = self.own.saturating_sub(1);
            self.own_seq = Some(frame.seq);
            return;
        }
        self.first.get_or_insert(frame.at);
        self.drawn = self.drawn.saturating_add(1);
        let work = frame.update_ms + frame.encode_ms;
        self.update_ms += frame.update_ms;
        self.encode_ms += frame.encode_ms;
        self.work_max_ms = self.work_max_ms.max(work);
    }

    /// Records one frame the window could not draw.
    const fn skip(&mut self) {
        self.skipped = self.skipped.saturating_add(1);
    }

    /// Records one frame the display showed at `at`.
    fn present(&mut self, seq: u64, at: Instant) {
        if self.own_seq == Some(seq) {
            self.own_seq = None;
            return;
        }
        self.reported = true;
        self.shown = self.shown.saturating_add(1);
        if let Some(gap) = self.shown_gap(at)
            && gap < REST * 1000.0
        {
            self.shown_min_ms =
                Some(self.shown_min_ms.map_or(gap, |min| min.min(gap)));
            self.shown_max_ms =
                Some(self.shown_max_ms.map_or(gap, |max| max.max(gap)));
        }
        self.shown_at = Some(at);
    }

    /// The milliseconds since the frame the display showed before `at`.
    fn shown_gap(&self, at: Instant) -> Option<f64> {
        let previous = self.shown_at?;
        Some(at.saturating_duration_since(previous).as_secs_f64() * 1000.0)
    }

    /// Records one stage boundary.
    #[expect(
        clippy::too_many_arguments,
        reason = "a boundary is its stage, its time, and which edge it is"
    )]
    fn stage(&mut self, stage: FrameStage, at: Instant, begin: bool) {
        let Some(slot) = STAGES.iter().position(|(named, _)| *named == stage)
        else {
            return;
        };
        let Some(time) = self.stages.get_mut(slot) else {
            return;
        };
        if begin {
            time.opened = Some(at);
            return;
        }
        let Some(from) = time.opened.take() else {
            return;
        };
        time.sum_ms +=
            at.saturating_duration_since(from).as_secs_f64() * 1000.0;
        time.busy = time.busy.saturating_add(1);
    }

    /// The refreshes `at` left the display without a frame, since the one before it.
    fn missed_since(&self, at: Instant, refresh_hz: Option<f64>) -> u32 {
        let (Some(hz), Some(last)) = (refresh_hz, self.last) else {
            return 0;
        };
        let Some(period) = period(hz) else {
            return 0;
        };
        let gap = at.saturating_duration_since(last).as_secs_f64();
        // A gap after a rest is the window waking, not refreshes it missed.
        if gap >= REST || gap <= period * 1.5 {
            return 0;
        }
        misses(gap, period)
    }

    /// The seconds between the first and last frame, or `None` before two arrived: one frame
    /// has no rate, and the display's own period would overstate every slower window.
    fn span(&self) -> Option<f64> {
        if self.drawn < 2 {
            return None;
        }
        let (first, last) = (self.first?, self.last?);
        Some(last.saturating_duration_since(first).as_secs_f64())
    }

    /// The window's frame rate: every interval it drew, over the span they cover.
    fn rate(&self, span: f64) -> f64 {
        f64::from(self.drawn.saturating_sub(1)) / span
    }

    /// The stage that cost the most in this window, when one cost enough to name.
    fn worst_stage(&self) -> Option<(&'static str, f64)> {
        STAGES
            .iter()
            .enumerate()
            .filter_map(|(slot, (_, name))| {
                let time = self.stages.get(slot)?;
                (time.busy > 0)
                    .then(|| (*name, time.sum_ms / f64::from(time.busy)))
            })
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
            .filter(|(_, mean)| *mean >= 0.05)
    }

    /// The lines these frames make, or nothing before the window drew one.
    fn line(&self, screen: Screen) -> String {
        let Some(span) = self.span() else {
            return String::new();
        };
        let hz = self
            .refresh_hz
            .map_or_else(|| String::from("?"), |hz| format!("{hz:.0}"));
        let frames = f64::from(self.drawn);
        let mut cadence =
            vec![format!("{hz} Hz"), format!("{:.0} fps", self.rate(span))];
        if self.reported {
            // The same interval the rate counts, so a window that drew and showed every
            // frame reads the same number twice.
            let shown = f64::from(self.shown.saturating_sub(1)) / span;
            cadence.push(format!("{shown:.0} shown"));
        }
        cadence.push(format!("{} missed", self.missed));

        let mut work = Vec::new();
        if let Some((min, max)) = self.shown_min_ms.zip(self.shown_max_ms) {
            work.push(format!("gaps {min:.1}-{max:.1} ms"));
        }
        work.push(format!("update {:.2}", self.update_ms / frames));
        work.push(format!("encode {:.2}", self.encode_ms / frames));
        work.push(format!("max {:.1} ms", self.work_max_ms));

        let mut window = Vec::new();
        if let Some((name, mean)) = self.worst_stage() {
            window.push(format!("worst {name} {mean:.1}"));
        }
        window.push(format!("{} frames", self.drawn));
        window.push(format!("{} skipped", self.skipped));
        let (width, height) = screen.drawable();
        window.push(format!("{width:.0}x{height:.0}@{:.0}", screen.scale));

        format!(
            "{}\n{}\n{}",
            cadence.join("  "),
            work.join("  "),
            window.join("  ")
        )
    }
}

/// One display refresh for `hz`, when it is a rate worth dividing by.
fn period(hz: f64) -> Option<f64> {
    (hz.is_finite() && hz > 0.0).then(|| 1.0 / hz)
}

/// How many refreshes `gap` covers past its first, for a display refreshing every `period`.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a gap under a second is far inside u32 when divided by a refresh period"
)]
fn misses(gap: f64, period: f64) -> u32 {
    ((gap / period).round() - 1.0).max(0.0) as u32
}

/// The HUD: the tally the frame hooks fill, and the line the shell draws.
pub struct Hud {
    /// The tally the hooks share.
    shared: Rc<RefCell<Tally>>,
    line: String,
    taken: Option<f64>,
}

impl Default for Hud {
    fn default() -> Self {
        Self {
            shared: Rc::new(RefCell::new(Tally::default())),
            line: String::new(),
            taken: None,
        }
    }
}

impl Hud {
    /// The tally to hand Rune's frame hooks.
    #[must_use]
    pub fn shared(&self) -> Rc<RefCell<Tally>> {
        Rc::clone(&self.shared)
    }

    /// Takes a new line once the window behind the last one is over. Says whether the shell
    /// has to commit for it.
    ///
    /// The rates cover the frames and the span they took, not the wall time since the last take,
    /// so a window that slept through the take keeps its last accurate line instead of reading
    /// a rate for time it spent resting. Only a window that is drawing gets a commit, and the
    /// one frame that commit draws moves the clock without counting as the window's own, so the
    /// HUD neither keeps a resting window awake nor inflates the rate it reports.
    pub fn poll(&mut self, now: f64, screen: Screen) -> bool {
        let shared = &self.shared;
        let taken = *self.taken.get_or_insert(now);
        let seconds = now - taken;
        if seconds < WINDOW {
            return false;
        }
        let line = shared.borrow().line(screen);
        {
            // What crosses a take is what measures a gap: the display's rate, the last frame,
            // the last presented frame, the HUD's own unshown frame, and whether presentation
            // times arrive at all. The frames and stages belong to the window that took them.
            let mut tally = shared.borrow_mut();
            let (refresh_hz, last, shown_at, reported, own_seq) = (
                tally.refresh_hz,
                tally.last,
                tally.shown_at,
                tally.reported,
                tally.own_seq,
            );
            *tally = Tally {
                last,
                shown_at,
                refresh_hz,
                reported,
                own_seq,
                ..Tally::default()
            };
        }
        self.taken = Some(now);
        // One frame has no rate, so a window that drew none or one has no line to show: the
        // take needs two frames before it draws anything of its own.
        if line.is_empty() || line == self.line {
            return false;
        }
        self.line = line;
        // The frame this line draws is the HUD's, not the window's own.
        shared.borrow_mut().own = 1;
        true
    }

    /// The HUD's lines as an element in the window's top right corner, over the shell.
    #[must_use]
    pub fn view(&self, colors: Palette, system_top: f32) -> Option<El> {
        if self.line.is_empty() {
            return None;
        }
        let mut lines = col()
            .key("frame-hud")
            .pin(
                None,
                Some(system_top + Space::RELATED.px()),
                Some(Space::RELATED.px()),
                None,
            )
            .inert()
            .fill(alpha(colors.crust, 0.9))
            .pad_x(Space::RELATED)
            .pad_y(Space::INLINE);
        for line in self.line.lines() {
            lines =
                lines.child(text(line).font(FACE).color(colors.subtext).wrap());
        }
        Some(lines)
    }
}

#[cfg(test)]
impl Hud {
    /// A line to draw, so the shell's placement test needs no frames.
    pub(crate) fn set_line(&mut self, line: &str) {
        self.line = line.to_owned();
    }
}

/// `app` with the hooks that fill a fresh HUD, and that HUD for the window's state.
#[must_use]
pub fn hooks(app: App<State>) -> (App<State>, Hud) {
    let hud = Hud::default();
    let tally = hud.shared();
    let drawn = Rc::clone(&tally);
    let recorded = app.on_frame_encoded(move |frame| encoded(&drawn, frame));
    let presented_tally = Rc::clone(&tally);
    let presenting = recorded
        .on_frame_presented(move |frame| shown(&presented_tally, frame));
    let staged = Rc::clone(&tally);
    let hooked = presenting.on_frame_stage(move |event| stage(&staged, event));
    (hooked, hud)
}

/// Records one frame Rune encoded.
pub fn encoded(tally: &RefCell<Tally>, frame: &FrameEncoded) {
    let mut held = tally.borrow_mut();
    match frame.outcome() {
        FrameOutcome::Drawn => held.frame(Drawn {
            seq: frame.seq(),
            at: frame.at(),
            refresh_hz: frame.refresh_hz(),
            update_ms: frame.update_ms().unwrap_or_default(),
            encode_ms: frame.encode_ms().unwrap_or_default(),
        }),
        FrameOutcome::Skipped => {
            // No frame drew the HUD's line, so the next one that does is the window's own.
            held.own = 0;
            held.skip();
        }
        // A timer's frame that drew what was already there, or a variant Rune adds later.
        FrameOutcome::Unchanged | _ => held.own = 0,
    }
}

/// Records one presentation time.
pub fn shown(tally: &RefCell<Tally>, frame: &FramePresented) {
    if let Some(at) = frame.presented_at() {
        tally.borrow_mut().present(frame.seq(), at);
    }
}

/// Records one stage boundary.
pub fn stage(tally: &RefCell<Tally>, event: &FrameStageEvent) {
    tally.borrow_mut().stage(
        event.stage(),
        event.at(),
        event.boundary() == StageBoundary::Begin,
    );
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::time::{Duration, Instant};

    use rune::{FrameStage, StageBoundary};

    use super::{Hud, Screen, Tally};
    use crate::theme::{Theme, palette};

    const PERIOD: Duration = Duration::from_micros(6_944);
    const SCREEN: Screen = Screen {
        size: [640.0, 400.0],
        scale: 2.0,
    };

    /// Adds `count` frames, each `periods` refreshes after the one before it.
    #[expect(
        clippy::too_many_arguments,
        reason = "a run is its tally, its start, its length, and the gap between frames"
    )]
    fn spaced(
        tally: &mut Tally,
        start: Instant,
        count: u32,
        periods: u32,
    ) -> Instant {
        let mut at = start;
        for _ in 0..count {
            let step = PERIOD.checked_mul(periods).expect("a gap");
            at = at.checked_add(step).expect("a frame time");
            draw(tally, at);
        }
        at
    }

    fn draw(tally: &mut Tally, at: Instant) {
        draw_seq(tally, at, 0);
    }

    fn draw_seq(tally: &mut Tally, at: Instant, seq: u64) {
        tally.frame(super::Drawn {
            seq,
            at,
            refresh_hz: Some(144.0),
            update_ms: 0.25,
            encode_ms: 0.25,
        });
    }

    /// Adds `count` frames a full refresh apart.
    fn frames(tally: &mut Tally, count: u32) -> Instant {
        spaced(tally, Instant::now(), count, 1)
    }

    /// Adds `count` frames to the tally the hooks share.
    fn feed(shared: &RefCell<Tally>, start: Instant, count: u32) -> Instant {
        spaced(&mut shared.borrow_mut(), start, count, 1)
    }

    fn later(start: Instant, periods: u32) -> Instant {
        PERIOD
            .checked_mul(periods)
            .and_then(|gap| start.checked_add(gap))
            .expect("a frame time")
    }

    fn fps(line: &str) -> f64 {
        line.split("  ")
            .nth(1)
            .and_then(|field| field.strip_suffix(" fps"))
            .and_then(|field| field.parse().ok())
            .expect("a line reports its fps")
    }

    #[test]
    fn a_line_puts_the_display_and_the_window_side_by_side() {
        let mut tally = Tally::default();
        frames(&mut tally, 72);
        let line = tally.line(SCREEN);
        let first = line.lines().next().expect("a first line");
        assert!(first.starts_with("144 Hz"), "{first}");
        assert!(first.contains("144 fps"), "{first}");
        assert!(first.ends_with("0 missed"), "{first}");
        assert!(line.contains("update 0.25"), "{line}");
        assert!(line.contains("encode 0.25"), "{line}");
        assert!(line.contains("max 0.5 ms"), "{line}");
        assert!(line.contains("72 frames"), "{line}");
        assert!(line.contains("1280x800@2"), "{line}");
    }

    #[test]
    fn a_window_behind_the_display_shows_fewer_frames_than_it_refreshes() {
        let mut tally = Tally::default();
        spaced(&mut tally, Instant::now(), 72, 2);
        let line = tally.line(SCREEN);
        assert!(line.starts_with("144 Hz"), "{line}");
        assert!((fps(&line) - 72.0).abs() < 0.6, "{line}");
    }

    #[test]
    fn a_line_after_a_rest_reads_the_frames_it_saw_not_the_rest() {
        let mut hud = Hud::default();
        let shared = hud.shared();
        assert!(!hud.poll(0.0, SCREEN), "the first poll starts the window");
        let start = Instant::now();
        feed(&shared, start, 30);
        assert!(hud.poll(0.5, SCREEN), "the tail commits");
        assert!(hud.line.contains("144 fps"), "{}", hud.line);
        // The window sleeps until a wake a second later takes the next line.
        assert!(!hud.poll(1.7, SCREEN), "no frames, no new line");
        assert!(hud.line.contains("144 fps"), "{}", hud.line);
    }

    #[test]
    fn a_frame_two_refreshes_late_counts_the_one_it_missed() {
        let mut tally = Tally::default();
        let start = Instant::now();
        draw(&mut tally, start);
        draw(&mut tally, later(start, 1));
        draw(&mut tally, later(start, 3));
        assert_eq!(tally.missed, 1);
        draw(&mut tally, later(start, 5));
        assert_eq!(tally.missed, 2);
    }

    #[test]
    fn a_gap_after_a_rest_misses_nothing() {
        let mut tally = Tally::default();
        let start = Instant::now();
        draw(&mut tally, start);
        draw(
            &mut tally,
            start
                .checked_add(Duration::from_secs(2))
                .expect("a frame time"),
        );
        assert_eq!(tally.missed, 0);
    }

    #[test]
    fn a_skipped_frame_is_named_and_not_counted_as_drawn() {
        let mut tally = Tally::default();
        frames(&mut tally, 8);
        tally.skip();
        let line = tally.line(SCREEN);
        assert!(line.contains("1 skipped"), "{line}");
        assert!(line.contains("8 frames"), "{line}");
    }

    #[test]
    fn the_present_gap_reports_the_shortest_and_longest_wait() {
        let mut tally = Tally::default();
        frames(&mut tally, 8);
        let start = Instant::now();
        tally.present(1, start);
        tally.present(2, later(start, 1));
        tally.present(3, later(start, 3));
        let line = tally.line(SCREEN);
        assert!(line.contains("gaps 6.9-13.9 ms"), "{line}");
    }

    #[test]
    fn a_named_stage_reports_its_mean() {
        let mut tally = Tally::default();
        frames(&mut tally, 8);
        let start = Instant::now();
        tally.stage(FrameStage::Paint, start, true);
        tally.stage(
            FrameStage::Paint,
            start
                .checked_add(Duration::from_millis(1))
                .expect("a stage"),
            false,
        );
        let line = tally.line(SCREEN);
        assert!(line.contains("worst paint 1.0"), "{line}");
    }

    #[test]
    fn a_stage_boundary_nobody_opened_reports_nothing() {
        let mut tally = Tally::default();
        frames(&mut tally, 8);
        tally.stage(FrameStage::Paint, Instant::now(), false);
        assert!(!tally.line(SCREEN).contains("worst"));
    }

    #[test]
    fn an_active_window_takes_a_line_only_when_it_changes() {
        let mut hud = Hud::default();
        let shared = hud.shared();
        assert!(!hud.poll(1.0, SCREEN), "the first poll starts the window");
        assert!(!hud.poll(1.4, SCREEN), "half a window is too soon");
        feed(&shared, Instant::now(), 72);
        assert!(hud.poll(1.6, SCREEN), "the first line lands");
        // The frame that commit drew lands in the next window, before its own.
        draw(&mut shared.borrow_mut(), Instant::now());
        feed(&shared, Instant::now(), 72);
        assert!(
            !hud.poll(2.2, SCREEN),
            "a line that reads the same draws nothing"
        );
    }

    #[test]
    fn an_idle_window_never_draws_for_the_line() {
        let mut hud = Hud::default();
        let shared = hud.shared();
        feed(&shared, Instant::now(), 1);
        assert!(!hud.poll(1.0, SCREEN), "the first poll starts the window");
        assert!(
            !hud.poll(4.0, SCREEN),
            "an idle window draws nothing for the HUD"
        );
        assert_eq!(hud.line, "", "and shows nothing it did not draw");
    }

    #[test]
    fn a_window_at_a_few_frames_a_second_still_takes_a_line() {
        let mut hud = Hud::default();
        let shared = hud.shared();
        assert!(!hud.poll(0.0, SCREEN), "the first poll starts the window");
        let start = Instant::now();
        let step = Duration::from_millis(125);
        let first = start.checked_add(step).expect("a frame time");
        draw_seq(&mut shared.borrow_mut(), first, 1);
        let second = first.checked_add(step).expect("a frame time");
        draw_seq(&mut shared.borrow_mut(), second, 2);
        assert!(hud.poll(0.5, SCREEN), "two frames are a drawing window");
        assert!((fps(&hud.line) - 8.0).abs() < 0.6, "{}", hud.line);
    }

    #[test]
    fn the_frame_a_line_asks_for_is_the_huds_and_not_the_windows() {
        let mut hud = Hud::default();
        let shared = hud.shared();
        assert!(!hud.poll(0.0, SCREEN), "the first poll starts the window");
        let at = feed(&shared, Instant::now(), 72);
        assert!(hud.poll(0.5, SCREEN), "the line commits");
        // The frame that commit drew lands in the window it started.
        draw(&mut shared.borrow_mut(), at);
        let tally = shared.borrow();
        assert_eq!(tally.drawn, 0, "the HUD's frame is not the window's");
        assert_eq!(tally.missed, 0, "and it leaves no gap behind");
    }

    #[test]
    fn a_window_below_the_display_rate_does_not_keep_the_hud_awake() {
        let mut hud = Hud::default();
        let shared = hud.shared();
        assert!(!hud.poll(0.0, SCREEN), "the first poll starts the window");
        let mut at = feed(&shared, Instant::now(), 4);
        assert!(hud.poll(0.5, SCREEN), "four frames commit the first line");
        // The frame that commit drew lands in the next window, beside one of its own.
        draw(&mut shared.borrow_mut(), at);
        at = feed(&shared, at, 1);
        assert!(
            !hud.poll(1.0, SCREEN),
            "one frame and the HUD's own are not a drawing window: {at:?}"
        );
    }

    #[test]
    fn every_frame_the_window_drew_is_counted_across_a_line_change() {
        let mut hud = Hud::default();
        let shared = hud.shared();
        let mut at = Instant::now();
        assert!(!hud.poll(0.0, SCREEN), "the first poll starts the window");
        for window in 1..=3 {
            at = feed(&shared, at, 71);
            hud.poll(0.5 * f64::from(window), SCREEN);
            assert!(
                hud.line.starts_with("144 Hz  144 fps"),
                "window {window}: {}",
                hud.line
            );
            assert!(
                hud.line
                    .lines()
                    .next()
                    .is_some_and(|first| first.ends_with("0 missed")),
                "window {window}: {}",
                hud.line
            );
        }
    }

    #[test]
    fn a_line_says_shown_once_a_presentation_arrives() {
        let mut tally = Tally::default();
        frames(&mut tally, 72);
        assert!(!tally.line(SCREEN).contains("shown"), "no clock, no field");
        tally.present(1, Instant::now());
        tally.present(2, later(Instant::now(), 1));
        let line = tally.line(SCREEN);
        assert!(line.contains("2 shown"), "{line}");
    }

    #[test]
    fn the_present_of_the_lines_own_frame_is_not_the_windows() {
        let mut hud = Hud::default();
        let shared = hud.shared();
        assert!(!hud.poll(0.0, SCREEN), "the first poll starts the window");
        let at = feed(&shared, Instant::now(), 3);
        assert!(hud.poll(0.5, SCREEN), "the line commits");
        let mut tally = shared.borrow_mut();
        draw_seq(&mut tally, at, 7);
        tally.present(7, at);
        tally.present(8, at);
        assert_eq!(tally.shown, 1, "the line's own frame was not shown");
    }

    #[test]
    fn a_window_that_showed_every_frame_reads_the_same_rate_twice() {
        let mut tally = Tally::default();
        let start = Instant::now();
        for step in 0..72 {
            let at = start
                .checked_add(PERIOD.checked_mul(step).expect("a gap"))
                .expect("a frame time");
            draw_seq(&mut tally, at, u64::from(step).saturating_add(1));
            tally.present(u64::from(step).saturating_add(1), at);
        }
        let line = tally.line(SCREEN);
        assert!(line.starts_with("144 Hz  144 fps  144 shown"), "{line}");
    }

    #[test]
    fn a_boundary_is_only_ended_by_a_begin() {
        let mut tally = Tally::default();
        frames(&mut tally, 8);
        tally.stage(FrameStage::Paint, Instant::now(), true);
        tally.stage(FrameStage::Paint, Instant::now(), false);
        tally.stage(FrameStage::Paint, Instant::now(), false);
        assert_eq!(tally.stages.first().map(|stage| stage.busy), Some(1));
    }

    #[test]
    fn an_unwatched_stage_is_ignored() {
        let mut tally = Tally::default();
        tally.stage(FrameStage::Redraw, Instant::now(), true);
        tally.stage(FrameStage::Redraw, Instant::now(), false);
        assert_eq!(tally.stages.first().map(|stage| stage.busy), Some(0));
        assert_ne!(StageBoundary::Begin, StageBoundary::End);
    }

    #[test]
    fn the_element_waits_for_a_line() {
        let colors = palette(Theme::Dark);
        let mut hud = Hud::default();
        assert!(hud.view(colors, 0.0).is_none(), "nothing to say yet");
        hud.set_line("144 Hz  144 fps");
        assert!(hud.view(colors, 0.0).is_some());
    }
}
