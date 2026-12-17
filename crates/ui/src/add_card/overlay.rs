pub(super) const WIDTH: f32 = 300.0;

#[derive(Clone, Copy)]
pub(super) struct PlacementBounds {
    pub(super) window_width: f32,
    pub(super) bottom: f32,
}

pub(super) fn place(
    anchor: [f32; 4],
    height: f32,
    bounds: PlacementBounds,
) -> (f32, f32) {
    let [x, y, _width, h] = anchor;
    let left = x.min(bounds.window_width - WIDTH).max(0.0);
    let below = y + h;
    let top = if below + height <= bounds.bottom {
        below
    } else {
        (y - height).max(0.0)
    };
    (left, top)
}
