//! EPC binary encoding and decoding for RAIN RFID tags (GS1 TDS 2.3).
//!
//! Every routine uses pure integer arithmetic on a `u128` holding the
//! 96-bit EPC bank. No floating point is involved.

// Rust guideline compliant 2026-10-09

use std::fmt;
use std::str::FromStr;

use crate::check_digit::{compute_mod10_check_digit, validate_sscc};
use crate::error::Gs1Error;

/// Number of bits in a 96-bit EPC bank.
const EPC96_BITS: u32 = 96;

/// Number of hex digits in a 96-bit EPC bank.
const EPC96_HEX_LEN: usize = 24;

/// SSCC-96 header byte (TDS 2.3 Table 14-1).
const SSCC96_HEADER: u128 = 0x31;

/// Width of the trailing reserved field of SSCC-96 (TDS 2.3 Table 14-3).
const SSCC96_RESERVED_BITS: u32 = 24;

/// Number of digits shared by company prefix and serial reference in an SSCC.
const SSCC_PREFIX_AND_REFERENCE_DIGITS: usize = 17;

/// SSCC-96 partition table (TDS 2.3 Table 14-4).
///
/// Indexed by partition value `0..=6`: `(company prefix digits, company prefix
/// bits, serial reference digits, serial reference bits)`.
const SSCC96_PARTITIONS: [(usize, u32, usize, u32); 7] = [
    (12, 40, 5, 18),
    (11, 37, 6, 21),
    (10, 34, 7, 24),
    (9, 30, 8, 28),
    (8, 27, 9, 31),
    (7, 24, 10, 34),
    (6, 20, 11, 38),
];

/// Highest EPC filter value (3-bit field).
const MAX_FILTER_VALUE: u8 = 7;

fn invalid(reason: impl Into<String>) -> Gs1Error {
    Gs1Error::InvalidEpc {
        reason: reason.into(),
    }
}

/// A 96-bit EPC memory bank value.
///
/// Parses from and formats to 24 uppercase hexadecimal digits, the form
/// RFID printers write and read back.
///
/// # Examples
///
/// ```
/// use zetik_gs1::Epc96;
///
/// let epc: Epc96 = "3174257bf4499602d2000000".parse().expect("valid hex");
/// assert_eq!(epc.to_hex(), "3174257BF4499602D2000000");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Epc96(u128);

impl Epc96 {
    /// Returns the EPC as 24 uppercase hexadecimal digits.
    #[must_use]
    pub fn to_hex(self) -> String {
        format!("{:024X}", self.0)
    }

    /// Returns bits `[offset, offset + width)` counted from the most significant bit.
    fn field(self, offset: u32, width: u32) -> u128 {
        let shift = EPC96_BITS - offset - width;
        (self.0 >> shift) & ((1_u128 << width) - 1)
    }
}

impl fmt::Display for Epc96 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:024X}", self.0)
    }
}

impl FromStr for Epc96 {
    type Err = Gs1Error;

    fn from_str(hex: &str) -> Result<Self, Self::Err> {
        if hex.len() != EPC96_HEX_LEN || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(invalid(format!(
                "EPC-96 must be exactly {EPC96_HEX_LEN} hexadecimal digits"
            )));
        }
        u128::from_str_radix(hex, 16)
            .map(Self)
            .map_err(|_| invalid("EPC-96 hex could not be parsed"))
    }
}

/// An SSCC-96 identity: filter value, company prefix, and serial reference.
///
/// The serial reference includes the SSCC extension digit as its first
/// digit, as in the pure identity URI `urn:epc:id:sscc:CompanyPrefix.SerialReference`.
///
/// # Examples
///
/// ```
/// use zetik_gs1::Sscc96;
///
/// let sscc = Sscc96::new(3, "0614141", "1234567890").expect("valid");
/// assert_eq!(sscc.encode().to_hex(), "3174257BF4499602D2000000");
/// assert_eq!(sscc.sscc(), "106141412345678908");
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Sscc96 {
    filter: u8,
    partition: u8,
    company_prefix: String,
    serial_reference: String,
}

impl Sscc96 {
    /// Builds an SSCC-96 identity from its TDS fields.
    ///
    /// `company_prefix` must hold 6 to 12 digits, and `serial_reference` the
    /// remaining `17 - company_prefix.len()` digits, extension digit first.
    ///
    /// # Errors
    ///
    /// Returns [`Gs1Error::InvalidEpc`] if `filter` exceeds 7, a field holds a
    /// non-digit, or the field lengths do not match a partition.
    pub fn new(filter: u8, company_prefix: &str, serial_reference: &str) -> Result<Self, Gs1Error> {
        if filter > MAX_FILTER_VALUE {
            return Err(invalid(format!(
                "filter value {filter} exceeds {MAX_FILTER_VALUE}"
            )));
        }
        if !is_ascii_digits(company_prefix) || !is_ascii_digits(serial_reference) {
            return Err(invalid(
                "company prefix and serial reference must contain only ASCII digits",
            ));
        }
        let partition = SSCC96_PARTITIONS
            .iter()
            .position(|&(prefix_digits, _, _, _)| prefix_digits == company_prefix.len())
            .ok_or_else(|| invalid("company prefix must hold 6 to 12 digits"))?;
        let (_, _, reference_digits, _) = SSCC96_PARTITIONS[partition];
        if serial_reference.len() != reference_digits {
            return Err(invalid(format!(
                "serial reference must hold {reference_digits} digits for a {}-digit company prefix",
                company_prefix.len()
            )));
        }
        Ok(Self {
            filter,
            partition: u8::try_from(partition).map_err(|_| invalid("partition out of range"))?,
            company_prefix: company_prefix.to_owned(),
            serial_reference: serial_reference.to_owned(),
        })
    }

    /// Builds an SSCC-96 identity from an 18-digit SSCC and its company prefix.
    ///
    /// # Errors
    ///
    /// Returns [`Gs1Error::InvalidCheckDigitInput`] or [`Gs1Error::InvalidCheckDigit`]
    /// if `sscc` is not a valid SSCC, and [`Gs1Error::InvalidEpc`] if it does not
    /// carry `company_prefix` or the other fields are invalid.
    pub fn from_sscc(filter: u8, company_prefix: &str, sscc: &str) -> Result<Self, Gs1Error> {
        validate_sscc(sscc)?;
        let prefix_end = 1 + company_prefix.len();
        if sscc.get(1..prefix_end) != Some(company_prefix) {
            return Err(invalid(format!(
                "SSCC {sscc} does not carry company prefix {company_prefix}"
            )));
        }
        let extension_digit = &sscc[..1];
        let reference_tail = sscc
            .get(prefix_end..SSCC_PREFIX_AND_REFERENCE_DIGITS)
            .ok_or_else(|| invalid("company prefix is longer than the SSCC allows"))?;
        Self::new(
            filter,
            company_prefix,
            &format!("{extension_digit}{reference_tail}"),
        )
    }

    /// Returns the 3-bit filter value.
    #[must_use]
    pub fn filter(&self) -> u8 {
        self.filter
    }

    /// Returns the partition value (`0` for a 12-digit prefix, `6` for 6 digits).
    #[must_use]
    pub fn partition(&self) -> u8 {
        self.partition
    }

    /// Returns the GS1 company prefix digits.
    #[must_use]
    pub fn company_prefix(&self) -> &str {
        &self.company_prefix
    }

    /// Returns the serial reference digits, extension digit first.
    #[must_use]
    pub fn serial_reference(&self) -> &str {
        &self.serial_reference
    }

    /// Returns the 18-digit SSCC, check digit included.
    #[must_use]
    pub fn sscc(&self) -> String {
        let (extension_digit, reference_tail) = self.serial_reference.split_at(1);
        let payload = format!("{extension_digit}{}{reference_tail}", self.company_prefix);
        // The payload holds 17 ASCII digits by construction, so the check digit always computes.
        let check = compute_mod10_check_digit(&payload).unwrap_or_default();
        format!("{payload}{check}")
    }

    /// Returns the pure identity URI, e.g. `urn:epc:id:sscc:0614141.1234567890`.
    #[must_use]
    pub fn pure_identity_uri(&self) -> String {
        format!(
            "urn:epc:id:sscc:{}.{}",
            self.company_prefix, self.serial_reference
        )
    }

    /// Returns the EPC tag URI, e.g. `urn:epc:tag:sscc-96:3.0614141.1234567890`.
    #[must_use]
    pub fn tag_uri(&self) -> String {
        format!(
            "urn:epc:tag:sscc-96:{}.{}.{}",
            self.filter, self.company_prefix, self.serial_reference
        )
    }

    /// Encodes the identity into its 96-bit EPC bank value.
    #[must_use]
    pub fn encode(&self) -> Epc96 {
        let (_, prefix_bits, _, reference_bits) = SSCC96_PARTITIONS[usize::from(self.partition)];
        // Both fields hold at most 12 digits, validated in `new`, so they fit in a u128.
        let prefix = parse_digits(&self.company_prefix);
        let reference = parse_digits(&self.serial_reference);
        let mut bits = SSCC96_HEADER;
        bits = (bits << 3) | u128::from(self.filter);
        bits = (bits << 3) | u128::from(self.partition);
        bits = (bits << prefix_bits) | prefix;
        bits = (bits << reference_bits) | reference;
        Epc96(bits << SSCC96_RESERVED_BITS)
    }
}

/// A decoded 96-bit EPC, one variant per supported scheme.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum DecodedEpc {
    /// Serial Shipping Container Code, 96-bit encoding.
    Sscc96(Sscc96),
}

/// Decodes a 96-bit EPC bank value into its GS1 identity.
///
/// # Examples
///
/// ```
/// use zetik_gs1::{DecodedEpc, Epc96, decode_epc96};
///
/// let epc: Epc96 = "3174257BF4499602D2000000".parse().expect("valid hex");
/// let Ok(DecodedEpc::Sscc96(sscc)) = decode_epc96(epc) else {
///     panic!("expected an SSCC-96 EPC");
/// };
/// assert_eq!(sscc.pure_identity_uri(), "urn:epc:id:sscc:0614141.1234567890");
/// ```
///
/// # Errors
///
/// Returns [`Gs1Error::InvalidEpc`] if the header names an unsupported scheme,
/// the partition is reserved, or a field exceeds its decimal digit count.
pub fn decode_epc96(epc: Epc96) -> Result<DecodedEpc, Gs1Error> {
    match epc.field(0, 8) {
        SSCC96_HEADER => decode_sscc96(epc).map(DecodedEpc::Sscc96),
        header => Err(invalid(format!("unsupported EPC header 0x{header:02X}"))),
    }
}

fn decode_sscc96(epc: Epc96) -> Result<Sscc96, Gs1Error> {
    let filter = epc.field(8, 3);
    let partition = epc.field(11, 3);
    let &(prefix_digits, prefix_bits, reference_digits, reference_bits) =
        usize::try_from(partition)
            .ok()
            .and_then(|index| SSCC96_PARTITIONS.get(index))
            .ok_or_else(|| invalid(format!("SSCC-96 partition {partition} is reserved")))?;
    let prefix = epc.field(14, prefix_bits);
    let reference = epc.field(14 + prefix_bits, reference_bits);
    let company_prefix = format_digits(prefix, prefix_digits)?;
    let serial_reference = format_digits(reference, reference_digits)?;
    let filter = u8::try_from(filter).map_err(|_| invalid("filter out of range"))?;
    Sscc96::new(filter, &company_prefix, &serial_reference)
}

fn is_ascii_digits(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn parse_digits(digits: &str) -> u128 {
    digits
        .bytes()
        .fold(0_u128, |acc, byte| acc * 10 + u128::from(byte - b'0'))
}

fn format_digits(value: u128, digits: usize) -> Result<String, Gs1Error> {
    let text = format!("{value:0digits$}");
    if text.len() > digits {
        return Err(invalid(format!(
            "decoded field {value} exceeds {digits} decimal digits"
        )));
    }
    Ok(text)
}
