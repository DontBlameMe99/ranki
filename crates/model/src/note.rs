//! Note records, note types, and the card ordinals a note type generates.

use std::collections::{BTreeSet, HashMap};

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
    /// Imports can carry that kind inconsistently, so a stock name match
    /// counts too.
    #[must_use]
    pub fn is_image_occlusion(&self) -> bool {
        self.original_stock_kind
            == Some(stock::ORIGINAL_STOCK_KIND_IMAGE_OCCLUSION)
            || stock::StockModelKind::of(self)
                == Some(stock::StockModelKind::ImageOcclusion)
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
        let requirements = self.requirements();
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
            .filter(|(template, ordinal)| {
                // Preserved per-template requirements decide when the
                // model carries them. Models without requirements, such
                // as the stock definitions, keep the whole-template
                // guard heuristic, which the optional reversed stock
                // type relies on.
                requirements.get(ordinal).map_or_else(
                    || self.template_has_required_fields(template, fields),
                    |(kind, required)| requirement_met(kind, required, fields),
                )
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

    /// The preserved generation requirement for one card ordinal, from
    /// the `req` entries storage round trips as `[ord, kind, fields]`.
    /// A malformed or missing entry counts as no requirement.
    fn requirements(&self) -> HashMap<u16, GenerationRequirement> {
        fn parse(
            req: &serde_json::Value,
        ) -> Option<(u16, GenerationRequirement)> {
            let parts = req.as_array()?;
            let ordinal = parts
                .first()
                .and_then(serde_json::Value::as_u64)
                .and_then(|value| u16::try_from(value).ok())?;
            let kind = parts.get(1)?.as_str()?.to_owned();
            let fields = parts
                .get(2)?
                .as_array()?
                .iter()
                .filter_map(serde_json::Value::as_u64)
                .filter_map(|value| u16::try_from(value).ok())
                .collect();
            Some((ordinal, (kind, fields)))
        }
        let mut requirements = HashMap::new();
        let Some(entry) = self.raw_json.as_deref().and_then(|json| {
            serde_json::from_str::<serde_json::Value>(json).ok()
        }) else {
            return requirements;
        };
        let Some(reqs) = entry.get("req").and_then(serde_json::Value::as_array)
        else {
            return requirements;
        };
        for (ordinal, requirement) in reqs.iter().filter_map(parse) {
            let _ = requirements.insert(ordinal, requirement);
        }
        requirements
    }
}

/// One preserved generation requirement: its kind and required fields.
type GenerationRequirement = (String, Vec<u16>);
/// Whether fields meet one preserved requirement. An unknown kind
/// generates the card, as `none` does.
fn requirement_met(kind: &str, required: &[u16], fields: &[String]) -> bool {
    let filled = |index: &u16| {
        fields
            .get(usize::from(*index))
            .is_some_and(|value| !value.trim().is_empty())
    };
    match kind {
        "any" => required.iter().any(filled),
        "all" => required.iter().all(filled),
        _ => true,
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

#[cfg(test)]
mod tests {
    use super::super::stock::StockModelKind;

    #[test]
    fn preserved_requirements_decide_card_generation() {
        let mut model = StockModelKind::BasicAndReversed.definition();
        model.raw_json =
            Some(r#"{"req":[[0,"any",[0]],[1,"all",[0,1]]]}"#.to_owned());
        let only_back = [String::new(), "back".to_owned()];
        let both = ["front".to_owned(), "back".to_owned()];
        assert_eq!(model.card_ordinals(&only_back), Vec::<u16>::new());
        assert_eq!(model.card_ordinals(&both), [0, 1]);
        let mut model = StockModelKind::ImageOcclusion.definition();
        model.original_stock_kind = None;
        assert!(model.is_image_occlusion());
        let model = StockModelKind::BasicOptionalReversed.definition();
        let plain = ["Front".to_owned(), "Back".to_owned(), String::new()];
        let reversed =
            ["Front".to_owned(), "Back".to_owned(), "yes".to_owned()];
        assert_eq!(model.card_ordinals(&plain), [0]);
        assert_eq!(model.card_ordinals(&reversed), [0, 1]);
    }
}
