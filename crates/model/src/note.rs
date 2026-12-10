//! Note records, note types, and the card ordinals a note type generates.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::Id;
use crate::cloze::cloze_ordinals;
use crate::stock;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Note {
    pub id: Id,
    pub guid: String,
    pub model_id: Id,
    /// Seconds since epoch.
    pub modified: i64,
    pub usn: i32,
    pub tags: Vec<String>,
    pub fields: Vec<String>,
    pub sort_field: String,
    pub checksum: i32,
    pub flags: i32,
    pub data: String,
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize,
)]
pub enum NoteKind {
    #[default]
    Normal,
    Cloze,
}

impl NoteKind {
    const TABLE: &[(Self, i32)] = &[(Self::Normal, 0), (Self::Cloze, 1)];

    /// Anki's `type` value for the note kind.
    #[must_use]
    pub fn code(self) -> i32 {
        crate::code_of(Self::TABLE, self, 0)
    }

    /// Unknown values are treated as normal, matching Anki's tolerant readers.
    #[must_use]
    pub fn from_code(code: i32) -> Self {
        crate::enum_of(Self::TABLE, code, Self::Normal)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CardTemplate {
    pub name: String,
    pub question_format: String,
    pub answer_format: String,
    #[serde(default)]
    pub ord: u16,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteModel {
    pub id: Id,
    pub name: String,
    pub fields: Vec<String>,
    pub templates: Vec<CardTemplate>,
    pub css: String,
    #[serde(default)]
    pub sort_field_index: u16,
    #[serde(default)]
    pub kind: NoteKind,
    #[serde(default)]
    pub original_stock_kind: Option<i32>,
    #[serde(default)]
    pub field_tags: Vec<Option<u32>>,
    /// Ordinals parallel to `templates`; missing `ord` values use the position.
    #[serde(default)]
    pub template_ordinals: Vec<u16>,
    /// Raw schema-18 protobuf config kept for export round trips.
    #[serde(default)]
    pub raw_config: Option<Vec<u8>>,
    /// Full schema-11 model JSON, kept so unknown keys and field or template
    /// settings survive a read/write round trip.
    #[serde(default)]
    pub raw_json: Option<String>,
}

impl NoteModel {
    /// True for cloze note types, including Image Occlusion.
    #[must_use]
    pub const fn is_cloze(&self) -> bool {
        matches!(self.kind, NoteKind::Cloze)
    }

    /// True when Anki's original stock kind identifies Image Occlusion.
    #[must_use]
    pub fn is_image_occlusion(&self) -> bool {
        self.original_stock_kind
            == Some(stock::ORIGINAL_STOCK_KIND_IMAGE_OCCLUSION)
    }

    /// Finds the template for a card ordinal.
    ///
    /// Cloze note types use their first template for every ordinal. Older
    /// models without ordinals fall back to the template position.
    #[must_use]
    pub fn template_for(&self, ordinal: u16) -> Option<&CardTemplate> {
        if self.is_cloze() {
            return self.templates.first();
        }
        self.templates
            .iter()
            .find(|template| template.ord == ordinal)
            .or_else(|| self.templates.get(usize::from(ordinal)))
    }

    /// Ordinals of the cards Anki generates for a note with these fields.
    #[must_use]
    pub fn card_ordinals(&self, fields: &[String]) -> Vec<u16> {
        if self.is_cloze() {
            return cloze_ordinals(fields).into_iter().collect();
        }
        let mut used = BTreeSet::new();
        let mut ordinals = self
            .templates
            .iter()
            .enumerate()
            .map(|(position, template)| {
                let declared = self
                    .template_ordinals
                    .get(position)
                    .copied()
                    .unwrap_or(template.ord);
                (template, unique_ordinal(declared, position, &mut used))
            })
            .filter(|(template, _)| {
                self.template_has_required_fields(template, fields)
            })
            .map(|(_, ordinal)| ordinal)
            .collect::<Vec<_>>();
        ordinals.sort_unstable();
        ordinals
    }

    #[expect(
        clippy::excessive_nesting,
        reason = "template guards are parsed in one pass"
    )]
    /// True when every field guarded by `{{#Field}}` in a template has content.
    ///
    /// Anki uses these guards in the optional reversed stock type to skip the
    /// reverse card until `Add Reverse` is filled.
    fn template_has_required_fields(
        &self,
        template: &CardTemplate,
        fields: &[String],
    ) -> bool {
        let format = template.question_format.trim();
        for part in format.split("{{#").skip(1) {
            let Some(end) = part.find("}}") else {
                continue;
            };
            let Some(name) = part.get(..end).map(str::trim) else {
                continue;
            };
            if name.is_empty() {
                continue;
            }
            let close = format!("{{{{/{name}}}}}");
            if format.starts_with(&format!("{{{{#{name}}}}}"))
                && format.ends_with(&close)
                && !self.field_filled(name, fields)
            {
                return false;
            }
        }
        true
    }

    fn field_filled(&self, name: &str, fields: &[String]) -> bool {
        let index = self
            .fields
            .iter()
            .position(|field| field.eq_ignore_ascii_case(name));
        index.is_none_or(|position| {
            fields
                .get(position)
                .is_some_and(|value| !value.trim().is_empty())
        })
    }
}
fn unique_ordinal(
    declared: u16,
    position: usize,
    used: &mut BTreeSet<u16>,
) -> u16 {
    if used.insert(declared) {
        return declared;
    }
    let fallback = u16::try_from(position)
        .unwrap_or(u16::MAX)
        .min(u16::MAX.saturating_sub(1));
    // Scan forward from the fallback, then wrap to 0. A saturating increment
    // alone spins forever once the scan reaches u16::MAX.
    let ordinal = (fallback..=u16::MAX)
        .chain(0..fallback)
        .find(|candidate| !used.contains(candidate))
        .unwrap_or(declared);
    let _ = used.insert(ordinal);
    ordinal
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewNote {
    pub model_id: Id,
    pub deck_id: Id,
    pub fields: Vec<String>,
    pub tags: Vec<String>,
}
