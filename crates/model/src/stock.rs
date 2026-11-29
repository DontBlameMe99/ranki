//! Anki-compatible stock note types used by the CLI and storage.

use crate::CardTemplate;
use crate::NoteKind;
use crate::NoteModel;

/// Anki's `originalStockKind` value for Basic.
pub const ORIGINAL_STOCK_KIND_BASIC: i32 = 1;
/// Anki's `originalStockKind` value for Basic (and reversed card).
pub const ORIGINAL_STOCK_KIND_BASIC_AND_REVERSED: i32 = 2;
/// Anki's `originalStockKind` value for Basic (optional reversed card).
pub const ORIGINAL_STOCK_KIND_BASIC_OPTIONAL_REVERSED: i32 = 3;
/// Anki's `originalStockKind` value for Basic (type in the answer).
pub const ORIGINAL_STOCK_KIND_BASIC_TYPING: i32 = 4;
/// Anki's `originalStockKind` value for Cloze.
pub const ORIGINAL_STOCK_KIND_CLOZE: i32 = 5;
/// Anki's `originalStockKind` value for Image Occlusion.
pub const ORIGINAL_STOCK_KIND_IMAGE_OCCLUSION: i32 = 6;

const NORMAL_CSS: &str = ".card {\n    font-family: arial;\n    font-size: 20px;\n    text-align: center;\n    color: black;\n    background-color: white;\n}\n";
const CLOZE_CSS: &str = ".cloze {\n    font-weight: bold;\n    color: blue;\n}\n.nightMode .cloze {\n    color: lightblue;\n}\n";
const IMAGE_OCCLUSION_CSS: &str = "#image-occlusion-canvas {\n    --inactive-shape-color: #ffeba2;\n    --active-shape-color: #ff8e8e;\n    --inactive-shape-border: 1px #212121;\n    --active-shape-border: 1px #212121;\n    --highlight-shape-color: #ff8e8e00;\n    --highlight-shape-border: 1px #ff8e8e;\n}\n\n.card {\n    font-family: arial;\n    font-size: 20px;\n    text-align: center;\n    color: black;\n    background-color: white;\n}\n";
const IMAGE_OCCLUSION_QFMT: &str = "{{#Header}}<div>{{Header}}</div>{{/Header}}\n<div style=\"display: none\">{{cloze:Occlusion}}</div>\n<div id=\"err\"></div>\n<div id=\"image-occlusion-container\">\n    {{Image}}\n    <canvas id=\"image-occlusion-canvas\"></canvas>\n</div>\n<script>\ntry { anki.imageOcclusion.setup(); }\ncatch (exc) { document.getElementById(\"err\").innerHTML = `<error><br><br>${exc}`; }\n</script>\n";
const IMAGE_OCCLUSION_AFMT: &str = "{{#Header}}<div>{{Header}}</div>{{/Header}}\n<div style=\"display: none\">{{cloze:Occlusion}}</div>\n<div id=\"err\"></div>\n<div id=\"image-occlusion-container\">\n    {{Image}}\n    <canvas id=\"image-occlusion-canvas\"></canvas>\n</div>\n<script>\ntry { anki.imageOcclusion.setup(); }\ncatch (exc) { document.getElementById(\"err\").innerHTML = `<error><br><br>${exc}`; }\n</script>\n\n<div><button id=\"toggle\">Toggle masks</button></div>\n{{#Back Extra}}<div>{{Back Extra}}</div>{{/Back Extra}}\n";

/// Stock note types Ranki can install into a collection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StockModelKind {
    Basic,
    BasicAndReversed,
    BasicOptionalReversed,
    BasicTyping,
    Cloze,
    ImageOcclusion,
}

impl StockModelKind {
    /// Every stock type, in Anki's new-collection order.
    pub const ALL: [Self; 6] = [
        Self::Basic,
        Self::BasicAndReversed,
        Self::BasicOptionalReversed,
        Self::BasicTyping,
        Self::Cloze,
        Self::ImageOcclusion,
    ];

    /// Name the stock type is installed under.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Basic => "Basic",
            Self::BasicAndReversed => "Basic (and reversed card)",
            Self::BasicOptionalReversed => "Basic (optional reversed card)",
            Self::BasicTyping => "Basic (type in the answer)",
            Self::Cloze => "Cloze",
            Self::ImageOcclusion => "Image Occlusion",
        }
    }

    /// Stock kind for a note type name, including genanki-suffixed names.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        let lower = name.trim().to_ascii_lowercase();
        let base = lower
            .strip_suffix("(genanki)")
            .unwrap_or(lower.as_str())
            .trim();
        Self::ALL
            .into_iter()
            .find(|kind| kind.name().eq_ignore_ascii_case(base))
    }

    /// Stock kind of a stored model. Names take priority because imported
    /// decks can set `originalStockKind` inconsistently.
    #[must_use]
    pub fn of(model: &NoteModel) -> Option<Self> {
        if let Some(kind) = Self::from_name(&model.name) {
            return Some(kind);
        }
        match model.original_stock_kind {
            Some(ORIGINAL_STOCK_KIND_BASIC) => Some(Self::Basic),
            Some(ORIGINAL_STOCK_KIND_BASIC_AND_REVERSED) => {
                Some(Self::BasicAndReversed)
            }
            Some(ORIGINAL_STOCK_KIND_BASIC_OPTIONAL_REVERSED) => {
                Some(Self::BasicOptionalReversed)
            }
            Some(ORIGINAL_STOCK_KIND_BASIC_TYPING) => Some(Self::BasicTyping),
            Some(ORIGINAL_STOCK_KIND_CLOZE) => Some(Self::Cloze),
            Some(ORIGINAL_STOCK_KIND_IMAGE_OCCLUSION) => {
                Some(Self::ImageOcclusion)
            }
            _ => None,
        }
    }

    /// Definition installed into a collection. The id is a placeholder.
    #[must_use]
    pub fn definition(self) -> NoteModel {
        match self {
            Self::Basic => basic(),
            Self::BasicAndReversed => basic_and_reversed(),
            Self::BasicOptionalReversed => basic_optional_reversed(),
            Self::BasicTyping => basic_typing(),
            Self::Cloze => cloze(),
            Self::ImageOcclusion => image_occlusion(),
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "the four template fields belong together"
)]
fn template(
    ord: u16,
    name: &str,
    question: &str,
    answer: &str,
) -> CardTemplate {
    CardTemplate {
        name: name.to_owned(),
        question_format: question.to_owned(),
        answer_format: answer.to_owned(),
        ord,
    }
}

fn basic() -> NoteModel {
    NoteModel {
        id: 0,
        name: "Basic".to_owned(),
        fields: vec!["Front".to_owned(), "Back".to_owned()],
        templates: vec![template(
            0,
            "Card 1",
            "{{Front}}",
            "{{FrontSide}}\n\n<hr id=answer>\n\n{{Back}}",
        )],
        css: NORMAL_CSS.to_owned(),
        sort_field_index: 0,
        kind: NoteKind::Normal,
        original_stock_kind: Some(ORIGINAL_STOCK_KIND_BASIC),
        field_tags: vec![None, None],
        template_ordinals: vec![0],
        raw_config: None,
        raw_json: None,
    }
}

fn basic_and_reversed() -> NoteModel {
    let mut reversed = basic();
    "Basic (and reversed card)".clone_into(&mut reversed.name);
    reversed.original_stock_kind = Some(ORIGINAL_STOCK_KIND_BASIC_AND_REVERSED);
    reversed.templates.push(template(
        1,
        "Card 2",
        "{{Back}}",
        "{{FrontSide}}\n\n<hr id=answer>\n\n{{Front}}",
    ));
    reversed.template_ordinals.push(1);
    reversed
}

fn basic_optional_reversed() -> NoteModel {
    let mut model = basic();
    model.name = String::from("Basic (optional reversed card)");
    model.original_stock_kind =
        Some(ORIGINAL_STOCK_KIND_BASIC_OPTIONAL_REVERSED);
    model.fields.push(String::from("Add Reverse"));
    model.field_tags.push(None);
    model.templates.push(template(
        1,
        "Card 2",
        "{{#Add Reverse}}{{Back}}{{/Add Reverse}}",
        "{{FrontSide}}\n\n<hr id=answer>\n\n{{Front}}",
    ));
    model.template_ordinals.push(1);
    model
}

fn basic_typing() -> NoteModel {
    let mut model = basic();
    model.name = String::from("Basic (type in the answer)");
    model.original_stock_kind = Some(ORIGINAL_STOCK_KIND_BASIC_TYPING);
    model.templates.clear();
    model.templates.push(template(
        0,
        "Card 1",
        "{{Front}}\n\n{{type:Back}}",
        "{{FrontSide}}\n\n<hr id=answer>\n\n{{type:Back}}",
    ));
    model
}

fn cloze() -> NoteModel {
    NoteModel {
        id: 0,
        name: "Cloze".to_owned(),
        fields: vec!["Text".to_owned(), "Back Extra".to_owned()],
        templates: vec![template(
            0,
            "Cloze",
            "{{cloze:Text}}",
            "{{cloze:Text}}<br>\n{{Back Extra}}",
        )],
        css: format!("{NORMAL_CSS}{CLOZE_CSS}"),
        sort_field_index: 0,
        kind: NoteKind::Cloze,
        original_stock_kind: Some(ORIGINAL_STOCK_KIND_CLOZE),
        field_tags: vec![Some(0), Some(1)],
        template_ordinals: vec![0],
        raw_config: None,
        raw_json: None,
    }
}

fn image_occlusion() -> NoteModel {
    NoteModel {
        id: 0,
        name: "Image Occlusion".to_owned(),
        fields: vec![
            "Occlusion".to_owned(),
            "Image".to_owned(),
            "Header".to_owned(),
            "Back Extra".to_owned(),
            "Comments".to_owned(),
        ],
        templates: vec![template(
            0,
            "Image Occlusion",
            IMAGE_OCCLUSION_QFMT,
            IMAGE_OCCLUSION_AFMT,
        )],
        css: IMAGE_OCCLUSION_CSS.to_owned(),
        sort_field_index: 0,
        kind: NoteKind::Cloze,
        original_stock_kind: Some(ORIGINAL_STOCK_KIND_IMAGE_OCCLUSION),
        field_tags: vec![Some(0), Some(1), Some(2), Some(3), Some(4)],
        template_ordinals: vec![0],
        raw_config: None,
        raw_json: None,
    }
}

/// Stock note types available to Ranki, with placeholder ids.
///
/// Ids are assigned by the collection when a stock type is installed.
#[must_use]
pub fn stock_models() -> Vec<NoteModel> {
    StockModelKind::ALL.map(StockModelKind::definition).to_vec()
}

#[cfg(test)]
mod tests {
    use super::StockModelKind;
    use super::stock_models;
    use super::{
        ORIGINAL_STOCK_KIND_BASIC, ORIGINAL_STOCK_KIND_BASIC_OPTIONAL_REVERSED,
        ORIGINAL_STOCK_KIND_BASIC_TYPING, ORIGINAL_STOCK_KIND_IMAGE_OCCLUSION,
    };
    use crate::NoteKind;

    #[test]
    fn stock_models_match_anki_templates_and_ordinals() {
        let models = stock_models();
        assert_eq!(models.len(), 6);
        assert_eq!(models[0].templates.len(), 1);
        assert_eq!(models[1].templates.len(), 2);
        assert_eq!(
            models[1]
                .templates
                .iter()
                .map(|item| item.ord)
                .collect::<Vec<_>>(),
            [0, 1]
        );
        assert_eq!(models[2].fields, ["Front", "Back", "Add Reverse"]);
        assert_eq!(models[2].templates.len(), 2);
        assert_eq!(models[2].template_ordinals, [0, 1]);
        assert_eq!(
            models[2].original_stock_kind,
            Some(ORIGINAL_STOCK_KIND_BASIC_OPTIONAL_REVERSED)
        );
        assert!(
            models[2].templates[1]
                .question_format
                .contains("{{#Add Reverse}}")
        );
        assert!(models[2].templates[1].answer_format.contains("{{Front}}"));
        assert_eq!(models[3].fields, ["Front", "Back"]);
        assert_eq!(
            models[3].original_stock_kind,
            Some(ORIGINAL_STOCK_KIND_BASIC_TYPING)
        );
        assert!(
            models[3].templates[0]
                .answer_format
                .contains("{{type:Back}}")
        );
        assert_eq!(models[4].kind, NoteKind::Cloze);
        assert_eq!(models[4].field_tags, [Some(0), Some(1)]);
        assert_eq!(
            models[5].original_stock_kind,
            Some(ORIGINAL_STOCK_KIND_IMAGE_OCCLUSION)
        );
        assert_eq!(models[5].field_tags.len(), 5);
        assert!(
            models[5].templates[0]
                .question_format
                .contains("{{cloze:Occlusion}}")
        );
    }

    #[test]
    fn optional_reversed_needs_the_add_reverse_field() {
        let model = StockModelKind::BasicOptionalReversed.definition();
        let plain = ["Front".to_owned(), "Back".to_owned(), String::new()];
        let reversed =
            ["Front".to_owned(), "Back".to_owned(), "yes".to_owned()];
        assert_eq!(model.card_ordinals(&plain), [0]);
        assert_eq!(model.card_ordinals(&reversed), [0, 1]);
    }

    #[test]
    fn partial_conditional_does_not_suppress_a_card() {
        let mut model = StockModelKind::Basic.definition();
        model.fields = vec!["Front".to_owned(), "Hint".to_owned()];
        if let Some(template) = model.templates.first_mut() {
            template.question_format =
                "{{Front}}{{#Hint}}{{Hint}}{{/Hint}}".to_owned();
        }
        assert_eq!(
            model.card_ordinals(&["Question".to_owned(), String::new()]),
            [0]
        );
    }

    #[test]
    fn stock_kinds_map_to_their_names_and_definitions() {
        for kind in StockModelKind::ALL {
            assert_eq!(StockModelKind::from_name(kind.name()), Some(kind));
            let definition = kind.definition();
            assert_eq!(definition.name, kind.name());
            assert_eq!(StockModelKind::of(&definition), Some(kind));
        }
        assert_eq!(
            StockModelKind::from_name("basic (AND reversed card)"),
            Some(StockModelKind::BasicAndReversed)
        );
        assert_eq!(
            StockModelKind::from_name("Basic (and reversed card) (genanki)"),
            Some(StockModelKind::BasicAndReversed)
        );
        assert_eq!(StockModelKind::from_name("Custom"), None);
        let mut genanki = StockModelKind::BasicAndReversed.definition();
        genanki.name = String::from("Basic (and reversed card) (genanki)");
        genanki.original_stock_kind = None;
        assert_eq!(
            StockModelKind::of(&genanki),
            Some(StockModelKind::BasicAndReversed)
        );
        let mut mislabeled = StockModelKind::BasicAndReversed.definition();
        mislabeled.original_stock_kind = Some(ORIGINAL_STOCK_KIND_BASIC);
        assert_eq!(
            StockModelKind::of(&mislabeled),
            Some(StockModelKind::BasicAndReversed)
        );
        let mut renamed = StockModelKind::Cloze.definition();
        renamed.name = String::from("Meine Karten");
        assert_eq!(StockModelKind::of(&renamed), Some(StockModelKind::Cloze));
    }
}
