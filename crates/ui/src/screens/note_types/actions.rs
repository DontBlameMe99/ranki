use ranki_core::Store;
use ranki_model::{Id, StockModelKind, StoreError};
use rune::{Mods, PointerPress, Tx};

use crate::app::{Confirmation, State as AppState, ToastKind, View};
use crate::browse::{AfterWrite, Outcome, queue_write};

use super::state::{Create, Draft, Menu};

pub fn refresh(state: &mut AppState) {
    state.ui_note_types_actions_refresh();
}

pub fn refresh_after_write(state: &mut AppState) {
    state
        .note_types
        .selection
        .retain(|id| state.models.iter().any(|model| model.id == *id));
    if state.note_types.selection.primary().is_none()
        && let Some(first) = state.models.first()
    {
        state.note_types.selection.select(first.id);
    }
    let primary = state.note_types.selection.primary().copied();
    let draft_id = state.note_types.draft.as_ref().map(Draft::id);
    let stored = draft_id.is_some_and(|id| {
        primary == Some(id) && state.models.iter().any(|model| model.id == id)
    });
    if !stored {
        state.note_types.draft = primary.and_then(|id| draft_for(state, id));
        state.note_types.error = None;
    }
    if let Ok(counts) = state.store.model_note_counts() {
        state.note_types.notes = counts;
    }
    state.note_types.revision = state.note_types.revision.wrapping_add(1);
}

fn draft_for(state: &AppState, id: Id) -> Option<Draft> {
    state.ui_note_types_actions_draft_for(id)
}

pub fn click(state: &mut AppState, id: Id, mods: Mods) {
    let order = state
        .models
        .iter()
        .map(|model| model.id)
        .collect::<Vec<_>>();
    if mods.shift {
        state.note_types.selection.extend(id, &order);
    } else if mods.cmd || mods.ctrl {
        state.note_types.selection.toggle(id);
    } else {
        state.note_types.selection.select(id);
    }
    if state.note_types.selection.is_empty() {
        state.note_types.selection.select(id);
    }
    follow(state);
}

pub fn open_menu(state: &mut AppState, id: Id, at: PointerPress) {
    if !state.note_types.selection.contains(&id) {
        click(state, id, Mods::default());
    }
    state.note_types.menu = Some(Menu { id, at });
}

pub fn select_all(state: &mut AppState) -> bool {
    let ids = state
        .models
        .iter()
        .map(|model| model.id)
        .collect::<Vec<_>>();
    state.note_types.selection.select_all(&ids);
    follow(state);
    true
}

fn follow(state: &mut AppState) {
    let anchor = state.note_types.selection.primary().copied();
    if anchor.is_some()
        && anchor == state.note_types.draft.as_ref().map(Draft::id)
    {
        return;
    }
    state.note_types.draft = anchor.and_then(|id| draft_for(state, id));
    state.note_types.error = None;
}

pub fn ask_remove(state: &mut AppState, ids: Vec<Id>) {
    if ids.is_empty() {
        return;
    }
    let names = ids
        .iter()
        .map(|id| {
            state
                .models
                .iter()
                .find(|model| model.id == *id)
                .map_or_else(
                    || format!("Note type {id}"),
                    |model| model.name.clone(),
                )
        })
        .collect();
    state.confirmation = Some(Confirmation::RemoveNoteType { ids, names });
}

pub fn ask_remove_unused(state: &mut AppState) {
    let used = match state.store.models_with_cards() {
        Ok(used) => used,
        Err(error) => {
            state.toast(
                ToastKind::Error,
                format!("Could not read note types: {error}"),
            );
            return;
        }
    };
    let mut unused: Vec<Id> = state
        .models
        .iter()
        .filter(|model| StockModelKind::from_exact_name(&model.name).is_none())
        .map(|model| model.id)
        .filter(|id| !used.contains(id))
        .collect();
    if unused.len() == state.models.len()
        && let Some(keep) = state.models.first()
    {
        unused.retain(|id| *id != keep.id);
    }
    if unused.is_empty() {
        state.toast(ToastKind::Warning, String::from("No unused note types"));
        return;
    }
    state.confirmation =
        Some(Confirmation::RemoveUnusedNoteTypes { ids: unused });
}

pub fn remove_unused(state: &mut AppState, ids: &[Id], _tx: &mut Tx) {
    let used = match state.store.models_with_cards() {
        Ok(used) => used,
        Err(error) => {
            state.confirmation = None;
            state.toast(
                ToastKind::Error,
                format!("Could not read note types: {error}"),
            );
            return;
        }
    };
    let unused: Vec<Id> = ids
        .iter()
        .copied()
        .filter(|id| !used.contains(id))
        .filter(|id| {
            !state.models.iter().any(|model| {
                model.id == *id
                    && StockModelKind::from_exact_name(&model.name).is_some()
            })
        })
        .collect();
    if unused.is_empty() {
        state.confirmation = None;
        state.toast(ToastKind::Warning, String::from("No unused note types"));
        return;
    }
    state.confirmation = None;
    state.note_types.selection.clear();
    state.models.retain(|model| !unused.contains(&model.id));
    queue_write(state, move |store| {
        let targets = unused_targets(store, unused);
        if targets.is_empty() {
            return Outcome {
                after: AfterWrite::NoteTypes,
                ..Outcome::toast(
                    ToastKind::Warning,
                    String::from("No unused note types"),
                )
            };
        }
        match remove_models(store, &targets) {
            Ok(count) => Outcome {
                after: AfterWrite::NoteTypes,
                ..Outcome::toast(ToastKind::Success, removed(count))
            },
            Err(error) => Outcome {
                after: AfterWrite::NoteTypes,
                ..Outcome::failed(error, "remove note type")
            },
        }
    });
}

pub fn save(state: &mut AppState) {
    let Some(model) = state.note_types.draft.as_ref().map(Draft::model) else {
        return;
    };
    if model.name.is_empty() {
        state.note_types.error = Some(String::from("A note type needs a name"));
        return;
    }
    if let Some(draft) = state.note_types.draft.as_mut() {
        draft.apply_ordinals(&model.template_ordinals);
    }
    if let Some(stored) =
        state.models.iter_mut().find(|stored| stored.id == model.id)
    {
        stored.clone_from(&model);
    }
    queue_write(state, move |store| match store.update_model(&model) {
        Ok(()) => Outcome {
            after: AfterWrite::NoteTypes,
            ..Outcome::toast(
                ToastKind::Success,
                String::from("Note type saved"),
            )
        },
        Err(error) => Outcome {
            after: AfterWrite::NoteTypes,
            ..Outcome::failed(error, "save note type")
        },
    });
}

pub fn browse_cards(state: &mut AppState, tx: &mut Tx) {
    let Some(id) = state.note_types.draft.as_ref().map(Draft::id) else {
        return;
    };
    let Some(name) = state
        .models
        .iter()
        .find(|model| model.id == id)
        .map(|model| model.name.clone())
    else {
        return;
    };
    state.set_browse_search(&note_type_query(&name));
    state.goto(View::Browse, tx);
}

fn note_type_query(name: &str) -> String {
    let mut query = String::from("note:\"");
    for character in name.chars() {
        if matches!(character, '"' | '\\') {
            query.push('\\');
        }
        query.push(character);
    }
    query.push('"');
    query
}

pub fn add_field(state: &mut AppState) {
    if let Some(draft) = state.note_types.draft.as_mut() {
        draft.add_field();
    }
}

pub fn remove_field(state: &mut AppState, index: usize) {
    if let Some(draft) = state.note_types.draft.as_mut() {
        draft.remove_field(index);
    }
}

pub fn add_card(state: &mut AppState) {
    if let Some(draft) = state.note_types.draft.as_mut() {
        draft.add_template();
    }
}

pub fn remove_card(state: &mut AppState, index: usize) {
    if let Some(draft) = state.note_types.draft.as_mut() {
        draft.remove_template(index);
    }
}

pub fn open_create(state: &mut AppState, tx: &mut Tx) {
    state.note_types.create = Some(Create::default());
    tx.focus("note-types-create-name", true);
}

pub fn close_create(state: &mut AppState) {
    state.note_types.create = None;
}

pub fn submit_create(state: &mut AppState) {
    let Some(create) = state.note_types.create.as_ref() else {
        return;
    };
    let name = create.name.text.trim().to_owned();
    if name.is_empty() {
        if let Some(create) = state.note_types.create.as_mut() {
            create.error = Some(String::from("A note type needs a name"));
        }
        return;
    }
    let mut model = create.shape.definition();
    model.name = name;
    model.original_stock_kind = None;
    let model_from = state.note_types.draft.as_ref().map(Draft::model);
    state.note_types.create = None;
    queue_write(state, move |store| match store.create_model(&model) {
        Ok(stored) => Outcome {
            select_model: Some(stored.id),
            model_from,
            after: AfterWrite::NoteTypes,
            toast: Some((
                ToastKind::Success,
                String::from("Note type created"),
            )),
            ..Outcome::default()
        },
        Err(StoreError::InvalidData(message)) => Outcome {
            after: AfterWrite::NoteTypes,
            ..Outcome::toast(ToastKind::Error, message)
        },
        Err(error) => Outcome {
            after: AfterWrite::NoteTypes,
            ..Outcome::failed(error, "create note type")
        },
    });
}

pub fn remove_note_types(state: &mut AppState, ids: &[Id], _tx: &mut Tx) {
    let owned = ids.to_vec();
    state.confirmation = None;
    state.note_types.selection.clear();
    state.models.retain(|model| !owned.contains(&model.id));
    queue_write(state, move |store| match remove_models(store, &owned) {
        Ok(count) => Outcome {
            after: AfterWrite::NoteTypes,
            ..Outcome::toast(ToastKind::Success, removed(count))
        },
        Err(error) => Outcome {
            after: AfterWrite::NoteTypes,
            ..Outcome::failed(error, "remove note type")
        },
    });
}

fn unused_targets(store: &dyn Store, ids: Vec<Id>) -> Vec<Id> {
    let used = store.models_with_cards().unwrap_or_default();
    let models = store.models().unwrap_or_default();
    ids.into_iter()
        .filter(|id| {
            !used.contains(id)
                && models.iter().find(|model| model.id == *id).is_none_or(
                    |model| {
                        StockModelKind::from_exact_name(&model.name).is_none()
                    },
                )
        })
        .collect()
}
fn remove_models(
    store: &mut dyn Store,
    ids: &[Id],
) -> Result<usize, StoreError> {
    let mut count = 0_usize;
    for id in ids {
        store.remove_model(*id)?;
        count = count.saturating_add(1);
    }
    Ok(count)
}

fn removed(types: usize) -> String {
    if types == 1 {
        String::from("Note type removed")
    } else {
        format!("{types} note types removed")
    }
}

impl AppState {
    fn ui_note_types_actions_draft_for(&self, id: Id) -> Option<Draft> {
        self.models
            .iter()
            .find(|model| model.id == id)
            .map(Draft::load)
    }

    pub fn ui_note_types_actions_refresh(&mut self) {
        self.note_types
            .selection
            .retain(|id| self.models.iter().any(|model| model.id == *id));
        if self.note_types.selection.primary().is_none()
            && let Some(first) = self.models.first()
        {
            self.note_types.selection.select(first.id);
        }
        self.note_types.draft = self
            .note_types
            .selection
            .primary()
            .and_then(|id| draft_for(self, *id));
        self.note_types.error = None;
        if let Ok(counts) = self.store.model_note_counts() {
            self.note_types.notes = counts;
        }
        self.note_types.revision = self.note_types.revision.wrapping_add(1);
    }
}
