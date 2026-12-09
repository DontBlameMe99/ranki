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

#[cfg(test)]
#[expect(
    clippy::excessive_nesting,
    reason = "the guard walks source text: files, then shapes, then matches"
)]
mod tests {
    use super::{BORDER_WIDTH, Edge, Rounding};
    use std::fs;
    use std::io;
    use std::path::{Path, PathBuf};

    /// Where a corner or a width can be named on its own: a builder call, or a
    /// value written to a field, a constant, or the component theme. `true`
    /// takes the rest of the line, `false` the first argument.
    const SHAPES: [(&str, bool); 9] = [
        (".radius(", false),
        (".border(", false),
        (".border_sides(", false),
        (".border_gradient(", false),
        (".corners(", false),
        (".clip_rounded(", false),
        ("radius:", true),
        ("kit.radius.", true),
        ("_RADIUS", true),
    ];

    /// Every Rust source under `dir`.
    fn sources(dir: &Path) -> io::Result<Vec<PathBuf>> {
        let mut files = Vec::new();
        let mut pending = vec![dir.to_path_buf()];
        while let Some(next) = pending.pop() {
            for entry in fs::read_dir(next)? {
                let path = entry?.path();
                if path.is_dir() {
                    pending.push(path);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    files.push(path);
                }
            }
        }
        Ok(files)
    }

    /// The first argument of a call, from just past its `(`.
    fn first_argument(rest: &str) -> &str {
        let mut depth = 1_usize;
        for (offset, character) in rest.char_indices() {
            match character {
                '(' | '[' => depth = depth.saturating_add(1),
                ')' | ']' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return rest.get(..offset).unwrap_or("");
                    }
                }
                ',' if depth == 1 => return rest.get(..offset).unwrap_or(""),
                _ => {}
            }
        }
        rest
    }

    /// A field's value, from just past its `:`.
    fn field_value(rest: &str) -> &str {
        let end = rest.find(['\n', ',', '}']).unwrap_or(rest.len());
        rest.get(..end).unwrap_or("")
    }

    /// The first number written in `text`, which the view picked itself.
    fn number_in(text: &str) -> Option<String> {
        let mut number = String::new();
        for (offset, character) in text.char_indices() {
            if character.is_ascii_digit() {
                let before =
                    text.get(..offset).unwrap_or("").chars().next_back();
                let named = before.is_some_and(|letter| {
                    letter.is_alphanumeric() || letter == '_'
                });
                if !named {
                    number.push(character);
                }
            } else if !number.is_empty()
                && (character == '.' || character == '_' || character == ':')
            {
                number.push(character);
            } else if !number.is_empty() {
                return Some(number);
            }
        }
        (!number.is_empty()).then_some(number)
    }

    /// Every number `source` writes into one shape, as `line: shape number`.
    fn numbers(source: &str, shape: &str, field: bool) -> Vec<String> {
        let mut found = Vec::new();
        let mut from = 0_usize;
        while let Some(offset) =
            source.get(from..).and_then(|rest| rest.find(shape))
        {
            let start = from.saturating_add(offset);
            let rest = source
                .get(start.saturating_add(shape.len())..)
                .unwrap_or("");
            let value = if field {
                field_value(rest)
            } else {
                first_argument(rest)
            };
            let line = source
                .get(..start)
                .map_or(1, |before| before.lines().count());
            found.extend(
                number_in(value)
                    .map(|number| format!("{line}: {shape} {number}")),
            );
            from = start.saturating_add(shape.len());
        }
        found
    }

    /// The kit and the screens that draw with it, so one guard covers both.
    fn roots() -> [PathBuf; 2] {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        [manifest.join("src"), manifest.join("../ui/src")]
    }

    #[test]
    fn every_border_and_corner_names_a_shared_token() {
        let mut found = Vec::new();
        for root in roots() {
            for file in sources(&root).expect("the UI sources are readable") {
                let name = file.to_string_lossy();
                if name.ends_with("theme/border.rs") {
                    continue;
                }
                let source =
                    fs::read_to_string(&file).expect("a source is readable");
                let hits = SHAPES
                    .iter()
                    .flat_map(|(shape, field)| numbers(&source, shape, *field))
                    .map(|hit| format!("{name}:{hit}"));
                found.extend(hits);
            }
        }
        assert!(
            found.is_empty(),
            "corners and borders take the shared tokens \
             (`Rounding`, `BORDER_WIDTH`, `Edge`), not numbers:\n{}",
            found.join("\n")
        );
    }

    #[test]
    fn rounding_steps_are_distinct_and_ordered() {
        let steps = [
            Rounding::Mark,
            Rounding::Chip,
            Rounding::Control,
            Rounding::Panel,
            Rounding::Sheet,
            Rounding::Stage,
            Rounding::Pill,
        ];
        let widths: Vec<f32> = steps.iter().map(|step| step.px()).collect();
        assert!(
            widths.windows(2).all(|pair| pair[0] < pair[1]),
            "the steps climb: {widths:?}"
        );
        let on_grid = steps.iter().take(6).all(|step| step.px() % 4.0 == 0.0);
        assert!(on_grid, "every step but the capsule sits on the 4 px grid");
        assert_eq!(Rounding::Pill.px(), 1000.0);
    }

    #[test]
    fn every_edge_draws_the_one_thickness() {
        let edges = [Edge::Top, Edge::Bottom, Edge::TopAndBottom];
        for edge in edges {
            let widths = edge.widths();
            assert!(
                widths
                    .iter()
                    .all(|width| *width == 0.0 || *width == BORDER_WIDTH),
                "{edge:?} draws {widths:?}"
            );
        }
        assert_eq!(Edge::None.widths(), [0.0; 4]);
    }
}
