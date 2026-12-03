//! Measured geometry from the browse mockup.

use crate::theme::Space;

pub(super) const PAGE_MAX_WIDTH: f32 = 1240.0;
pub(super) const PAGE_PAD_X_DESKTOP: Space = Space::GUTTER;
pub(super) const PAGE_PAD_X_MOBILE: Space = Space::BLOCK;
pub(super) const PAGE_PAD_TOP_DESKTOP: Space = Space::units(10);
pub(super) const PAGE_PAD_TOP_MOBILE: Space = Space::SECTION;
pub(super) const PAGE_PAD_BOTTOM_DESKTOP: Space = Space::units(16);
pub(super) const PAGE_PAD_BOTTOM_MOBILE: Space = Space::units(12);
pub(super) const PAGE_GAP: Space = Space::units(7);
pub(super) const BREAKPOINT: f32 = 960.0;

pub(super) const HEADER_GAP: Space = Space::SECTION;
pub(super) const TITLE_SIZE: f32 = 28.0;
pub(super) const TITLE_TRACKING: f32 = -0.28;
pub(super) const SEARCH_WIDTH: f32 = 420.0;
pub(super) const SEARCH_HEIGHT: f32 = 48.0;
pub(super) const SEARCH_ICON_X: f32 = 16.0;
pub(super) const SEARCH_TEXT_X: Space = Space::units(12);

pub(super) const GRID_GAP: Space = Space::SECTION;
pub(super) const PREVIEW_WIDTH: f32 = 340.0;
pub(super) const TABLE_MIN_HEIGHT: f32 = 140.0;
pub(super) const MOBILE_PREVIEW_MIN_HEIGHT: f32 = 160.0;
/// Share of the window height the preview may take on a narrow screen, so the
/// table under it keeps the room to scroll.
pub(super) const MOBILE_PREVIEW_MAX_RATIO: f32 = 0.30;

pub(super) const HEADER_ROW_HEIGHT: f32 = 44.0;
pub(super) const ROW_MIN_HEIGHT: f32 = 60.0;
pub(super) const ROW_PAD_LEFT: Space = Space::RELATED;
pub(super) const ROW_PAD_RIGHT: Space = Space::GROUP;
pub(super) const ROW_GAP: Space = Space::GROUP;
pub(super) const CARDS_COLUMN: f32 = 88.0;
pub(super) const DUE_COLUMN: f32 = 72.0;
pub(super) const ACTION_WIDTH: f32 = 48.0;
pub(super) const MOBILE_DUE_COLUMN: f32 = 56.0;
pub(super) const MOBILE_ACTION_WIDTH: f32 = 44.0;

pub(super) const NAME_GAP: Space = Space::RELATED;
/// Offset each level of nesting past the first adds, so a deep deck chain
/// stays narrow instead of walking into the name column.
pub(super) const SUB_STEP: f32 = 16.0;
pub(super) const SUB_INDENT: Space = Space::units(11);
pub(super) const CARD_INDENT: Space = Space::units(24);
pub(super) const MOBILE_SUB_INDENT: Space = Space::RELATED;
pub(super) const MOBILE_CARD_INDENT: Space = Space::GUTTER;
/// Width of the rule that marks one level of nesting, and where the top
/// level's rule sits on a narrow screen.
pub(super) const MARKER_WIDTH: f32 = 2.0;
pub(super) const MOBILE_MARKER_X: f32 = 22.0;

pub(super) const BUTTON_SIZE: f32 = 44.0;
pub(super) const TILE_SIZE: f32 = 40.0;
pub(super) const TILE_SMALL_SIZE: f32 = 32.0;
pub(super) const TILE_ICON_SIZE: f32 = 18.0;
pub(super) const TILE_SMALL_ICON_SIZE: f32 = 16.0;

pub(super) const PREVIEW_GAP: Space = Space::units(5);
pub(super) const PREVIEW_STICKY_TOP: Space = Space::SECTION;
pub(super) const PREVIEW_KV_GAP: Space = Space::BLOCK;
pub(super) const FIELD_PAD_X: Space = Space::BLOCK;
pub(super) const FIELD_PAD_Y: Space = Space::BLOCK;

pub(super) fn is_wide(viewport_width: f32) -> bool {
    viewport_width > BREAKPOINT
}

pub(super) const fn columns(wide: bool) -> (f32, f32, f32) {
    if wide {
        (CARDS_COLUMN, DUE_COLUMN, ACTION_WIDTH)
    } else {
        (0.0, MOBILE_DUE_COLUMN, MOBILE_ACTION_WIDTH)
    }
}
