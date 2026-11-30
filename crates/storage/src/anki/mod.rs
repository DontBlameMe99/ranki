#![expect(
    clippy::excessive_nesting,
    clippy::redundant_pub_crate,
    reason = "protobuf decoding walks nested Anki messages"
)]
//! Anki's value encodings: ids, guids, field separators and checksums.

mod deck;
mod fields;
mod html;
mod proto;
mod time;

pub use deck::*;
pub use fields::*;
pub use html::*;
pub use proto::*;
pub use time::*;
