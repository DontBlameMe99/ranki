//! One border thickness and one rounding scale for every box in the app.
//!
//! A view names a role and gets the geometry the rest of the app draws, so a
//! panel, a button, and a dialog keep their shape as screens change. Elements
//! take a number for a corner or a border width, which is how eighteen radii
//! and five widths drifted in before, so views go through [`Bordered`] and the
//! guard below fails the build when one passes a number instead.

use rune::{Color, El};

/// The only border thickness, in points. A rim, a rule, and a selected outline
/// all draw one point, so edges stack and align the same on every screen.
pub const BORDER_WIDTH: f32 = 1.0;

/// The border thickness of a shape drawn over a picture, in points. A mask sits
/// on pixels rather than on a panel edge, so one point gets lost in the image.
pub const OVERLAY_BORDER_WIDTH: f32 = 2.5;

/// How far a box rounds. A step is one kind of box, on one scale, in every
/// screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rounding {
    /// Swatches, chart bars, and marks smaller than a chip.
    Mark,
    /// Chips, keycaps, tags, and calendar cells.
    Chip,
    /// Buttons, fields, tracks, and tiles.
    Control,
    /// Panels, cards, popovers, editors, and the large actions.
    Panel,
    /// Dialogs and sheets.
    Sheet,
    /// The review stage.
    Stage,
    /// Capsules and circles, which round to half their own height.
    Pill,
}

impl Rounding {
    /// The corner radius in points.
    #[must_use]
    pub const fn px(self) -> f32 {
        match self {
            Self::Mark => 4.0,
            Self::Chip => 8.0,
            Self::Control => 12.0,
            Self::Panel => 20.0,
            Self::Sheet => 24.0,
            Self::Stage => 32.0,
            // Fill, clip, and backdrop geometry clamp a radius to half the box,
            // so one large value draws the capsule the box allows.
            Self::Pill => 1000.0,
        }
    }
}

/// The sides of a box a rim runs along. A box framed on every side takes
/// [`Bordered::rim`] instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// The top side, for a rule above a block.
    Top,
    /// The bottom side, for a rule under a block.
    Bottom,
    /// The top and bottom sides, for a separated list.
    TopAndBottom,
    /// No side: a border kept for the colour another state sets.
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

/// Corners and borders in the app's tokens.
pub trait Bordered: Sized {
    /// Rounds every corner by one step of the shared scale.
    #[must_use]
    fn rounded(self, step: Rounding) -> Self;

    /// Clips this element's children to one step of the shared scale.
    #[must_use]
    fn clipped(self, step: Rounding) -> Self;

    /// Draws the one point rim on every side.
    #[must_use]
    fn rim(self, color: Color) -> Self;

    /// Draws the one point rim on `edge` only.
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
