use rune::{Color, El};

pub const BORDER_WIDTH: f32 = 1.0;

pub const OVERLAY_BORDER_WIDTH: f32 = 2.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rounding {
    Mark,
    Chip,
    Control,
    Panel,
    Sheet,
    Stage,
    Pill,
}

impl Rounding {
    #[must_use]
    pub const fn px(self) -> f32 {
        match self {
            Self::Mark => 4.0,
            Self::Chip => 8.0,
            Self::Control => 12.0,
            Self::Panel => 20.0,
            Self::Sheet => 24.0,
            Self::Stage => 32.0,
            Self::Pill => 1000.0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    TopAndBottom,
    None,
}

impl Edge {
    const fn widths(self) -> [f32; 4] {
        match self {
            Self::Top => [BORDER_WIDTH, 0.0, 0.0, 0.0],
            Self::Bottom => [0.0, 0.0, BORDER_WIDTH, 0.0],
            Self::TopAndBottom => [BORDER_WIDTH, 0.0, BORDER_WIDTH, 0.0],
            Self::None => [0.0; 4],
        }
    }
}

pub trait Bordered: Sized {
    #[must_use]
    fn rounded(self, step: Rounding) -> Self;

    #[must_use]
    fn clipped(self, step: Rounding) -> Self;

    #[must_use]
    fn rim(self, color: Color) -> Self;

    #[must_use]
    fn rim_on(self, edge: Edge, color: Color) -> Self;
}

impl Bordered for El {
    fn rounded(self, step: Rounding) -> Self {
        self.radius(step.px())
    }

    fn clipped(self, step: Rounding) -> Self {
        self.clip_rounded(step.px())
    }

    fn rim(self, color: Color) -> Self {
        self.border(BORDER_WIDTH, color)
    }

    fn rim_on(self, edge: Edge, color: Color) -> Self {
        self.border_sides(edge.widths(), color)
    }
}
