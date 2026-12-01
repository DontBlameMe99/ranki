//! Measured geometry from the browse mockup.

pub(super) const PAGE_MAX_WIDTH: f32 = 1240.0;
pub(super) const PAGE_PAD_X_DESKTOP: f32 = 32.0;
pub(super) const PAGE_PAD_X_MOBILE: f32 = 16.0;
pub(super) const PAGE_PAD_TOP_DESKTOP: f32 = 40.0;
pub(super) const PAGE_PAD_TOP_MOBILE: f32 = 24.0;
pub(super) const PAGE_PAD_BOTTOM_DESKTOP: f32 = 64.0;
pub(super) const PAGE_PAD_BOTTOM_MOBILE: f32 = 48.0;
pub(super) const PAGE_GAP: f32 = 28.0;
pub(super) const BREAKPOINT: f32 = 960.0;

pub(super) const HEADER_GAP: f32 = 24.0;
pub(super) const TITLE_SIZE: f32 = 28.0;
pub(super) const TITLE_TRACKING: f32 = -0.28;
pub(super) const SEARCH_WIDTH: f32 = 420.0;
pub(super) const SEARCH_HEIGHT: f32 = 48.0;
pub(super) const SEARCH_RADIUS: f32 = 14.0;
pub(super) const SEARCH_ICON_X: f32 = 16.0;
pub(super) const SEARCH_TEXT_X: f32 = 47.0;

pub(super) const GRID_GAP: f32 = 24.0;
pub(super) const PREVIEW_WIDTH: f32 = 340.0;
pub(super) const PANEL_RADIUS: f32 = 20.0;
pub(super) const TABLE_MIN_HEIGHT: f32 = 140.0;
pub(super) const MOBILE_PREVIEW_MIN_HEIGHT: f32 = 160.0;

pub(super) const HEADER_ROW_HEIGHT: f32 = 44.0;
pub(super) const ROW_MIN_HEIGHT: f32 = 60.0;
pub(super) const ROW_PAD_LEFT: f32 = 12.0;
pub(super) const ROW_PAD_RIGHT: f32 = 8.0;
pub(super) const ROW_GAP: f32 = 8.0;
pub(super) const CARDS_COLUMN: f32 = 88.0;
pub(super) const DUE_COLUMN: f32 = 72.0;
pub(super) const ACTION_WIDTH: f32 = 48.0;
pub(super) const MOBILE_DUE_COLUMN: f32 = 56.0;
pub(super) const MOBILE_ACTION_WIDTH: f32 = 44.0;

pub(super) const NAME_GAP: f32 = 12.0;
pub(super) const SUB_INDENT: f32 = 44.0;
pub(super) const CARD_INDENT: f32 = 96.0;
pub(super) const MOBILE_SUB_INDENT: f32 = 12.0;
pub(super) const MOBILE_CARD_INDENT: f32 = 32.0;
pub(super) const MARKER_X: f32 = 34.0;
pub(super) const CARD_MARKER_X: f32 = 78.0;
pub(super) const MOBILE_MARKER_X: f32 = 22.0;
pub(super) const MOBILE_CARD_MARKER_X: f32 = 38.0;
pub(super) const MARKER_WIDTH: f32 = 2.0;

pub(super) const CHECKBOX_SIZE: f32 = 20.0;
pub(super) const CHECKBOX_RADIUS: f32 = 6.0;
pub(super) const CHECKBOX_ICON_SIZE: f32 = 12.0;
pub(super) const BAR_HEIGHT: f32 = 40.0;
pub(super) const BAR_GAP: f32 = 12.0;

pub(super) const BUTTON_SIZE: f32 = 44.0;
pub(super) const BUTTON_RADIUS: f32 = 10.0;
pub(super) const TILE_SIZE: f32 = 40.0;
pub(super) const TILE_SMALL_SIZE: f32 = 32.0;
pub(super) const TILE_RADIUS: f32 = 12.0;
pub(super) const TILE_SMALL_RADIUS: f32 = 10.0;
pub(super) const TILE_ICON_SIZE: f32 = 18.0;
pub(super) const TILE_SMALL_ICON_SIZE: f32 = 16.0;

pub(super) const PREVIEW_GAP: f32 = 20.0;
pub(super) const PREVIEW_STICKY_TOP: f32 = 24.0;
pub(super) const PREVIEW_KV_GAP: f32 = 16.0;
pub(super) const FIELD_PAD_X: f32 = 16.0;
pub(super) const FIELD_PAD_Y: f32 = 14.0;
pub(super) const FIELD_BORDER: f32 = 1.0;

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
