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

#[cfg(test)]
mod tests {
    use super::{short_name, shown_kind};
    use ranki_model::StockModelKind;

    #[test]
    fn a_renamed_stock_type_still_reads_as_its_stock_kind() {
        let typing = StockModelKind::BasicTyping.definition();
        assert_eq!(shown_kind(&typing), Some(StockModelKind::BasicTyping));
        let mut renamed = StockModelKind::Cloze.definition();
        renamed.name = String::from("Meine Karten");
        assert_eq!(shown_kind(&renamed), Some(StockModelKind::Cloze));
    }

    #[test]
    fn a_custom_type_reads_as_nothing() {
        let mut custom = StockModelKind::Basic.definition();
        custom.name = String::from("Vocab");
        custom.original_stock_kind = None;
        assert_eq!(shown_kind(&custom), None);
    }

    #[test]
    fn stock_short_names_stay_short() {
        assert_eq!(
            short_name(StockModelKind::BasicAndReversed),
            "Basic + reversed"
        );
    }
}
