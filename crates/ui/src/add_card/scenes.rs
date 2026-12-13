//! Headless scenes that seed the form for the reference artboards.

use std::fs;

use ranki_model::{
    Id, StockModelKind,
    image_occlusion::ShapeKind,
    occlusion::{NormalizedRect, OcclusionMask, label_rect},
};

use crate::app::State as AppState;

use super::fields::reset_fields;
use super::open::reset_draft;
use super::preview::update_preview;
const SCENE_IMAGE_BYTES: &[u8] =
    include_bytes!("../../assets/scene-occlusion.png");

const SCENE_IMAGE: &str = "memory-hierarchy.png";

/// Seeds the cloze example used by the reference artboard and headless scene.
pub fn seed_cloze_scene(state: &mut AppState) {
    if let Some((index, _)) =
        state.models.iter().enumerate().find(|(_, model)| {
            StockModelKind::of(model) == Some(StockModelKind::Cloze)
        })
    {
        state.add.model_index = index;
    }
    if let Some(deck) = state
        .decks
        .iter()
        .find(|deck| deck.name.contains("spanish"))
    {
        state.add.deck_id = Some(deck.id);
    }
    if let Some(field) = state.add.fields.first_mut() {
        field.replace_text(
            "In Spanish, 3 is written {{c1::tres}} and 4 is written {{c2::cuatro}}."
                .to_owned(),
        );
    }
    state.add.tag_chips = vec!["numbers".to_owned()];
    update_preview(state);
}

/// Seeds an edited card whose question is long enough to overrun the header.
pub fn seed_long_edit_scene(state: &mut AppState) {
    reset_draft(state);
    seed_cloze_scene(state);
    if let Some(field) = state.add.fields.first_mut() {
        field.replace_text(
            "In the first chapter of the manual the author explains why the \
             long established procedure for replacing a worn timing belt \
             should never be attempted while the engine is still warm"
                .to_owned(),
        );
    }
    state.add.edit = Some((1, 1));
    update_preview(state);
}

/// Seeds a Typst math draft for the reference artboard and headless scene.
pub fn seed_typst_scene(state: &mut AppState) {
    if let Some((index, _)) =
        state.models.iter().enumerate().find(|(_, model)| {
            StockModelKind::of(model) == Some(StockModelKind::Basic)
        })
    {
        state.add.model_index = index;
    }
    if let Some(deck) = state
        .decks
        .iter()
        .find(|deck| deck.name.contains("spanish"))
    {
        state.add.deck_id = Some(deck.id);
    }
    reset_fields(state);
    if let Some(field) = state.add.fields.first_mut() {
        field.replace_text(
            "Pythagoras: $x^2 + y^2 = z^2$ for right triangles.".to_owned(),
        );
    }
    if let Some(field) = state.add.fields.get_mut(1) {
        field.replace_text("Angles: $ alpha + beta = gamma $".to_owned());
    }
    state.add.tag_chips = vec!["math".to_owned()];
    update_preview(state);
}

/// Seeds a Typst draft whose math never closes, to show the field error.
pub fn seed_typst_error_scene(state: &mut AppState) {
    seed_typst_scene(state);
    if let Some(field) = state.add.fields.first_mut() {
        field.replace_text(
            "Pythagoras: $x^2 + y^2 = z^2 for right triangles.".to_owned(),
        );
    }
    update_preview(state);
}

/// Opens a stored image-occlusion note and selects its label, so the scene
/// shows the mask controls an edit offers.
pub fn seed_edit_occlusion_scene(
    state: &mut AppState,
    card_id: Id,
    note_id: Id,
) {
    super::open::load_note(state, card_id, note_id);
    let occlusion = &mut state.add.occlusion;
    occlusion.selected = occlusion
        .masks
        .iter()
        .position(|mask| mask.shape.is_label())
        .or_else(|| (!occlusion.masks.is_empty()).then_some(0));
    occlusion.sync_label();
}

/// Seeds the image-occlusion example used by the reference artboard.
pub fn seed_occlusion_scene(state: &mut AppState) {
    if let Some((index, _)) =
        state.models.iter().enumerate().find(|(_, model)| {
            StockModelKind::of(model) == Some(StockModelKind::ImageOcclusion)
        })
    {
        state.add.model_index = index;
    }
    if let Some(deck) = state
        .decks
        .iter()
        .find(|deck| deck.name.ends_with("electrical_engineering"))
    {
        let id = deck.id;
        state.selected = Some(id);
        state.add.deck_id = Some(id);
    }
    reset_fields(state);
    if let Some(field) = state.add.fields.get_mut(2) {
        field.replace_text("Shown above the image on every card".to_owned());
    }
    if let Some(field) = state.add.fields.get_mut(3) {
        field.replace_text("Notes shown after the answer".to_owned());
    }
    let media_dir = &state.options.paths.media_dir;
    if let Err(error) = fs::create_dir_all(media_dir) {
        eprintln!("ranki: cannot create media directory: {error}");
    } else {
        let path = media_dir.join(SCENE_IMAGE);
        if !path.exists()
            && let Err(error) = fs::write(&path, SCENE_IMAGE_BYTES)
        {
            eprintln!("ranki: cannot seed scene image: {error}");
        }
    }
    let occlusion = &mut state.add.occlusion;
    occlusion.image = Some(SCENE_IMAGE.to_owned());
    occlusion.masks = scene_masks();
    occlusion.selected = Some(1);
    state.add.tag_chips = vec!["hardware".to_owned()];
    update_preview(state);
}

/// Masks the occlusion scene draws: one per shape the editor supports.
fn scene_masks() -> Vec<OcclusionMask> {
    let mut masks: Vec<OcclusionMask> = [223.0, 393.0, 563.0]
        .into_iter()
        .enumerate()
        .map(|(index, x)| OcclusionMask {
            shape: ShapeKind::Rect,
            rect: NormalizedRect {
                left: x / 720.0,
                top: 236.0 / 340.0,
                width: 104.0 / 720.0,
                height: 36.0 / 340.0,
            },
            ordinal: u32::try_from(index).unwrap_or(0).saturating_add(1),
            ..OcclusionMask::default()
        })
        .collect();
    masks.push(OcclusionMask {
        shape: ShapeKind::Polygon,
        rect: NormalizedRect {
            left: 60.0 / 720.0,
            top: 40.0 / 340.0,
            width: 150.0 / 720.0,
            height: 90.0 / 340.0,
        },
        points: vec![
            (60.0 / 720.0, 90.0 / 340.0),
            (120.0 / 720.0, 40.0 / 340.0),
            (210.0 / 720.0, 130.0 / 340.0),
        ],
        ordinal: 4,
        ..OcclusionMask::default()
    });
    masks.push(OcclusionMask {
        shape: ShapeKind::Text,
        rect: label_rect(
            (500.0 / 720.0, 300.0 / 340.0),
            "Memory hierarchy",
            22.0 / 340.0,
        ),
        text: "Memory hierarchy".to_owned(),
        font_size: 22.0 / 340.0,
        ..OcclusionMask::default()
    });
    masks
}
