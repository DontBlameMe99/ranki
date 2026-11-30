//! The package version an export writes and the schema version it accepts.

use crate::FormatError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PackageVersion {
    Legacy1,
    Legacy2,
    Latest,
}

impl PackageVersion {
    pub(super) const fn collection_name(self) -> &'static str {
        match self {
            Self::Legacy1 => "collection.anki2",
            Self::Legacy2 => "collection.anki21",
            Self::Latest => "collection.anki21b",
        }
    }

    pub(super) const fn meta_byte(self) -> u8 {
        match self {
            Self::Legacy1 => 1,
            Self::Legacy2 => 2,
            Self::Latest => 3,
        }
    }

    pub(super) const fn from_byte(value: u64) -> Option<Self> {
        match value {
            1 => Some(Self::Legacy1),
            2 => Some(Self::Legacy2),
            3 => Some(Self::Latest),
            _ => None,
        }
    }

    pub(super) fn zstd(self) -> bool {
        self == Self::Latest
    }

    pub(super) fn protobuf_media_map(self) -> bool {
        self == Self::Latest
    }
}

pub fn choose_version(
    schema_version: i64,
    force_legacy: bool,
) -> Result<PackageVersion, FormatError> {
    match schema_version {
        11 => Ok(PackageVersion::Legacy2),
        18 if force_legacy => Err(FormatError::new(
            "a schema-18 collection cannot be exported as a legacy package",
        )),
        18 => Ok(PackageVersion::Latest),
        other => Err(FormatError::new(format!(
            "unsupported collection schema version: {other}"
        ))),
    }
}
