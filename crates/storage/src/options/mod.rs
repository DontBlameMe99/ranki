#![expect(
    clippy::absolute_paths,
    clippy::missing_const_for_fn,
    clippy::or_fun_call,
    clippy::redundant_closure,
    clippy::shadow_reuse,
    clippy::similar_names,
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::wildcard_enum_match_arm,
    reason = "Anki codecs mirror the stored JSON and protobuf shapes"
)]
//! Codec between Anki deck options and their stored JSON/protobuf forms.

mod codec;
mod deck;
mod preset;
mod store;

pub use deck::*;
pub use preset::*;
pub use store::*;
