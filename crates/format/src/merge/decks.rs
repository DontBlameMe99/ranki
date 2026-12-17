use std::collections::BTreeMap;
use std::collections::HashSet;

use ranki_model::DayLimit;
use ranki_model::DeckKind;
use ranki_model::DeckPreset;
use ranki_model::EffectiveDeck;

use crate::FormatError;
use crate::ImportCounts;

use super::MergeState;
use super::Metadata;
use super::claim_id;
use super::write::read_proto_varint;
use super::write::remove_proto_field;
use super::write::set_proto_varint;

pub(super) fn merge_presets(
    destination: &mut Vec<DeckPreset>,
    incoming: &[DeckPreset],
    state: &mut MergeState,
) -> Result<BTreeMap<i64, i64>, FormatError> {
    let mut mapping = BTreeMap::new();
    let mut used: HashSet<i64> =
        destination.iter().map(|preset| preset.id).collect();
    if !state.options.with_deck_configs {
        let target_default = destination
            .iter()
            .find(|preset| preset.name.eq_ignore_ascii_case("Default"))
            .or_else(|| destination.iter().find(|preset| preset.id == 1))
            .or_else(|| destination.first())
            .map_or(1, |preset| preset.id);
        for preset in incoming {
            let _ = mapping.insert(preset.id, target_default);
            let _ = ImportCounts::increment(
                &mut state.report.preset_outcomes.duplicate,
            );
        }
        return Ok(mapping);
    }

    for source in incoming {
        if let Some(preset) = matching_preset(destination, source) {
            let _ = mapping.insert(source.id, preset.id);
            let _ = ImportCounts::increment(
                &mut state.report.preset_outcomes.duplicate,
            );
            continue;
        }
        let id = claim_id(state, &mut used, source.id)?;
        let mut added = source.clone();
        added.id = id;
        let _ = mapping.insert(source.id, id);
        let _ = ImportCounts::increment(&mut state.report.preset_outcomes.new);
        let _ = state.changed_presets.insert(id);
        destination.push(added);
    }
    Ok(mapping)
}

fn matching_preset<'a>(
    destination: &'a [DeckPreset],
    source: &DeckPreset,
) -> Option<&'a DeckPreset> {
    if let Some(preset) =
        destination.iter().find(|preset| preset.id == source.id)
    {
        return Some(preset);
    }
    destination
        .iter()
        .find(|preset| preset.name.eq_ignore_ascii_case(&source.name))
}

pub(super) fn merge_decks(
    destination: &mut Metadata,
    source: &Metadata,
    state: &mut MergeState,
) -> Result<BTreeMap<i64, i64>, FormatError> {
    DeckMerger::new(destination, source, state).run()
}

#[derive(Clone, Copy)]
struct DayShift {
    delta: i64,
    source_today: i64,
    target_today: i64,
}

impl DayShift {
    const fn new(state: &MergeState) -> Self {
        Self {
            delta: state.source_day_delta,
            source_today: state.source_today,
            target_today: state.target_today,
        }
    }

    fn shift(self, limit: DayLimit) -> Option<DayLimit> {
        if limit.limit.is_none() && limit.today == 0 {
            return None;
        }
        let day = i64::from(limit.day)
            .checked_sub(self.delta)
            .unwrap_or_default()
            .max(0);
        let today = if limit.today == 0 {
            0
        } else if i64::from(limit.today) == self.source_today {
            self.target_today.max(0)
        } else if self.target_today > 0 {
            self.target_today
                .saturating_sub(1)
                .min(i64::from(limit.today))
        } else {
            0
        };
        Some(DayLimit {
            limit: limit.limit,
            today: u32::try_from(today).unwrap_or_default(),
            day: u32::try_from(day).unwrap_or_default(),
        })
    }
}

#[derive(Clone, Copy)]
struct DeckFieldUpdate {
    new_today: Option<DayLimit>,
    review_today: Option<DayLimit>,
    with_deck_configs: bool,
}

impl DeckFieldUpdate {
    fn apply_to(self, target: &mut EffectiveDeck, incoming: &EffectiveDeck) {
        if !incoming.description.is_empty() {
            target.description.clone_from(&incoming.description);
            target.markdown_description = incoming.markdown_description;
        }
        if self.with_deck_configs && incoming.preset_id != 1 {
            target.preset_id = incoming.preset_id;
        }
        target.overrides.new_limit =
            incoming.overrides.new_limit.or(target.overrides.new_limit);
        target.overrides.review_limit = incoming
            .overrides
            .review_limit
            .or(target.overrides.review_limit);
        if let Some(limit) = self.new_today {
            target.overrides.new_today = limit;
        }
        if let Some(limit) = self.review_today {
            target.overrides.review_today = limit;
        }
    }

    const fn apply_limits(self, deck: &mut EffectiveDeck) {
        if let Some(limit) = self.new_today {
            deck.overrides.new_today = limit;
        }
        if let Some(limit) = self.review_today {
            deck.overrides.review_today = limit;
        }
    }
}

struct DeckMerger<'a> {
    destination: &'a mut Metadata,
    source: &'a Metadata,
    state: &'a mut MergeState,
    used: HashSet<i64>,
    mapping: BTreeMap<i64, i64>,
    shift: DayShift,
}

impl<'a> DeckMerger<'a> {
    fn new(
        destination: &'a mut Metadata,
        source: &'a Metadata,
        state: &'a mut MergeState,
    ) -> Self {
        let used = destination.decks.iter().map(|deck| deck.id).collect();
        let shift = DayShift::new(state);
        Self {
            destination,
            source,
            state,
            used,
            mapping: BTreeMap::new(),
            shift,
        }
    }

    fn run(mut self) -> Result<BTreeMap<i64, i64>, FormatError> {
        let mut incoming = self.source.decks.clone();
        incoming.sort_unstable_by_key(|deck| deck.name.split("::").count());
        for original in &incoming {
            let _ = self.state.kind_blobs_new.insert(
                original.id,
                self.source
                    .kind_blobs
                    .get(&original.id)
                    .cloned()
                    .unwrap_or_default(),
            );
        }
        for original in &incoming {
            self.merge_deck(original)?;
        }
        Ok(self.mapping)
    }

    fn merge_deck(
        &mut self,
        original: &EffectiveDeck,
    ) -> Result<(), FormatError> {
        let mut deck = original.clone();
        deck.preset_id = self
            .state
            .preset_map
            .get(&deck.preset_id)
            .copied()
            .unwrap_or(deck.preset_id);
        let new_today = self.shift.shift(deck.overrides.new_today);
        let review_today = self.shift.shift(deck.overrides.review_today);
        let update = DeckFieldUpdate {
            new_today,
            review_today,
            with_deck_configs: self.state.options.with_deck_configs,
        };
        let match_position =
            deck_position_by_name(&self.destination.decks, &deck.name);
        let same_kind = match_position
            .and_then(|position| self.destination.decks.get(position))
            .is_some_and(|existing| existing.kind == deck.kind);
        let existing = match_position
            .filter(|_| same_kind)
            .and_then(|position| self.destination.decks.get_mut(position));
        if let Some(target) = existing {
            let target_id = target.id;
            update.apply_to(target, &deck);
            let _ = self.mapping.insert(original.id, target_id);
            let _ = ImportCounts::increment(
                &mut self.state.report.deck_outcomes.updated,
            );
            return Ok(());
        }
        update.apply_limits(&mut deck);
        if match_position.is_some() {
            deck.name = unique_deck_name(
                &self.destination.decks,
                &original.name,
                self.state.now_secs,
            );
            let _ = self
                .state
                .parent_renames
                .insert(original.name.to_lowercase(), deck.name.clone());
        }
        self.ensure_parents(&mut deck)?;
        let id = claim_id(self.state, &mut self.used, deck.id)?;
        let old_id = deck.id;
        deck.id = id;
        self.copy_deck_blobs(old_id, id);
        let _ = self.mapping.insert(original.id, id);
        let _ =
            ImportCounts::increment(&mut self.state.report.deck_outcomes.new);
        self.destination.decks.push(deck);
        Ok(())
    }

    fn copy_deck_blobs(&mut self, old_id: i64, new_id: i64) {
        if let Some(blob) = self.state.kind_blobs_new.get(&old_id).cloned() {
            let _ = self.destination.kind_blobs.insert(new_id, blob);
        }
        if let Some(blob) = self.source.common_blobs.get(&old_id).cloned() {
            let common = shift_common_day(blob, self.state.source_day_delta);
            let _ = self.destination.common_blobs.insert(new_id, common);
        }
    }

    fn ensure_parents(
        &mut self,
        deck: &mut EffectiveDeck,
    ) -> Result<(), FormatError> {
        let parts: Vec<String> =
            deck.name.split("::").map(str::to_owned).collect();
        if parts.len() < 2 {
            return Ok(());
        }
        let parent_count = parts.len().saturating_sub(1);
        let Some(first) = parts.first() else {
            return Ok(());
        };
        let mut prefix = first.clone();
        self.ensure_parent(&mut prefix, deck)?;
        for part in parts.iter().skip(1).take(parent_count.saturating_sub(1)) {
            prefix.push_str("::");
            prefix.push_str(part);
            self.ensure_parent(&mut prefix, deck)?;
        }
        Ok(())
    }

    fn ensure_parent(
        &mut self,
        prefix: &mut String,
        deck: &mut EffectiveDeck,
    ) -> Result<(), FormatError> {
        let Some(position) = self.deck_position(prefix) else {
            self.push_parent(prefix)?;
            return Ok(());
        };
        let filtered = self
            .destination
            .decks
            .get(position)
            .is_some_and(|existing| existing.kind == DeckKind::Filtered);
        if !filtered {
            return Ok(());
        }
        let renamed = self.parent_rename(prefix);
        if !self.has_deck_named(&renamed) {
            self.push_parent(&renamed)?;
        }
        deck.name = deck.name.replacen(prefix.as_str(), &renamed, 1);
        *prefix = renamed;
        Ok(())
    }

    fn deck_position(&self, name: &str) -> Option<usize> {
        let lowercase = name.to_lowercase();
        self.destination
            .decks
            .iter()
            .position(|existing| existing.name.to_lowercase() == lowercase)
    }

    fn has_deck_named(&self, name: &str) -> bool {
        self.destination
            .decks
            .iter()
            .any(|existing| existing.name.eq_ignore_ascii_case(name))
    }

    fn parent_rename(&mut self, prefix: &str) -> String {
        let key = prefix.to_lowercase();
        if let Some(existing) = self.state.parent_renames.get(&key).cloned() {
            return existing;
        }
        let candidate = unique_deck_name(
            &self.destination.decks,
            prefix,
            self.state.now_secs,
        );
        let _ = self.state.parent_renames.insert(key, candidate.clone());
        candidate
    }

    fn push_parent(&mut self, name: &str) -> Result<(), FormatError> {
        let id = claim_id(self.state, &mut self.used, 0)?;
        self.destination.decks.push(EffectiveDeck {
            id,
            name: name.to_owned(),
            kind: DeckKind::Normal,
            preset_id: 1,
            ..EffectiveDeck::default()
        });
        Ok(())
    }
}

fn deck_position_by_name(decks: &[EffectiveDeck], name: &str) -> Option<usize> {
    let lowercase = name.to_lowercase();
    decks
        .iter()
        .position(|existing| existing.name.to_lowercase() == lowercase)
}

fn shift_common_day(blob: Vec<u8>, delta: i64) -> Vec<u8> {
    let Some(day) = read_proto_varint(&blob, 3) else {
        return blob;
    };
    let shifted = day.saturating_sub(delta);
    if shifted >= 0 {
        set_proto_varint(&blob, 3, shifted).unwrap_or(blob)
    } else {
        remove_proto_field(&blob, 3).unwrap_or(blob)
    }
}

fn unique_deck_name(
    decks: &[EffectiveDeck],
    base: &str,
    now_secs: i64,
) -> String {
    let mut suffix = 0_u32;
    loop {
        let candidate =
            format!("{} {}", base, now_secs.saturating_add(i64::from(suffix)));
        if !decks
            .iter()
            .any(|entry| entry.name.eq_ignore_ascii_case(&candidate))
        {
            return candidate;
        }
        suffix = suffix.saturating_add(1);
    }
}
