#![expect(
    clippy::absolute_paths,
    clippy::excessive_nesting,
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
mod css;
mod markup;
mod math;
mod media;
mod metrics;
mod occlusion;
mod render;
mod runs;
mod template;
mod typing;
mod view;

#[cfg(test)]
mod fixtures;

pub use content::Side;
pub use media::{
    MediaKind, media_column, media_path, media_refs, picture_size,
};
pub use metrics::{MIN_STAGE_TEXT_SIZE, stage_text_sizes};
pub use occlusion::occlusion_media;
pub use render::{Cache, Rendered, build, render};
pub use view::{body_parts, field_view, typing_box, typing_comparison, view};
