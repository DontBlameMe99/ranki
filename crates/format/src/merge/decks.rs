//! Merging deck presets and decks, including their parent chains.

use std::collections::BTreeMap;
use std::collections::HashSet;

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

pub(super) fn settings_equal(preset: &DeckPreset, other: &DeckPreset) -> bool {
    let mut left = preset.clone();
    let mut right = other.clone();
    for entry in [&mut left, &mut right] {
        entry.id = 0;
        entry.name.clear();
        entry.mtime_secs = 0;
        entry.usn = 0;
        entry.raw_json = None;
        entry.raw.clear();
    }
    left == right
}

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
        let id_match = destination
            .iter()
            .position(|preset| preset.id == source.id)
            .filter(|position| {
                destination[*position]
                    .name
                    .eq_ignore_ascii_case(&source.name)
            });
        let name_match = destination
            .iter()
            .position(|preset| preset.name.eq_ignore_ascii_case(&source.name));
        let position = id_match.or(name_match);
        if let Some(position) = position {
            let target_id = destination[position].id;
            let _ = mapping.insert(source.id, target_id);
            if settings_equal(&destination[position], source) {
                let _ = ImportCounts::increment(
                    &mut state.report.preset_outcomes.duplicate,
                );
                continue;
            }
            let mut updated = source.clone();
            updated.id = target_id;
            destination[position] = updated;
            let _ = state.changed_presets.insert(target_id);
            let _ = ImportCounts::increment(
                &mut state.report.preset_outcomes.updated,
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

pub(super) fn merge_decks(
    destination: &mut Metadata,
    source: &Metadata,
    state: &mut MergeState,
) -> Result<BTreeMap<i64, i64>, FormatError> {
    let mut incoming = source.decks.clone();
    incoming.sort_unstable_by_key(|deck| deck.name.split("::").count());
    for original in &incoming {
        let _ = state.kind_blobs_new.insert(
            original.id,
            source
                .kind_blobs
                .get(&original.id)
                .cloned()
                .unwrap_or_default(),
        );
    }
    let mut mapping = BTreeMap::new();
    let mut used: HashSet<i64> =
        destination.decks.iter().map(|deck| deck.id).collect();
    for original in incoming {
        let mut deck = original.clone();
        deck.preset_id = state
            .preset_map
            .get(&deck.preset_id)
            .copied()
            .unwrap_or(deck.preset_id);
        let new_today = shift_limit(
            deck.overrides.new_today,
            state.source_day_delta,
            state.source_today,
            state.target_today,
        );
        let review_today = shift_limit(
            deck.overrides.review_today,
            state.source_day_delta,
            state.source_today,
            state.target_today,
        );
        let mut by_name = BTreeMap::new();
        for (position, existing) in destination.decks.iter().enumerate() {
            let _ = by_name
                .entry(existing.name.to_lowercase())
                .or_insert(position);
        }
        let match_position = by_name.get(&deck.name.to_lowercase()).copied();
        let same_kind = match_position
            .and_then(|position| destination.decks.get(position))
            .is_some_and(|existing| existing.kind == deck.kind);
        if let Some(position) = match_position.filter(|_| same_kind) {
            let target_id = destination.decks[position].id;
            merge_deck_fields(
                &mut destination.decks[position],
                &deck,
                new_today,
                review_today,
                state,
            );
            let _ = mapping.insert(original.id, target_id);
            let _ = ImportCounts::increment(
                &mut state.report.deck_outcomes.updated,
            );
            continue;
        }
        if let Some(limit) = new_today {
            deck.overrides.new_today = limit;
        }
        if let Some(limit) = review_today {
            deck.overrides.review_today = limit;
        }
        if match_position.is_some_and(|_| !same_kind) {
            let mut suffix = 0_u32;
            loop {
                let candidate = format!(
                    "{} {}",
                    original.name,
                    state.now_secs.saturating_add(i64::from(suffix))
                );
                if !destination
                    .decks
                    .iter()
                    .any(|entry| entry.name.eq_ignore_ascii_case(&candidate))
                {
                    deck.name = candidate;
                    break;
                }
                suffix = suffix.saturating_add(1);
            }
            let _ = state
                .parent_renames
                .insert(original.name.to_lowercase(), deck.name.clone());
        }
        ensure_parents(&mut destination.decks, &mut deck, state, &mut used)?;
        let id = claim_id(state, &mut used, deck.id)?;
        let old_id = deck.id;
        deck.id = id;
        if let Some(blob) = state.kind_blobs_new.get(&old_id).cloned() {
            let _ = destination.kind_blobs.insert(id, blob);
        }
        if let Some(blob) = source.common_blobs.get(&old_id).cloned() {
            let mut common = blob;
            if let Some(day) = read_proto_varint(&common, 3) {
                let shifted = day.saturating_sub(state.source_day_delta);
                common = if shifted >= 0 {
                    set_proto_varint(&common, 3, shifted).unwrap_or(common)
                } else {
                    remove_proto_field(&common, 3).unwrap_or(common)
                };
            }
            let _ = destination.common_blobs.insert(id, common);
        }
        let _ = mapping.insert(original.id, id);
        let _ = ImportCounts::increment(&mut state.report.deck_outcomes.new);
        destination.decks.push(deck);
    }
    Ok(mapping)
}

fn merge_deck_fields(
    target: &mut EffectiveDeck,
    incoming: &EffectiveDeck,
    new_today: Option<ranki_model::DayLimit>,
    review_today: Option<ranki_model::DayLimit>,
    state: &MergeState,
) {
    if !incoming.description.is_empty() {
        target.description.clone_from(&incoming.description);
        target.markdown_description = incoming.markdown_description;
    }
    if state.options.with_deck_configs && incoming.preset_id != 1 {
        target.preset_id = incoming.preset_id;
    }
    target.overrides.new_limit =
        incoming.overrides.new_limit.or(target.overrides.new_limit);
    target.overrides.review_limit = incoming
        .overrides
        .review_limit
        .or(target.overrides.review_limit);
    if let Some(limit) = new_today {
        target.overrides.new_today = limit;
    }
    if let Some(limit) = review_today {
        target.overrides.review_today = limit;
    }
}

fn shift_limit(
    limit: ranki_model::DayLimit,
    delta: i64,
    source_today: i64,
    target_today: i64,
) -> Option<ranki_model::DayLimit> {
    if limit.limit.is_none() && limit.today == 0 {
        return None;
    }
    let day = i64::from(limit.day)
        .checked_sub(delta)
        .unwrap_or_default()
        .max(0);
    let today = if limit.today == 0 {
        0
    } else if i64::from(limit.today) == source_today {
        target_today.max(0)
    } else if target_today > 0 {
        target_today.saturating_sub(1).min(i64::from(limit.today))
    } else {
        0
    };
    Some(ranki_model::DayLimit {
        limit: limit.limit,
        today: u32::try_from(today).unwrap_or_default(),
        day: u32::try_from(day).unwrap_or_default(),
    })
}

fn ensure_parents(
    decks: &mut Vec<EffectiveDeck>,
    deck: &mut EffectiveDeck,
    state: &mut MergeState,
    used: &mut HashSet<i64>,
) -> Result<(), FormatError> {
    let parts: Vec<String> = deck.name.split("::").map(str::to_owned).collect();
    if parts.len() < 2 {
        return Ok(());
    }
    let mut prefix = String::new();
    for part in parts.iter().take(parts.len().saturating_sub(1)) {
        if !prefix.is_empty() {
            prefix.push_str("::");
        }
        prefix.push_str(part);
        let position = decks.iter().position(|existing| {
            existing.name.to_lowercase() == prefix.to_lowercase()
        });
        match position {
            Some(position) if decks[position].kind == DeckKind::Filtered => {
                let key = prefix.to_lowercase();
                let renamed = if let Some(existing) =
                    state.parent_renames.get(&key)
                {
                    existing.clone()
                } else {
                    let mut suffix = 0_u32;
                    loop {
                        let candidate = format!(
                            "{} {}",
                            prefix,
                            state.now_secs.saturating_add(i64::from(suffix))
                        );
                        if !decks.iter().any(|entry| {
                            entry.name.eq_ignore_ascii_case(&candidate)
                        }) {
                            let _ = state
                                .parent_renames
                                .insert(key.clone(), candidate.clone());
                            break candidate;
                        }
                        suffix = suffix.saturating_add(1);
                    }
                };
                if !decks
                    .iter()
                    .any(|entry| entry.name.eq_ignore_ascii_case(&renamed))
                {
                    let id = claim_id(state, used, 0)?;
                    decks.push(EffectiveDeck {
                        id,
                        name: renamed.clone(),
                        kind: DeckKind::Normal,
                        preset_id: 1,
                        ..EffectiveDeck::default()
                    });
                }
                deck.name = deck.name.replacen(&prefix, &renamed, 1);
                prefix = renamed;
            }
            Some(_) => {}
            None => {
                let id = claim_id(state, used, 0)?;
                decks.push(EffectiveDeck {
                    id,
                    name: prefix.clone(),
                    kind: DeckKind::Normal,
                    preset_id: 1,
                    ..EffectiveDeck::default()
                });
            }
        }
    }
    Ok(())
}
