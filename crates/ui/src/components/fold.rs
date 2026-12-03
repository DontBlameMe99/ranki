//! Deck rows that fold: the rows a deck holds travel into it and fade as it
//! closes. Both deck tables move them the same way.

use rune::{El, Spring, SpringPair, Transition};

/// Layout spring for a deck's rows moving as its subdecks open or close.
pub const MOTION: Spring = Spring::new(0.2, 0.0);
/// Presence spring for the rows a closing deck takes with it.
const EXIT_MOTION: Spring = Spring::new(0.16, 0.0);

fn under(path: &str, parent: &str) -> bool {
    path == parent
        || path
            .strip_prefix(parent)
            .is_some_and(|rest| rest.starts_with("::"))
}

/// How far each row travels toward the deck header above it when that deck
/// closes: the header's first row stays put, and each row below it travels one
/// more `step`. `rows` gives each row's deck path and whether the row holds a
/// deck of its own, which starts the chain its rows hang from.
pub fn offsets<'a>(
    rows: impl IntoIterator<Item = (&'a str, bool)>,
    step: f32,
) -> Vec<f32> {
    let mut headers: Vec<(usize, &str)> = Vec::new();
    let mut offsets = Vec::new();
    for (index, (path, header)) in rows.into_iter().enumerate() {
        while headers
            .last()
            .is_some_and(|(_, parent)| !under(path, parent))
        {
            headers.pop();
        }
        let steps = headers.last().map_or(0, |(start, _)| {
            index.saturating_sub(start.saturating_add(1))
        });
        let below = u16::try_from(steps).unwrap_or(u16::MAX);
        offsets.push(-(f32::from(below) * step));
        if header {
            headers.push((index, path));
        }
    }
    offsets
}

/// Folds `row` into its deck: it travels toward the header above it and fades
/// as the deck closes, and its own height changes glide on the fold's spring.
#[must_use]
pub fn row(element: El, offset: f32) -> El {
    element
        .transition(
            Transition::asymmetric(
                Transition::opacity(),
                Transition::offset(0.0, offset).combined(Transition::opacity()),
            )
            .springs(SpringPair::new(MOTION, EXIT_MOTION)),
        )
        .fold_glide(MOTION)
}

#[cfg(test)]
mod tests {
    use super::offsets;

    #[test]
    fn rows_below_a_header_travel_one_step_further_each() {
        let rows = [
            ("Top", true),
            ("Top::a", false),
            ("Top::b", false),
            ("Top::c", false),
        ];
        assert_eq!(offsets(rows, 10.0), [0.0, 0.0, -10.0, -20.0]);
    }

    #[test]
    fn a_row_hangs_from_the_header_nearest_above_it() {
        let rows = [
            ("Top", true),
            ("Top::Child", true),
            ("Top::Child", false),
            ("Top::Child", false),
            ("Zulu", true),
            ("Zulu::a", false),
        ];
        assert_eq!(
            offsets(rows, 10.0),
            [0.0, 0.0, 0.0, -10.0, 0.0, 0.0],
            "a nested header starts its own chain, and a deck beside it starts another"
        );
    }
}
