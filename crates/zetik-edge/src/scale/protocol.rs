//! Pure-integer wire-frame parsers and command encoders for industrial scales.

// Rust guideline compliant 2026-10-09

use crate::error::EdgeError;
use crate::scale::{ScaleCommand, ScaleProtocol, ScaleStatus};

/// Maximum fractional digits accepted in ASCII decimal weight strings (nanogram precision).
const MAX_FRACTIONAL_DIGITS: u32 = 9;

/// Exact numerator for international avoirdupois pound to milligrams (`453.59237 g = 45359237 / 100 mg`).
const LB_TO_MG_NUM: i128 = 45_359_237;

/// Exact denominator for international avoirdupois pound to milligrams.
const LB_TO_MG_DEN: i128 = 100;

/// Exact numerator for international avoirdupois ounce to milligrams (`28.349523125 g = 28349523125 / 1_000_000 mg`).
const OZ_TO_MG_NUM: i128 = 28_349_523_125;

/// Exact denominator for international avoirdupois ounce to milligrams.
const OZ_TO_MG_DEN: i128 = 1_000_000;

/// Parsed result of a single industrial scale wire frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedScaleFrame {
    /// Explicit metrological status extracted from the frame.
    pub status: ScaleStatus,
    /// Whether the frame represents a stabilized reading.
    pub stable: bool,
    /// Optional net weight in integer milligrams.
    pub net_mg: Option<i64>,
    /// Optional gross weight in integer milligrams.
    pub gross_mg: Option<i64>,
    /// Optional tare weight in integer milligrams.
    pub tare_mg: Option<i64>,
    /// Optional raw unit token reported by the scale.
    pub unit_raw: Option<String>,
}

impl ParsedScaleFrame {
    /// Builds a fault frame (`OVERLOAD`, `UNDERLOAD`, or `MOTION`) without weight values.
    #[must_use]
    const fn fault(status: ScaleStatus) -> Self {
        Self {
            status,
            stable: false,
            net_mg: None,
            gross_mg: None,
            tare_mg: None,
            unit_raw: None,
        }
    }
}

/// Returns the wire bytes used to poll a live reading for `protocol`.
#[must_use]
pub const fn encode_poll_command(protocol: ScaleProtocol) -> &'static [u8] {
    match protocol {
        // MT-SICS: `SI` requests immediate weight (stable `S S` or dynamic `S D`).
        ScaleProtocol::MettlerToledoSics => b"SI\r\n",
        // Ohaus: `IP` requests immediate print regardless of stability.
        ScaleProtocol::Ohaus => b"IP\r\n",
        // Sartorius SBI: `ESC P CR LF` requests immediate weight print.
        ScaleProtocol::Sartorius => b"\x1bP\r\n",
        // Precia Molen: `P CR LF` polls the current indicator weight frame.
        ScaleProtocol::PreciaMolen => b"P\r\n",
        ScaleProtocol::Virtual => b"",
    }
}

/// Returns the wire bytes for an active Tare (`T`) or Zero (`Z`) command.
#[must_use]
pub const fn encode_scale_command(protocol: ScaleProtocol, command: ScaleCommand) -> &'static [u8] {
    match (protocol, command) {
        (
            ScaleProtocol::MettlerToledoSics | ScaleProtocol::Ohaus | ScaleProtocol::PreciaMolen,
            ScaleCommand::Tare,
        ) => b"T\r\n",
        (
            ScaleProtocol::MettlerToledoSics | ScaleProtocol::Ohaus | ScaleProtocol::PreciaMolen,
            ScaleCommand::Zero,
        ) => b"Z\r\n",
        (ScaleProtocol::Sartorius, ScaleCommand::Tare) => b"\x1bT\r\n",
        (ScaleProtocol::Sartorius, ScaleCommand::Zero) => b"\x1bK\r\n",
        (ScaleProtocol::Virtual, _) => b"",
    }
}

/// Converts an ASCII decimal value and unit string into integer milligrams.
///
/// Supports `mg`, `g`, `kg`, `lb`, and `oz` using exact `i128` rational scaling
/// rounded half away from zero, with zero floating-point operations.
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] if the decimal syntax is invalid, the unit is
/// unsupported, or the resulting milligram value overflows `i64`.
pub fn parse_decimal_to_mg(raw_value: &str, raw_unit: &str) -> Result<i64, EdgeError> {
    let (scaled_digits, frac_digits) = parse_ascii_decimal(raw_value)?;
    let unit = normalize_unit(raw_unit).ok_or_else(|| {
        EdgeError::BadRequest(format!("unsupported scale mass unit `{raw_unit}`"))
    })?;

    let (num, den): (i128, i128) = match unit {
        "mg" => (1, 1),
        "g" => (1_000, 1),
        "kg" => (1_000_000, 1),
        "lb" => (LB_TO_MG_NUM, LB_TO_MG_DEN),
        "oz" => (OZ_TO_MG_NUM, OZ_TO_MG_DEN),
        _ => {
            return Err(EdgeError::BadRequest(format!(
                "unsupported scale mass unit `{raw_unit}`"
            )));
        }
    };

    let pow10 = 10_i128
        .checked_pow(frac_digits)
        .ok_or_else(|| EdgeError::BadRequest("decimal precision overflow".to_owned()))?;
    let total_den = den
        .checked_mul(pow10)
        .ok_or_else(|| EdgeError::BadRequest("unit denominator overflow".to_owned()))?;
    let total_num = scaled_digits
        .checked_mul(num)
        .ok_or_else(|| EdgeError::BadRequest("weight numerator overflow".to_owned()))?;

    let rounded = div_round_half_away_from_zero(total_num, total_den)?;
    i64::try_from(rounded)
        .map_err(|_| EdgeError::BadRequest("milligram weight exceeds i64 range".to_owned()))
}

/// Parses one raw wire frame according to `protocol` into integer milligrams.
///
/// # Errors
///
/// Returns [`EdgeError::BadRequest`] if the wire frame is non-UTF-8, empty, or
/// malformed for the selected protocol.
pub fn parse_scale_frame(
    protocol: ScaleProtocol,
    raw_frame: &[u8],
) -> Result<ParsedScaleFrame, EdgeError> {
    let text = std::str::from_utf8(raw_frame)
        .map_err(|_| EdgeError::BadRequest("scale frame contains invalid UTF-8".to_owned()))?;
    let trimmed = text.trim_matches(|c: char| matches!(c, '\r' | '\n' | '\x02' | '\x03' | '\0'));
    if trimmed.trim().is_empty() {
        return Err(EdgeError::BadRequest("empty scale wire frame".to_owned()));
    }

    match protocol {
        ScaleProtocol::MettlerToledoSics => parse_sics_frame(trimmed),
        ScaleProtocol::Ohaus => parse_ohaus_frame(trimmed),
        ScaleProtocol::Sartorius => parse_sartorius_frame(trimmed),
        ScaleProtocol::PreciaMolen => parse_precia_molen_frame(trimmed),
        ScaleProtocol::Virtual => Err(EdgeError::BadRequest(
            "virtual scale does not parse raw wire frames".to_owned(),
        )),
    }
}

/// Parses Mettler Toledo SICS frames (`S S`, `S D`, `S +`, `S -`, `S I`, `TA A`, `T S`, `Z A`).
fn parse_sics_frame(line: &str) -> Result<ParsedScaleFrame, EdgeError> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.len() < 2 {
        return Err(EdgeError::BadRequest(format!(
            "malformed MT-SICS frame `{line}`"
        )));
    }

    match (tokens[0], tokens[1]) {
        ("S" | "SI", "S") => {
            let (val_mg, unit_raw) = parse_value_and_unit_tokens(&tokens[2..])?;
            Ok(ParsedScaleFrame {
                status: ScaleStatus::Ok,
                stable: true,
                net_mg: Some(val_mg),
                gross_mg: None,
                tare_mg: None,
                unit_raw: Some(unit_raw),
            })
        }
        ("S" | "SI", "D") => {
            let (val_mg, unit_raw) = parse_value_and_unit_tokens(&tokens[2..])?;
            Ok(ParsedScaleFrame {
                status: ScaleStatus::Motion,
                stable: false,
                net_mg: Some(val_mg),
                gross_mg: None,
                tare_mg: None,
                unit_raw: Some(unit_raw),
            })
        }
        ("S" | "SI" | "Z" | "ZI" | "T" | "TI", "+") => {
            Ok(ParsedScaleFrame::fault(ScaleStatus::Overload))
        }
        ("S" | "SI" | "Z" | "ZI" | "T" | "TI", "-") => {
            Ok(ParsedScaleFrame::fault(ScaleStatus::Underload))
        }
        ("S" | "SI" | "Z" | "ZI" | "T" | "TI", "I") => {
            Ok(ParsedScaleFrame::fault(ScaleStatus::Motion))
        }
        ("TA", "A") | ("T" | "TI", "S" | "D") => {
            let (tare_mg, unit_raw) = parse_value_and_unit_tokens(&tokens[2..])?;
            let stable = tokens[1] != "D";
            Ok(ParsedScaleFrame {
                status: if stable {
                    ScaleStatus::Ok
                } else {
                    ScaleStatus::Motion
                },
                stable,
                net_mg: None,
                gross_mg: None,
                tare_mg: Some(tare_mg),
                unit_raw: Some(unit_raw),
            })
        }
        ("Z" | "ZI", "A") => Ok(ParsedScaleFrame {
            status: ScaleStatus::Ok,
            stable: true,
            net_mg: Some(0),
            gross_mg: None,
            tare_mg: Some(0),
            unit_raw: None,
        }),
        _ => Err(EdgeError::BadRequest(format!(
            "unrecognized MT-SICS response `{line}`"
        ))),
    }
}

/// Parses Ohaus ASCII print frames (`1234.5 g N`, `1234.5 g ?`, `Overload`, `Err 8.4`).
fn parse_ohaus_frame(line: &str) -> Result<ParsedScaleFrame, EdgeError> {
    let upper = line.trim().to_ascii_uppercase();
    if upper.contains("OVERLOAD")
        || upper == "OL"
        || upper.contains("ERR 8.3")
        || upper.contains("++++")
    {
        return Ok(ParsedScaleFrame::fault(ScaleStatus::Overload));
    }
    if upper.contains("UNDERLOAD")
        || upper == "UL"
        || upper.contains("ERR 8.4")
        || upper.contains("----")
    {
        return Ok(ParsedScaleFrame::fault(ScaleStatus::Underload));
    }

    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.is_empty() {
        return Err(EdgeError::BadRequest("empty Ohaus frame".to_owned()));
    }

    let mut unstable = false;
    let mut mode: Option<&str> = None;
    let mut number_str: Option<String> = None;
    let mut unit_raw: Option<String> = None;

    let mut idx = 0;
    while idx < tokens.len() {
        let tok = tokens[idx];
        if tok == "?" {
            unstable = true;
        } else if matches!(tok, "+" | "-") && number_str.is_none() && idx + 1 < tokens.len() {
            number_str = Some(format!("{tok}{}", tokens[idx + 1]));
            idx += 1;
        } else if number_str.is_none() && looks_like_number(tok) {
            number_str = Some(tok.to_owned());
        } else if unit_raw.is_none() && normalize_unit(tok).is_some() {
            unit_raw = Some(tok.to_ascii_lowercase());
        } else if matches!(
            tok.to_ascii_uppercase().as_str(),
            "N" | "NET" | "G" | "GROSS" | "T" | "TARE" | "PT"
        ) {
            mode = Some(tok);
        }
        idx += 1;
    }

    let num = number_str
        .ok_or_else(|| EdgeError::BadRequest(format!("missing weight in Ohaus frame `{line}`")))?;
    let unit = unit_raw
        .ok_or_else(|| EdgeError::BadRequest(format!("missing unit in Ohaus frame `{line}`")))?;
    let mg = parse_decimal_to_mg(&num, &unit)?;
    let status = if unstable {
        ScaleStatus::Motion
    } else {
        ScaleStatus::Ok
    };

    let mut frame = ParsedScaleFrame {
        status,
        stable: !unstable,
        net_mg: None,
        gross_mg: None,
        tare_mg: None,
        unit_raw: Some(unit),
    };

    match mode.map(str::to_ascii_uppercase).as_deref() {
        Some("G" | "GROSS") => frame.gross_mg = Some(mg),
        Some("T" | "TARE" | "PT") => frame.tare_mg = Some(mg),
        _ => frame.net_mg = Some(mg),
    }

    Ok(frame)
}

/// Parses Sartorius SBI 16/22-character frames (`N     + 1234.5 g  `, `Stat  H`, `Stat  L`).
fn parse_sartorius_frame(line: &str) -> Result<ParsedScaleFrame, EdgeError> {
    let upper = line.trim().to_ascii_uppercase();
    if upper == "H"
        || upper.ends_with(" H")
        || upper.contains("STAT  H")
        || upper.contains("ERR 55")
        || upper.contains("HIGH")
    {
        return Ok(ParsedScaleFrame::fault(ScaleStatus::Overload));
    }
    if upper == "L"
        || upper.ends_with(" L")
        || upper.contains("STAT  L")
        || upper.contains("ERR 54")
        || upper.contains("LOW")
    {
        return Ok(ParsedScaleFrame::fault(ScaleStatus::Underload));
    }

    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.is_empty() {
        return Err(EdgeError::BadRequest("empty Sartorius frame".to_owned()));
    }

    let mut mode: Option<&str> = None;
    let mut number_str: Option<String> = None;
    let mut unit_raw: Option<String> = None;
    let mut explicit_unstable = false;

    let mut idx = 0;
    while idx < tokens.len() {
        let tok = tokens[idx];
        let tok_upper = tok.to_ascii_uppercase();
        if tok == "?" {
            explicit_unstable = true;
        } else if mode.is_none()
            && number_str.is_none()
            && matches!(tok_upper.as_str(), "N" | "N1" | "G" | "G1" | "T" | "T1")
        {
            mode = Some(tok);
        } else if matches!(tok, "+" | "-") && number_str.is_none() && idx + 1 < tokens.len() {
            number_str = Some(format!("{tok}{}", tokens[idx + 1]));
            idx += 1;
        } else if number_str.is_none() && looks_like_number(tok) {
            number_str = Some(tok.to_owned());
        } else if unit_raw.is_none() && normalize_unit(tok).is_some() {
            unit_raw = Some(tok.to_ascii_lowercase());
        }
        idx += 1;
    }

    let num = number_str.ok_or_else(|| {
        EdgeError::BadRequest(format!("missing weight in Sartorius frame `{line}`"))
    })?;

    // In Sartorius SBI, a blank unit field indicates an unstable/motion reading.
    let stable = !explicit_unstable && unit_raw.is_some();
    let effective_unit = unit_raw.clone().unwrap_or_else(|| "g".to_owned());
    let mg = parse_decimal_to_mg(&num, &effective_unit)?;

    let mut frame = ParsedScaleFrame {
        status: if stable {
            ScaleStatus::Ok
        } else {
            ScaleStatus::Motion
        },
        stable,
        net_mg: None,
        gross_mg: None,
        tare_mg: None,
        unit_raw,
    };

    match mode.map(str::to_ascii_uppercase).as_deref() {
        Some("G" | "G1") => frame.gross_mg = Some(mg),
        Some("T" | "T1") => frame.tare_mg = Some(mg),
        _ => frame.net_mg = Some(mg),
    }

    Ok(frame)
}

/// Parses Precia Molen industrial frames (single-field and multi-field `G`/`T`/`N`).
fn parse_precia_molen_frame(line: &str) -> Result<ParsedScaleFrame, EdgeError> {
    let upper = line.trim().to_ascii_uppercase();
    if upper.contains("OVERLOAD")
        || upper == "OVER"
        || upper == "O"
        || upper.starts_with("O ")
        || upper.contains("++++")
    {
        return Ok(ParsedScaleFrame::fault(ScaleStatus::Overload));
    }
    if upper.contains("UNDERLOAD")
        || upper == "UNDER"
        || upper == "U"
        || upper.starts_with("U ")
        || upper.contains("----")
    {
        return Ok(ParsedScaleFrame::fault(ScaleStatus::Underload));
    }

    let tokens: Vec<&str> = line.split_whitespace().collect();
    if tokens.is_empty() {
        return Err(EdgeError::BadRequest("empty Precia Molen frame".to_owned()));
    }

    let mut idx = 0;
    let mut stable = true;
    if matches!(tokens[0].to_ascii_uppercase().as_str(), "S" | "M" | "D") {
        stable = tokens[0].eq_ignore_ascii_case("S");
        idx = 1;
    }

    let mut net_mg = None;
    let mut gross_mg = None;
    let mut tare_mg = None;
    let mut unit_raw: Option<String> = None;
    let mut current_field = "N";

    while idx < tokens.len() {
        let tok = tokens[idx];
        let tok_upper = tok.to_ascii_uppercase();
        if tok == "?" {
            stable = false;
            idx += 1;
            continue;
        }
        if matches!(
            tok_upper.as_str(),
            "N" | "NET" | "G" | "GROSS" | "T" | "TARE"
        ) {
            current_field = match tok_upper.as_str() {
                "G" | "GROSS" => "G",
                "T" | "TARE" => "T",
                _ => "N",
            };
            idx += 1;
            continue;
        }

        let (num_str, next_idx) = if matches!(tok, "+" | "-") && idx + 1 < tokens.len() {
            (format!("{tok}{}", tokens[idx + 1]), idx + 2)
        } else if looks_like_number(tok) {
            (tok.to_owned(), idx + 1)
        } else {
            idx += 1;
            continue;
        };

        let unit = if next_idx < tokens.len() && normalize_unit(tokens[next_idx]).is_some() {
            idx = next_idx + 1;
            tokens[next_idx].to_ascii_lowercase()
        } else if let Some(ref known) = unit_raw {
            idx = next_idx;
            known.clone()
        } else {
            return Err(EdgeError::BadRequest(format!(
                "missing unit in Precia Molen frame `{line}`"
            )));
        };

        let mg = parse_decimal_to_mg(&num_str, &unit)?;
        unit_raw = Some(unit);
        match current_field {
            "G" => gross_mg = Some(mg),
            "T" => tare_mg = Some(mg),
            _ => net_mg = Some(mg),
        }
    }

    if net_mg.is_none() && gross_mg.is_none() && tare_mg.is_none() {
        return Err(EdgeError::BadRequest(format!(
            "missing weight value in Precia Molen frame `{line}`"
        )));
    }

    Ok(ParsedScaleFrame {
        status: if stable {
            ScaleStatus::Ok
        } else {
            ScaleStatus::Motion
        },
        stable,
        net_mg,
        gross_mg,
        tare_mg,
        unit_raw,
    })
}

/// Parses a `(value, unit)` pair from whitespace-separated tokens, handling split signs (`- 12.3 g`).
fn parse_value_and_unit_tokens(tokens: &[&str]) -> Result<(i64, String), EdgeError> {
    if tokens.len() < 2 {
        return Err(EdgeError::BadRequest(
            "expected numeric weight and unit tokens".to_owned(),
        ));
    }

    let (value_str, unit_token) = if matches!(tokens[0], "+" | "-") && tokens.len() >= 3 {
        (format!("{}{}", tokens[0], tokens[1]), tokens[2])
    } else {
        (tokens[0].to_owned(), tokens[1])
    };

    let mg = parse_decimal_to_mg(&value_str, unit_token)?;
    Ok((mg, unit_token.to_ascii_lowercase()))
}

/// Parses an ASCII decimal string into `(scaled_integer, fractional_digit_count)`.
fn parse_ascii_decimal(raw: &str) -> Result<(i128, u32), EdgeError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(EdgeError::BadRequest("empty decimal weight".to_owned()));
    }

    let (negative, rest) = if let Some(r) = trimmed.strip_prefix('-') {
        (true, r.trim_start())
    } else if let Some(r) = trimmed.strip_prefix('+') {
        (false, r.trim_start())
    } else {
        (false, trimmed)
    };

    let mut acc: i128 = 0;
    let mut seen_digit = false;
    let mut seen_decimal = false;
    let mut frac_digits: u32 = 0;

    for byte in rest.bytes() {
        match byte {
            b'0'..=b'9' => {
                seen_digit = true;
                if seen_decimal {
                    if frac_digits >= MAX_FRACTIONAL_DIGITS {
                        // Truncate excess sub-nanogram digits beyond 10^-9.
                        continue;
                    }
                    frac_digits += 1;
                }
                let digit = i128::from(byte - b'0');
                acc = acc
                    .checked_mul(10)
                    .and_then(|v| v.checked_add(digit))
                    .ok_or_else(|| EdgeError::BadRequest("decimal weight overflow".to_owned()))?;
            }
            b'.' | b',' if !seen_decimal => {
                seen_decimal = true;
            }
            _ => {
                return Err(EdgeError::BadRequest(format!(
                    "invalid character in decimal weight `{raw}`"
                )));
            }
        }
    }

    if !seen_digit {
        return Err(EdgeError::BadRequest(format!(
            "missing digits in decimal weight `{raw}`"
        )));
    }

    let signed = if negative {
        acc.checked_neg()
            .ok_or_else(|| EdgeError::BadRequest("decimal sign overflow".to_owned()))?
    } else {
        acc
    };

    Ok((signed, frac_digits))
}

/// Normalizes a supported mass unit token into its canonical lowercase form.
fn normalize_unit(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "mg" => Some("mg"),
        "g" => Some("g"),
        "kg" => Some("kg"),
        "lb" | "lbs" => Some("lb"),
        "oz" => Some("oz"),
        _ => None,
    }
}

/// Returns `true` when `token` starts with a digit or sign and contains at least one ASCII digit.
fn looks_like_number(token: &str) -> bool {
    let mut bytes = token.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    if !(first.is_ascii_digit() || matches!(first, b'+' | b'-' | b'.' | b',')) {
        return false;
    }
    token.bytes().any(|b| b.is_ascii_digit())
}

/// Divides `num` by positive `den`, rounding half away from zero with pure integer math.
fn div_round_half_away_from_zero(num: i128, den: i128) -> Result<i128, EdgeError> {
    if den <= 0 {
        return Err(EdgeError::BadRequest("non-positive divisor".to_owned()));
    }
    let half = den / 2;
    let adjusted = if num >= 0 {
        num.checked_add(half)
    } else {
        num.checked_sub(half)
    }
    .ok_or_else(|| EdgeError::BadRequest("rounding overflow".to_owned()))?;
    Ok(adjusted / den)
}
