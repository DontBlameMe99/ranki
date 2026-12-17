#![cfg_attr(
    not(test),
    forbid(
        unsafe_code,
        unused_imports,
        unused_mut,
        dead_code,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::shadow_reuse,
        clippy::todo,
        clippy::unimplemented,
        clippy::dbg_macro,
        clippy::undocumented_unsafe_blocks,
        clippy::indexing_slicing,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::cast_precision_loss,
        clippy::arithmetic_side_effects,
        clippy::multiple_unsafe_ops_per_block,
        clippy::wildcard_imports,
        clippy::enum_glob_use,
        clippy::unused_result_ok,
        clippy::allow_attributes,
        clippy::missing_panics_doc,
        clippy::unsafe_derive_deserialize,
        clippy::cast_ptr_alignment,
        clippy::result_unit_err,
        clippy::or_fun_call,
        clippy::expect_fun_call,
        clippy::cast_lossless,
        clippy::vec_resize_to_zero,
        clippy::clone_on_ref_ptr,
        clippy::rc_buffer,
        clippy::arc_with_non_send_sync,
        clippy::wildcard_enum_match_arm,
        clippy::match_same_arms,
        clippy::single_match_else,
        clippy::missing_const_for_fn,
        clippy::redundant_pub_crate,
        clippy::option_if_let_else,
        clippy::needless_pass_by_ref_mut,
        clippy::integer_division,
        clippy::use_self,
        clippy::redundant_clone,
        clippy::collapsible_if,
        clippy::excessive_nesting,
        clippy::explicit_auto_deref,
        clippy::explicit_iter_loop,
        clippy::float_cmp,
        clippy::fn_params_excessive_bools,
        clippy::manual_pattern_char_comparison,
        clippy::needless_borrow,
        clippy::needless_pass_by_value,
        clippy::redundant_closure,
        clippy::semicolon_if_nothing_returned,
        clippy::struct_excessive_bools,
        clippy::struct_field_names,
        clippy::too_many_arguments,
        clippy::too_many_lines,
        clippy::type_complexity,
        clippy::unnecessary_wraps,
        clippy::unused_async_trait_impl,
        clippy::unused_self,
        clippy::useless_conversion
    )
)]
pub mod badge;
pub mod deck;
pub mod field;
pub mod fold;
pub mod icons;
pub mod look;
pub mod pointer;
pub mod popup;
pub mod screen;
pub mod segmented;
pub mod tags;
pub mod theme;
pub mod tip;
pub mod tone;

mod button;

pub use badge::{
    IconButton, icon, icon_tile, keycap, keycap_tinted, status_dot,
};
pub use button::{Button, ToolbarButton, button_keycap};
pub use deck::{label as deck_label, path as deck_path};
pub use field::{
    LabelledField, LineInput, SEARCH_WIDTH, SearchBar, SearchLayout, divider,
};
pub use look::{kit, tooltip_look};
pub use popup::{
    DialogKeys, Modal, PopupPlacement, close_on_outside_press, modal_actions,
    modal_scrim, popup, popup_backdrop,
};
pub use screen::{
    CardHeader, EmptyState, Page, PageHeader, page_title, panel_frame,
    scrolling_panel,
};
pub use segmented::Segmented;
pub use tags::CHIP_H;
pub use tip::{Tip, tip_layer};
pub use tone::{Shades, Tone, interaction, pressable, shades};
