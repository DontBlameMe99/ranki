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

const WINDOW: f64 = 0.5;
const REST: f64 = 0.5;
const FACE: TextStyle = TextStyle::new(11.0, 500.0).mono();
const STAGES: [(FrameStage, &str); 6] = [
    (FrameStage::Paint, "paint"),
    (FrameStage::GlyphAtlas, "glyph"),
    (FrameStage::Layout, "layout"),
    (FrameStage::Text, "text"),
    (FrameStage::Submit, "submit"),
    (FrameStage::Present, "present"),
];
#[derive(Clone, Copy, Debug, Default)]
pub struct Screen {
    pub size: [f32; 2],
    pub scale: f32,
}

impl Screen {
    fn drawable(&self) -> (f32, f32) {
        let [width, height] = self.size;
        (width * self.scale, height * self.scale)
    }
}

#[derive(Clone, Copy, Default)]
struct StageTime {
    sum_ms: f64,
    busy: u32,
    opened: Option<Instant>,
}

#[derive(Clone, Copy)]
struct Drawn {
    seq: u64,
    at: Instant,
    refresh_hz: Option<f64>,
    update_ms: f64,
    encode_ms: f64,
}

#[derive(Default)]
pub struct Tally {
    drawn: u32,
    skipped: u32,
    shown: u32,
    update_ms: f64,
    encode_ms: f64,
    work_max_ms: f64,
    missed: u32,
    first: Option<Instant>,
    last: Option<Instant>,
    shown_at: Option<Instant>,
    shown_min_ms: Option<f64>,
    shown_max_ms: Option<f64>,
    refresh_hz: Option<f64>,
    reported: bool,
    own: u32,
    own_seq: Option<u64>,
    stages: [StageTime; STAGES.len()],
}

impl Tally {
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

    const fn skip(&mut self) {
        self.skipped = self.skipped.saturating_add(1);
    }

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

    fn shown_gap(&self, at: Instant) -> Option<f64> {
        let previous = self.shown_at?;
        Some(at.saturating_duration_since(previous).as_secs_f64() * 1000.0)
    }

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

    fn missed_since(&self, at: Instant, refresh_hz: Option<f64>) -> u32 {
        let (Some(hz), Some(last)) = (refresh_hz, self.last) else {
            return 0;
        };
        let Some(period) = period(hz) else {
            return 0;
        };
        let gap = at.saturating_duration_since(last).as_secs_f64();
        if gap >= REST || gap <= period * 1.5 {
            return 0;
        }
        misses(gap, period)
    }

    fn span(&self) -> Option<f64> {
        if self.drawn < 2 {
            return None;
        }
        let (first, last) = (self.first?, self.last?);
        Some(last.saturating_duration_since(first).as_secs_f64())
    }

    fn rate(&self, span: f64) -> f64 {
        f64::from(self.drawn.saturating_sub(1)) / span
    }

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

fn period(hz: f64) -> Option<f64> {
    (hz.is_finite() && hz > 0.0).then(|| 1.0 / hz)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "a gap under a second is far inside u32 when divided by a refresh period"
)]
fn misses(gap: f64, period: f64) -> u32 {
    ((gap / period).round() - 1.0).max(0.0) as u32
}

#[derive(Default)]
pub struct Hud {
    shared: Rc<RefCell<Tally>>,
    line: String,
    taken: Option<f64>,
}

impl Hud {
    #[must_use]
    pub fn shared(&self) -> Rc<RefCell<Tally>> {
        Rc::clone(&self.shared)
    }

    pub fn poll(&mut self, now: f64, screen: Screen) -> bool {
        let shared = &self.shared;
        let taken = *self.taken.get_or_insert(now);
        let seconds = now - taken;
        if seconds < WINDOW {
            return false;
        }
        let line = shared.borrow().line(screen);
        {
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
        if line.is_empty() || line == self.line {
            return false;
        }
        self.line = line;
        shared.borrow_mut().own = 1;
        true
    }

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
            held.own = 0;
            held.skip();
        }
        FrameOutcome::Unchanged | _ => held.own = 0,
    }
}

pub fn shown(tally: &RefCell<Tally>, frame: &FramePresented) {
    if let Some(at) = frame.presented_at() {
        tally.borrow_mut().present(frame.seq(), at);
    }
}

pub fn stage(tally: &RefCell<Tally>, event: &FrameStageEvent) {
    tally.borrow_mut().stage(
        event.stage(),
        event.at(),
        event.boundary() == StageBoundary::Begin,
    );
}
