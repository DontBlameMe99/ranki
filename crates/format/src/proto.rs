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

pub fn read_varint(bytes: &[u8], position: &mut usize) -> Option<u64> {
    let mut value = 0_u64;
    let mut shift = 0_u32;
    loop {
        let byte = *bytes.get(*position)?;
        *position = position.checked_add(1)?;
        value =
            value.checked_add(u64::from(byte & 0x7f).checked_shl(shift)?)?;
        if byte & 0x80 == 0 {
            return Some(value);
        }
        shift = shift.checked_add(7)?;
    }
}

pub fn append_varint(bytes: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        bytes.push(u8::try_from(value & 0x7f).unwrap_or(0) | 0x80);
        value >>= 7;
    }
    bytes.push(u8::try_from(value).unwrap_or(0));
}
