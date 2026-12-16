//! A/B Root Slot identifiers and the partitions each slot owns.

// Rust guideline compliant 2026-12-12

use std::fmt;

/// One of the two immutable A/B Root Slots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SlotId {
    /// Slot A, the factory-installed slot.
    A,
    /// Slot B, the first update target.
    B,
}

impl SlotId {
    /// Both slots in canonical order.
    pub const ALL: [Self; 2] = [Self::A, Self::B];

    /// Returns the opposite slot (the passive slot when `self` is active).
    #[must_use]
    pub const fn other(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }

    /// Returns the lowercase file-name token (`"a"` or `"b"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::A => "a",
            Self::B => "b",
        }
    }

    /// Parses the lowercase file-name token produced by [`SlotId::as_str`].
    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "a" => Some(Self::A),
            "b" => Some(Self::B),
            _ => None,
        }
    }
}

impl fmt::Display for SlotId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::A => "A",
            Self::B => "B",
        })
    }
}

/// A block partition owned by one A/B Root Slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SlotPartition {
    /// The read-only root filesystem image.
    Root,
    /// The `dm-verity` hash tree protecting the root filesystem.
    Verity,
}

impl SlotPartition {
    /// Both partitions in canonical order.
    pub const ALL: [Self; 2] = [Self::Root, Self::Verity];

    /// Returns the lowercase file-name token (`"root"` or `"verity"`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Root => "root",
            Self::Verity => "verity",
        }
    }
}
