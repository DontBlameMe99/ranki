use ranki_motion::animations as motion;
use rune::{El, Transition};

fn under(path: &str, parent: &str) -> bool {
    path == parent
        || path
            .strip_prefix(parent)
            .is_some_and(|rest| rest.starts_with("::"))
}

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

#[must_use]
pub fn row(element: El, offset: f32, animations: bool) -> El {
    motion().fold.apply(
        element.transition(
            Transition::offset(0.0, offset).combined(Transition::opacity()),
        ),
        animations,
    )
}
