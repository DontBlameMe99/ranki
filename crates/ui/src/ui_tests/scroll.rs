//! A finger that holds a list still keeps its place while the list grows.
//!
//! Every list screen draws its rows through `Page` and `virtual_rows`, so rows
//! join and leave the page as it scrolls. A finger resting past the end of the
//! list must keep the content where it is when that happens: Rune rebases the
//! pan on the finger's held offset, and without that the next move applies the
//! whole stretched overscroll at once and the page jumps.

use rune::{GrowthSpec, Runtime, TouchPhase};

use crate::components::{self, look::kit};
use crate::theme::{Style, Theme, mocha};

const FRAME: f64 = 1.0 / 120.0;
const ROW_HEIGHT: f32 = 64.0;

/// A page of virtual rows, as every list screen builds one.
#[derive(Default)]
struct List {
    rows: usize,
}

fn view(list: &List, _cx: &mut rune::Cx<List>) -> rune::El {
    let theme = Theme::Dark;
    let page =
        components::Page::new(Style::new(mocha(), theme), "probe-scroll", true)
            .child(
                rune::col()
                    .key("probe-rows")
                    .w_full()
                    .growth(GrowthSpec::default())
                    .virtual_rows(
                        list.rows,
                        ROW_HEIGHT,
                        |_: &List, index| format!("probe-row-{index}").into(),
                        |_: &List, _| rune::el().w_full().h(ROW_HEIGHT),
                    ),
            );
    page.build(&kit(mocha(), theme))
}

fn row_top(rt: &Runtime<List>, key: &str) -> f32 {
    rt.elements()
        .iter()
        .find(|element| element.key.as_deref() == Some(key) && !element.exiting)
        .map_or(f32::INFINITY, |element| element.rect[1])
}

#[test]
fn a_held_overscroll_holds_its_place_when_rows_join() {
    let mut rt = Runtime::new(
        List { rows: 40 },
        view,
        (390.0, 844.0),
        rune::Env::new(true, 1.0),
    );
    rt.set_touch_controls(true);
    rt.frame(0.0);
    rt.update(|_, tx| tx.scroll_to_instant("probe-scroll", 0.0, 99_999.0));
    rt.frame(FRAME);

    let anchor = "probe-row-38";
    let end = row_top(&rt, anchor);

    // A finger drags past the end: the page stretches into its bottom overscroll.
    rt.touch(1, TouchPhase::Started, 195.0, 500.0, 1.0);
    rt.touch(1, TouchPhase::Moved, 195.0, 470.0, 1.02);
    rt.frame(FRAME);
    let held = row_top(&rt, anchor);
    assert!(
        held < end - 5.0,
        "the finger stretches the end: {end:.1} to {held:.1}"
    );

    // Rows join below the finger, so the page's bounds grow under it.
    rt.update(|list, _| list.rows += 10);
    rt.frame(0.0);
    let joined = row_top(&rt, anchor);
    assert!(
        (joined - held).abs() < 1.0,
        "rows joining leave the held content alone: {held:.1} to {joined:.1}"
    );

    // Two points of finger move the content two points, not the whole stretch.
    rt.touch(1, TouchPhase::Moved, 195.0, 468.0, 1.04);
    rt.frame(FRAME);
    let moved = row_top(&rt, anchor);
    assert!(
        (moved - joined).abs() < 4.0,
        "a 2 pt move moves the held page 2 pt, not the stretched overscroll: \
         {joined:.1} to {moved:.1}"
    );
}
