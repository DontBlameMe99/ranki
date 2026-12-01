//! Anki's protobuf schema, built from the vendored files in `proto/`.
//!
//! Messages are read and written as `DynamicMessage` values so that fields this
//! build does not know about survive a decode and re-encode untouched.

use std::sync::LazyLock;

use prost_reflect::DescriptorPool;
use prost_reflect::MessageDescriptor;

const DESCRIPTORS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/anki.pb"));

static POOL: LazyLock<DescriptorPool> = LazyLock::new(|| {
    #[expect(
        clippy::expect_used,
        reason = "the descriptor set is compiled from the vendored schema"
    )]
    let pool = DescriptorPool::decode(DESCRIPTORS)
        .expect("the vendored schema forms a valid descriptor set");
    pool
});

#[must_use]
pub fn message(full_name: &str) -> MessageDescriptor {
    #[expect(
        clippy::expect_used,
        reason = "message names are constants from the vendored schema"
    )]
    let found = POOL.get_message_by_name(full_name).expect(full_name);
    found
}
