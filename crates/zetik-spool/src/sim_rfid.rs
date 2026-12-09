//! Simulated UHF RFID encoder used by the virtual printer.

// Rust guideline compliant 2026-12-08

use serde::{Deserialize, Serialize};

use crate::protocol::FaultKind;

/// TID prefix of the simulated chip (Impinj class identifier `E2801160`).
const SIMULATED_TID_PREFIX: &str = "E2801160";

/// UHF tag encoded by the virtual printer's simulated RFID encoder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SimulatedTag {
    /// EPC bank contents as uppercase hex, as written by `^RFW`.
    pub epc_hex: String,
    /// Factory TID of the simulated chip as uppercase hex.
    pub tid_hex: String,
}

/// RFID commands found in one ZPL II label format.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RfidCommands {
    /// EPC hex payload of the `^RFW,H` write command.
    pub(crate) epc_hex: String,
    /// Whether the label asks for the EPC back through `^HV1`.
    pub(crate) read_back_epc: bool,
    /// Whether the label asks for the TID back through `^HV2`.
    pub(crate) read_back_tid: bool,
}

impl RfidCommands {
    /// Extracts the `^RFW` write and `^HV` read-back requests from a ZPL II label.
    ///
    /// Returns `None` when the label carries no `^RFW` write with a `^FD` payload.
    pub(crate) fn parse(label: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(label).ok()?;
        let write_start = text.find("^RFW,")?;
        let after_write = &text[write_start..];
        let data_start = after_write.find("^FD")? + 3;
        let data = &after_write[data_start..];
        let data_end = data.find("^FS")?;
        let epc_hex = data[..data_end].trim().to_ascii_uppercase();
        if epc_hex.is_empty() || !epc_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some(Self {
            epc_hex,
            read_back_epc: text.contains("^HV1,"),
            read_back_tid: text.contains("^HV2,"),
        })
    }
}

/// Returns the deterministic TID of the `index`-th chip for `seed`.
pub(crate) fn simulated_tid(seed: u32, index: usize) -> String {
    let offset = u32::try_from(index).unwrap_or(u32::MAX);
    format!("{SIMULATED_TID_PREFIX}{:08X}", seed.wrapping_add(offset))
}

/// Label voided by the simulated RFID encoder because of an injected fault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoidedLabel {
    /// Zero-based physical label index on the virtual printer.
    pub label_index: u64,
    /// RFID fault that voided the label.
    pub fault: FaultKind,
}

/// Returns the EPC a faulted chip reports back, or `None` when nothing answers.
///
/// A weak write clobbers the last 16-bit word; a read mismatch reports the
/// neighbor tag whose last nibble differs. Dead chips and missing inlays answer
/// nothing.
pub(crate) fn faulted_read_back_epc(fault: FaultKind, epc_hex: &str) -> Option<String> {
    let split = epc_hex.len().checked_sub(4)?;
    let (head, last_word) = epc_hex.split_at(split);
    match fault {
        FaultKind::WeakWrite => {
            let clobbered = if last_word == "0000" { "FFFF" } else { "0000" };
            Some(format!("{head}{clobbered}"))
        }
        FaultKind::ReadMismatch => {
            let (prefix, last) = epc_hex.split_at(epc_hex.len() - 1);
            let nibble = u8::from_str_radix(last, 16).ok()? ^ 1;
            Some(format!("{prefix}{nibble:X}"))
        }
        _ => None,
    }
}

/// Builds the host-bound `^HV` reply for an encoded tag.
pub(crate) fn read_back_reply(commands: &RfidCommands, tag: &SimulatedTag) -> Vec<u8> {
    let mut reply = String::new();
    if commands.read_back_epc {
        reply.push_str("EPC:");
        reply.push_str(&tag.epc_hex);
        reply.push_str("\r\n");
    }
    if commands.read_back_tid {
        reply.push_str("TID:");
        reply.push_str(&tag.tid_hex);
        reply.push_str("\r\n");
    }
    reply.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_ignores_labels_without_rfid_write() {
        assert_eq!(RfidCommands::parse(b"^XA^FO1,1^FDX^FS^XZ"), None);
    }

    #[test]
    fn parse_reads_write_payload_and_read_back_flags() {
        let commands =
            RfidCommands::parse(b"^XA^RFW,H,,,A^FD3174abcd^FS^FH_^HV1,8,EPC:,_0D_0A,L^FS^XZ");
        assert_eq!(
            commands,
            Some(RfidCommands {
                epc_hex: "3174ABCD".to_owned(),
                read_back_epc: true,
                read_back_tid: false,
            })
        );
    }

    #[test]
    fn faulted_read_back_epc_corrupts_or_silences_the_tag() {
        let epc = "3174257BF4499602D2001234";
        assert_eq!(
            faulted_read_back_epc(FaultKind::WeakWrite, epc).as_deref(),
            Some("3174257BF4499602D2000000")
        );
        assert_eq!(
            faulted_read_back_epc(FaultKind::ReadMismatch, epc).as_deref(),
            Some("3174257BF4499602D2001235")
        );
        assert_eq!(faulted_read_back_epc(FaultKind::DeadChip, epc), None);
        assert_eq!(faulted_read_back_epc(FaultKind::NoTag, epc), None);
    }

    #[test]
    fn simulated_tid_is_seeded_and_wraps() {
        assert_eq!(simulated_tid(0x1234_5678, 2), "E28011601234567A");
        assert_eq!(simulated_tid(u32::MAX, 1), "E280116000000000");
    }
}
