#![expect(
    clippy::absolute_paths,
    clippy::excessive_nesting,
    clippy::indexing_slicing,
    clippy::map_unwrap_or,
    clippy::match_same_arms,
    clippy::missing_const_for_fn,
    clippy::needless_pass_by_value,
    clippy::shadow_reuse,
    clippy::struct_excessive_bools,
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::type_complexity,
    reason = "the card pipeline and Rune view builders favor direct trees and plain data"
)]
//! Card bodies: note fields turned into drawable blocks.

mod content;
mod markup;
mod math;
mod media;
mod metrics;
mod occlusion;
mod render;
mod runs;
mod template;
mod view;

#[cfg(test)]
mod fixtures;

pub use content::{Side, TextRun};
pub use media::{media_column, media_refs};
pub use metrics::{MIN_STAGE_TEXT_SIZE, stage_text_sizes};
pub use render::{Cache, Rendered, render, render_preview};
pub use view::{field_view, view};
