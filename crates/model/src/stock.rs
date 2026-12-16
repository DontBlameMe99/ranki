use crate::CardTemplate;
use crate::NoteKind;
use crate::NoteModel;

pub const ORIGINAL_STOCK_KIND_BASIC: i32 = 1;
pub const ORIGINAL_STOCK_KIND_BASIC_AND_REVERSED: i32 = 2;
pub const ORIGINAL_STOCK_KIND_BASIC_OPTIONAL_REVERSED: i32 = 3;
pub const ORIGINAL_STOCK_KIND_BASIC_TYPING: i32 = 4;
pub const ORIGINAL_STOCK_KIND_CLOZE: i32 = 5;
pub const ORIGINAL_STOCK_KIND_IMAGE_OCCLUSION: i32 = 6;

pub const NORMAL_CSS: &str = ".card {\n    font-family: arial;\n    font-size: 20px;\n    line-height: 1.5;\n    text-align: center;\n    color: black;\n    background-color: white;\n}\n";
pub const STOCK_LATEX_PRE: &str = "\\documentclass[12pt]{article}\n\\special{papersize=3in,5in}\n\\usepackage[utf8]{inputenc}\n\\usepackage{amssymb,amsmath}\n\\pagestyle{empty}\n\\setlength{\\parindent}{0in}\n\\begin{document}\n";
pub const STOCK_LATEX_POST: &str = "\\end{document}";
const CLOZE_CSS: &str = ".cloze {\n    font-weight: bold;\n    color: blue;\n}\n.nightMode .cloze {\n    color: lightblue;\n}\n";
const IMAGE_OCCLUSION_CSS: &str = "#image-occlusion-canvas {\n    --inactive-shape-color: #ffeba2;\n    --active-shape-color: #ff8e8e;\n    --inactive-shape-border: 1px #212121;\n    --active-shape-border: 1px #212121;\n    --highlight-shape-color: #ff8e8e00;\n    --highlight-shape-border: 1px #ff8e8e;\n}\n\n.card {\n    font-family: arial;\n    font-size: 20px;\n    text-align: center;\n    color: black;\n    background-color: white;\n}\n";
const IMAGE_OCCLUSION_QFMT: &str = "{{#Header}}<div>{{Header}}</div>{{/Header}}\n<div style=\"display: none\">{{cloze:Occlusion}}</div>\n<div id=\"err\"></div>\n<div id=\"image-occlusion-container\">\n    {{Image}}\n    <canvas id=\"image-occlusion-canvas\"></canvas>\n</div>\n<script>\ntry {\n    anki.imageOcclusion.setup();\n} catch (exc) {\n    document.getElementById(\"err\").innerHTML = `Error loading image occlusion. Is your Anki version up to date?<br><br>${exc}`;\n}\n</script>\n";
const IMAGE_OCCLUSION_AFMT: &str = "{{#Header}}<div>{{Header}}</div>{{/Header}}\n<div style=\"display: none\">{{cloze:Occlusion}}</div>\n<div id=\"err\"></div>\n<div id=\"image-occlusion-container\">\n    {{Image}}\n    <canvas id=\"image-occlusion-canvas\"></canvas>\n</div>\n<script>\ntry {\n    anki.imageOcclusion.setup();\n} catch (exc) {\n    document.getElementById(\"err\").innerHTML = `Error loading image occlusion. Is your Anki version up to date?<br><br>${exc}`;\n}\n</script>\n\n<div><button id=\"toggle\">Toggle Masks</button></div>\n{{#Back Extra}}<div>{{Back Extra}}</div>{{/Back Extra}}\n";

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
    pub const ALL: [Self; 6] = [
        Self::Basic,
        Self::BasicAndReversed,
        Self::BasicOptionalReversed,
        Self::BasicTyping,
        Self::Cloze,
        Self::ImageOcclusion,
    ];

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

    #[must_use]
    pub fn from_exact_name(name: &str) -> Option<Self> {
        let base = name.trim();
        Self::ALL
            .into_iter()
            .find(|kind| kind.name().eq_ignore_ascii_case(base))
    }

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
        "{{Front}}\n\n<hr id=answer>\n\n{{type:Back}}",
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

#[must_use]
pub fn stock_models() -> Vec<NoteModel> {
    StockModelKind::ALL.map(StockModelKind::definition).to_vec()
}

#[cfg(test)]
mod tests {
    use super::StockModelKind;

    #[test]
    fn typing_answer_uses_front_not_front_side() {
        let model = StockModelKind::BasicTyping.definition();
        assert_eq!(model.templates.len(), 1);
        assert_eq!(
            model.templates[0].question_format,
            "{{Front}}\n\n{{type:Back}}"
        );
        assert_eq!(
            model.templates[0].answer_format,
            "{{Front}}\n\n<hr id=answer>\n\n{{type:Back}}"
        );
    }

    #[test]
    fn stock_css_and_latex_match_anki_builtins() {
        assert_eq!(
            StockModelKind::Basic.definition().css,
            ".card {\n    font-family: arial;\n    font-size: 20px;\n    line-height: 1.5;\n    text-align: center;\n    color: black;\n    background-color: white;\n}\n"
        );
        assert_eq!(
            StockModelKind::Cloze.definition().css,
            ".card {\n    font-family: arial;\n    font-size: 20px;\n    line-height: 1.5;\n    text-align: center;\n    color: black;\n    background-color: white;\n}\n.cloze {\n    font-weight: bold;\n    color: blue;\n}\n.nightMode .cloze {\n    color: lightblue;\n}\n"
        );
        assert_eq!(
            super::STOCK_LATEX_PRE,
            "\\documentclass[12pt]{article}\n\\special{papersize=3in,5in}\n\\usepackage[utf8]{inputenc}\n\\usepackage{amssymb,amsmath}\n\\pagestyle{empty}\n\\setlength{\\parindent}{0in}\n\\begin{document}\n"
        );
        assert_eq!(super::STOCK_LATEX_POST, "\\end{document}");
    }

    #[test]
    fn image_occlusion_templates_match_anki_builtin() {
        let model = StockModelKind::ImageOcclusion.definition();
        assert_eq!(model.templates.len(), 1);
        assert_eq!(
            model.templates[0].question_format,
            "{{#Header}}<div>{{Header}}</div>{{/Header}}\n<div style=\"display: none\">{{cloze:Occlusion}}</div>\n<div id=\"err\"></div>\n<div id=\"image-occlusion-container\">\n    {{Image}}\n    <canvas id=\"image-occlusion-canvas\"></canvas>\n</div>\n<script>\ntry {\n    anki.imageOcclusion.setup();\n} catch (exc) {\n    document.getElementById(\"err\").innerHTML = `Error loading image occlusion. Is your Anki version up to date?<br><br>${exc}`;\n}\n</script>\n"
        );
        assert_eq!(
            model.templates[0].answer_format,
            "{{#Header}}<div>{{Header}}</div>{{/Header}}\n<div style=\"display: none\">{{cloze:Occlusion}}</div>\n<div id=\"err\"></div>\n<div id=\"image-occlusion-container\">\n    {{Image}}\n    <canvas id=\"image-occlusion-canvas\"></canvas>\n</div>\n<script>\ntry {\n    anki.imageOcclusion.setup();\n} catch (exc) {\n    document.getElementById(\"err\").innerHTML = `Error loading image occlusion. Is your Anki version up to date?<br><br>${exc}`;\n}\n</script>\n\n<div><button id=\"toggle\">Toggle Masks</button></div>\n{{#Back Extra}}<div>{{Back Extra}}</div>{{/Back Extra}}\n"
        );
    }
}
