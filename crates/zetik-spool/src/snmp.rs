//! Pure-Rust SNMPv1/v2c BER codec and Printer-MIB status client.

// Rust guideline compliant 2026-12-08

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::net::UdpSocket;

use crate::error::SpoolError;

/// `SNMPv2-MIB::sysDescr.0` OID.
pub const OID_SYS_DESCR: &[u32] = &[1, 3, 6, 1, 2, 1, 1, 1, 0];
/// `HOST-RESOURCES-MIB::hrPrinterStatus.1` OID (3=idle, 4=printing, 5=warning).
pub const OID_HR_PRINTER_STATUS: &[u32] = &[1, 3, 6, 1, 2, 1, 25, 3, 5, 1, 1, 1];
/// `HOST-RESOURCES-MIB::hrPrinterDetectedErrorState.1` OID.
pub const OID_HR_PRINTER_ERROR_STATE: &[u32] = &[1, 3, 6, 1, 2, 1, 25, 3, 5, 1, 2, 1];
/// `Printer-MIB::prtMarkerLifeCount.1.1` OID.
pub const OID_PRT_MARKER_LIFE_COUNT: &[u32] = &[1, 3, 6, 1, 2, 1, 43, 10, 2, 1, 4, 1, 1];
/// `Printer-MIB::prtConsoleDisplayBufferText.1.1` OID.
pub const OID_PRT_CONSOLE_DISPLAY: &[u32] = &[1, 3, 6, 1, 2, 1, 43, 16, 5, 1, 2, 1, 1];

// ASN.1 BER universal and SNMP context-specific tags.
const TAG_INTEGER: u8 = 0x02;
const TAG_OCTET_STRING: u8 = 0x04;
const TAG_NULL: u8 = 0x05;
const TAG_OID: u8 = 0x06;
const TAG_SEQUENCE: u8 = 0x30;
const TAG_COUNTER32: u8 = 0x41;
const TAG_GET_REQUEST: u8 = 0xA0;
const TAG_GET_RESPONSE: u8 = 0xA2;

/// Maximum UDP datagram size for local SNMP status queries.
const MAX_SNMP_DATAGRAM: usize = 2048;

/// Typed value returned by an SNMP GET response varbind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SnmpValue {
    /// Signed 64-bit ASN.1 integer.
    Integer(i64),
    /// Unsigned 32-bit SNMP `Counter32`.
    Counter32(u32),
    /// Raw ASN.1 octet string.
    OctetString(Vec<u8>),
    /// ASN.1 NULL value.
    Null,
}

/// Aggregated Printer-MIB and Host-Resources-MIB status snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnmpStatus {
    /// `hrPrinterStatus`: 3 = idle, 4 = printing, 5 = warning/fault.
    pub hr_printer_status: i64,
    /// `hrPrinterDetectedErrorState` RFC 3805 bitmask bytes.
    pub detected_error_state: Vec<u8>,
    /// `prtMarkerLifeCount` cumulative label counter.
    pub marker_life_count: u64,
    /// `prtConsoleDisplayBufferText` status banner.
    pub console_display: String,
    /// `sysDescr` printer identification string.
    pub sys_descr: String,
}

impl SnmpStatus {
    /// Returns a human-readable fault reason when SNMP indicates a printer error state.
    #[must_use]
    pub fn fault_reason(&self) -> Option<String> {
        let has_error_bits = self.detected_error_state.iter().any(|&b| b != 0);
        if self.hr_printer_status == 5 || has_error_bits {
            let banner = self.console_display.trim();
            if banner.is_empty() {
                Some(format!(
                    "snmp_fault(hrPrinterStatus={})",
                    self.hr_printer_status
                ))
            } else {
                Some(format!("snmp_fault({banner})"))
            }
        } else {
            None
        }
    }
}

/// Decoded SNMP GET request message.
#[derive(Debug, Clone)]
pub(crate) struct SnmpRequest {
    pub(crate) version: i64,
    pub(crate) community: String,
    pub(crate) request_id: i64,
    pub(crate) oids: Vec<Vec<u32>>,
}

/// Queries standard Printer-MIB status OIDs over UDP `SNMPv2c`.
///
/// # Errors
/// Returns [`SpoolError::Io`], [`SpoolError::Timeout`], or [`SpoolError::Protocol`]
/// if the UDP exchange fails or the agent returns malformed BER.
pub async fn query_snmp_status(
    addr: SocketAddr,
    community: &str,
    timeout: Duration,
) -> Result<SnmpStatus, SpoolError> {
    let oids = [
        OID_HR_PRINTER_STATUS,
        OID_HR_PRINTER_ERROR_STATE,
        OID_PRT_MARKER_LIFE_COUNT,
        OID_PRT_CONSOLE_DISPLAY,
        OID_SYS_DESCR,
    ];
    let values = query_snmp_oids(addr, community, &oids, timeout).await?;
    if values.len() != 5 {
        return Err(SpoolError::Protocol(format!(
            "expected 5 SNMP varbinds, got {}",
            values.len()
        )));
    }

    let SnmpValue::Integer(hr_printer_status) = values[0] else {
        return Err(SpoolError::Protocol(
            "hrPrinterStatus is not an INTEGER".to_owned(),
        ));
    };
    let detected_error_state = match &values[1] {
        SnmpValue::OctetString(b) => b.clone(),
        _ => {
            return Err(SpoolError::Protocol(
                "hrPrinterDetectedErrorState is not an OCTET STRING".to_owned(),
            ));
        }
    };
    let marker_life_count = match values[2] {
        SnmpValue::Counter32(c) => u64::from(c),
        SnmpValue::Integer(v) => u64::try_from(v).unwrap_or(0),
        _ => {
            return Err(SpoolError::Protocol(
                "prtMarkerLifeCount is not a Counter32/INTEGER".to_owned(),
            ));
        }
    };
    let console_display = match &values[3] {
        SnmpValue::OctetString(b) => String::from_utf8_lossy(b).into_owned(),
        _ => {
            return Err(SpoolError::Protocol(
                "prtConsoleDisplayBufferText is not an OCTET STRING".to_owned(),
            ));
        }
    };
    let sys_descr = match &values[4] {
        SnmpValue::OctetString(b) => String::from_utf8_lossy(b).into_owned(),
        _ => {
            return Err(SpoolError::Protocol(
                "sysDescr is not an OCTET STRING".to_owned(),
            ));
        }
    };

    Ok(SnmpStatus {
        hr_printer_status,
        detected_error_state,
        marker_life_count,
        console_display,
        sys_descr,
    })
}

/// Queries a single OID from an `SNMPv2c` agent over UDP.
///
/// # Errors
/// Returns [`SpoolError::Io`], [`SpoolError::Timeout`], or [`SpoolError::Protocol`]
/// on transport failure, timeout, or invalid BER response.
pub async fn query_snmp_oid(
    addr: SocketAddr,
    community: &str,
    oid: &[u32],
    timeout: Duration,
) -> Result<SnmpValue, SpoolError> {
    let mut vals = query_snmp_oids(addr, community, &[oid], timeout).await?;
    vals.pop()
        .ok_or_else(|| SpoolError::Protocol("empty SNMP response".to_owned()))
}

async fn query_snmp_oids(
    addr: SocketAddr,
    community: &str,
    oids: &[&[u32]],
    timeout: Duration,
) -> Result<Vec<SnmpValue>, SpoolError> {
    let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    let socket = UdpSocket::bind(bind_addr).await?;
    let packet = encode_get_request(1, community, 1, oids)?;
    socket.send_to(&packet, addr).await?;

    let mut buf = vec![0u8; MAX_SNMP_DATAGRAM];
    let timeout_ms = u64::try_from(timeout.as_millis()).unwrap_or(u64::MAX);
    let (n, _) = tokio::time::timeout(timeout, socket.recv_from(&mut buf))
        .await
        .map_err(|_| SpoolError::Timeout { timeout_ms })??;

    decode_get_response(&buf[..n])
}

pub(crate) fn decode_get_request(data: &[u8]) -> Result<SnmpRequest, SpoolError> {
    let (msg_body, _) = read_tlv(data, TAG_SEQUENCE)?;
    let (version, rest) = read_integer(msg_body)?;
    let (comm_bytes, rest) = read_tlv(rest, TAG_OCTET_STRING)?;
    let community = String::from_utf8_lossy(comm_bytes).into_owned();
    let (pdu_body, _) = read_tlv(rest, TAG_GET_REQUEST)?;
    let (request_id, rest) = read_integer(pdu_body)?;
    let (_err_status, rest) = read_integer(rest)?;
    let (_err_index, rest) = read_integer(rest)?;
    let (varbinds_body, _) = read_tlv(rest, TAG_SEQUENCE)?;

    let mut oids = Vec::new();
    let mut cursor = varbinds_body;
    while !cursor.is_empty() {
        let (vb_body, next) = read_tlv(cursor, TAG_SEQUENCE)?;
        let (oid_bytes, _) = read_tlv(vb_body, TAG_OID)?;
        oids.push(decode_oid(oid_bytes)?);
        cursor = next;
    }

    Ok(SnmpRequest {
        version,
        community,
        request_id,
        oids,
    })
}

pub(crate) fn encode_get_response(
    version: i64,
    community: &str,
    request_id: i64,
    varbinds: &[(&[u32], SnmpValue)],
) -> Result<Vec<u8>, SpoolError> {
    let mut vb_list = Vec::new();
    for (oid, val) in varbinds {
        let mut vb = Vec::new();
        write_tlv(&mut vb, TAG_OID, &encode_oid(oid)?);
        write_value(&mut vb, val);
        write_tlv(&mut vb_list, TAG_SEQUENCE, &vb);
    }

    let mut pdu = Vec::new();
    write_integer(&mut pdu, request_id);
    write_integer(&mut pdu, 0); // error-status: noError
    write_integer(&mut pdu, 0); // error-index: 0
    write_tlv(&mut pdu, TAG_SEQUENCE, &vb_list);

    let mut msg = Vec::new();
    write_integer(&mut msg, version);
    write_tlv(&mut msg, TAG_OCTET_STRING, community.as_bytes());
    write_tlv(&mut msg, TAG_GET_RESPONSE, &pdu);

    let mut out = Vec::new();
    write_tlv(&mut out, TAG_SEQUENCE, &msg);
    Ok(out)
}

fn encode_get_request(
    version: i64,
    community: &str,
    request_id: i64,
    oids: &[&[u32]],
) -> Result<Vec<u8>, SpoolError> {
    let mut vb_list = Vec::new();
    for oid in oids {
        let mut vb = Vec::new();
        write_tlv(&mut vb, TAG_OID, &encode_oid(oid)?);
        write_tlv(&mut vb, TAG_NULL, &[]);
        write_tlv(&mut vb_list, TAG_SEQUENCE, &vb);
    }

    let mut pdu = Vec::new();
    write_integer(&mut pdu, request_id);
    write_integer(&mut pdu, 0);
    write_integer(&mut pdu, 0);
    write_tlv(&mut pdu, TAG_SEQUENCE, &vb_list);

    let mut msg = Vec::new();
    write_integer(&mut msg, version);
    write_tlv(&mut msg, TAG_OCTET_STRING, community.as_bytes());
    write_tlv(&mut msg, TAG_GET_REQUEST, &pdu);

    let mut out = Vec::new();
    write_tlv(&mut out, TAG_SEQUENCE, &msg);
    Ok(out)
}

fn decode_get_response(data: &[u8]) -> Result<Vec<SnmpValue>, SpoolError> {
    let (msg_body, _) = read_tlv(data, TAG_SEQUENCE)?;
    let (_version, rest) = read_integer(msg_body)?;
    let (_comm, rest) = read_tlv(rest, TAG_OCTET_STRING)?;
    let (pdu_body, _) = read_tlv(rest, TAG_GET_RESPONSE)?;
    let (_req_id, rest) = read_integer(pdu_body)?;
    let (err_status, rest) = read_integer(rest)?;
    if err_status != 0 {
        return Err(SpoolError::Protocol(format!(
            "SNMP agent returned error-status {err_status}"
        )));
    }
    let (_err_index, rest) = read_integer(rest)?;
    let (varbinds_body, _) = read_tlv(rest, TAG_SEQUENCE)?;

    let mut values = Vec::new();
    let mut cursor = varbinds_body;
    while !cursor.is_empty() {
        let (vb_body, next) = read_tlv(cursor, TAG_SEQUENCE)?;
        let (_oid_bytes, val_slice) = read_tlv(vb_body, TAG_OID)?;
        values.push(read_value(val_slice)?);
        cursor = next;
    }
    Ok(values)
}

fn write_tlv(out: &mut Vec<u8>, tag: u8, value: &[u8]) {
    out.push(tag);
    write_length(out, value.len());
    out.extend_from_slice(value);
}

fn write_length(out: &mut Vec<u8>, len: usize) {
    if len < 0x80 {
        #[expect(clippy::cast_possible_truncation, reason = "len < 128 fits in u8")]
        out.push(len as u8);
    } else if len <= 0xFF {
        out.push(0x81);
        #[expect(clippy::cast_possible_truncation, reason = "len <= 255 fits in u8")]
        out.push(len as u8);
    } else {
        out.push(0x82);
        #[expect(clippy::cast_possible_truncation, reason = "SNMP datagrams <= 65535")]
        out.push((len >> 8) as u8);
        #[expect(clippy::cast_possible_truncation, reason = "low byte of length")]
        out.push((len & 0xFF) as u8);
    }
}

fn write_integer(out: &mut Vec<u8>, val: i64) {
    let bytes = val.to_be_bytes();
    let mut start = 0;
    while start < 7 {
        let curr = bytes[start];
        let next_sign = bytes[start + 1] & 0x80;
        if (curr == 0x00 && next_sign == 0) || (curr == 0xFF && next_sign != 0) {
            start += 1;
        } else {
            break;
        }
    }
    write_tlv(out, TAG_INTEGER, &bytes[start..]);
}

fn write_value(out: &mut Vec<u8>, val: &SnmpValue) {
    match val {
        SnmpValue::Integer(v) => write_integer(out, *v),
        SnmpValue::Counter32(v) => {
            let bytes = v.to_be_bytes();
            let mut start = 0;
            while start < 3 && bytes[start] == 0 {
                start += 1;
            }
            let mut payload = Vec::new();
            if bytes[start] & 0x80 != 0 {
                payload.push(0x00);
            }
            payload.extend_from_slice(&bytes[start..]);
            write_tlv(out, TAG_COUNTER32, &payload);
        }
        SnmpValue::OctetString(b) => write_tlv(out, TAG_OCTET_STRING, b),
        SnmpValue::Null => write_tlv(out, TAG_NULL, &[]),
    }
}

fn encode_oid(oid: &[u32]) -> Result<Vec<u8>, SpoolError> {
    if oid.len() < 2 {
        return Err(SpoolError::Protocol(
            "SNMP OID must have at least 2 arcs".to_owned(),
        ));
    }
    let first = oid[0]
        .checked_mul(40)
        .and_then(|v| v.checked_add(oid[1]))
        .ok_or_else(|| SpoolError::Protocol("OID prefix overflow".to_owned()))?;
    let mut out = Vec::new();
    encode_base128(&mut out, first);
    for &arc in &oid[2..] {
        encode_base128(&mut out, arc);
    }
    Ok(out)
}

fn encode_base128(out: &mut Vec<u8>, mut val: u32) {
    let mut stack = [0u8; 5];
    let mut idx = 0;
    stack[idx] = (val & 0x7F) as u8;
    val >>= 7;
    while val > 0 {
        idx += 1;
        stack[idx] = ((val & 0x7F) as u8) | 0x80;
        val >>= 7;
    }
    for i in (0..=idx).rev() {
        out.push(stack[i]);
    }
}

fn decode_oid(bytes: &[u8]) -> Result<Vec<u32>, SpoolError> {
    if bytes.is_empty() {
        return Err(SpoolError::Protocol("empty OID encoding".to_owned()));
    }
    let mut arcs = Vec::new();
    let first = u32::from(bytes[0]);
    arcs.push(first / 40);
    arcs.push(first % 40);

    let mut current: u32 = 0;
    let mut in_arc = false;
    for &b in &bytes[1..] {
        in_arc = true;
        current = current
            .checked_shl(7)
            .ok_or_else(|| SpoolError::Protocol("OID arc overflow".to_owned()))?
            | u32::from(b & 0x7F);
        if b & 0x80 == 0 {
            arcs.push(current);
            current = 0;
            in_arc = false;
        }
    }
    if in_arc {
        return Err(SpoolError::Protocol("truncated OID arc".to_owned()));
    }
    Ok(arcs)
}

fn read_tlv(data: &[u8], expected_tag: u8) -> Result<(&[u8], &[u8]), SpoolError> {
    let (tag, body, rest) = read_any_tlv(data)?;
    if tag != expected_tag {
        return Err(SpoolError::Protocol(format!(
            "expected BER tag 0x{expected_tag:02x}, got 0x{tag:02x}"
        )));
    }
    Ok((body, rest))
}

fn read_any_tlv(data: &[u8]) -> Result<(u8, &[u8], &[u8]), SpoolError> {
    if data.len() < 2 {
        return Err(SpoolError::Protocol("truncated BER TLV".to_owned()));
    }
    let tag = data[0];
    let first_len = data[1];
    let (len, header_len) = if first_len < 0x80 {
        (usize::from(first_len), 2usize)
    } else {
        let num_bytes = usize::from(first_len & 0x7F);
        if num_bytes == 0 || num_bytes > 2 || data.len() < 2 + num_bytes {
            return Err(SpoolError::Protocol("invalid BER length".to_owned()));
        }
        let mut len = 0usize;
        for &b in &data[2..2 + num_bytes] {
            len = (len << 8) | usize::from(b);
        }
        (len, 2 + num_bytes)
    };
    if data.len() < header_len + len {
        return Err(SpoolError::Protocol("truncated BER value".to_owned()));
    }
    Ok((
        tag,
        &data[header_len..header_len + len],
        &data[header_len + len..],
    ))
}

fn read_integer(data: &[u8]) -> Result<(i64, &[u8]), SpoolError> {
    let (body, rest) = read_tlv(data, TAG_INTEGER)?;
    Ok((decode_signed_int(body)?, rest))
}

fn decode_signed_int(body: &[u8]) -> Result<i64, SpoolError> {
    if body.is_empty() || body.len() > 8 {
        return Err(SpoolError::Protocol("invalid INTEGER length".to_owned()));
    }
    let mut val: i64 = if body[0] & 0x80 != 0 { -1 } else { 0 };
    for &b in body {
        val = (val << 8) | i64::from(b);
    }
    Ok(val)
}

fn read_value(data: &[u8]) -> Result<SnmpValue, SpoolError> {
    let (tag, body, _) = read_any_tlv(data)?;
    match tag {
        TAG_INTEGER => Ok(SnmpValue::Integer(decode_signed_int(body)?)),
        TAG_COUNTER32 => {
            if body.is_empty() || body.len() > 5 {
                return Err(SpoolError::Protocol("invalid Counter32 length".to_owned()));
            }
            let mut val: u64 = 0;
            for &b in body {
                val = (val << 8) | u64::from(b);
            }
            let c32 = u32::try_from(val)
                .map_err(|_| SpoolError::Protocol("Counter32 overflow".to_owned()))?;
            Ok(SnmpValue::Counter32(c32))
        }
        TAG_OCTET_STRING => Ok(SnmpValue::OctetString(body.to_vec())),
        TAG_NULL => Ok(SnmpValue::Null),
        other => Err(SpoolError::Protocol(format!(
            "unsupported SNMP value tag 0x{other:02x}"
        ))),
    }
}
