//! Strongly typed identifiers and schema version wrappers for `zetik-ir`.

// Rust guideline compliant 2026-10-09

use core::fmt::{Display, Formatter};
use core::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use zetik_crypto::{CONTENT_HASH_LEN, ContentHash};

use crate::error::IrError;

/// Canonical string literal for `LabelDocument` schema version 1.0.
pub const IR_VERSION_V1_0: &str = "1.0";

/// Canonical string literal for `LabelDocument` schema version 1.1 (RFID `filter_value`).
pub const IR_VERSION_V1_1: &str = "1.1";

/// Byte length of a 128-bit UUID value.
const UUID_BYTE_LEN: usize = 16;

/// Character length of a canonical hyphenated UUID string (`8-4-4-4-12`).
const UUID_STR_LEN: usize = 36;

/// Character length of a 64-byte `SHA-512` digest encoded as hexadecimal.
const COMMIT_HEX_LEN: usize = CONTENT_HASH_LEN * 2;

/// Supported `LabelDocument` intermediate representation schema versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum IrVersion {
    /// Original `LabelDocument` schema version `"1.0"`.
    V1_0,
    /// Current `LabelDocument` schema version `"1.1"`, adding RFID `filter_value`.
    #[default]
    V1_1,
}

impl IrVersion {
    /// Returns the canonical string representation of this IR schema version.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::V1_0 => IR_VERSION_V1_0,
            Self::V1_1 => IR_VERSION_V1_1,
        }
    }
}

impl Display for IrVersion {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for IrVersion {
    type Err = IrError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            IR_VERSION_V1_0 => Ok(Self::V1_0),
            IR_VERSION_V1_1 => Ok(Self::V1_1),
            other => Err(IrError::UnsupportedIrVersion {
                version: other.to_owned(),
            }),
        }
    }
}

impl Serialize for IrVersion {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for IrVersion {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::from_str(&raw).map_err(de::Error::custom)
    }
}

/// Owned 128-bit UUID identifying a `LabelDocument` without leaking third-party types.
///
/// Formats canonically as a lowercase hyphenated `8-4-4-4-12` UUID string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DocumentId([u8; UUID_BYTE_LEN]);

impl DocumentId {
    /// Constructs a [`DocumentId`] from raw 16-byte UUID material.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; UUID_BYTE_LEN]) -> Self {
        Self(bytes)
    }

    /// Borrows the raw 16-byte UUID representation.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; UUID_BYTE_LEN] {
        &self.0
    }

    /// Consumes the identifier and returns the raw 16-byte UUID representation.
    #[must_use]
    pub const fn into_bytes(self) -> [u8; UUID_BYTE_LEN] {
        self.0
    }
}

impl Display for DocumentId {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        for (idx, byte) in self.0.iter().enumerate() {
            if matches!(idx, 4 | 6 | 8 | 10) {
                f.write_str("-")?;
            }
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl FromStr for DocumentId {
    type Err = IrError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bytes = s.as_bytes();
        if bytes.len() != UUID_STR_LEN
            || bytes[8] != b'-'
            || bytes[13] != b'-'
            || bytes[18] != b'-'
            || bytes[23] != b'-'
        {
            return Err(IrError::InvalidDocumentId {
                input: s.to_owned(),
            });
        }

        let mut out = [0_u8; UUID_BYTE_LEN];
        let mut src_idx = 0_usize;
        for slot in &mut out {
            if matches!(src_idx, 8 | 13 | 18 | 23) {
                src_idx += 1;
            }
            let hi =
                decode_hex_nibble(bytes[src_idx]).ok_or_else(|| IrError::InvalidDocumentId {
                    input: s.to_owned(),
                })?;
            let lo = decode_hex_nibble(bytes[src_idx + 1]).ok_or_else(|| {
                IrError::InvalidDocumentId {
                    input: s.to_owned(),
                }
            })?;
            *slot = (hi << 4) | lo;
            src_idx += 2;
        }

        Ok(Self(out))
    }
}

impl Serialize for DocumentId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for DocumentId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::from_str(&raw).map_err(de::Error::custom)
    }
}

/// Owned 64-byte `SHA-512` digest identifying a canonical document revision.
///
/// Formats canonically as a 128-character lowercase hexadecimal string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CommitId([u8; CONTENT_HASH_LEN]);

impl CommitId {
    /// Constructs a [`CommitId`] from raw 64-byte `SHA-512` digest material.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; CONTENT_HASH_LEN]) -> Self {
        Self(bytes)
    }

    /// Borrows the raw 64-byte `SHA-512` digest.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; CONTENT_HASH_LEN] {
        &self.0
    }

    /// Consumes the digest and returns the raw 64-byte `SHA-512` bytes.
    #[must_use]
    pub const fn into_bytes(self) -> [u8; CONTENT_HASH_LEN] {
        self.0
    }
}

impl From<ContentHash> for CommitId {
    fn from(hash: ContentHash) -> Self {
        Self(hash.into_bytes())
    }
}

impl From<CommitId> for ContentHash {
    fn from(commit: CommitId) -> Self {
        Self::from_bytes(commit.0)
    }
}

impl AsRef<[u8]> for CommitId {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl Display for CommitId {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

impl FromStr for CommitId {
    type Err = IrError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let bytes = s.as_bytes();
        if bytes.len() != COMMIT_HEX_LEN {
            return Err(IrError::InvalidCommitId {
                input: s.to_owned(),
            });
        }

        let mut out = [0_u8; CONTENT_HASH_LEN];
        for (idx, slot) in out.iter_mut().enumerate() {
            let hi = decode_hex_nibble(bytes[idx * 2]).ok_or_else(|| IrError::InvalidCommitId {
                input: s.to_owned(),
            })?;
            let lo =
                decode_hex_nibble(bytes[idx * 2 + 1]).ok_or_else(|| IrError::InvalidCommitId {
                    input: s.to_owned(),
                })?;
            *slot = (hi << 4) | lo;
        }

        Ok(Self(out))
    }
}

impl Serialize for CommitId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for CommitId {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::from_str(&raw).map_err(de::Error::custom)
    }
}

/// Version-pinned Master Fragment reference (`<fragment_id>@<commit_id>`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FragmentRef {
    fragment_id: String,
    commit: CommitId,
}

impl FragmentRef {
    /// Constructs a validated [`FragmentRef`] from a fragment identifier and `SHA-512` commit.
    ///
    /// # Errors
    ///
    /// Returns [`IrError::InvalidFragmentRef`] if `fragment_id` is empty or contains
    /// whitespace or `@`.
    pub fn new(fragment_id: impl Into<String>, commit: CommitId) -> Result<Self, IrError> {
        let fragment_id = fragment_id.into();
        if !is_valid_fragment_id(&fragment_id) {
            return Err(IrError::InvalidFragmentRef {
                input: format!("{fragment_id}@{commit}"),
            });
        }
        Ok(Self {
            fragment_id,
            commit,
        })
    }

    /// Returns the logical Master Fragment identifier.
    #[must_use]
    pub fn fragment_id(&self) -> &str {
        &self.fragment_id
    }

    /// Returns the pinned `SHA-512` commit digest of the Master Fragment.
    #[must_use]
    pub const fn commit(&self) -> CommitId {
        self.commit
    }
}

impl Display for FragmentRef {
    fn fmt(&self, f: &mut Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}@{}", self.fragment_id, self.commit)
    }
}

impl FromStr for FragmentRef {
    type Err = IrError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let Some((fragment_id, commit_str)) = s.split_once('@') else {
            return Err(IrError::InvalidFragmentRef {
                input: s.to_owned(),
            });
        };

        if !is_valid_fragment_id(fragment_id) {
            return Err(IrError::InvalidFragmentRef {
                input: s.to_owned(),
            });
        }

        let commit = CommitId::from_str(commit_str).map_err(|_| IrError::InvalidFragmentRef {
            input: s.to_owned(),
        })?;

        Ok(Self {
            fragment_id: fragment_id.to_owned(),
            commit,
        })
    }
}

impl Serialize for FragmentRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for FragmentRef {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::from_str(&raw).map_err(de::Error::custom)
    }
}

fn is_valid_fragment_id(id: &str) -> bool {
    !id.is_empty() && !id.chars().any(|ch| ch.is_whitespace() || ch == '@')
}

const fn decode_hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
