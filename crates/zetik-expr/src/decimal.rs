//! Float-free fixed-point decimal arithmetic and deterministic rounding.

// Rust guideline compliant 2026-10-09

use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::str::FromStr;

use crate::error::ExprError;

/// Maximum fractional scale supported by [`FixedDecimal`].
///
/// Chosen as `18` because `10^18` is the largest power of ten that fits inside a
/// signed 64-bit integer (`i64::MAX` is approximately `9.22 * 10^18`).
pub const MAX_DECIMAL_SCALE: u8 = 18;

/// Deterministic tie-breaking strategy for [`FixedDecimal`] rounding and division.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RoundingMode {
    /// Round half away from zero (`2.5 -> 3`, `-2.5 -> -3`).
    HalfUp,
    /// Round half to the nearest even digit (`2.5 -> 2`, `3.5 -> 4`, `-2.5 -> -2`).
    HalfEven,
}

/// Deterministic float-free fixed-point decimal number (`mantissa / 10^scale`).
///
/// Designed for net/drained weight and unit-price calculations without IEEE-754
/// floating-point drift across native, `musl`, and `wasm32` targets.
#[derive(Debug, Clone, Copy)]
pub struct FixedDecimal {
    mantissa: i64,
    scale: u8,
}

impl FixedDecimal {
    /// Creates a [`FixedDecimal`] from a signed `mantissa` and fractional `scale`.
    ///
    /// # Errors
    /// Returns [`ExprError::InvalidDecimal`] when `scale` exceeds [`MAX_DECIMAL_SCALE`].
    pub fn new(mantissa: i64, scale: u8) -> Result<Self, ExprError> {
        if scale > MAX_DECIMAL_SCALE {
            return Err(ExprError::InvalidDecimal {
                input: format!("scale {scale} exceeds maximum {MAX_DECIMAL_SCALE}"),
            });
        }
        Ok(Self { mantissa, scale })
    }

    /// Creates an exact whole-number [`FixedDecimal`] with scale `0`.
    #[must_use]
    pub const fn from_int(value: i64) -> Self {
        Self {
            mantissa: value,
            scale: 0,
        }
    }

    /// Parses a base-10 decimal string such as `"12.50"` or `"-0.05"`.
    ///
    /// Preserves trailing fractional zeros in the resulting [`scale`](Self::scale).
    ///
    /// # Errors
    /// Returns [`ExprError::InvalidDecimal`] if `input` is malformed, exceeds
    /// [`MAX_DECIMAL_SCALE`], or overflows `i64`.
    pub fn parse(input: impl AsRef<str>) -> Result<Self, ExprError> {
        let input = input.as_ref();
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(ExprError::InvalidDecimal {
                input: input.to_owned(),
            });
        }

        let (negative, rest) = if let Some(stripped) = trimmed.strip_prefix('-') {
            (true, stripped)
        } else if let Some(stripped) = trimmed.strip_prefix('+') {
            (false, stripped)
        } else {
            (false, trimmed)
        };

        let (int_part, frac_part) = if let Some((i, f)) = rest.split_once('.') {
            if i.is_empty() || f.is_empty() || f.contains('.') {
                return Err(ExprError::InvalidDecimal {
                    input: input.to_owned(),
                });
            }
            (i, f)
        } else {
            if rest.is_empty() {
                return Err(ExprError::InvalidDecimal {
                    input: input.to_owned(),
                });
            }
            (rest, "")
        };

        if !int_part.bytes().all(|b| b.is_ascii_digit())
            || !frac_part.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(ExprError::InvalidDecimal {
                input: input.to_owned(),
            });
        }

        let scale = u8::try_from(frac_part.len()).map_err(|_| ExprError::InvalidDecimal {
            input: input.to_owned(),
        })?;
        if scale > MAX_DECIMAL_SCALE {
            return Err(ExprError::InvalidDecimal {
                input: input.to_owned(),
            });
        }

        let mut acc: i128 = 0;
        for byte in int_part.bytes().chain(frac_part.bytes()) {
            let digit = i128::from(byte - b'0');
            acc = acc
                .checked_mul(10)
                .and_then(|v| v.checked_add(digit))
                .ok_or_else(|| ExprError::InvalidDecimal {
                    input: input.to_owned(),
                })?;
        }

        let signed = if negative {
            acc.checked_neg().ok_or_else(|| ExprError::InvalidDecimal {
                input: input.to_owned(),
            })?
        } else {
            acc
        };

        let mantissa = i64::try_from(signed).map_err(|_| ExprError::InvalidDecimal {
            input: input.to_owned(),
        })?;

        Ok(Self { mantissa, scale })
    }

    /// Returns the unscaled signed integer mantissa.
    #[must_use]
    pub const fn mantissa(self) -> i64 {
        self.mantissa
    }

    /// Returns the number of base-10 fractional digits.
    #[must_use]
    pub const fn scale(self) -> u8 {
        self.scale
    }

    /// Returns `true` when the decimal value is numerically zero.
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.mantissa == 0
    }

    /// Returns `true` when the decimal value is strictly less than zero.
    #[must_use]
    pub const fn is_negative(self) -> bool {
        self.mantissa < 0
    }

    /// Removes trailing fractional zeros while preserving the numeric value.
    #[must_use]
    pub const fn normalize(self) -> Self {
        if self.mantissa == 0 {
            return Self {
                mantissa: 0,
                scale: 0,
            };
        }
        let mut mantissa = self.mantissa;
        let mut scale = self.scale;
        while scale > 0 && mantissa % 10 == 0 {
            mantissa /= 10;
            scale -= 1;
        }
        Self { mantissa, scale }
    }

    /// Negates this decimal using checked arithmetic.
    ///
    /// # Errors
    /// Returns [`ExprError::ArithmeticOverflow`] when `mantissa == i64::MIN`.
    pub fn checked_neg(self) -> Result<Self, ExprError> {
        let mantissa = self
            .mantissa
            .checked_neg()
            .ok_or(ExprError::ArithmeticOverflow)?;
        Ok(Self {
            mantissa,
            scale: self.scale,
        })
    }

    /// Returns the absolute value using checked arithmetic.
    ///
    /// # Errors
    /// Returns [`ExprError::ArithmeticOverflow`] when `mantissa == i64::MIN`.
    pub fn checked_abs(self) -> Result<Self, ExprError> {
        let mantissa = self
            .mantissa
            .checked_abs()
            .ok_or(ExprError::ArithmeticOverflow)?;
        Ok(Self {
            mantissa,
            scale: self.scale,
        })
    }

    /// Adds two decimals using checked integer arithmetic.
    ///
    /// # Errors
    /// Returns [`ExprError::ArithmeticOverflow`] if rescaling or addition overflows `i64`.
    pub fn checked_add(self, rhs: Self) -> Result<Self, ExprError> {
        let (lhs_scaled, rhs_scaled, scale) = align_scales(self, rhs)?;
        let sum = lhs_scaled
            .checked_add(rhs_scaled)
            .ok_or(ExprError::ArithmeticOverflow)?;
        let mantissa = i64::try_from(sum).map_err(|_| ExprError::ArithmeticOverflow)?;
        Ok(Self { mantissa, scale })
    }

    /// Subtracts `rhs` from `self` using checked integer arithmetic.
    ///
    /// # Errors
    /// Returns [`ExprError::ArithmeticOverflow`] if rescaling or subtraction overflows `i64`.
    pub fn checked_sub(self, rhs: Self) -> Result<Self, ExprError> {
        let (lhs_scaled, rhs_scaled, scale) = align_scales(self, rhs)?;
        let diff = lhs_scaled
            .checked_sub(rhs_scaled)
            .ok_or(ExprError::ArithmeticOverflow)?;
        let mantissa = i64::try_from(diff).map_err(|_| ExprError::ArithmeticOverflow)?;
        Ok(Self { mantissa, scale })
    }

    /// Multiplies two decimals using checked integer arithmetic.
    ///
    /// # Errors
    /// Returns [`ExprError::ArithmeticOverflow`] if the resulting scale exceeds
    /// [`MAX_DECIMAL_SCALE`] or the product overflows `i64`.
    pub fn checked_mul(self, rhs: Self) -> Result<Self, ExprError> {
        let mut prod = i128::from(self.mantissa)
            .checked_mul(i128::from(rhs.mantissa))
            .ok_or(ExprError::ArithmeticOverflow)?;
        let mut scale = u32::from(self.scale) + u32::from(rhs.scale);

        while scale > u32::from(MAX_DECIMAL_SCALE) && prod % 10 == 0 {
            prod /= 10;
            scale -= 1;
        }

        if scale > u32::from(MAX_DECIMAL_SCALE) {
            return Err(ExprError::ArithmeticOverflow);
        }

        let mantissa = i64::try_from(prod).map_err(|_| ExprError::ArithmeticOverflow)?;
        let scale_u8 = u8::try_from(scale).map_err(|_| ExprError::ArithmeticOverflow)?;
        Ok(Self {
            mantissa,
            scale: scale_u8,
        })
    }

    /// Divides `self` by `rhs`, rounding to `target_scale` with `mode`.
    ///
    /// # Errors
    /// Returns [`ExprError::DivisionByZero`] if `rhs` is zero,
    /// [`ExprError::InvalidDecimal`] if `target_scale` exceeds [`MAX_DECIMAL_SCALE`],
    /// or [`ExprError::ArithmeticOverflow`] if intermediate or final values overflow.
    pub fn checked_div(
        self,
        rhs: Self,
        target_scale: u8,
        mode: RoundingMode,
    ) -> Result<Self, ExprError> {
        if rhs.mantissa == 0 {
            return Err(ExprError::DivisionByZero);
        }
        if target_scale > MAX_DECIMAL_SCALE {
            return Err(ExprError::InvalidDecimal {
                input: format!("scale {target_scale} exceeds maximum {MAX_DECIMAL_SCALE}"),
            });
        }

        let exp = i32::from(target_scale) + i32::from(rhs.scale) - i32::from(self.scale);
        let (numerator, denominator) = if exp >= 0 {
            let factor = pow10_i128(exp.unsigned_abs())?;
            let num = i128::from(self.mantissa)
                .checked_mul(factor)
                .ok_or(ExprError::ArithmeticOverflow)?;
            (num, i128::from(rhs.mantissa))
        } else {
            let factor = pow10_i128(exp.unsigned_abs())?;
            let den = i128::from(rhs.mantissa)
                .checked_mul(factor)
                .ok_or(ExprError::ArithmeticOverflow)?;
            (i128::from(self.mantissa), den)
        };

        let mantissa = div_round_i128(numerator, denominator, mode)?;
        Ok(Self {
            mantissa,
            scale: target_scale,
        })
    }

    /// Rounds or rescales this decimal to `target_scale` using `mode`.
    ///
    /// # Errors
    /// Returns [`ExprError::InvalidDecimal`] if `target_scale` exceeds [`MAX_DECIMAL_SCALE`],
    /// or [`ExprError::ArithmeticOverflow`] if rescaling overflows `i64`.
    pub fn round(self, target_scale: u8, mode: RoundingMode) -> Result<Self, ExprError> {
        if target_scale > MAX_DECIMAL_SCALE {
            return Err(ExprError::InvalidDecimal {
                input: format!("scale {target_scale} exceeds maximum {MAX_DECIMAL_SCALE}"),
            });
        }
        match target_scale.cmp(&self.scale) {
            Ordering::Equal => Ok(self),
            Ordering::Greater => {
                let diff = u32::from(target_scale - self.scale);
                let factor = pow10_i128(diff)?;
                let scaled = i128::from(self.mantissa)
                    .checked_mul(factor)
                    .ok_or(ExprError::ArithmeticOverflow)?;
                let mantissa = i64::try_from(scaled).map_err(|_| ExprError::ArithmeticOverflow)?;
                Ok(Self {
                    mantissa,
                    scale: target_scale,
                })
            }
            Ordering::Less => {
                let diff = u32::from(self.scale - target_scale);
                let divisor = pow10_i128(diff)?;
                let mantissa = div_round_i128(i128::from(self.mantissa), divisor, mode)?;
                Ok(Self {
                    mantissa,
                    scale: target_scale,
                })
            }
        }
    }
}

impl FromStr for FixedDecimal {
    type Err = ExprError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl fmt::Display for FixedDecimal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.scale == 0 {
            return write!(f, "{}", self.mantissa);
        }

        let abs = self.mantissa.unsigned_abs();
        let factor = 10_u64.pow(u32::from(self.scale));
        let int_part = abs / factor;
        let frac_part = abs % factor;
        let sign = if self.mantissa < 0 { "-" } else { "" };
        let width = usize::from(self.scale);
        write!(f, "{sign}{int_part}.{frac_part:0width$}")
    }
}

impl PartialEq for FixedDecimal {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for FixedDecimal {}

impl PartialOrd for FixedDecimal {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for FixedDecimal {
    fn cmp(&self, other: &Self) -> Ordering {
        let a = self.normalize();
        let b = other.normalize();
        if a.scale == b.scale {
            return a.mantissa.cmp(&b.mantissa);
        }
        let max_scale = a.scale.max(b.scale);
        let a_shift = u32::from(max_scale - a.scale);
        let b_shift = u32::from(max_scale - b.scale);
        let lhs = i128::from(a.mantissa) * 10_i128.pow(a_shift);
        let rhs = i128::from(b.mantissa) * 10_i128.pow(b_shift);
        lhs.cmp(&rhs)
    }
}

impl Hash for FixedDecimal {
    fn hash<H: Hasher>(&self, state: &mut H) {
        let normalized = self.normalize();
        normalized.mantissa.hash(state);
        normalized.scale.hash(state);
    }
}

fn pow10_i128(exp: u32) -> Result<i128, ExprError> {
    10_i128
        .checked_pow(exp)
        .ok_or(ExprError::ArithmeticOverflow)
}

fn align_scales(lhs: FixedDecimal, rhs: FixedDecimal) -> Result<(i128, i128, u8), ExprError> {
    let target_scale = lhs.scale.max(rhs.scale);
    let lhs_factor = pow10_i128(u32::from(target_scale - lhs.scale))?;
    let rhs_factor = pow10_i128(u32::from(target_scale - rhs.scale))?;

    let lhs_scaled = i128::from(lhs.mantissa)
        .checked_mul(lhs_factor)
        .ok_or(ExprError::ArithmeticOverflow)?;
    let rhs_scaled = i128::from(rhs.mantissa)
        .checked_mul(rhs_factor)
        .ok_or(ExprError::ArithmeticOverflow)?;
    Ok((lhs_scaled, rhs_scaled, target_scale))
}

fn div_round_i128(
    numerator: i128,
    denominator: i128,
    mode: RoundingMode,
) -> Result<i64, ExprError> {
    if denominator == 0 {
        return Err(ExprError::DivisionByZero);
    }

    let negative = (numerator < 0) ^ (denominator < 0);
    let n = numerator.unsigned_abs();
    let d = denominator.unsigned_abs();

    let mut quotient = n / d;
    let remainder = n % d;

    if remainder > 0 {
        let half = d / 2;
        let is_exact_half = d.is_multiple_of(2) && remainder == half;
        let is_gt_half = remainder > half;

        let round_up = match mode {
            RoundingMode::HalfUp => is_gt_half || is_exact_half,
            RoundingMode::HalfEven => is_gt_half || (is_exact_half && quotient % 2 == 1),
        };

        if round_up {
            quotient = quotient
                .checked_add(1)
                .ok_or(ExprError::ArithmeticOverflow)?;
        }
    }

    let signed: i128 = if negative {
        let mag = i128::try_from(quotient).map_err(|_| ExprError::ArithmeticOverflow)?;
        mag.checked_neg().ok_or(ExprError::ArithmeticOverflow)?
    } else {
        i128::try_from(quotient).map_err(|_| ExprError::ArithmeticOverflow)?
    };

    i64::try_from(signed).map_err(|_| ExprError::ArithmeticOverflow)
}
