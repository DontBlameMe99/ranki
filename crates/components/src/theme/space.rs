//! The 4 px spacing grid.
//!
//! Every padding, margin, and gap in the app is a [`Space`]: a whole number of
//! four-pixel units. The value carries that unit, so a spacing between the grid
//! lines cannot be written. Views apply one through [`Pad`], and the test at the
//! bottom of this file fails when a view reaches past this module to Rune's raw
//! pixel builders.

use rune::El;

const UNIT: f32 = 4.0;

/// A distance on the 4 px grid, counted in whole units.
///
/// The steps name the relation between two elements: parts of one control,
/// siblings in a group, groups in a block, blocks in a panel, panels in a
/// section, and the page edge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Space(u16);

impl Space {
    /// Touching.
    pub const NONE: Self = Self(0);
    /// Parts of one control, and the default spacing.
    pub const INLINE: Self = Self(1);
    /// Siblings in a group.
    pub const GROUP: Self = Self(2);
    /// Groups that read together.
    pub const RELATED: Self = Self(3);
    /// Blocks inside a panel.
    pub const BLOCK: Self = Self(4);
    /// Panels inside a section.
    pub const SECTION: Self = Self(6);
    /// Sections at a page edge.
    pub const GUTTER: Self = Self(8);

    /// A spacing of `units` four-pixel steps.
    #[must_use]
    pub const fn units(units: u16) -> Self {
        Self(units)
    }

    /// This spacing repeated `times`.
    #[must_use]
    pub const fn times(self, times: u16) -> Self {
        Self(self.0.saturating_mul(times))
    }

    /// The spacing in pixels.
    #[must_use]
    pub const fn px(self) -> f32 {
        self.0 as f32 * UNIT
    }

    /// The grid line nearest `px`, for a length measured outside the design:
    /// a system inset, or a column summed from other metrics.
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

/// Pads and spaces an element by a [`Space`].
///
/// Rune's own builders take bare pixels, so this trait is the only spacing
/// surface a view may use. The names differ on purpose: an inherent method
/// would shadow a trait method of the same name.
pub trait Pad: Sized {
    /// Space inside every edge.
    #[must_use]
    fn pad(self, space: Space) -> Self;
    /// Space inside the left and right edges.
    #[must_use]
    fn pad_x(self, space: Space) -> Self;
    /// Space inside the top and bottom edges.
    #[must_use]
    fn pad_y(self, space: Space) -> Self;
    /// Space inside the top edge.
    #[must_use]
    fn pad_t(self, space: Space) -> Self;
    /// Space inside the bottom edge.
    #[must_use]
    fn pad_b(self, space: Space) -> Self;
    /// Space inside the left edge.
    #[must_use]
    fn pad_l(self, space: Space) -> Self;
    /// Space inside the right edge.
    #[must_use]
    fn pad_r(self, space: Space) -> Self;
    /// Space between children.
    #[must_use]
    fn gap_by(self, space: Space) -> Self;
    /// Space outside the left and right edges.
    #[must_use]
    fn margin_x(self, space: Space) -> Self;
    /// Space outside the top edge.
    #[must_use]
    fn margin_t(self, space: Space) -> Self;
    /// Space outside the bottom edge.
    #[must_use]
    fn margin_b(self, space: Space) -> Self;
    /// Space outside the right edge.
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

    fn margin_x(self, space: Space) -> Self {
        self.mx(space.px())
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

#[cfg(test)]
mod tests {
    use super::Space;
    use std::fs;
    use std::path::{Path, PathBuf};

    /// Rune's pixel builders. A view spaces elements through [`super::Pad`],
    /// which is the single place these are called. `.px()` is the [`Space`]
    /// accessor rather than a builder, so the empty call is left alone.
    const RAW_BUILDERS: [&str; 15] = [
        ".padding(",
        ".px(",
        ".py(",
        ".pt(",
        ".pb(",
        ".pl(",
        ".pr(",
        ".ml(",
        ".mr(",
        ".mt(",
        ".mb(",
        ".mx(",
        ".my(",
        ".gap(",
        ".gaps(",
    ];

    /// Rune paints its tooltips through its own builder, which takes pixels.
    const FOREIGN_BUILDERS: [&str; 1] = ["look.rs"];

    /// One directory entry: a directory to walk, or a source file to keep.
    fn entry(path: &Path, found: &mut Vec<PathBuf>) {
        if path.is_dir() {
            sources(path, found);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            found.push(path.to_path_buf());
        }
    }

    fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for path in entries.flatten().map(|item| item.path()) {
            entry(&path, found);
        }
    }

    /// A file's path inside the crate's `src`.
    fn shown(root: &Path, file: &Path) -> String {
        file.strip_prefix(root)
            .unwrap_or(file)
            .display()
            .to_string()
    }

    /// True when a line calls one of Rune's pixel builders.
    fn calls_raw_builder(line: &str) -> bool {
        let call = line.replace(".px()", ".space-accessor");
        RAW_BUILDERS.iter().any(|builder| call.contains(builder))
    }

    /// Every raw builder call in one file, as `path:line: source`.
    fn raw_calls(file: &Path, shown: &str) -> Vec<String> {
        let Ok(text) = fs::read_to_string(file) else {
            return Vec::new();
        };
        text.lines()
            .enumerate()
            .filter(|(_, line)| calls_raw_builder(line))
            .map(|(index, line)| {
                let number = index.saturating_add(1);
                format!("{shown}:{number}: {}", line.trim())
            })
            .collect()
    }

    /// This module and the tooltip builder are the only places that name
    /// pixels.
    fn skipped(shown: &str) -> bool {
        shown == "theme/space.rs" || FOREIGN_BUILDERS.contains(&shown)
    }

    fn scan(root: &Path, files: &[PathBuf]) -> Vec<String> {
        files
            .iter()
            .filter(|file| !skipped(&shown(root, file)))
            .flat_map(|file| raw_calls(file, &shown(root, file)))
            .collect()
    }

    /// The kit and the screens that draw with it, so one guard covers both.
    fn roots() -> Vec<PathBuf> {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        vec![manifest.join("src"), manifest.join("../ui/src")]
    }

    #[test]
    fn views_space_elements_only_through_this_module() {
        let mut found = 0_usize;
        let mut offenders = Vec::new();
        for root in roots() {
            let mut files = Vec::new();
            sources(&root, &mut files);
            found = found.saturating_add(files.len());
            offenders.extend(scan(&root, &files));
        }
        assert!(found > 0, "no sources under the kit and the ui");

        assert!(
            offenders.is_empty(),
            "spacing goes through theme::Pad with a theme::Space, which is \
             always a multiple of 4 px:\n{}",
            offenders.join("\n")
        );
    }

    #[test]
    fn every_step_is_a_whole_number_of_four_pixel_units() {
        let steps = [
            Space::NONE,
            Space::INLINE,
            Space::GROUP,
            Space::RELATED,
            Space::BLOCK,
            Space::SECTION,
            Space::GUTTER,
        ];
        assert!(
            steps
                .iter()
                .zip(steps.iter().skip(1))
                .all(|(near, far)| near < far)
        );
        assert_eq!(Space::INLINE.px(), 4.0);
        assert_eq!(Space::GUTTER.px(), 32.0);
        for step in steps {
            assert_eq!(step.px() % 4.0, 0.0);
        }
    }
}
