//! Pure-Rust 1D linear barcode encoders (Code 128, GS1-128, ITF-14, EAN-13).

// Rust guideline compliant 2026-10-09

use zetik_gs1::{EncodedGs1, Gs1Token, verify_mod10_check_digit};

use crate::barcode::LinearBarcodeSymbol;
use crate::error::RenderError;

/// ISO/IEC 15417 Code 128 symbol values `0..=105` as 6 bar/space run lengths (`[b1, s1, b2, s2, b3, s3]`).
///
/// Every entry sums to 11 modules with even bar-width parity (`b1 + b2 + b3` is even).
const CODE128_PATTERNS: [[u8; 6]; 106] = [
    [2, 1, 2, 2, 2, 2], // 0
    [2, 2, 2, 1, 2, 2], // 1
    [2, 2, 2, 2, 2, 1], // 2
    [1, 2, 1, 2, 2, 3], // 3
    [1, 2, 1, 3, 2, 2], // 4
    [1, 3, 1, 2, 2, 2], // 5
    [1, 2, 2, 2, 1, 3], // 6
    [1, 2, 2, 3, 1, 2], // 7
    [1, 3, 2, 2, 1, 2], // 8
    [2, 2, 1, 2, 1, 3], // 9
    [2, 2, 1, 3, 1, 2], // 10
    [2, 3, 1, 2, 1, 2], // 11
    [1, 1, 2, 2, 3, 2], // 12
    [1, 2, 2, 1, 3, 2], // 13
    [1, 2, 2, 2, 3, 1], // 14
    [1, 1, 3, 2, 2, 2], // 15
    [1, 2, 3, 1, 2, 2], // 16
    [1, 2, 3, 2, 2, 1], // 17
    [2, 2, 3, 2, 1, 1], // 18
    [2, 2, 1, 1, 3, 2], // 19
    [2, 2, 1, 2, 3, 1], // 20
    [2, 1, 3, 2, 1, 2], // 21
    [2, 2, 3, 1, 1, 2], // 22
    [3, 1, 2, 1, 3, 1], // 23
    [3, 1, 1, 2, 2, 2], // 24
    [3, 2, 1, 1, 2, 2], // 25
    [3, 2, 1, 2, 2, 1], // 26
    [3, 1, 2, 2, 1, 2], // 27
    [3, 2, 2, 1, 1, 2], // 28
    [3, 2, 2, 2, 1, 1], // 29
    [2, 1, 2, 1, 2, 3], // 30
    [2, 1, 2, 3, 2, 1], // 31
    [2, 3, 2, 1, 2, 1], // 32
    [1, 1, 1, 3, 2, 3], // 33
    [1, 3, 1, 1, 2, 3], // 34
    [1, 3, 1, 3, 2, 1], // 35
    [1, 1, 2, 3, 1, 3], // 36
    [1, 3, 2, 1, 1, 3], // 37
    [1, 3, 2, 3, 1, 1], // 38
    [2, 1, 1, 3, 1, 3], // 39
    [2, 3, 1, 1, 1, 3], // 40
    [2, 3, 1, 3, 1, 1], // 41
    [1, 1, 2, 1, 3, 3], // 42
    [1, 1, 2, 3, 3, 1], // 43
    [1, 3, 2, 1, 3, 1], // 44
    [1, 1, 3, 1, 2, 3], // 45
    [1, 1, 3, 3, 2, 1], // 46
    [1, 3, 3, 1, 2, 1], // 47
    [3, 1, 3, 1, 2, 1], // 48
    [2, 1, 1, 3, 3, 1], // 49
    [2, 3, 1, 1, 3, 1], // 50
    [2, 1, 3, 1, 1, 3], // 51
    [2, 1, 3, 3, 1, 1], // 52
    [2, 1, 3, 1, 3, 1], // 53
    [3, 1, 1, 1, 2, 3], // 54
    [3, 1, 1, 3, 2, 1], // 55
    [3, 3, 1, 1, 2, 1], // 56
    [3, 1, 2, 1, 1, 3], // 57
    [3, 1, 2, 3, 1, 1], // 58
    [3, 3, 2, 1, 1, 1], // 59
    [3, 1, 4, 1, 1, 1], // 60
    [2, 2, 1, 4, 1, 1], // 61
    [4, 3, 1, 1, 1, 1], // 62
    [1, 1, 1, 2, 2, 4], // 63
    [1, 1, 1, 4, 2, 2], // 64
    [1, 2, 1, 1, 2, 4], // 65
    [1, 2, 1, 4, 2, 1], // 66
    [1, 4, 1, 1, 2, 2], // 67
    [1, 4, 1, 2, 2, 1], // 68
    [1, 1, 2, 2, 1, 4], // 69
    [1, 1, 2, 4, 1, 2], // 70
    [1, 2, 2, 1, 1, 4], // 71
    [1, 2, 2, 4, 1, 1], // 72
    [1, 4, 2, 1, 1, 2], // 73
    [1, 4, 2, 2, 1, 1], // 74
    [2, 4, 1, 2, 1, 1], // 75
    [2, 2, 1, 1, 1, 4], // 76
    [4, 1, 3, 1, 1, 1], // 77
    [2, 4, 1, 1, 1, 2], // 78
    [1, 3, 4, 1, 1, 1], // 79
    [1, 1, 1, 2, 4, 2], // 80
    [1, 2, 1, 1, 4, 2], // 81
    [1, 2, 1, 2, 4, 1], // 82
    [1, 1, 4, 2, 1, 2], // 83
    [1, 2, 4, 1, 1, 2], // 84
    [1, 2, 4, 2, 1, 1], // 85
    [4, 1, 1, 2, 1, 2], // 86
    [4, 2, 1, 1, 1, 2], // 87
    [4, 2, 1, 2, 1, 1], // 88
    [2, 1, 2, 1, 4, 1], // 89
    [2, 1, 4, 1, 2, 1], // 90
    [4, 1, 2, 1, 2, 1], // 91
    [1, 1, 1, 1, 4, 3], // 92
    [1, 1, 1, 3, 4, 1], // 93
    [1, 3, 1, 1, 4, 1], // 94
    [1, 1, 4, 1, 1, 3], // 95
    [1, 1, 4, 3, 1, 1], // 96
    [4, 1, 1, 1, 1, 3], // 97
    [4, 1, 1, 3, 1, 1], // 98 (SHIFT)
    [1, 1, 3, 1, 4, 1], // 99 (CODE C)
    [1, 1, 4, 1, 3, 1], // 100 (CODE B)
    [3, 1, 1, 1, 4, 1], // 101 (CODE A)
    [4, 1, 1, 1, 3, 1], // 102 (FNC1)
    [2, 1, 1, 4, 1, 2], // 103 (START A)
    [2, 1, 1, 2, 1, 4], // 104 (START B)
    [2, 1, 1, 2, 3, 2], // 105 (START C)
];

/// ISO/IEC 15417 Code 128 Stop pattern (value 106, 13 modules: `1100011101011`).
const CODE128_STOP_PATTERN: [u8; 7] = [2, 3, 3, 1, 1, 1, 2];

/// Code 128 special control symbol values per ISO/IEC 15417.
const CODE128_SHIFT: u8 = 98;
const CODE128_CODE_C: u8 = 99;
const CODE128_CODE_B: u8 = 100;
const CODE128_CODE_A: u8 = 101;
const CODE128_FNC1: u8 = 102;
const CODE128_START_A: u8 = 103;
const CODE128_START_B: u8 = 104;
const CODE128_START_C: u8 = 105;

/// ISO/IEC 16390 ITF-14 digit bar/space width patterns (`false` = narrow 1X, `true` = wide 3X).
const ITF_DIGIT_WIDE: [[bool; 5]; 10] = [
    [false, false, true, true, false], // 0: nnWWn
    [true, false, false, false, true], // 1: WnnnW
    [false, true, false, false, true], // 2: nWnnW
    [true, true, false, false, false], // 3: WWnnn
    [false, false, true, false, true], // 4: nnWnW
    [true, false, true, false, false], // 5: WnWnn
    [false, true, true, false, false], // 6: nWWnn
    [false, false, false, true, true], // 7: nnnWW
    [true, false, false, true, false], // 8: WnnWn
    [false, true, false, true, false], // 9: nWnWn
];

/// Integer wide-to-narrow bar ratio for thermal ITF-14 (ISO/IEC 16390 allows 2.25:1..3.0:1).
const ITF_WIDE_MODULES: usize = 3;

/// ISO/IEC 15420 EAN-13 L-code (odd parity) 7-bit patterns for digits `0..=9`.
const EAN13_L_CODES: [u8; 10] = [
    0b000_1101, // 0
    0b001_1001, // 1
    0b001_0011, // 2
    0b011_1101, // 3
    0b010_0011, // 4
    0b011_0001, // 5
    0b010_1111, // 6
    0b011_1011, // 7
    0b011_0111, // 8
    0b000_1011, // 9
];

/// ISO/IEC 15420 EAN-13 G-code (even parity) 7-bit patterns for digits `0..=9`.
const EAN13_G_CODES: [u8; 10] = [
    0b010_0111, // 0
    0b011_0011, // 1
    0b001_1011, // 2
    0b010_0001, // 3
    0b001_1101, // 4
    0b011_1001, // 5
    0b000_0101, // 6
    0b001_0001, // 7
    0b000_1001, // 8
    0b001_0111, // 9
];

/// ISO/IEC 15420 EAN-13 R-code (even parity) 7-bit patterns for digits `0..=9`.
const EAN13_R_CODES: [u8; 10] = [
    0b111_0010, // 0
    0b110_0110, // 1
    0b110_1100, // 2
    0b100_0010, // 3
    0b101_1100, // 4
    0b100_1110, // 5
    0b101_0000, // 6
    0b100_0100, // 7
    0b100_1000, // 8
    0b111_0100, // 9
];

/// ISO/IEC 15420 EAN-13 first-digit parity masks (`false` = L-code, `true` = G-code).
const EAN13_PARITY: [[bool; 6]; 10] = [
    [false, false, false, false, false, false], // 0: LLLLLL
    [false, false, true, false, true, true],    // 1: LLGLGG
    [false, false, true, true, false, true],    // 2: LLGGLG
    [false, false, true, true, true, false],    // 3: LLGGGL
    [false, true, false, false, true, true],    // 4: LGLLGG
    [false, true, true, false, false, true],    // 5: LGGLLG
    [false, true, true, true, false, false],    // 6: LGGGLL
    [false, true, false, true, false, true],    // 7: LGLGLG
    [false, true, false, true, true, false],    // 8: LGLGGL
    [false, true, true, false, true, false],    // 9: LGGLGL
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum C128Input {
    Byte(u8),
    Fnc1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
enum C128Subset {
    A = 0,
    B = 1,
    C = 2,
}

const ALL_SUBSETS: [C128Subset; 3] = [C128Subset::A, C128Subset::B, C128Subset::C];

impl C128Subset {
    const fn start_code(self) -> u8 {
        match self {
            Self::A => CODE128_START_A,
            Self::B => CODE128_START_B,
            Self::C => CODE128_START_C,
        }
    }

    const fn latch_code(self) -> u8 {
        match self {
            Self::A => CODE128_CODE_A,
            Self::B => CODE128_CODE_B,
            Self::C => CODE128_CODE_C,
        }
    }
}

const fn encode_in_subset_a(byte: u8) -> Option<u8> {
    match byte {
        32..=95 => Some(byte - 32),
        0..=31 => Some(byte + 64),
        _ => None,
    }
}

const fn encode_in_subset_b(byte: u8) -> Option<u8> {
    match byte {
        32..=127 => Some(byte - 32),
        _ => None,
    }
}

const fn digit_pair_value(first: C128Input, second: C128Input) -> Option<u8> {
    match (first, second) {
        (C128Input::Byte(a @ b'0'..=b'9'), C128Input::Byte(b @ b'0'..=b'9')) => {
            Some((a - b'0') * 10 + (b - b'0'))
        }
        _ => None,
    }
}

#[derive(Clone, Copy)]
struct C128Transition {
    cost: usize,
    next_pos: usize,
    next_subset: C128Subset,
    emit: [u8; 2],
    emit_len: u8,
}

const C128_INF_COST: usize = usize::MAX / 4;

fn best_direct_or_shift_transition(
    items: &[C128Input],
    dp: &[[C128Transition; 3]],
    pos: usize,
    subset: C128Subset,
    byte: u8,
    best: &mut C128Transition,
) {
    let mut consider = |tr: C128Transition| {
        if tr.cost < best.cost {
            *best = tr;
        }
    };
    match subset {
        C128Subset::A => {
            if let Some(code) = encode_in_subset_a(byte) {
                let next_cost = dp[pos + 1][C128Subset::A as usize].cost;
                consider(C128Transition {
                    cost: 1 + next_cost,
                    next_pos: pos + 1,
                    next_subset: C128Subset::A,
                    emit: [code, 0],
                    emit_len: 1,
                });
            }
            if let Some(code) = encode_in_subset_b(byte) {
                let next_cost = dp[pos + 1][C128Subset::A as usize].cost;
                consider(C128Transition {
                    cost: 2 + next_cost,
                    next_pos: pos + 1,
                    next_subset: C128Subset::A,
                    emit: [CODE128_SHIFT, code],
                    emit_len: 2,
                });
            }
        }
        C128Subset::B => {
            if let Some(code) = encode_in_subset_b(byte) {
                let next_cost = dp[pos + 1][C128Subset::B as usize].cost;
                consider(C128Transition {
                    cost: 1 + next_cost,
                    next_pos: pos + 1,
                    next_subset: C128Subset::B,
                    emit: [code, 0],
                    emit_len: 1,
                });
            }
            if let Some(code) = encode_in_subset_a(byte) {
                let next_cost = dp[pos + 1][C128Subset::B as usize].cost;
                consider(C128Transition {
                    cost: 2 + next_cost,
                    next_pos: pos + 1,
                    next_subset: C128Subset::B,
                    emit: [CODE128_SHIFT, code],
                    emit_len: 2,
                });
            }
        }
        C128Subset::C => {
            if pos + 1 < items.len()
                && let Some(pair) = digit_pair_value(items[pos], items[pos + 1])
            {
                let next_cost = dp[pos + 2][C128Subset::C as usize].cost;
                consider(C128Transition {
                    cost: 1 + next_cost,
                    next_pos: pos + 2,
                    next_subset: C128Subset::C,
                    emit: [pair, 0],
                    emit_len: 1,
                });
            }
        }
    }
}

fn best_latch_transition(
    items: &[C128Input],
    dp: &[[C128Transition; 3]],
    pos: usize,
    subset: C128Subset,
    byte: u8,
    best: &mut C128Transition,
) {
    let mut consider = |tr: C128Transition| {
        if tr.cost < best.cost {
            *best = tr;
        }
    };
    for target in ALL_SUBSETS {
        if target == subset {
            continue;
        }
        match target {
            C128Subset::A => {
                if let Some(code) = encode_in_subset_a(byte) {
                    let next_cost = dp[pos + 1][C128Subset::A as usize].cost;
                    consider(C128Transition {
                        cost: 2 + next_cost,
                        next_pos: pos + 1,
                        next_subset: C128Subset::A,
                        emit: [target.latch_code(), code],
                        emit_len: 2,
                    });
                }
            }
            C128Subset::B => {
                if let Some(code) = encode_in_subset_b(byte) {
                    let next_cost = dp[pos + 1][C128Subset::B as usize].cost;
                    consider(C128Transition {
                        cost: 2 + next_cost,
                        next_pos: pos + 1,
                        next_subset: C128Subset::B,
                        emit: [target.latch_code(), code],
                        emit_len: 2,
                    });
                }
            }
            C128Subset::C => {
                if pos + 1 < items.len()
                    && let Some(pair) = digit_pair_value(items[pos], items[pos + 1])
                {
                    let next_cost = dp[pos + 2][C128Subset::C as usize].cost;
                    consider(C128Transition {
                        cost: 2 + next_cost,
                        next_pos: pos + 2,
                        next_subset: C128Subset::C,
                        emit: [target.latch_code(), pair],
                        emit_len: 2,
                    });
                }
            }
        }
    }
}

/// Computes the minimum-length Code 128 symbol sequence using exact dynamic programming.
fn encode_code128_items(items: &[C128Input], prepend_fnc1: bool) -> Vec<u8> {
    let n = items.len();
    let empty_tr = C128Transition {
        cost: C128_INF_COST,
        next_pos: n,
        next_subset: C128Subset::B,
        emit: [0, 0],
        emit_len: 0,
    };

    let mut dp = vec![[empty_tr; 3]; n + 1];
    for subset in ALL_SUBSETS {
        dp[n][subset as usize] = C128Transition {
            cost: 0,
            next_pos: n,
            next_subset: subset,
            emit: [0, 0],
            emit_len: 0,
        };
    }

    for pos in (0..n).rev() {
        for subset in ALL_SUBSETS {
            let mut best = empty_tr;
            match items[pos] {
                C128Input::Fnc1 => {
                    let next_cost = dp[pos + 1][subset as usize].cost;
                    best = C128Transition {
                        cost: 1 + next_cost,
                        next_pos: pos + 1,
                        next_subset: subset,
                        emit: [CODE128_FNC1, 0],
                        emit_len: 1,
                    };
                }
                C128Input::Byte(byte) => {
                    best_direct_or_shift_transition(items, &dp, pos, subset, byte, &mut best);
                    best_latch_transition(items, &dp, pos, subset, byte, &mut best);
                }
            }
            dp[pos][subset as usize] = best;
        }
    }

    let preferred_order = [C128Subset::C, C128Subset::B, C128Subset::A];
    let mut best_start = C128Subset::B;
    let mut best_cost = C128_INF_COST;
    for subset in preferred_order {
        let c = dp[0][subset as usize].cost;
        if c < best_cost {
            best_cost = c;
            best_start = subset;
        }
    }

    let mut codewords = Vec::with_capacity(best_cost + 4);
    codewords.push(best_start.start_code());
    if prepend_fnc1 {
        codewords.push(CODE128_FNC1);
    }

    let mut pos = 0;
    let mut subset = best_start;
    while pos < n {
        let tr = dp[pos][subset as usize];
        codewords.extend_from_slice(&tr.emit[..usize::from(tr.emit_len)]);
        pos = tr.next_pos;
        subset = tr.next_subset;
    }

    codewords.push(code128_check_character(&codewords));

    codewords
}

/// Computes the ISO/IEC 15417 modulo 103 check character of `codewords`.
///
/// `codewords` starts with the start character: start + sum(i * val[i] for i >= 1).
fn code128_check_character(codewords: &[u8]) -> u8 {
    let mut checksum = codewords.first().map_or(0, |&start| usize::from(start));
    for (idx, &val) in codewords.iter().enumerate().skip(1) {
        checksum = (checksum + idx * usize::from(val)) % 103;
    }
    u8::try_from(checksum).unwrap_or(0)
}

fn code128_codewords_to_modules(codewords: &[u8]) -> Vec<bool> {
    let mut modules = Vec::with_capacity(codewords.len() * 11 + 13);
    for &cw in codewords {
        let pattern = CODE128_PATTERNS[usize::from(cw)];
        let mut is_bar = true;
        for run in pattern {
            for _ in 0..run {
                modules.push(is_bar);
            }
            is_bar = !is_bar;
        }
    }
    let mut is_bar = true;
    for run in CODE128_STOP_PATTERN {
        for _ in 0..run {
            modules.push(is_bar);
        }
        is_bar = !is_bar;
    }
    modules
}

/// Encodes a Code 128 barcode held in Subset B, one symbol character per data byte.
///
/// Legacy label streams often keep the printer in Subset B. Their symbols are wider than
/// the ones [`encode_code128_raw`] draws wherever the data holds a run of digits.
///
/// # Errors
/// Returns [`RenderError::BarcodeEncoding`] if `data` is empty or holds a byte outside
/// printable ASCII (`0x20..=0x7E`).
pub fn encode_code128_b(layer_id: &str, data: &str) -> Result<LinearBarcodeSymbol, RenderError> {
    if data.is_empty() {
        return Err(RenderError::BarcodeEncoding {
            layer_id: layer_id.to_owned(),
            symbology: "code128_b",
            reason: "Code 128 payload must not be empty".to_owned(),
        });
    }
    let mut codewords = Vec::with_capacity(data.len() + 2);
    codewords.push(CODE128_START_B);
    for byte in data.bytes() {
        let Some(code) = encode_in_subset_b(byte).filter(|_| byte != 0x7F) else {
            return Err(RenderError::BarcodeEncoding {
                layer_id: layer_id.to_owned(),
                symbology: "code128_b",
                reason: "Code 128 Subset B payload must contain only printable ASCII characters"
                    .to_owned(),
            });
        };
        codewords.push(code);
    }
    codewords.push(code128_check_character(&codewords));
    let modules = code128_codewords_to_modules(&codewords);

    Ok(LinearBarcodeSymbol {
        modules,
        payload: data.to_owned(),
        hri: data.to_owned(),
    })
}

/// Encodes a raw Code 128 barcode using optimal dynamic Subset A/B/C compaction.
///
/// # Errors
/// Returns [`RenderError::BarcodeEncoding`] if `data` is empty or contains non-ASCII bytes.
pub fn encode_code128_raw(layer_id: &str, data: &str) -> Result<LinearBarcodeSymbol, RenderError> {
    if data.is_empty() {
        return Err(RenderError::BarcodeEncoding {
            layer_id: layer_id.to_owned(),
            symbology: "code128_raw",
            reason: "Code 128 payload must not be empty".to_owned(),
        });
    }
    if !data.is_ascii() {
        return Err(RenderError::BarcodeEncoding {
            layer_id: layer_id.to_owned(),
            symbology: "code128_raw",
            reason: "Code 128 payload must contain only 7-bit ASCII characters".to_owned(),
        });
    }

    let items: Vec<C128Input> = data.bytes().map(C128Input::Byte).collect();
    let codewords = encode_code128_items(&items, false);
    let modules = code128_codewords_to_modules(&codewords);

    Ok(LinearBarcodeSymbol {
        modules,
        payload: data.to_owned(),
        hri: data.to_owned(),
    })
}

/// Encodes a GS1-128 barcode from an optimized [`EncodedGs1`] contract.
///
/// Prepends the mandatory leading `FNC1` codeword immediately after the Start code and
/// maps every [`Gs1Token::Fnc1`] separator to an exact Code 128 `FNC1` (`102`) symbol.
///
/// # Errors
/// Returns [`RenderError::BarcodeEncoding`] if the GS1 token stream is empty or contains
/// non-ASCII characters.
pub fn encode_gs1_128(
    layer_id: &str,
    encoded: &EncodedGs1,
) -> Result<LinearBarcodeSymbol, RenderError> {
    if encoded.tokens().is_empty() {
        return Err(RenderError::BarcodeEncoding {
            layer_id: layer_id.to_owned(),
            symbology: "gs1_128",
            reason: "GS1-128 token stream must not be empty".to_owned(),
        });
    }

    let mut items = Vec::with_capacity(encoded.element_string().len());
    for token in encoded.tokens() {
        match token {
            Gs1Token::Fnc1 => items.push(C128Input::Fnc1),
            Gs1Token::Data(segment) => {
                if !segment.is_ascii() {
                    return Err(RenderError::BarcodeEncoding {
                        layer_id: layer_id.to_owned(),
                        symbology: "gs1_128",
                        reason: "GS1-128 data segment must contain only 7-bit ASCII characters"
                            .to_owned(),
                    });
                }
                items.extend(segment.bytes().map(C128Input::Byte));
            }
        }
    }

    if items.is_empty() {
        return Err(RenderError::BarcodeEncoding {
            layer_id: layer_id.to_owned(),
            symbology: "gs1_128",
            reason: "GS1-128 payload must not be empty".to_owned(),
        });
    }

    let codewords = encode_code128_items(&items, true);
    let modules = code128_codewords_to_modules(&codewords);

    Ok(LinearBarcodeSymbol {
        modules,
        payload: encoded.element_string().to_owned(),
        hri: encoded.hri().to_owned(),
    })
}

/// Encodes a 14-digit ITF-14 carton barcode using a strict 3:1 wide-to-narrow ratio.
///
/// Produces the exact 135-module ISO/IEC 16390 bit pattern (4-module Start `1010`,
/// 7 interleaved digit pairs of 18 modules each, and 5-module Stop `11101`).
///
/// # Errors
/// Returns [`RenderError::BarcodeEncoding`] if `digits` is not 14 ASCII digits or fails
/// Mod-10 check digit validation.
pub fn encode_itf14(layer_id: &str, digits: &str) -> Result<LinearBarcodeSymbol, RenderError> {
    if digits.len() != 14 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(RenderError::BarcodeEncoding {
            layer_id: layer_id.to_owned(),
            symbology: "itf14",
            reason: format!(
                "ITF-14 requires exactly 14 ASCII digits, got {} characters",
                digits.len()
            ),
        });
    }
    verify_mod10_check_digit(digits).map_err(|err| RenderError::BarcodeEncoding {
        layer_id: layer_id.to_owned(),
        symbology: "itf14",
        reason: err.to_string(),
    })?;

    let mut modules = Vec::with_capacity(135);
    // Start pattern: narrow bar, narrow space, narrow bar, narrow space.
    modules.extend_from_slice(&[true, false, true, false]);

    let bytes = digits.as_bytes();
    for pair in bytes.as_chunks::<2>().0 {
        let d_bar = usize::from(pair[0] - b'0');
        let d_space = usize::from(pair[1] - b'0');
        let bar_pattern = ITF_DIGIT_WIDE[d_bar];
        let space_pattern = ITF_DIGIT_WIDE[d_space];
        for i in 0..5 {
            let bar_w = if bar_pattern[i] { ITF_WIDE_MODULES } else { 1 };
            let space_w = if space_pattern[i] {
                ITF_WIDE_MODULES
            } else {
                1
            };
            modules.extend(std::iter::repeat_n(true, bar_w));
            modules.extend(std::iter::repeat_n(false, space_w));
        }
    }

    // Stop pattern: wide bar (3X), narrow space (1X), narrow bar (1X).
    modules.extend_from_slice(&[true, true, true, false, true]);

    Ok(LinearBarcodeSymbol {
        modules,
        payload: digits.to_owned(),
        hri: digits.to_owned(),
    })
}

/// Encodes a 13-digit EAN-13 retail barcode into its exact 95-module ISO/IEC 15420 pattern.
///
/// # Errors
/// Returns [`RenderError::BarcodeEncoding`] if `digits` is not 13 ASCII digits or fails
/// Mod-10 check digit validation.
pub fn encode_ean13(layer_id: &str, digits: &str) -> Result<LinearBarcodeSymbol, RenderError> {
    if digits.len() != 13 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(RenderError::BarcodeEncoding {
            layer_id: layer_id.to_owned(),
            symbology: "ean13",
            reason: format!(
                "EAN-13 requires exactly 13 ASCII digits, got {} characters",
                digits.len()
            ),
        });
    }
    verify_mod10_check_digit(digits).map_err(|err| RenderError::BarcodeEncoding {
        layer_id: layer_id.to_owned(),
        symbology: "ean13",
        reason: err.to_string(),
    })?;

    let bytes = digits.as_bytes();
    let first_digit = usize::from(bytes[0] - b'0');
    let parity = EAN13_PARITY[first_digit];

    let mut modules = Vec::with_capacity(95);
    // Left guard: 101
    modules.extend_from_slice(&[true, false, true]);

    // Left 6 digits (indices 1..=6) using L or G parity table.
    for (idx, &b) in bytes[1..7].iter().enumerate() {
        let d = usize::from(b - b'0');
        let bits = if parity[idx] {
            EAN13_G_CODES[d]
        } else {
            EAN13_L_CODES[d]
        };
        push_7bit_pattern(&mut modules, bits);
    }

    // Center guard: 01010
    modules.extend_from_slice(&[false, true, false, true, false]);

    // Right 6 digits (indices 7..=12) using R parity table.
    for &b in &bytes[7..13] {
        let d = usize::from(b - b'0');
        push_7bit_pattern(&mut modules, EAN13_R_CODES[d]);
    }

    // Right guard: 101
    modules.extend_from_slice(&[true, false, true]);

    Ok(LinearBarcodeSymbol {
        modules,
        payload: digits.to_owned(),
        hri: digits.to_owned(),
    })
}

fn push_7bit_pattern(modules: &mut Vec<bool>, bits: u8) {
    for shift in (0..7).rev() {
        modules.push(((bits >> shift) & 1) == 1);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn code128_pattern_table_satisfies_iso_15417_invariants() {
        let mut seen = BTreeSet::new();
        for (idx, pat) in CODE128_PATTERNS.iter().enumerate() {
            let sum: u8 = pat.iter().sum();
            assert_eq!(sum, 11, "Code 128 pattern {idx} must sum to 11");
            let bar_sum = pat[0] + pat[2] + pat[4];
            assert_eq!(
                bar_sum % 2,
                0,
                "Code 128 pattern {idx} must have even bar parity"
            );
            assert!(
                seen.insert(*pat),
                "Code 128 pattern {idx} duplicates an earlier pattern"
            );
        }
        assert_eq!(CODE128_STOP_PATTERN.iter().sum::<u8>(), 13);
    }
}
