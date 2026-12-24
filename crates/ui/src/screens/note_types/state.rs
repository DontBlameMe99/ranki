use std::collections::{BTreeSet, HashMap};

use ranki_model::{CardTemplate, Id, NoteKind, NoteModel, StockModelKind};
use rune::{PointerPress, TextEdit};

use crate::selection::Selection;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    #[default]
    Basic,
    Cloze,
}

impl Shape {
    #[must_use]
    pub fn definition(self) -> NoteModel {
        match self {
            Self::Basic => StockModelKind::Basic.definition(),
            Self::Cloze => StockModelKind::Cloze.definition(),
        }
    }

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Basic => "Basic",
            Self::Cloze => "Cloze",
        }
    }

    #[must_use]
    pub const fn caption(self) -> &'static str {
        match self {
            Self::Basic => {
                "Two fields, Front and Back, with one card that shows the back under the front."
            }
            Self::Cloze => {
                "One field, Text, with one card for each {{c1::blank}} in it."
            }
        }
    }

    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Basic => 0,
            Self::Cloze => 1,
        }
    }

    #[must_use]
    pub const fn at(index: usize) -> Self {
        match index {
            1 => Self::Cloze,
            _ => Self::Basic,
        }
    }
}

#[derive(Default)]
pub struct Create {
    pub name: TextEdit,
    pub shape: Shape,
    pub error: Option<String>,
}

pub struct Template {
    pub name: TextEdit,
    pub front: TextEdit,
    pub back: TextEdit,
    /// Stored ordinal; follows the template through removals, never the row it lands on.
    pub ord: Option<u16>,
}

pub struct Draft {
    base: NoteModel,
    pub name: TextEdit,
    pub fields: Vec<TextEdit>,
    pub templates: Vec<Template>,
    pub css: TextEdit,
}

impl Draft {
    #[must_use]
    pub fn load(model: &NoteModel) -> Self {
        Self {
            base: model.clone(),
            name: TextEdit::new(model.name.clone()),
            fields: model
                .fields
                .iter()
                .map(|field| TextEdit::new(field.clone()))
                .collect(),
            templates: model
                .templates
                .iter()
                .map(|template| Template {
                    name: TextEdit::new(template.name.clone()),
                    front: TextEdit::new(template.question_format.clone()),
                    back: TextEdit::new(template.answer_format.clone()),
                    ord: Some(template.ord),
                })
                .collect(),
            css: TextEdit::new(model.css.clone()),
        }
    }

    #[must_use]
    pub const fn id(&self) -> Id {
        self.base.id
    }

    #[must_use]
    pub fn display_name(&self) -> String {
        self.name.text.clone()
    }

    #[must_use]
    pub fn field_is_required(&self, index: usize) -> bool {
        self.base.field_tags.get(index).is_some_and(Option::is_some)
    }

    #[must_use]
    pub const fn is_cloze(&self) -> bool {
        matches!(self.base.kind, NoteKind::Cloze)
    }

    #[must_use]
    pub const fn fields_len(&self) -> usize {
        self.fields.len()
    }

    #[must_use]
    pub fn field(&self, index: usize) -> Option<&TextEdit> {
        self.fields.get(index)
    }

    pub fn field_mut(&mut self, index: usize) -> Option<&mut TextEdit> {
        self.fields.get_mut(index)
    }

    pub fn add_field(&mut self) {
        let name = format!("Field {}", self.fields.len().saturating_add(1));
        self.fields.push(TextEdit::new(name));
    }

    pub fn remove_field(&mut self, index: usize) {
        if self.fields.len() > 1 && index < self.fields.len() {
            let _ = self.fields.remove(index);
        }
    }

    #[must_use]
    pub const fn templates_len(&self) -> usize {
        self.templates.len()
    }

    #[must_use]
    pub fn template(&self, index: usize) -> Option<&Template> {
        self.templates.get(index)
    }

    pub fn template_name_mut(&mut self, index: usize) -> Option<&mut TextEdit> {
        self.templates
            .get_mut(index)
            .map(|template| &mut template.name)
    }

    pub fn template_front_mut(
        &mut self,
        index: usize,
    ) -> Option<&mut TextEdit> {
        self.templates
            .get_mut(index)
            .map(|template| &mut template.front)
    }

    pub fn template_back_mut(&mut self, index: usize) -> Option<&mut TextEdit> {
        self.templates
            .get_mut(index)
            .map(|template| &mut template.back)
    }

    pub fn add_template(&mut self) {
        if self.is_cloze() {
            return;
        }
        let (front, back) = self.template_formats();
        let name = format!("Card {}", self.templates.len().saturating_add(1));
        self.templates.push(Template {
            name: TextEdit::new(name),
            front: TextEdit::new(front),
            back: TextEdit::new(back),
            ord: None,
        });
    }

    pub fn remove_template(&mut self, index: usize) {
        if self.templates.len() > 1 && index < self.templates.len() {
            let _ = self.templates.remove(index);
        }
    }

    pub fn apply_ordinals(&mut self, ordinals: &[u16]) {
        for (template, ord) in
            self.templates.iter_mut().zip(ordinals.iter().copied())
        {
            template.ord = Some(ord);
        }
    }

    fn template_formats(&self) -> (String, String) {
        let field = |index: usize| {
            self.fields
                .get(index)
                .map(|field| field.text.trim().to_owned())
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| String::from("Front"))
        };
        let front = field(0);
        let back = field(self.fields.len().saturating_sub(1));
        (
            format!("{{{{{front}}}}}"),
            format!("{{{{FrontSide}}}}\n\n<hr id=answer>\n\n{{{{{back}}}}}"),
        )
    }

    #[must_use]
    pub fn model(&self) -> NoteModel {
        let mut model = self.base.clone();
        self.name.text.trim().clone_into(&mut model.name);
        model.fields = self
            .fields
            .iter()
            .map(|field| field.text.trim().to_owned())
            .collect();
        model.field_tags = tag_slots(&self.base.field_tags, model.fields.len());
        let last = u16::try_from(model.fields.len().saturating_sub(1))
            .unwrap_or(u16::MAX);
        model.sort_field_index = model.sort_field_index.min(last);
        let ordinals = ordinals(&self.templates);
        model.templates = self
            .templates
            .iter()
            .zip(ordinals.iter().copied())
            .map(|(template, ord)| CardTemplate {
                name: template.name.text.trim().to_owned(),
                question_format: template.front.text.clone(),
                answer_format: template.back.text.clone(),
                ord,
            })
            .collect();
        model.template_ordinals = ordinals;
        self.css.text.clone_into(&mut model.css);
        if model.fields != self.base.fields
            || model.templates != self.base.templates
        {
            model.raw_json = model.raw_json.as_deref().and_then(strip_req);
        }
        model
    }
}

fn strip_req(raw: &str) -> Option<String> {
    let mut entry: serde_json::Value = serde_json::from_str(raw).ok()?;
    entry.as_object_mut()?.remove("req");
    serde_json::to_string(&entry).ok()
}
fn tag_slots(stored: &[Option<u32>], count: usize) -> Vec<Option<u32>> {
    (0..count)
        .map(|index| stored.get(index).copied().flatten())
        .collect()
}

fn ordinals(templates: &[Template]) -> Vec<u16> {
    let mut used = BTreeSet::new();
    let mut ordinals = Vec::with_capacity(templates.len());
    for template in templates {
        let ordinal = match template.ord {
            Some(stored) if !used.contains(&stored) => stored,
            _ => free_ordinal(&mut used),
        };
        let _ = used.insert(ordinal);
        ordinals.push(ordinal);
    }
    ordinals
}

fn free_ordinal(used: &mut BTreeSet<u16>) -> u16 {
    let mut ordinal = 0;
    while used.contains(&ordinal) {
        ordinal = ordinal.saturating_add(1);
    }
    let _ = used.insert(ordinal);
    ordinal
}

#[derive(Clone, Copy)]
pub struct Menu {
    pub id: Id,
    pub at: PointerPress,
}

#[derive(Default)]
pub struct State {
    pub selection: Selection<Id>,
    pub draft: Option<Draft>,
    pub notes: HashMap<Id, usize>,
    pub menu: Option<Menu>,
    pub error: Option<String>,
    pub create: Option<Create>,
    pub fallback: TextEdit,
    pub revision: u64,
}

impl State {
    pub const fn set_shape(&mut self, index: usize) {
        if let Some(create) = self.create.as_mut() {
            create.shape = Shape::at(index);
        }
    }

    pub fn edit<F>(&mut self, pick: F) -> &mut TextEdit
    where
        F: FnOnce(&mut Draft) -> Option<&mut TextEdit>,
    {
        match self.draft.as_mut().and_then(pick) {
            Some(edit) => edit,
            None => &mut self.fallback,
        }
    }

    pub fn edit_create(&mut self) -> &mut TextEdit {
        match self.create.as_mut().map(|create| &mut create.name) {
            Some(name) => name,
            None => &mut self.fallback,
        }
    }
}
