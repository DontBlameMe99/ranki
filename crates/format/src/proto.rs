//! Unknown fields survive decode and re-encode: messages are `DynamicMessage` values.

use std::sync::LazyLock;

use prost_reflect::DescriptorPool;
use prost_reflect::MessageDescriptor;

const DESCRIPTORS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/anki.pb"));

static POOL: LazyLock<DescriptorPool> = LazyLock::new(|| {
    let Ok(pool) = DescriptorPool::decode(DESCRIPTORS) else {
        unreachable!("the vendored schema forms a valid descriptor set")
    };
    pool
});

#[must_use]
pub fn message(full_name: &str) -> MessageDescriptor {
    let Some(found) = POOL.get_message_by_name(full_name) else {
        unreachable!("message names come from the vendored schema")
    };
    found
}
