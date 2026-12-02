//! Note-type names every screen shows, in place of the stored names.

use ranki_model::{NoteModel, StockModelKind};

/// The type a model reads as: the stock kind it was written with, its name's
/// base when Anki renamed a duplicate, or nothing for a custom one.
pub fn shown_kind(model: &NoteModel) -> Option<StockModelKind> {
    duplicate_base(&model.name).or_else(|| StockModelKind::of(model))
}

/// The name a screen shows for a model: the stock name, or the model's own.
pub fn label(model: &NoteModel) -> String {
    shown_kind(model)
        .map_or_else(|| model.name.clone(), |kind| short_name(kind).to_owned())
}

/// Short name for a stock type.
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

/// Stock type an imported duplicate stands for. Anki renames a stock note type
/// with a trailing underscore when another note type already uses that name.
pub fn duplicate_base(name: &str) -> Option<StockModelKind> {
    let trimmed = name.trim();
    let base = trimmed.trim_end_matches('_');
    if base == trimmed {
        return None;
    }
    StockModelKind::from_name(base)
}

#[cfg(test)]
mod tests {
    use super::{label, shown_kind};
    use ranki_model::StockModelKind;

    #[test]
    fn a_renamed_stock_type_reads_as_its_stock_name() {
        let typing = StockModelKind::BasicTyping.definition();
        assert_eq!(shown_kind(&typing), Some(StockModelKind::BasicTyping));
        let mut renamed = StockModelKind::Cloze.definition();
        renamed.name = String::from("Meine Karten");
        assert_eq!(shown_kind(&renamed), Some(StockModelKind::Cloze));
    }

    #[test]
    fn an_imported_duplicate_reads_as_the_stock_name() {
        let mut duplicate = StockModelKind::Basic.definition();
        duplicate.name = String::from("Basic_");
        duplicate.original_stock_kind = None;
        assert_eq!(shown_kind(&duplicate), Some(StockModelKind::Basic));
        assert_eq!(label(&duplicate), "Basic");
    }

    #[test]
    fn a_custom_type_keeps_its_own_name() {
        let mut custom = StockModelKind::Basic.definition();
        custom.name = String::from("Vocab");
        custom.original_stock_kind = None;
        assert_eq!(label(&custom), "Vocab");
    }
}
