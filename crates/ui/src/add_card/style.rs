#![expect(
    dead_code,
    reason = "the shared token set covers both add-card artboards"
)]

//! Measured layout and type tokens for the new-card form.

use rune::tok::{Family, TextStyle};

pub const PAGE_MAX_WIDTH: f32 = 1240.0;
pub const PAGE_X: f32 = 32.0;
pub const PAGE_TOP: f32 = 40.0;
pub const PAGE_BOTTOM: f32 = 64.0;
pub const PAGE_GAP: f32 = 24.0;

pub const HEADER_GAP: f32 = 16.0;
pub const NARROW_WIDTH: f32 = 960.0;
pub const NARROW_X: f32 = 16.0;
pub const NARROW_TOP: f32 = 24.0;
pub const NARROW_BOTTOM: f32 = 48.0;
pub const DECK_MIN_W: f32 = 280.0;
pub const DECK_MIN_H: f32 = 56.0;
pub const DECK_PAD_X: f32 = 16.0;
pub const DECK_PAD_Y: f32 = 6.0;
pub const DECK_RADIUS: f32 = 14.0;
pub const SECTION_GAP: f32 = 12.0;
pub const TYPE_GAP: f32 = 12.0;
pub const TYPE_MIN_W: f32 = 180.0;
pub const TYPE_MIN_H: f32 = 112.0;
pub const TYPE_CARD_H: f32 = 88.0;
pub const TYPE_PAD: f32 = 16.0;
pub const TYPE_RADIUS: f32 = 16.0;
pub const EDITOR_RADIUS: f32 = 16.0;
pub const PREVIEW_W: f32 = 400.0;
pub const PREVIEW_RADIUS: f32 = 20.0;
pub const PREVIEW_PAD: f32 = 24.0;
pub const PREVIEW_GAP: f32 = 20.0;

pub const PREVIEW_QUESTION_MIN_H: f32 = 96.0;
pub const TOOLBAR_GAP: f32 = 6.0;
pub const TOOLBAR_PAD_X: f32 = 12.0;
pub const TOOLBAR_PAD_Y: f32 = 10.0;
pub const TOOLBAR_BUTTON_H: f32 = 44.0;
pub const TOOLBAR_RADIUS: f32 = 10.0;
pub const FIELD_PAD: f32 = 16.0;
pub const FIELD_MIN_H: f32 = 104.0;
/// A field's label row and the gap under it. The preview rail clears this much
/// so its outline sits level with the first field's outline.
pub const FIELD_LABEL_OFFSET: f32 = 24.0;
pub const BACK_MIN_H: f32 = 80.0;
pub const TAG_MIN_H: f32 = 60.0;
pub const TAG_PAD_Y: f32 = 8.0;
pub const TAG_PAD_X: f32 = 12.0;

pub const TAG_INPUT_MIN_W: f32 = 120.0;
pub const CHIP_H: f32 = 36.0;
pub const CHIP_RADIUS: f32 = 10.0;
pub const FOOTER_PAD_TOP: f32 = 20.0;
pub const PRIMARY_H: f32 = 52.0;
pub const PRIMARY_PAD_X: f32 = 22.0;
pub const PRIMARY_RADIUS: f32 = 14.0;
pub const CARD_RADIUS: f32 = 20.0;
pub const CARD_PAD_Y: f32 = 20.0;
pub const CARD_PAD_X: f32 = 24.0;
pub const CANVAS_MIN_H: f32 = 400.0;
pub const CANVAS_PAD: f32 = 20.0;
pub const SIDE_W: f32 = 300.0;
pub const MODE_MIN_H: f32 = 64.0;
pub const MODE_PAD_X: f32 = 14.0;
pub const MODE_PAD_Y: f32 = 12.0;
pub const LOWER_GAP: f32 = 20.0;
pub const OCCLUSION_TEXT_MIN_H: f32 = 84.0;

pub const OCCLUSION_HEADER_MB: f32 = 16.0;
pub const OCCLUSION_LABEL_GAP: f32 = 8.0;
pub const MASK_HANDLE_SIZE: f32 = 22.0;
pub const CLOZE_SPAN_RADIUS: f32 = 6.0;
pub const CLOZE_SPAN_PAD_X: f32 = 6.0;
pub const CLOZE_SPAN_PAD_Y: f32 = 2.0;

/// Any size and weight in the form's font stack.
#[must_use]
pub(super) const fn font(size: f32, weight: f32) -> TextStyle {
    TextStyle::new(size, weight).family(Family::Named("Inter, Liberation Sans"))
}

/// Page title.
#[must_use]
pub const fn title() -> TextStyle {
    font(28.0, 700.0).lh(34.0).tracking(-0.28)
}

/// Section label, rendered in uppercase by the caller.
#[must_use]
pub const fn section() -> TextStyle {
    font(13.0, 600.0).lh(16.0).tracking(0.78)
}

/// Deck button eyebrow, rendered in uppercase by the caller.
#[must_use]
pub const fn deck_eyebrow() -> TextStyle {
    font(11.0, 600.0).tracking(0.66)
}

/// Note type card title.
#[must_use]
pub const fn type_title() -> TextStyle {
    font(15.0, 600.0).lh(19.0)
}

/// Deck name.
#[must_use]
pub const fn deck_name() -> TextStyle {
    font(15.0, 600.0).lh(19.0)
}

/// Note type card description.
#[must_use]
pub const fn type_caption() -> TextStyle {
    font(13.0, 400.0).lh(18.2)
}

/// Field label.
#[must_use]
pub const fn field_label() -> TextStyle {
    font(13.0, 600.0).lh(16.0)
}

/// Field editor text.
#[must_use]
pub const fn field_text() -> TextStyle {
    font(16.0, 400.0).lh(27.2)
}

/// Toolbar button label.
#[must_use]
pub const fn toolbar_button() -> TextStyle {
    font(14.0, 600.0).lh(17.0)
}

/// Keyboard shortcut label.
#[must_use]
pub const fn keycap() -> TextStyle {
    font(12.0, 500.0)
}

/// Chip remove button label.
#[must_use]
pub const fn chip_remove() -> TextStyle {
    TextStyle::new(16.0, 400.0).family(Family::Named("Arial"))
}

/// Preview panel heading.
#[must_use]
pub const fn preview_heading() -> TextStyle {
    font(18.0, 600.0).lh(21.0)
}

/// Preview question and answer text.
#[must_use]
pub const fn preview_body() -> TextStyle {
    font(22.0, 400.0).lh(33.0)
}

/// Footer helper text.
#[must_use]
pub const fn footer_muted() -> TextStyle {
    font(14.0, 400.0).lh(17.0)
}

/// Occlusion editor heading, rendered in uppercase by the caller.
#[must_use]
pub const fn occlusion_heading() -> TextStyle {
    font(13.0, 600.0).tracking(0.78)
}

/// Occlusion mode title.
#[must_use]
pub const fn mode_title() -> TextStyle {
    font(14.0, 600.0).lh(17.0)
}

/// Occlusion mode caption.
#[must_use]
pub const fn mode_caption() -> TextStyle {
    font(13.0, 400.0).lh(16.0)
}

/// Occlusion text editor text.
#[must_use]
pub const fn occlusion_text() -> TextStyle {
    font(16.0, 400.0).lh(25.6)
}
