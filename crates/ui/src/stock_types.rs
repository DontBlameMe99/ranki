//! Which stock behavior a stored note type reads as, for icons and help.

use ranki_model::{NoteModel, StockModelKind};

/// The stock kind a model behaves like, or nothing for a custom one.
pub fn shown_kind(model: &NoteModel) -> Option<StockModelKind> {
    StockModelKind::of(model)
}

/// Short name a stock kind shows as before the collection installs it.
pub const fn short_name(kind: StockModelKind) -> &'static str {
    match kind {
        StockModelKind::Basic => "Basic",
        StockModelKind::BasicAndReversed => "Basic + reversed",
        StockModelKind::BasicOptionalReversed => "Optional reversed",
        StockModelKind::BasicTyping => "Type the answer",
        StockModelKind::Cloze => "Cloze",
        StockModelKind::ImageOcclusion => "Image occlusion",
    }
}
