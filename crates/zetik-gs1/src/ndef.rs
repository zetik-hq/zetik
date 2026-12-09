//! NFC Forum NDEF URI record carrying a GS1 Digital Link.
//!
//! Builds the single-record NDEF message an NFC tag stores so a phone opens the
//! Digital Link. The URI is the canonical Digital Link, AI `91` KMAC tag
//! included, so the tag stays verifiable after a read.

// Rust guideline compliant 2026-10-09

use crate::digital_link::{DigitalLinkError, DigitalLinkUri};
use crate::error::Gs1Error;

/// Message Begin flag (NFC Forum NDEF 1.0, Section 3.2.1).
const FLAG_MB: u8 = 0x80;

/// Message End flag; with `FLAG_MB` it marks a single-record message.
const FLAG_ME: u8 = 0x40;

/// Chunk Flag; chunked records are not used for a URI this size.
const FLAG_CF: u8 = 0x20;

/// Short Record flag: the payload length fits in one byte.
const FLAG_SR: u8 = 0x10;

/// ID Length flag; the Digital Link record carries no record ID.
const FLAG_IL: u8 = 0x08;

/// Mask of the 3-bit Type Name Format field.
const TNF_MASK: u8 = 0x07;

/// TNF value for an NFC Forum well-known type such as `U`.
const TNF_WELL_KNOWN: u8 = 0x01;

/// Record type of the NFC Forum URI Record Type Definition.
const URI_RECORD_TYPE: u8 = b'U';

/// Largest payload a short record can declare.
const SHORT_RECORD_MAX_PAYLOAD: usize = 0xFF;

/// URI identifier codes usable for a Digital Link, from the URI RTD table.
///
/// A Digital Link is always `http` or `https`, so only these prefixes apply.
/// Longer prefixes come first so the encoder picks the shortest payload.
const URI_PREFIXES: [(u8, &str); 4] = [
    (0x02, "https://www."),
    (0x01, "http://www."),
    (0x04, "https://"),
    (0x03, "http://"),
];

/// Identifier code meaning the payload holds the full, unabbreviated URI.
const NO_PREFIX: u8 = 0x00;

/// Uppercase hexadecimal digits, matching the EPC hex convention.
const HEX_DIGITS: &[u8; 16] = b"0123456789ABCDEF";

fn invalid(reason: impl Into<String>) -> Gs1Error {
    Gs1Error::InvalidNdef {
        reason: reason.into(),
    }
}

/// NFC Forum NDEF URI record that carries a GS1 Digital Link.
///
/// The record is a complete single-record NDEF message (`MB` and `ME` set,
/// well-known type `U`). It is a short record when the payload fits in 255
/// bytes, and a normal record with a 4-byte payload length otherwise.
///
/// # Examples
///
/// ```
/// use zetik_gs1::{DigitalLinkUri, NdefUriRecord};
///
/// let link = DigitalLinkUri::builder("id.gs1.org")
///     .element("01", "09506000134352")
///     .build()
///     .expect("valid Digital Link");
/// let record = NdefUriRecord::from_digital_link(&link).expect("NDEF record");
///
/// assert_eq!(record.identifier_code(), 0x04); // "https://"
/// assert_eq!(record.to_digital_link().expect("round trip"), link);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NdefUriRecord {
    bytes: Vec<u8>,
    uri: String,
    identifier_code: u8,
}

impl NdefUriRecord {
    /// Builds the NDEF URI record for a validated Digital Link.
    ///
    /// The URI is the link's canonical form, so an AI `91` KMAC tag is
    /// carried verbatim. The longest matching URI identifier code replaces
    /// the scheme prefix to save tag memory.
    ///
    /// # Errors
    ///
    /// Returns [`Gs1Error::InvalidNdef`] if the payload exceeds the 4-byte
    /// NDEF payload length field.
    pub fn from_digital_link(link: &DigitalLinkUri) -> Result<Self, Gs1Error> {
        let uri = link.as_str();
        let (identifier_code, rest) = URI_PREFIXES
            .iter()
            .find_map(|&(code, prefix)| uri.strip_prefix(prefix).map(|rest| (code, rest)))
            .unwrap_or((NO_PREFIX, uri));

        let payload_len = rest.len() + 1;
        let mut bytes = Vec::with_capacity(payload_len + 7);
        if payload_len <= SHORT_RECORD_MAX_PAYLOAD {
            let short_len = u8::try_from(payload_len)
                .map_err(|_| invalid("short record payload length overflow"))?;
            bytes.extend_from_slice(&[FLAG_MB | FLAG_ME | FLAG_SR | TNF_WELL_KNOWN, 1, short_len]);
        } else {
            let long_len = u32::try_from(payload_len)
                .map_err(|_| invalid("payload exceeds the 4-byte NDEF length field"))?;
            bytes.extend_from_slice(&[FLAG_MB | FLAG_ME | TNF_WELL_KNOWN, 1]);
            bytes.extend_from_slice(&long_len.to_be_bytes());
        }
        bytes.push(URI_RECORD_TYPE);
        bytes.push(identifier_code);
        bytes.extend_from_slice(rest.as_bytes());

        Ok(Self {
            bytes,
            uri: uri.to_owned(),
            identifier_code,
        })
    }

    /// Parses a single-record NDEF message holding a URI record.
    ///
    /// Accepts the identifier codes a Digital Link can use (`0x00` to
    /// `0x04`). The URI is not checked against the Digital Link grammar;
    /// call [`Self::to_digital_link`] for that.
    ///
    /// # Errors
    ///
    /// Returns [`Gs1Error::InvalidNdef`] if the bytes are truncated, are not
    /// a single unchunked well-known `U` record without ID, declare a payload
    /// length that does not match, use another identifier code, or hold a
    /// URI that is not UTF-8.
    pub fn parse(bytes: &[u8]) -> Result<Self, Gs1Error> {
        let (&header, rest) = bytes
            .split_first()
            .ok_or_else(|| invalid("record is empty"))?;
        if header & (FLAG_MB | FLAG_ME) != FLAG_MB | FLAG_ME {
            return Err(invalid(
                "record must be a single-record message (MB and ME set)",
            ));
        }
        if header & FLAG_CF != 0 {
            return Err(invalid("chunked records are not supported"));
        }
        if header & FLAG_IL != 0 {
            return Err(invalid("records with an ID field are not supported"));
        }
        if header & TNF_MASK != TNF_WELL_KNOWN {
            return Err(invalid(
                "type name format must be NFC Forum well-known (0x01)",
            ));
        }

        let (&type_len, rest) = rest
            .split_first()
            .ok_or_else(|| invalid("record is truncated before the type length"))?;
        let (payload_len, rest) = if header & FLAG_SR != 0 {
            let (&len, rest) = rest
                .split_first()
                .ok_or_else(|| invalid("record is truncated before the payload length"))?;
            (usize::from(len), rest)
        } else {
            let (len, rest) = rest
                .split_first_chunk::<4>()
                .ok_or_else(|| invalid("record is truncated before the payload length"))?;
            let len = usize::try_from(u32::from_be_bytes(*len))
                .map_err(|_| invalid("payload length does not fit in memory"))?;
            (len, rest)
        };

        if type_len != 1 {
            return Err(invalid("record type must be the single byte `U`"));
        }
        let (&record_type, payload) = rest
            .split_first()
            .ok_or_else(|| invalid("record is truncated before the type"))?;
        if record_type != URI_RECORD_TYPE {
            return Err(invalid("record type must be `U` (URI)"));
        }
        if payload.len() != payload_len {
            return Err(invalid(format!(
                "payload length field says {payload_len} bytes, record holds {}",
                payload.len()
            )));
        }

        let (&identifier_code, uri_rest) = payload
            .split_first()
            .ok_or_else(|| invalid("payload is missing the URI identifier code"))?;
        let prefix = if identifier_code == NO_PREFIX {
            ""
        } else {
            URI_PREFIXES
                .iter()
                .find(|&&(code, _)| code == identifier_code)
                .map(|&(_, prefix)| prefix)
                .ok_or_else(|| {
                    invalid(format!(
                        "URI identifier code 0x{identifier_code:02X} is not used by a GS1 Digital Link"
                    ))
                })?
        };
        let uri_rest =
            std::str::from_utf8(uri_rest).map_err(|_| invalid("URI is not valid UTF-8"))?;

        Ok(Self {
            bytes: bytes.to_vec(),
            uri: format!("{prefix}{uri_rest}"),
            identifier_code,
        })
    }

    /// Returns the full NDEF message bytes to write to the NFC tag.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Returns the NDEF message bytes as uppercase hexadecimal.
    #[must_use]
    pub fn to_hex(&self) -> String {
        let mut out = String::with_capacity(self.bytes.len() * 2);
        for &byte in &self.bytes {
            out.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
            out.push(char::from(HEX_DIGITS[usize::from(byte & 0x0F)]));
        }
        out
    }

    /// Returns the full URI the record expands to, prefix included.
    #[must_use]
    pub fn uri(&self) -> &str {
        &self.uri
    }

    /// Returns the URI identifier code that abbreviates the URI prefix.
    #[must_use]
    pub const fn identifier_code(&self) -> u8 {
        self.identifier_code
    }

    /// Returns `true` when the record uses the 1-byte short payload length.
    #[must_use]
    pub fn is_short_record(&self) -> bool {
        self.bytes
            .first()
            .is_some_and(|header| header & FLAG_SR != 0)
    }

    /// Parses the record's URI back into a validated GS1 Digital Link.
    ///
    /// # Errors
    ///
    /// Returns [`DigitalLinkError`] if the URI is not a valid GS1 Digital Link.
    pub fn to_digital_link(&self) -> Result<DigitalLinkUri, DigitalLinkError> {
        DigitalLinkUri::parse(&self.uri)
    }
}
