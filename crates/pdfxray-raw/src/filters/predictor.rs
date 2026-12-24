//! The PNG (10–15) and TIFF (2) predictors of `/DecodeParms`, run after `Flate` and `LZW`.

use super::{DecodeIssue, Resolver, Step, StepStatus, int_param};
use crate::{Dict, Name};

/// Predictor rows wider than this (16 MiB) are refused instead of allocated.
const MAX_ROW_BYTES: usize = 16 * 1024 * 1024;

struct Predictor {
    kind: i64,
    colors: usize,
    bits: usize,
    columns: usize,
}

/// Applies `/Predictor` to a successfully (or partly) decoded Flate/LZW step.
pub(super) fn predict(
    step: Step,
    parms: &Dict,
    resolve: Resolver<'_>,
    filter: &Name,
    issues: &mut Vec<DecodeIssue>,
    limit: usize,
) -> Step {
    // No /Predictor, or 1, means none.
    let Some(kind) = int_param(parms, b"Predictor", resolve).filter(|&k| k > 1) else {
        return step;
    };
    let get = |key: &[u8], default: i64| int_param(parms, key, resolve).unwrap_or(default);
    let colors = usize::try_from(get(b"Colors", 1))
        .ok()
        .filter(|c| (1..=64).contains(c));
    let bits = usize::try_from(get(b"BitsPerComponent", 8))
        .ok()
        .filter(|b| matches!(b, 1 | 2 | 4 | 8 | 16));
    let columns = usize::try_from(get(b"Columns", 1))
        .ok()
        .filter(|c| (1..=1 << 24).contains(c));
    let valid_kind = kind == 2 || (10..=15).contains(&kind);
    let (Some(colors), Some(bits), Some(columns), true) = (colors, bits, columns, valid_kind) else {
        issues.push(DecodeIssue::BadPredictorParams(filter.clone()));
        return step;
    };
    let predictor = Predictor {
        kind,
        colors,
        bits,
        columns,
    };
    let row_bits = colors * bits * columns;
    if row_bits.div_ceil(8) > MAX_ROW_BYTES {
        issues.push(DecodeIssue::BadPredictorParams(filter.clone()));
        return step;
    }
    let row_bytes = row_bits.div_ceil(8);
    let mut bytes = step.bytes;
    let truncated_row = if predictor.kind == 2 {
        tiff_predict(&mut bytes, &predictor, row_bytes)
    } else {
        let (out, partial) = png_predict(&bytes, row_bytes, (colors * bits).div_ceil(8), limit);
        bytes = out;
        partial
    };
    if truncated_row && step.status == StepStatus::Done {
        issues.push(DecodeIssue::TruncatedPredictorRow(filter.clone()));
    }
    Step {
        bytes,
        status: step.status,
    }
}

/// Undoes PNG row filters. Returns the data and whether the last row was short.
fn png_predict(data: &[u8], row_bytes: usize, bpp: usize, limit: usize) -> (Vec<u8>, bool) {
    let mut out = Vec::with_capacity(data.len());
    let mut prev = vec![0u8; row_bytes];
    let mut short = false;
    for chunk in data.chunks(row_bytes + 1) {
        let tag = chunk[0];
        let mut row = chunk[1..].to_vec();
        if row.len() < row_bytes {
            short = true;
        }
        for i in 0..row.len() {
            let left = if i >= bpp { row[i - bpp] } else { 0 };
            let up = prev.get(i).copied().unwrap_or(0);
            let up_left = if i >= bpp {
                prev.get(i - bpp).copied().unwrap_or(0)
            } else {
                0
            };
            let add = match tag {
                1 => left,
                2 => up,
                3 => u8::midpoint(left, up),
                4 => paeth(left, up, up_left),
                _ => 0,
            };
            row[i] = row[i].wrapping_add(add);
        }
        out.extend_from_slice(&row);
        // Only the last chunk can be short, and nothing reads `prev` after it.
        prev = row;
        if out.len() >= limit {
            out.truncate(limit);
            break;
        }
    }
    (out, short)
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let (ia, ib, ic) = (i32::from(a), i32::from(b), i32::from(c));
    let p = ia + ib - ic;
    let (pa, pb, pc) = ((p - ia).abs(), (p - ib).abs(), (p - ic).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// Undoes TIFF predictor 2 in place. Returns whether the last row was short.
fn tiff_predict(data: &mut [u8], p: &Predictor, row_bytes: usize) -> bool {
    let mut short = false;
    for row in data.chunks_mut(row_bytes) {
        if row.len() < row_bytes {
            short = true;
        }
        match p.bits {
            8 => {
                for i in p.colors..row.len() {
                    row[i] = row[i].wrapping_add(row[i - p.colors]);
                }
            }
            16 => {
                let step = p.colors * 2;
                let mut i = step;
                while i + 1 < row.len() {
                    let prev = u16::from_be_bytes([row[i - step], row[i - step + 1]]);
                    let cur = u16::from_be_bytes([row[i], row[i + 1]]);
                    let sum = cur.wrapping_add(prev).to_be_bytes();
                    row[i] = sum[0];
                    row[i + 1] = sum[1];
                    i += 2;
                }
            }
            bits => {
                let samples = (row.len() * 8 / bits).min(p.columns * p.colors);
                // 1, 2 or 4 bits: a sample and the sum of two fit in a byte.
                let mask: u8 = (1 << bits) - 1;
                let read = |row: &[u8], s: usize| -> u8 {
                    let bit = s * bits;
                    let shift = 8 - bits - (bit % 8);
                    (row[bit / 8] >> shift) & mask
                };
                for s in p.colors..samples {
                    let sum = (read(row, s) + read(row, s - p.colors)) & mask;
                    let bit = s * bits;
                    let shift = 8 - bits - (bit % 8);
                    let cleared = row[bit / 8] & !(mask << shift);
                    row[bit / 8] = cleared | (sum << shift);
                }
            }
        }
    }
    short
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::super::Decoded;
    use super::super::test_util::{dict, run, zlib};
    use super::*;
    use crate::Object;

    #[test]
    fn png_predictors() {
        // Two rows of three bytes: Sub then Up.
        let filtered = [1, 1, 1, 1, 2, 1, 1, 1];
        let parms = dict(vec![("Predictor", Object::Int(12)), ("Columns", Object::Int(3))]);
        let d = dict(vec![
            ("Filter", Object::Name(Name::new("FlateDecode"))),
            ("DecodeParms", Object::Dict(parms)),
        ]);
        let out = run(&zlib(&filtered), &d);

        assert_eq!(out.bytes, [1, 2, 3, 2, 3, 4]);
        assert!(out.complete);
    }

    #[test]
    fn png_average_rounds_down_and_does_not_overflow() {
        // Under [250 251], an Average row: byte 0 adds 250 / 2 = 125 to 75; byte 1 adds
        // (200 + 251) / 2 = 225, rounded down, to 10. Neither sum fits in a byte before halving.
        assert_eq!(
            png_predict(&[0, 250, 251, 3, 75, 10], 2, 1, 100),
            (vec![250, 251, 200, 235], false)
        );
        // Smoke: under [2 3], small values halve the same way: 1 + 1, then (2 + 3) / 2 = 2, + 1.
        assert_eq!(
            png_predict(&[0, 2, 3, 3, 1, 1], 2, 1, 100),
            (vec![2, 3, 2, 3], false)
        );
    }

    #[test]
    fn png_average_and_paeth() {
        assert_eq!(png_predict(&[3, 10, 10, 3, 2, 2], 2, 1, 100).0, [10, 15, 7, 13]);
        assert_eq!(png_predict(&[0, 5, 5, 4, 1, 1], 2, 1, 100).0, [5, 5, 6, 7]);
        // Paeth row under [20 20]: byte 0 has no left or upper-left and takes up (246 + 20);
        // byte 1 has left 10, up 20, upper-left 20 and takes left.
        assert_eq!(
            png_predict(&[0, 20, 20, 4, 246, 0], 2, 1, 100).0,
            [20, 20, 10, 10]
        );
        // One-byte rows: the first byte has no upper-left, so Paeth(0, 1, 0) takes up.
        assert_eq!(png_predict(&[0, 1, 4, 0], 1, 1, 100).0, [1, 1]);
        // The limit stops after the row that reaches it, before the short third row.
        assert_eq!(png_predict(&[0, 1, 0, 2, 0], 1, 1, 2), (vec![1, 2], false));
        // Smoke: without the limit the empty third row is read and reported short.
        assert_eq!(png_predict(&[0, 1, 0, 2, 0], 1, 1, 100), (vec![1, 2], true));
    }

    #[test]
    fn paeth_picks_the_nearest_of_left_up_and_upper_left() {
        // (left, up, upper-left): ties between left and the others go to left, between up and
        // upper-left go to up (ISO 32000-2 §7.4.4.4 uses the PNG rule).
        let picks = [
            paeth(10, 20, 20),
            paeth(0, 1, 0),
            paeth(5, 10, 8),
            paeth(8, 11, 10),
            paeth(11, 8, 10),
        ];

        assert_eq!(picks, [10, 1, 8, 8, 8]);
        // Smoke: when all three are equal the result is that value.
        assert_eq!(paeth(7, 7, 7), 7);
    }

    #[test]
    fn tiff_predictor_8_and_sub_byte() {
        let mut eight = vec![1, 1, 1, 5, 1, 0];
        let p8 = Predictor {
            kind: 2,
            colors: 1,
            bits: 8,
            columns: 3,
        };
        assert!(!tiff_predict(&mut eight, &p8, 3));
        assert_eq!(eight, [1, 2, 3, 5, 6, 6]);

        let mut one_bit = vec![0b1100_0000u8];
        let p1 = Predictor {
            kind: 2,
            colors: 1,
            bits: 1,
            columns: 8,
        };
        tiff_predict(&mut one_bit, &p1, 1);
        assert_eq!(one_bit, [0b1000_0000]);
    }

    #[test]
    fn tiff_predictor_sub_byte_and_short_rows() {
        // 2-bit samples, two colours, two columns: 01 10 | 01 01 becomes 01 10 | 10 11.
        let two_colors = Predictor {
            kind: 2,
            colors: 2,
            bits: 2,
            columns: 2,
        };
        let mut one_row = vec![0x65];
        assert!(!tiff_predict(&mut one_row, &two_colors, 1));
        assert_eq!(one_row, [0x6B]);

        // 2-bit samples, one colour, eight columns (two bytes a row), then a one-byte row:
        // the running sums 1 2 3 0 repeat, and the short row is read only as far as it goes.
        let eight_columns = Predictor {
            kind: 2,
            colors: 1,
            bits: 2,
            columns: 8,
        };
        let mut short_tail = vec![0x55; 3];
        assert!(tiff_predict(&mut short_tail, &eight_columns, 2));
        assert_eq!(short_tail, [0x6C; 3]);

        // 16-bit samples, two columns (four bytes a row), then a three-byte row with only one
        // whole sample: that row is left as it is.
        let sixteen = Predictor {
            kind: 2,
            colors: 1,
            bits: 16,
            columns: 2,
        };
        let mut odd_tail = vec![0, 1, 0, 2, 0, 1, 0];
        assert!(tiff_predict(&mut odd_tail, &sixteen, 4));
        assert_eq!(odd_tail, [0, 1, 0, 3, 0, 1, 0]);

        // Smoke: an 8-bit short row is summed as far as it goes and reported.
        let eight = Predictor {
            kind: 2,
            colors: 1,
            bits: 8,
            columns: 3,
        };
        let mut eight_tail = vec![1, 1, 1, 5, 1];
        assert!(tiff_predict(&mut eight_tail, &eight, 3));
        assert_eq!(eight_tail, [1, 2, 3, 5, 6]);
    }

    /// One row of a predictor table: the `/DecodeParms` entries, the inflated data, the result.
    type PredictorCase = (Vec<(&'static str, i64)>, Vec<u8>, Decoded);

    #[test]
    fn predictor_parameters_are_used_up_to_their_limits_and_flagged_past_them() {
        let flate = |bytes: &[u8], issues: Vec<DecodeIssue>| Decoded {
            bytes: bytes.to_vec(),
            filters: vec![Name::new("FlateDecode")],
            complete: issues.is_empty(),
            applied: 1,
            issues,
        };
        let bad = || vec![DecodeIssue::BadPredictorParams(Name::new("FlateDecode"))];
        let short = || vec![DecodeIssue::TruncatedPredictorRow(Name::new("FlateDecode"))];
        let cases: Vec<PredictorCase> = vec![
            // /Columns 0 and /Colors 0 are refused; the data is returned without the predictor.
            (
                vec![("Predictor", 12), ("Columns", 0)],
                b"abc".to_vec(),
                flate(b"abc", bad()),
            ),
            (
                vec![("Predictor", 12), ("Colors", 0)],
                b"abc".to_vec(),
                flate(b"abc", bad()),
            ),
            // One bit per component is valid: 1 1 becomes 1 0 (the second bit wraps to 0).
            (
                vec![("Predictor", 2), ("BitsPerComponent", 1), ("Columns", 8)],
                vec![0xC0],
                flate(&[0x80], vec![]),
            ),
            // /Columns defaults to 1: two one-byte rows, Up filter.
            (vec![("Predictor", 12)], vec![2, 5, 2, 1], flate(&[5, 6], vec![])),
            // A row of exactly 16 MiB is still allowed; this data ends inside it.
            (
                vec![("Predictor", 12), ("Columns", 1 << 24)],
                vec![0, 1, 2],
                flate(&[1, 2], short()),
            ),
            // Three 8-bit colours make three bytes per pixel for the Sub filter.
            (
                vec![("Predictor", 11), ("Colors", 3), ("Columns", 2)],
                vec![1, 10, 20, 30, 1, 2, 3],
                flate(&[10, 20, 30, 11, 22, 33], vec![]),
            ),
        ];
        for (parms, data, expected) in cases {
            let label = format!("{parms:?}");
            let parms = dict(parms.into_iter().map(|(k, v)| (k, Object::Int(v))).collect());
            let d = dict(vec![
                ("Filter", Object::Name(Name::new("FlateDecode"))),
                ("DecodeParms", Object::Dict(parms)),
            ]);

            assert_eq!(run(&zlib(&data), &d), expected, "{label}");
        }
        // Smoke: two colours at 2^24 columns make a 32 MiB row, which is refused.
        let wide = dict(vec![
            ("Predictor", Object::Int(12)),
            ("Colors", Object::Int(2)),
            ("Columns", Object::Int(1 << 24)),
        ]);
        let d = dict(vec![
            ("Filter", Object::Name(Name::new("FlateDecode"))),
            ("DecodeParms", Object::Dict(wide)),
        ]);
        assert_eq!(run(&zlib(&[0, 1, 2]), &d), flate(&[0, 1, 2], bad()));
    }

    #[test]
    fn all_five_png_row_filters() {
        let filtered = [
            0, 1, 2, 3, // None
            1, 1, 1, 1, // Sub
            2, 1, 1, 1, // Up
            3, 2, 2, 2, // Average
            4, 1, 1, 1, // Paeth
        ];
        let (out, short) = png_predict(&filtered, 3, 1, 1000);

        assert_eq!(out, [1, 2, 3, 1, 2, 3, 2, 3, 4, 3, 5, 6, 4, 6, 7]);
        assert!(!short);
        // Smoke: unknown filter tags leave the row untouched.
        assert_eq!(png_predict(&[9, 7, 8, 9], 3, 1, 1000).0, [7, 8, 9]);
    }

    #[test]
    fn png_predictor_uses_bytes_per_pixel_for_the_left_neighbour() {
        // Two RGB pixels, Sub filter: the left neighbour is three bytes back.
        let (out, _) = png_predict(&[1, 10, 20, 30, 1, 2, 3], 6, 3, 1000);

        assert_eq!(out, [10, 20, 30, 11, 22, 33]);
    }

    #[test]
    fn short_last_png_row_is_flagged() {
        let parms = dict(vec![("Predictor", Object::Int(12)), ("Columns", Object::Int(3))]);
        let d = dict(vec![
            ("Filter", Object::Name(Name::new("FlateDecode"))),
            ("DecodeParms", Object::Dict(parms)),
        ]);
        let out = run(&zlib(&[2, 1, 2, 3, 2, 1]), &d);

        assert_eq!(out.bytes, [1, 2, 3, 2]);
        assert!(!out.complete);
        assert_eq!(
            out.issues,
            vec![DecodeIssue::TruncatedPredictorRow(Name::new("FlateDecode"))]
        );
    }

    #[test]
    fn tiff_predictor_16_bit_and_rgb() {
        let mut sixteen = vec![0, 1, 0, 1, 0xFF, 0xFF, 0, 2];
        let p16 = Predictor {
            kind: 2,
            colors: 1,
            bits: 16,
            columns: 4,
        };
        assert!(!tiff_predict(&mut sixteen, &p16, 8));
        assert_eq!(sixteen, [0, 1, 0, 2, 0, 1, 0, 3]);

        let mut rgb = vec![1, 2, 3, 1, 1, 1];
        let p3 = Predictor {
            kind: 2,
            colors: 3,
            bits: 8,
            columns: 2,
        };
        tiff_predict(&mut rgb, &p3, 6);
        assert_eq!(rgb, [1, 2, 3, 2, 3, 4]);
    }

    #[test]
    fn tiff_predictor_through_the_chain() {
        let parms = dict(vec![("Predictor", Object::Int(2)), ("Columns", Object::Int(4))]);
        let d = dict(vec![
            ("Filter", Object::Name(Name::new("Fl"))),
            ("DP", Object::Dict(parms)),
        ]);
        let out = run(&zlib(&[5, 1, 1, 1, 9, 0, 0, 1]), &d);

        assert_eq!(out.bytes, [5, 6, 7, 8, 9, 9, 9, 10]);
        assert!(out.complete);
    }
}
