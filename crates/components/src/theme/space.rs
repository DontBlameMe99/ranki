use rune::El;

const UNIT: f32 = 4.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Space(u16);

impl Space {
    pub const NONE: Self = Self(0);
    pub const INLINE: Self = Self(1);
    pub const GROUP: Self = Self(2);
    pub const RELATED: Self = Self(3);
    pub const BLOCK: Self = Self(4);
    pub const SECTION: Self = Self(6);
    pub const GUTTER: Self = Self(8);

    #[must_use]
    pub const fn units(units: u16) -> Self {
        Self(units)
    }

    #[must_use]
    pub const fn times(self, times: u16) -> Self {
        Self(self.0.saturating_mul(times))
    }

    #[must_use]
    pub const fn px(self) -> f32 {
        self.0 as f32 * UNIT
    }

    #[must_use]
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to a whole, non-negative count of 4 px units"
    )]
    pub fn nearest(px: f32) -> Self {
        Self((px.max(0.0) / UNIT).round().min(f32::from(u16::MAX)) as u16)
    }
}

impl From<Space> for f32 {
    fn from(space: Space) -> Self {
        space.px()
    }
}

pub trait Pad: Sized {
    #[must_use]
    fn pad(self, space: Space) -> Self;
    #[must_use]
    fn pad_x(self, space: Space) -> Self;
    #[must_use]
    fn pad_y(self, space: Space) -> Self;
    #[must_use]
    fn pad_t(self, space: Space) -> Self;
    #[must_use]
    fn pad_b(self, space: Space) -> Self;
    #[must_use]
    fn pad_l(self, space: Space) -> Self;
    #[must_use]
    fn pad_r(self, space: Space) -> Self;
    #[must_use]
    fn gap_by(self, space: Space) -> Self;
    #[must_use]
    fn margin_t(self, space: Space) -> Self;
    #[must_use]
    fn margin_b(self, space: Space) -> Self;
    #[must_use]
    fn margin_r(self, space: Space) -> Self;
}

impl Pad for El {
    fn pad(self, space: Space) -> Self {
        self.padding(space.px())
    }

    fn pad_x(self, space: Space) -> Self {
        self.px(space.px())
    }

    fn pad_y(self, space: Space) -> Self {
        self.py(space.px())
    }

    fn pad_t(self, space: Space) -> Self {
        self.pt(space.px())
    }

    fn pad_b(self, space: Space) -> Self {
        self.pb(space.px())
    }

    fn pad_l(self, space: Space) -> Self {
        self.pl(space.px())
    }

    fn pad_r(self, space: Space) -> Self {
        self.pr(space.px())
    }

    fn gap_by(self, space: Space) -> Self {
        self.gap(space.px())
    }

    fn margin_t(self, space: Space) -> Self {
        self.mt(space.px())
    }

    fn margin_b(self, space: Space) -> Self {
        self.mb(space.px())
    }

    fn margin_r(self, space: Space) -> Self {
        self.mr(space.px())
    }
}
