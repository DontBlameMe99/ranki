//! Where the markup pickers open, anchored to the toolbar button that asks.

/// Width every markup picker opens at.
pub(super) const WIDTH: f32 = 300.0;

/// The left and top of a picker `height` tall under `anchor`, or above it when
/// the space below `bottom` cannot hold it. The bar sits low on a phone, so
/// the second case is the common one there.
#[expect(
    clippy::too_many_arguments,
    reason = "a picker's anchor, size, and the window it must fit"
)]
pub(super) fn place(
    anchor: [f32; 4],
    height: f32,
    window_width: f32,
    bottom: f32,
) -> (f32, f32) {
    let [x, y, _width, h] = anchor;
    let left = x.min(window_width - WIDTH).max(0.0);
    let below = y + h;
    let top = if below + height <= bottom {
        below
    } else {
        (y - height).max(0.0)
    };
    (left, top)
}
