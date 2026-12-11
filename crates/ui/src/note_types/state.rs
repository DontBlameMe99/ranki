//! Note types screen state: the selected type and the draft the editor holds.

use std::collections::{BTreeSet, HashMap};

use ranki_model::{CardTemplate, Id, NoteKind, NoteModel, StockModelKind};
use rune::{PointerPress, TextEdit};

use crate::selection::Selection;

/// Shape a new note type starts from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shape {
    /// Two fields and one card, as the Basic stock type has.
    #[default]
    Basic,
    /// One field and one cloze card.
    Cloze,
}

impl Shape {
    /// The stock definition the shape starts from.
    #[must_use]
    pub fn definition(self) -> NoteModel {
        match self {
            Self::Basic => StockModelKind::Basic.definition(),
            Self::Cloze => StockModelKind::Cloze.definition(),
        }
    }

    /// The word the dialog's choice control shows for this shape.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Basic => "Basic",
            Self::Cloze => "Cloze",
        }
    }

    /// What the shape starts with, spelled out under the choice control.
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

    /// Position of the shape in the dialog's choice control.
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Basic => 0,
            Self::Cloze => 1,
        }
    }

    /// The shape a choice control's position stands for.
    #[must_use]
    pub const fn at(index: usize) -> Self {
        match index {
            1 => Self::Cloze,
            _ => Self::Basic,
        }
    }
}

/// The new-note-type dialog, open while it is `Some`.
#[derive(Default)]
pub struct Create {
    pub name: TextEdit,
    pub shape: Shape,
    pub error: Option<String>,
}

/// One card template as the editor holds it.
pub struct Template {
    pub name: TextEdit,
    pub front: TextEdit,
    pub back: TextEdit,
    /// The stored ordinal this template came from, or `None` for a new one.
    /// The ordinal is what its cards belong to, so it follows the template
    /// through a removal and never the row it lands on.
    pub ord: Option<u16>,
}

/// The editor's copy of one stored note type.
///
/// The stored model is kept whole and the draft edits sit beside it, so a save
/// hands a full [`NoteModel`] back to the store.
pub struct Draft {
    base: NoteModel,
    pub name: TextEdit,
    pub fields: Vec<TextEdit>,
    pub templates: Vec<Template>,
    pub css: TextEdit,
}

impl Draft {
    /// Copies a stored note type into an editable draft.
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

    /// The stored id the draft edits.
    #[must_use]
    pub const fn id(&self) -> Id {
        self.base.id
    }

    /// True for a field the stored type marks as required, which its cards
    /// read: the cloze field, or an image occlusion column.
    #[must_use]
    pub fn field_is_required(&self, index: usize) -> bool {
        self.base.field_tags.get(index).is_some_and(Option::is_some)
    }

    /// True for a cloze type, which has its one card template.
    #[must_use]
    pub const fn is_cloze(&self) -> bool {
        matches!(self.base.kind, NoteKind::Cloze)
    }

    /// The model a save writes: the stored type with the draft's edits applied.
    ///
    /// Field tags, ordinals, and the sort field follow the stored type where
    /// the edit keeps that field or template, so a rename costs nothing and a
    /// removed field takes its tag with it.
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
        // Preserved generation requirements describe the stored fields
        // and templates. When either changes, they no longer match, so
        // generation falls back to the template guards until the type is
        // rewritten with fresh requirements.
        if model.fields != self.base.fields
            || model.templates != self.base.templates
        {
            model.raw_json = model.raw_json.as_deref().and_then(strip_req);
        }
        model
    }
}

/// The raw model JSON with its preserved requirements removed.
fn strip_req(raw: &str) -> Option<String> {
    let mut entry: serde_json::Value = serde_json::from_str(raw).ok()?;
    entry.as_object_mut()?.remove("req");
    serde_json::to_string(&entry).ok()
}
/// Field tag slots for an edited field list: the stored ones that are kept.
fn tag_slots(stored: &[Option<u32>], count: usize) -> Vec<Option<u32>> {
    (0..count)
        .map(|index| stored.get(index).copied().flatten())
        .collect()
}

/// Card ordinals for an edited template list: a template the draft keeps keeps
/// its ordinal, and a new one takes the next free number.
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

/// A right-click on a stored type: the type its menu acts on, and the point
/// the menu opens at.
#[derive(Clone, Copy)]
pub struct Menu {
    pub id: Id,
    pub at: PointerPress,
}

/// Everything the note types screen draws.
#[derive(Default)]
pub struct State {
    /// The types the list highlights. The anchor is the one the editor shows,
    /// and a Ctrl or Shift click grows the rest into the set the row menu acts
    /// on.
    pub selection: Selection<Id>,
    pub draft: Option<Draft>,
    /// How many notes each stored type has, by id. A type with no notes is
    /// left out of the store's list.
    pub notes: HashMap<Id, usize>,
    /// The menu a right-click on a list row opened.
    pub menu: Option<Menu>,
    /// Why the last save was refused, shown inside the screen.
    pub error: Option<String>,
    pub create: Option<Create>,
    /// A scratch editor the view's field accessors return when a stale frame
    /// still asks for one after the draft went away.
    pub fallback: TextEdit,
    /// Bumped whenever the stored types are read again, so the list tells its
    /// virtual rows the keys are the ones of the last commit.
    pub revision: u64,
}

impl State {
    /// Adopts the shape the dialog's choice control picked.
    #[expect(
        clippy::missing_const_for_fn,
        reason = "clippy misses the mutable borrow the setter needs"
    )]
    pub fn set_shape(&mut self, index: usize) {
        if let Some(create) = self.create.as_mut() {
            create.shape = Shape::at(index);
        }
    }

    /// The draft editor `pick` names, or the scratch one when a stale frame
    /// still asks for a field after the draft went away.
    pub fn edit<F>(&mut self, pick: F) -> &mut TextEdit
    where
        F: FnOnce(&mut Draft) -> Option<&mut TextEdit>,
    {
        match self.draft.as_mut().and_then(pick) {
            Some(edit) => edit,
            None => &mut self.fallback,
        }
    }

    /// The create dialog's name editor, or the scratch one when it is shut.
    pub fn edit_create(&mut self) -> &mut TextEdit {
        match self.create.as_mut().map(|create| &mut create.name) {
            Some(name) => name,
            None => &mut self.fallback,
        }
    }
}
